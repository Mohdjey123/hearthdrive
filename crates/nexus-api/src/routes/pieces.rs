//! Sending several things at once.
//!
//! One request after the other leaves the connection idle for a round trip
//! each time, and one stream carries only so much at a time ([`Pace`]). So
//! large files travel as pieces and small ones as bundles, several at once:
//! as many as take about half a second, whatever the connection.

use super::bundles::{self, Got, MAX_FILE, MAX_FILES, Put, Reader, WRITERS, Wanted, frame};
use super::transfers::{Job, Meta, Mover, Progress, RETRIES, Side, counted, retryable};
use super::uploads::{self, NewUpload};
use crate::auth::AuthUser;
use crate::peers::{Acting, CALL_TIMEOUT, PeerClient, TRANSFER_TIMEOUT, Target, peer_error, read_body, read_body_limited};
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use futures_util::future::BoxFuture;
use futures_util::stream::{FuturesUnordered, StreamExt};
use nexus_common::{NexusError, Result};
use nexus_network::Lane;
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

const KB: u64 = 1024;
/// Files with more than this left are sent as pieces.
pub(crate) const MIN_SPLIT: u64 = 1024 * KB;
const PIECE: std::ops::RangeInclusive<u64> = 256 * KB..=4096 * KB;
/// What may be on the way at once, and so in memory.
const IN_FLIGHT: u64 = if cfg!(target_os = "android") { 16 * 1024 * KB } else { 32 * 1024 * KB };
const MOST: usize = 32;
/// Connections used for a file on a fast network, and what counts as one:
/// bytes a second that one connection still manages.
const LANES: usize = if cfg!(target_os = "android") { 2 } else { 4 };
const FAST: f64 = 60e6;
/// Files up to this size are always small enough for a bundle; larger ones
/// (up to [`MAX_FILE`]) once the connection has proved fast: a bundle that
/// is cut off starts again.
const SMALL: u64 = 1024 * KB;
/// Files at least this large are sent one after the other.
const LARGE: u64 = 32 * 1024 * KB;
const MAX_REPLY: usize = 16 * 1024 * 1024;

/// How much to send at once, learned from how long it takes. It starts
/// small, as little is lost when a slow connection drops, and grows while
/// pieces take less than about half a second.
pub(crate) struct Pace {
    round_trip: Duration,
    pub size: u64,
    pub count: usize,
    fast: bool,
}

impl Pace {
    pub fn new(round_trip: Duration) -> Self {
        Self { round_trip, size: *PIECE.start(), count: 2, fast: false }
    }

    pub fn took(&mut self, bytes: u64, time: Duration) {
        if time < Duration::from_millis(500) + 4 * self.round_trip {
            if time < Duration::from_millis(250) + 2 * self.round_trip {
                self.size = (self.size * 2).min(*PIECE.end());
            }
            self.count = (self.count + 1).min(MOST).min((IN_FLIGHT / self.size) as usize);
        } else if time > Duration::from_secs(3) + 8 * self.round_trip {
            self.size = (self.size / 2).max(*PIECE.start());
            self.count = (self.count - 1).max(2);
        }
        self.fast |= (bytes * self.count as u64) as f64 / time.as_secs_f64().max(1e-6) > FAST && self.size == *PIECE.end();
    }
}

/// Connections to one device, opened as they turn out to be useful.
struct Lanes {
    peers: PeerClient,
    target: Target,
    open: Vec<Arc<Lane>>,
    /// No more could be opened: do with these.
    full: bool,
    turn: usize,
}

impl Lanes {
    fn new(peers: &PeerClient, target: &Target) -> Self {
        Self { peers: peers.clone(), target: target.clone(), open: Vec::new(), full: false, turn: 0 }
    }

    /// The connection for the next piece; `None` for the usual one.
    async fn next(&mut self, pace: &Pace) -> Option<Arc<Lane>> {
        if pace.fast && !self.full && self.open.len() + 1 < LANES {
            match self.peers.lane(&self.target).await {
                Some(lane) => self.open.push(Arc::new(lane)),
                None => self.full = true,
            }
        }
        self.turn = (self.turn + 1) % (self.open.len() + 1);
        self.turn.checked_sub(1).map(|i| self.open[i].clone())
    }
}

