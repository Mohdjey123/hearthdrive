//! Sending only what changed in a file.
//!
//! The side with an older version of the file cuts it into chunks where the
//! content says so (not every so many bytes), and lists them by hash. The
//! side with the new version cuts it the same way and sends the chunks the
//! other does not have, with "copy this from your version" for the rest.
//! Bytes added in the middle only change the chunks around them.
//!
//! What is sent is a stream of parts: 17 bytes (kind, two numbers), and for
//! new content the bytes themselves. Whoever puts the file together checks
//! its BLAKE3 afterwards, so a list that no longer fits the file on the disk
//! can not go unnoticed.

use axum::body::Body;
use bytes::{Buf, Bytes, BytesMut};
use futures_util::StreamExt;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::mpsc;

/// Files smaller than this are sent whole.
pub const MIN_SIZE: u64 = 1024 * 1024;
/// Bytes one chunk takes in a list: half a BLAKE3, and its length.
const ENTRY: usize = 20;
/// The largest list accepted from another device.
pub const MAX_LIST: usize = 32 * 1024 * 1024;
/// Chunks are 2^bits bytes long on average (and a little more).
const BITS: std::ops::RangeInclusive<u32> = 16..=22;
/// Each thread cuts this much; a chunk ends at every multiple of it.
const SEGMENT: u64 = 64 * 1024 * 1024;
const THREADS: usize = if cfg!(target_os = "android") { 2 } else { 4 };
/// Bytes read at once, and how many reads may wait to be sent.
const READ: usize = 512 * 1024;
const READ_AHEAD: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chunk {
    hash: [u8; 16],
    len: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    /// Bytes of the new version, sent along.
    New { from: u64, len: u64 },
    /// Bytes the other side has in its version.
    Old { from: u64, len: u64 },
}

/// How a new version is made out of an older one.
pub struct Plan {
    parts: Vec<Part>,
    /// BLAKE3 of the whole new version.
    pub hash: String,
}

/// The chunk size for a file of `size` bytes: at most about 16,000 chunks,
/// until they are as large as they get.
pub fn bits_for(size: u64) -> u32 {
    (64 - (size >> 14).leading_zeros()).clamp(*BITS.start(), *BITS.end())
}

pub fn valid_bits(bits: u32) -> bool {
    BITS.contains(&bits)
}

/// One random number per byte value. Made from a hash so every version of
/// the app has the same: devices must cut the same content alike.
fn gear() -> &'static [u64; 256] {
    static GEAR: std::sync::OnceLock<[u64; 256]> = std::sync::OnceLock::new();
    GEAR.get_or_init(|| {
        std::array::from_fn(|i| {
            let hash = blake3::derive_key("HearthDrive 2026 content chunks", &[i as u8]);
            u64::from_le_bytes(hash[..8].try_into().unwrap())
        })
    })
}

/// Where the first chunk of `data` ends. `None` if that takes more data;
/// `last`: there is none.
fn cut(data: &[u8], bits: u32, last: bool) -> Option<usize> {
    let (min, max) = (1usize << (bits - 2), 1usize << (bits + 2));
    let mask = u64::MAX << (64 - bits);
    let gear = gear();
    let mut h = 0u64;
    let end = data.len().min(max);
    for (i, b) in data.iter().enumerate().take(end).skip(min) {
        h = (h << 1).wrapping_add(gear[*b as usize]);
        if h & mask == 0 {
            return Some(i + 1);
        }
    }
    (end == max || last).then_some(end)
}

fn cut_segment(path: &Path, start: u64, len: u64, bits: u32) -> Result<Vec<Chunk>> {
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(start))?;
    let mut file = file.take(len);
    let max = 1usize << (bits + 2);
    let mut buf = vec![0u8; (2 * max).max(1024 * 1024)];
    let (mut from, mut to, mut left) = (0, 0, len);
    let mut chunks = Vec::new();
    loop {
        while to < buf.len() && left > 0 {
            let n = file.read(&mut buf[to..])?;
            if n == 0 {
                return Err(Error::new(ErrorKind::UnexpectedEof, "the file became shorter"));
            }
            to += n;
            left -= n as u64;
        }
        while from < to {
            let Some(n) = cut(&buf[from..to], bits, left == 0) else { break };
            let hash = blake3::hash(&buf[from..from + n]);
            chunks.push(Chunk { hash: hash.as_bytes()[..16].try_into().unwrap(), len: n as u32 });
            from += n;
        }
        if left == 0 && from == to {
            return Ok(chunks);
        }
        buf.copy_within(from..to, 0);
        to -= from;
        from = 0;
    }
}