/// The next `size` bytes of `body`, or what is left. Can be cancelled:
/// `have` keeps what was read.
async fn gather(body: &mut axum::body::BodyDataStream, have: &mut VecDeque<Bytes>, size: u64) -> Result<Vec<Bytes>> {
    while have.iter().map(|b| b.len() as u64).sum::<u64>() < size {
        match body.next().await {
            Some(chunk) => have.push_back(chunk.map_err(|e| NexusError::PeerUnreachable(e.to_string()))?),
            None => break,
        }
    }
    let mut left = size;
    let mut out = Vec::new();
    while left > 0
        && let Some(mut b) = have.pop_front()
    {
        if b.len() as u64 > left {
            have.push_front(b.split_off(left as usize));
        }
        left -= b.len() as u64;
        out.push(b);
    }
    Ok(out)
}

/// Sends bytes `offset..size` of an upload to a device, several pieces at
/// a time.
pub(crate) async fn send(
    peers: &PeerClient,
    user: &AuthUser,
    target: &Target,
    upload: &str,
    (offset, size): (u64, u64),
    body: Body,
    progress: &Progress,
) -> Result<()> {
    let mut pace = Pace::new(peers.round_trip(target));
    let mut lanes = Lanes::new(peers, target);
    let mut body = body.into_data_stream();
    let mut have = VecDeque::new();
    let mut at = offset;
    let mut flying: JoinSet<Result<(u64, Duration)>> = JoinSet::new();
    loop {
        tokio::select! {
            piece = gather(&mut body, &mut have, pace.size.min(size - at)), if at < size && flying.len() < pace.count => {
                let piece = piece?;
                let len: u64 = piece.iter().map(|b| b.len() as u64).sum();
                if len == 0 {
                    return Err(NexusError::invalid("The file became shorter while it was read"));
                }
                let lane = lanes.next(&pace).await;
                let (peers, user, target, progress) = (peers.clone(), user.clone(), target.clone(), progress.clone());
                let url = format!("/api/v1/files/uploads/{upload}?offset={at}&piece=1");
                at += len;
                flying.spawn(async move {
                    let started = Instant::now();
                    let mut headers = HeaderMap::new();
                    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
                    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
                    let body = Body::from_stream(futures_util::stream::iter(piece.into_iter().map(Ok::<_, std::io::Error>)));
                    let body = counted(body, progress);
                    let (res, _) = peers
                        .send_on(lane.as_deref(), &target, Method::PUT, &url, headers, body, Some(Acting::of(&user)), TRANSFER_TIMEOUT)
                        .await?;
                    let status = res.status();
                    let bytes = read_body(res).await.map_err(|e| NexusError::PeerUnreachable(format!("{}: {e}", target.name)))?;
                    if !status.is_success() {
                        return Err(peer_error(&target.name, status, &bytes));
                    }
                    Ok((len, started.elapsed()))
                });
            }
            Some(done) = flying.join_next(), if !flying.is_empty() => {
                let (len, time) = done.map_err(NexusError::internal)??;
                pace.took(len, time);
            }
            else => return Ok(()),
        }
    }
}

/// Bytes `offset..end` of the content at `url` on a device, fetched several
/// pieces at a time and handed on in order.
pub(crate) fn fetch(peers: &PeerClient, user: &AuthUser, target: &Target, url: String, offset: u64, end: u64) -> Body {
    let (tx, rx) = mpsc::channel::<std::io::Result<Bytes>>(8);
    let (peers, user, target) = (peers.clone(), user.clone(), target.clone());
    tokio::spawn(async move {
        let run = async {
            let mut pace = Pace::new(peers.round_trip(&target));
            let mut lanes = Lanes::new(&peers, &target);
            let (mut asked, mut given) = (offset, offset);
            let mut ready: BTreeMap<u64, Vec<Bytes>> = BTreeMap::new();
            let mut flying: JoinSet<Result<(u64, Vec<Bytes>, u64, Duration)>> = JoinSet::new();
            while given < end {
                while asked < end && flying.len() + ready.len() < pace.count {
                    let (from, to) = (asked, (asked + pace.size).min(end));
                    asked = to;
                    let lane = lanes.next(&pace).await;
                    let (peers, user, target, url) = (peers.clone(), user.clone(), target.clone(), url.clone());
                    flying.spawn(async move {
                        let started = Instant::now();
                        let mut headers = HeaderMap::new();
                        let range = format!("bytes={from}-{}", to - 1);
                        headers.insert(header::RANGE, HeaderValue::from_str(&range).map_err(NexusError::internal)?);
                        let (res, _) = peers
                            .send_on(lane.as_deref(), &target, Method::GET, &url, headers, Body::empty(), Some(Acting::of(&user)), CALL_TIMEOUT)
                            .await?;
                        let status = res.status();
                        if status != StatusCode::PARTIAL_CONTENT {
                            let bytes = read_body(res).await.unwrap_or_default();
                            return Err(match status.is_success() {
                                true => NexusError::PeerUnreachable(format!("{} could not continue from the middle of the file", target.name)),
                                false => peer_error(&target.name, status, &bytes),
                            });
                        }
                        let mut stream = Body::new(res.into_body()).into_data_stream();
                        let (mut piece, mut len) = (Vec::new(), 0);
                        while let Some(chunk) = stream.next().await {
                            let chunk = chunk.map_err(|e| NexusError::PeerUnreachable(format!("{}: {e}", target.name)))?;
                            len += chunk.len() as u64;
                            piece.push(chunk);
                        }
                        if len != to - from {
                            return Err(NexusError::PeerUnreachable(format!("{} sent part of the file only", target.name)));
                        }
                        Ok((from, piece, len, started.elapsed()))
                    });
                }
                let done = flying.join_next().await.ok_or_else(|| NexusError::internal("nothing was asked for"))?;
                let (from, piece, len, time) = done.map_err(NexusError::internal)??;
                pace.took(len, time);
                ready.insert(from, piece);
                while let Some(piece) = ready.remove(&given) {
                    for bytes in piece {
                        given += bytes.len() as u64;
                        if tx.send(Ok(bytes)).await.is_err() {
                            return Ok(()); // nobody wants the rest
                        }
                    }
                }
            }
            Ok::<_, NexusError>(())
        };
        if let Err(e) = run.await {
            let _ = tx.send(Err(std::io::Error::other(e))).await;
        }
    });
    Body::from_stream(futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|item| (item, rx)) }))
}

/// One of the files to send with [`Mover::send_many`].
pub struct Outgoing {
    pub src: Meta,
    /// Where it is, if it is not in a storage location (a phone's photos).
    pub disk: Option<PathBuf>,
    pub req: NewUpload,
}

/// What became of each file, by its place in the list.
pub type Told = mpsc::UnboundedSender<(usize, Result<Meta>)>;
pub type Tell = mpsc::UnboundedReceiver<(usize, Result<Meta>)>;

impl Outgoing {
    /// A file that is not in any storage location.
    pub fn from_disk(path: PathBuf, req: NewUpload) -> Self {
        let src = Meta {
            id: String::new(),
            root_id: String::new(),
            relative_path: String::new(),
            filename: req.name.clone(),
            is_dir: false,
            size: req.size as i64,
            modified_at: req.modified_at,
            content_hash: None,
        };
        Self { src, disk: Some(path), req }
    }
}

/// What became of a bundle.
#[derive(Default)]
struct Landed {
    done: Vec<(usize, Result<Meta>)>,
    /// To be sent one by one: they changed, or something is wrong.
    alone: Vec<usize>,
    /// Not known: the connection dropped, say.
    left: Vec<usize>,
    error: Option<NexusError>,
    /// The device does not know bundles yet.
    unknown: bool,
}

enum Flight {
    Bundle(Landed, u64, Duration),
    File(usize, Result<Meta>, u64, Duration),
}