/// Cuts a file into chunks, on a few threads.
pub fn chunks_of(path: &Path, size: u64, bits: u32) -> Result<Vec<Chunk>> {
    let segments = size.div_ceil(SEGMENT) as usize;
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<Option<Vec<Chunk>>>> = Mutex::new(vec![None; segments]);
    let work = || -> Result<()> {
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= segments {
                return Ok(());
            }
            let start = i as u64 * SEGMENT;
            let chunks = cut_segment(path, start, SEGMENT.min(size - start), bits)?;
            done.lock().unwrap()[i] = Some(chunks);
        }
    };
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..THREADS.min(segments)).map(|_| scope.spawn(work)).collect();
        threads.into_iter().try_for_each(|t| t.join().unwrap_or_else(|_| Err(Error::other("cutting the file failed"))))
    })?;
    Ok(done.into_inner().unwrap().into_iter().flatten().flatten().collect())
}

pub fn hash_of(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        match file.read(&mut buf)? {
            0 => return Ok(hasher.finalize().to_hex().to_string()),
            n => hasher.update(&buf[..n]),
        };
    }
}

pub fn write_list(chunks: &[Chunk]) -> Vec<u8> {
    chunks.iter().flat_map(|c| c.hash.into_iter().chain(c.len.to_le_bytes())).collect()
}

pub fn read_list(bytes: &[u8]) -> Option<Vec<Chunk>> {
    bytes.len().is_multiple_of(ENTRY).then(|| {
        bytes
            .chunks_exact(ENTRY)
            .map(|e| Chunk { hash: e[..16].try_into().unwrap(), len: u32::from_le_bytes(e[16..].try_into().unwrap()) })
            .collect()
    })
}

/// What to send of `path` to a side that has the chunks `theirs`. `None` if
/// it has too little of it to be worth the trouble. `hash`: the file's
/// BLAKE3, when known.
pub fn plan(path: &Path, bits: u32, theirs: &[Chunk], hash: Option<String>) -> Result<Option<Plan>> {
    let size = std::fs::metadata(path)?.len();
    let (mine, hash) = std::thread::scope(|scope| {
        let whole = hash.is_none().then(|| scope.spawn(|| hash_of(path)));
        let mine = chunks_of(path, size, bits);
        let hash = match whole {
            Some(t) => t.join().unwrap_or_else(|_| Err(Error::other("hashing the file failed"))),
            None => Ok(hash.unwrap_or_default()),
        };
        (mine, hash)
    });
    let parts = parts_of(&mine?, theirs);
    let new: u64 = parts.iter().map(|p| if let Part::New { len, .. } = p { *len } else { 0 }).sum();
    Ok((new < size - size / 10).then_some(Plan { parts, hash: hash? }))
}

fn parts_of(mine: &[Chunk], theirs: &[Chunk]) -> Vec<Part> {
    let mut have = HashMap::with_capacity(theirs.len());
    let mut at = 0u64;
    for c in theirs {
        have.entry((c.hash, c.len)).or_insert(at);
        at += c.len as u64;
    }
    let mut parts: Vec<Part> = Vec::new();
    let mut at = 0u64;
    for c in mine {
        let n = c.len as u64;
        match (parts.last_mut(), have.get(&(c.hash, c.len))) {
            (Some(Part::Old { from, len }), Some(old)) if *from + *len == *old => *len += n,
            (_, Some(old)) => parts.push(Part::Old { from: *old, len: n }),
            (Some(Part::New { len, .. }), None) => *len += n,
            (_, None) => parts.push(Part::New { from: at, len: n }),
        }
        at += n;
    }
    parts
}

impl Plan {
    /// The parts that make the new version from byte `offset` on.
    fn from(&self, offset: u64) -> Vec<Part> {
        let mut skip = offset;
        let mut out = Vec::new();
        for part in &self.parts {
            let (Part::New { from, len } | Part::Old { from, len }) = *part;
            let cut = skip.min(len);
            skip -= cut;
            if cut < len {
                let (from, len) = (from + cut, len - cut);
                out.push(if matches!(part, Part::New { .. }) { Part::New { from, len } } else { Part::Old { from, len } });
            }
        }
        out
    }

    /// Everything the other side needs to make the new version from byte
    /// `offset` on.
    pub fn send(&self, path: PathBuf, offset: u64) -> Body {
        let parts = self.from(offset);
        stream_from(move |tx| {
            let mut file = File::open(path)?;
            for part in parts {
                match part {
                    Part::Old { from, len } => give(tx, head(1, from, len))?,
                    Part::New { from, len } => {
                        give(tx, head(0, len, 0))?;
                        read_part(&mut file, from, len, tx)?;
                    }
                }
            }
            Ok(())
        })
    }
}