impl Mover<'_> {
    /// Sends files, several at a time, and says what became of each (by its
    /// place in `files`). Stops when nobody listens any more, or when the
    /// job is cancelled.
    pub async fn send_many(
        &self,
        job: &Arc<Job>,
        from: &Side,
        to: &Side,
        files: &[Outgoing],
        told: Told,
    ) {
        let other = match (from, to) {
            (Side::Local, Side::Peer(t)) | (Side::Peer(t), Side::Local) => Some(t),
            _ => None,
        };
        job.involves(from);
        job.involves(to);
        let mut bundles = other.is_some();
        let mut pace = Pace::new(other.map_or(Duration::ZERO, |t| self.s.peers.round_trip(t)));
        let mut queue: VecDeque<usize> = (0..files.len()).collect();
        let mut alone = vec![false; files.len()];
        let mut again = vec![false; files.len()];
        let mut tries = 0;
        let mut wait = None;
        let mut load = 0.0f32;
        let mut flying: FuturesUnordered<BoxFuture<'_, (f32, Flight)>> = FuturesUnordered::new();
        loop {
            while let Some(&i) = queue.front() {
                if job.is_cancelled() || told.is_closed() {
                    queue.clear();
                    break;
                }
                if job.must_stop() || wait.is_some() {
                    if !flying.is_empty() {
                        break;
                    }
                    if let Some(time) = wait.take() {
                        tokio::time::sleep(time).await;
                    }
                    if !self.s.jobs.checkpoint(self.s, job).await {
                        queue.clear();
                        break;
                    }
                    continue;
                }
                let small = SMALL.max(pace.size).min(MAX_FILE);
                let fits = |i: usize| bundles && !alone[i] && files[i].req.size <= small;
                let weight = match files[i].req.size {
                    _ if fits(i) => 1.0 / pace.count as f32,
                    n if n < LARGE => 0.25,
                    _ => 1.0,
                };
                if !flying.is_empty() && load + weight > 1.01 {
                    break;
                }
                load += weight;
                job.update(|info| info.current = Some(files[i].src.filename.clone()));
                if fits(i) {
                    let mut bytes = 0;
                    let mut group = Vec::new();
                    while let Some(&i) = queue.front()
                        && fits(i)
                        && group.len() < MAX_FILES
                        && (group.is_empty() || bytes + files[i].req.size <= pace.size)
                    {
                        bytes += files[i].req.size;
                        group.push((i, again[i]));
                        queue.pop_front();
                    }
                    flying.push(Box::pin(async move {
                        let started = Instant::now();
                        let landed = match (from, to) {
                            (Side::Local, Side::Peer(t)) => self.send_bundle(job, t, files, group).await,
                            (Side::Peer(t), _) => self.fetch_bundle(job, t, files, group).await,
                            _ => unreachable!("bundles go to or come from a device"),
                        };
                        (weight, Flight::Bundle(landed, bytes, started.elapsed()))
                    }));
                } else {
                    queue.pop_front();
                    let file = &files[i];
                    flying.push(Box::pin(async move {
                        let started = Instant::now();
                        let sent = match &file.disk {
                            Some(path) => self.send_disk_file(job, path, to, file.req.clone()).await,
                            None => self.send_file(job, from, &file.src, to, file.req.clone()).await,
                        };
                        (weight, Flight::File(i, sent, file.req.size, started.elapsed()))
                    }));
                }
            }
            let Some((weight, flight)) = flying.next().await else { break };
            load -= weight;
            match flight {
                Flight::File(i, sent, bytes, time) => {
                    if sent.is_ok() {
                        pace.took(bytes, time);
                    }
                    let _ = told.send((i, sent));
                }
                Flight::Bundle(landed, bytes, time) => {
                    if landed.unknown {
                        bundles = false;
                    } else if landed.error.is_none() {
                        pace.took(bytes, time);
                        tries = 0;
                    }
                    for (i, sent) in landed.done {
                        let _ = told.send((i, sent));
                    }
                    for i in landed.alone {
                        alone[i] = true;
                        queue.push_front(i);
                    }
                    let Some(e) = landed.error else {
                        landed.left.into_iter().rev().for_each(|i| queue.push_front(i));
                        continue;
                    };
                    if job.is_cancelled() {
                        continue;
                    }
                    if !job.must_stop() {
                        if wait.is_none() {
                            tries += 1;
                            job.update(|i| i.retries += 1);
                            wait = Some(Duration::from_secs((1u64 << tries.min(5)).min(30)));
                        }
                        if !retryable(&e) || tries > RETRIES {
                            wait = None;
                            for i in landed.left {
                                let _ = told.send((i, Err(NexusError::PeerUnreachable(e.to_string()))));
                            }
                            continue;
                        }
                        tracing::info!(error = %e, attempt = tries, "transfer interrupted; continuing");
                    }
                    for i in landed.left.into_iter().rev() {
                        again[i] = true;
                        queue.push_front(i);
                    }
                }
            }
        }
    }

    /// Sends small files to a device in one request.
    async fn send_bundle(&self, job: &Arc<Job>, to: &Target, files: &[Outgoing], group: Vec<(usize, bool)>) -> Landed {
        let mut landed = Landed::default();
        let read = futures_util::stream::iter(group)
            .map(|(i, again)| async move {
                let f = &files[i];
                let path = match &f.disk {
                    Some(path) => Ok(path.clone()),
                    None => uploads::old_version(self.s, self.user, &f.src.root_id, &f.src.relative_path).await,
                };
                (i, again, async { bundles::read_disk(path?).await }.await)
            })
            .buffered(WRITERS);
        futures_util::pin_mut!(read);
        let mut parts: Vec<std::io::Result<Bytes>> = Vec::new();
        let mut sent = Vec::new();
        while let Some((i, again, read)) = read.next().await {
            let f = &files[i];
            let fine = |(content, hash): &(Bytes, String)| {
                content.len() as u64 == f.req.size && f.src.content_hash.as_ref().is_none_or(|want| want == hash)
            };
            match read.ok().filter(fine) {
                Some((content, hash)) => match frame(&Put { file: f.req.clone(), hash: Some(hash), again }) {
                    Ok(head) => {
                        parts.extend([Ok(head), Ok(content)]);
                        sent.push(i);
                    }
                    Err(_) => landed.alone.push(i),
                },
                None => landed.alone.push(i),
            }
        }
        if sent.is_empty() {
            return landed;
        }
        let answer = async {
            let progress = Progress::unseen(job);
            let body = counted(Body::from_stream(futures_util::stream::iter(parts)), progress);
            let mut headers = HeaderMap::new();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
            let acting = Some(Acting::of(self.user));
            let (res, _) = self.s.peers.send(to, Method::POST, "/api/v1/files/bundle", headers, body, acting, TRANSFER_TIMEOUT).await?;
            let status = res.status();
            let bytes = read_body_limited(res, MAX_REPLY).await.map_err(|e| NexusError::PeerUnreachable(format!("{}: {e}", to.name)))?;
            if matches!(status, StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED) {
                return Ok(None);
            }
            if !status.is_success() {
                return Err(peer_error(&to.name, status, &bytes));
            }
            serde_json::from_slice::<Vec<serde_json::Value>>(&bytes)
                .ok()
                .filter(|results| results.len() == sent.len())
                .map(Some)
                .ok_or_else(|| NexusError::PeerUnreachable(format!("{} sent an unexpected reply", to.name)))
        }
        .await;
        match answer {
            Err(e) => {
                landed.error = Some(e);
                landed.left = sent;
            }
            Ok(None) => {
                landed.unknown = true;
                landed.left = sent;
            }
            Ok(Some(results)) => {
                for (i, result) in sent.into_iter().zip(results) {
                    let placed = match result.get("file").map(|f| serde_json::from_value::<Meta>(f.clone())) {
                        Some(Ok(meta)) => Ok(meta),
                        _ => Err(peer_error(&to.name, StatusCode::BAD_GATEWAY, result.to_string().as_bytes())),
                    };
                    self.landed(job, &mut landed, files, i, placed);
                }
            }
        }
        landed
    }

    /// Fetches small files from a device in one request.
    async fn fetch_bundle(&self, job: &Arc<Job>, from: &Target, files: &[Outgoing], group: Vec<(usize, bool)>) -> Landed {
        let mut landed = Landed::default();
        let mut waiting: VecDeque<usize> = group.into_iter().map(|(i, _)| i).collect();
        let mut writing = FuturesUnordered::new();
        let mut stored = Vec::new();
        let fetched: Result<bool> = async {
            let ids: Vec<String> = waiting.iter().map(|i| files[*i].src.id.clone()).collect();
            let body = serde_json::to_vec(&Wanted { ids }).map_err(NexusError::internal)?;
            let mut headers = HeaderMap::new();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
            let acting = Some(Acting::of(self.user));
            let (res, _) = self.s.peers.send(from, Method::POST, "/api/v1/files/bundle/get", headers, body.into(), acting, CALL_TIMEOUT).await?;
            let status = res.status();
            if matches!(status, StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED) {
                return Ok(false);
            }
            if !status.is_success() {
                let bytes = read_body(res).await.unwrap_or_default();
                return Err(peer_error(&from.name, status, &bytes));
            }
            let body = counted(Body::new(res.into_body()), Progress::unseen(job));
            let mut reader = Reader::new(body.into_data_stream());
            while let Some(&i) = waiting.front() {
                let f = &files[i];
                let next = async {
                    let got = reader.head::<Got>().await?.ok_or_else(|| NexusError::PeerUnreachable(format!("{} sent some of the files only", from.name)))?;
                    let content = reader.content(got.size).await?;
                    Ok::<_, NexusError>((got, content))
                };
                tokio::pin!(next);
                let (got, content) = loop {
                    tokio::select! {
                        read = &mut next, if writing.len() < WRITERS => break read?,
                        Some(done) = writing.next(), if !writing.is_empty() => stored.push(done),
                    }
                };
                waiting.pop_front();
                match got.hash {
                    Some(hash)
                        if got.id == f.src.id && got.size == f.req.size && f.src.content_hash.as_ref().is_none_or(|want| *want == hash) =>
                    {
                        let put = Put { file: f.req.clone(), hash: Some(hash), again: false };
                        writing.push(async move { (i, bundles::store(self.s, self.user, put, content).await) });
                    }
                    _ => landed.alone.push(i),
                }
            }
            Ok(true)
        }
        .await;
        while let Some(done) = writing.next().await {
            stored.push(done);
        }
        for (i, placed) in bundles::index(self.s, self.user, stored).await {
            self.landed(job, &mut landed, files, i, placed.map(Meta::from));
        }
        landed.left = waiting.into();
        match fetched {
            Ok(known) => landed.unknown = !known,
            Err(e) => landed.error = Some(e),
        }
        landed
    }

    fn landed(&self, job: &Arc<Job>, landed: &mut Landed, files: &[Outgoing], i: usize, placed: Result<Meta>) {
        match placed {
            Ok(meta) => {
                job.add(files[i].req.size);
                if files[i].src.content_hash.is_some() {
                    job.update(|info| info.verified += 1);
                }
                landed.done.push((i, Ok(meta)));
            }
            // Sent on its own it is tried again, or says what is wrong.
            Err(e) if retryable(&e) => landed.alone.push(i),
            Err(e) => landed.done.push((i, Err(e))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(pieces: usize, round_trip: u64, time: impl Fn(&Pace) -> u64) -> Pace {
        let mut pace = Pace::new(Duration::from_millis(round_trip));
        for _ in 0..pieces {
            let ms = time(&pace);
            pace.took(pace.size, Duration::from_millis(ms));
            assert!(pace.size * pace.count as u64 <= IN_FLIGHT.max(2 * pace.size) && pace.count >= 1);
        }
        pace
    }

    #[test]
    fn a_fast_connection_gets_more_at_once() {
        // 1 Gbit/s, devices 80 ms apart.
        let pace = after(60, 80, |p| 160 + (p.size * p.count as u64 / 125_000));
        assert!(pace.size * pace.count as u64 >= 16 << 20, "{} x {}", pace.size, pace.count);
        assert!(!after(60, 80, |_| 300).fast || LANES > 1);
        // In the same house, one connection is not enough.
        assert!(after(60, 0, |_| 20).fast);
        // By satellite.
        let pace = after(60, 600, |_| 1300);
        assert!(pace.size * pace.count as u64 >= 8 << 20, "{} x {}", pace.size, pace.count);
    }

    #[test]
    fn a_slow_connection_risks_little() {
        // 1 Mbit/s: a few hundred KB may be lost when it drops.
        let pace = after(60, 40, |p| p.size * p.count as u64 / 125);
        assert_eq!((pace.size, pace.count, pace.fast), (256 * KB, 2, false));
        // A connection that became slow.
        let mut pace = after(60, 0, |_| 20);
        for _ in 0..20 {
            pace.took(pace.size, Duration::from_secs(5));
        }
        assert_eq!((pace.size, pace.count), (256 * KB, 2));
    }

    #[tokio::test]
    async fn pieces_are_cut_from_what_arrives() {
        let parts: Vec<std::io::Result<Bytes>> = [3usize, 10, 1, 6].iter().map(|n| Ok(Bytes::from(vec![*n as u8; *n]))).collect();
        let mut body = Body::from_stream(futures_util::stream::iter(parts)).into_data_stream();
        let mut have = VecDeque::new();
        let mut sizes = Vec::new();
        loop {
            let piece = gather(&mut body, &mut have, 8).await.unwrap();
            if piece.is_empty() {
                break;
            }
            sizes.push(piece.iter().map(|b| b.len()).sum::<usize>());
        }
        assert_eq!(sizes, [8, 8, 4]);
    }
}