fn head(kind: u8, a: u64, b: u64) -> Bytes {
    let mut out = Vec::with_capacity(17);
    out.push(kind);
    out.extend(a.to_le_bytes());
    out.extend(b.to_le_bytes());
    out.into()
}

type Sender = mpsc::Sender<Result<Bytes>>;

fn give(tx: &Sender, bytes: Bytes) -> Result<()> {
    tx.blocking_send(Ok(bytes)).map_err(|_| Error::new(ErrorKind::BrokenPipe, "nobody is reading any more"))
}

fn read_part(file: &mut File, from: u64, len: u64, tx: &Sender) -> Result<()> {
    file.seek(SeekFrom::Start(from))?;
    let mut left = len;
    while left > 0 {
        let mut buf = Vec::with_capacity(READ.min(left as usize));
        let n = file.by_ref().take(READ.min(left as usize) as u64).read_to_end(&mut buf)?;
        if n == 0 {
            return Err(Error::new(ErrorKind::UnexpectedEof, "the file became shorter"));
        }
        left -= n as u64;
        give(tx, buf.into())?;
    }
    Ok(())
}

/// A body filled by a thread that reads ahead while the last bytes are sent.
fn stream_from(fill: impl FnOnce(&Sender) -> Result<()> + Send + 'static) -> Body {
    let (tx, rx) = mpsc::channel(READ_AHEAD);
    tokio::task::spawn_blocking(move || {
        if let Err(e) = fill(&tx) {
            let _ = tx.blocking_send(Err(e));
        }
    });
    received(rx)
}

fn received(rx: mpsc::Receiver<Result<Bytes>>) -> Body {
    Body::from_stream(futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|item| (item, rx)) }))
}

/// Reads a file from `offset` up to `end` (exclusive), or to where it ends.
pub fn read_file(mut file: File, offset: u64, end: Option<u64>) -> Body {
    stream_from(move |tx| {
        file.seek(SeekFrom::Start(offset))?;
        let mut left = end.map_or(u64::MAX, |end| end.saturating_sub(offset));
        while left > 0 {
            let want = left.min(READ as u64);
            let mut buf = Vec::with_capacity(want as usize);
            let n = file.by_ref().take(want).read_to_end(&mut buf)?;
            if n == 0 {
                break;
            }
            left -= n as u64;
            give(tx, buf.into())?;
        }
        Ok(())
    })
}

/// Turns the parts sent by [`Plan::send`] back into the file's bytes, with
/// `old` for what was not sent.
pub fn expand(body: Body, old: PathBuf) -> Body {
    let (tx, rx) = mpsc::channel(READ_AHEAD);
    tokio::spawn(async move {
        if let Err(e) = expand_into(body, old, &tx).await {
            let _ = tx.send(Err(e)).await;
        }
    });
    received(rx)
}

async fn expand_into(body: Body, old: PathBuf, tx: &Sender) -> Result<()> {
    let gone = || Error::new(ErrorKind::BrokenPipe, "nobody is reading any more");
    let mut stream = body.into_data_stream();
    let mut buf = BytesMut::new();
    loop {
        while buf.len() < 17 {
            match stream.next().await {
                Some(chunk) => buf.extend_from_slice(&chunk.map_err(Error::other)?),
                None if buf.is_empty() => return Ok(()),
                None => return Err(Error::new(ErrorKind::UnexpectedEof, "the changes ended early")),
            }
        }
        let (kind, a, b) = (buf.get_u8(), buf.get_u64_le(), buf.get_u64_le());
        match kind {
            0 => {
                let mut left = a;
                while left > 0 {
                    let bytes = if buf.is_empty() {
                        stream
                            .next()
                            .await
                            .ok_or_else(|| Error::new(ErrorKind::UnexpectedEof, "the changes ended early"))?
                            .map_err(Error::other)?
                    } else {
                        buf.split().freeze()
                    };
                    let n = (bytes.len() as u64).min(left) as usize;
                    buf.extend_from_slice(&bytes[n..]);
                    left -= n as u64;
                    tx.send(Ok(bytes.slice(..n))).await.map_err(|_| gone())?;
                }
            }
            1 => {
                let (old, tx) = (old.clone(), tx.clone());
                tokio::task::spawn_blocking(move || read_part(&mut File::open(old)?, a, b, &tx)).await.map_err(Error::other)??;
            }
            _ => return Err(Error::new(ErrorKind::InvalidData, "not a list of changes")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same "random" bytes every time.
    fn noise(len: usize, seed: u8) -> Vec<u8> {
        let mut out = vec![0; len];
        blake3::Hasher::new().update(&[seed]).finalize_xof().fill(&mut out);
        out
    }

    async fn all(body: Body) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut stream = body.into_data_stream();
        while let Some(chunk) = stream.next().await {
            out.extend(chunk.map_err(Error::other)?);
        }
        Ok(out)
    }

    /// Sends `new` to a side that has `old`; the bytes that took.
    async fn round_trip(old: &[u8], new: &[u8], offset: u64) -> Option<usize> {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("old"), dir.path().join("new"));
        std::fs::write(&a, old).unwrap();
        std::fs::write(&b, new).unwrap();
        let bits = bits_for(new.len() as u64);
        let list = read_list(&write_list(&chunks_of(&a, old.len() as u64, bits).unwrap())).unwrap();
        let plan = plan(&b, bits, &list, None).unwrap()?;
        assert_eq!(plan.hash, blake3::hash(new).to_hex().to_string());
        let sent = all(plan.send(b, offset)).await.unwrap();
        let made = all(expand(Body::from(sent.clone()), a.clone())).await.unwrap();
        assert!(made == new[offset as usize..], "the file came out different");
        // Small deliveries, and a connection that drops, are no trouble.
        let bits: Vec<Result<Bytes>> = sent.chunks(1000).map(|c| Ok(Bytes::copy_from_slice(c))).collect();
        assert!(all(expand(Body::from_stream(futures_util::stream::iter(bits)), a.clone())).await.unwrap() == new[offset as usize..]);
        assert!(all(expand(Body::from(sent[..sent.len() - 1].to_vec()), a)).await.is_err() || sent.len() < 18);
        Some(sent.len())
    }

    #[tokio::test]
    async fn only_changed_parts_are_sent() {
        let old = noise(20 << 20, 1);
        let mut new = old.clone();
        new[9_000_000..9_000_100].fill(7);
        assert!(round_trip(&old, &new, 0).await.unwrap() < 600_000);
        // Inserted and removed bytes move everything after them.
        let mut new = old.clone();
        new.splice(5_000_000..5_000_000, noise(1000, 2));
        new.drain(15_000_000..15_000_500);
        assert!(round_trip(&old, &new, 0).await.unwrap() < 1_200_000);
        // From the middle, as after a dropped connection.
        assert!(round_trip(&old, &new, 5_000_123).await.unwrap() < 1_200_000);
        // Longer, shorter and unchanged.
        let longer = [old.clone(), noise(300_000, 3)].concat();
        assert!(round_trip(&old, &longer, 0).await.unwrap() < 800_000);
        assert!(round_trip(&old, &old[..12_345_678], 0).await.unwrap() < 600_000);
        assert_eq!(round_trip(&old, &old, 0).await, Some(17));
    }

    #[tokio::test]
    async fn a_different_file_is_sent_whole() {
        assert_eq!(round_trip(&noise(3 << 20, 1), &noise(3 << 20, 2), 0).await, None);
        assert_eq!(round_trip(&[], &noise(3 << 20, 2), 0).await, None);
    }

    #[tokio::test]
    async fn segments_are_cut_like_the_rest() {
        // More than one segment, with a change in each.
        let old = noise(130 << 20, 1);
        let mut new = old.clone();
        for at in [1_000_000, 70_000_000, 135_000_000] {
            new[at] ^= 1;
        }
        assert!(round_trip(&old, &new, 0).await.unwrap() < 1_500_000);
    }

    #[tokio::test]
    async fn nonsense_is_refused() {
        let old = std::env::temp_dir().join("hearthdrive-no-such-file");
        assert!(all(expand(Body::from(vec![9u8; 40]), old.clone())).await.is_err());
        assert!(all(expand(Body::from(head(1, 0, 10)), old)).await.is_err());
        assert!(read_list(&[0; 19]).is_none());
    }

    /// Other versions of the app must cut the same content the same way.
    #[test]
    fn chunks_do_not_change_between_versions() {
        let data = noise(1 << 20, 1);
        let mut at = 0;
        let mut cuts = Vec::new();
        while at < data.len() {
            at += cut(&data[at..], 16, true).unwrap();
            cuts.push(at);
        }
        assert_eq!(cuts, CUTS);
    }

    const CUTS: &[usize] = &[
        25735, 117026, 162514, 207825, 233857, 274908, 298876, 432631, 471554, 494917, 524497, 568805, 658801, 750907, 827628, 854742,
        944381, 1004508, 1048576,
    ];
}
