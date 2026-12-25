//! "Link from this PC": share links served by this node itself.
//!
//! The link opens a static page (see `apps/link-page`) that runs iroh in the
//! browser and dials this node by key with [`LINK_ALPN`]. Nothing is uploaded
//! anywhere: the file is read from disk while someone downloads it, so the
//! link works only while this computer is on and remote access is allowed.
//!
//! The link's `#` part carries a random token. Browsers never send it to the
//! page's server; it reaches this node only inside the QUIC connection,
//! which is encrypted end to end with TLS bound to this node's key (relays
//! forward packets they cannot read).
//!
//! Each request is one bidirectional stream: a 4-byte big-endian length and
//! a JSON [`Req`], then the stream's end. The answer is a length and a JSON
//! header; for `get` the file's bytes follow until the stream ends.
//!
//! A review link ([`crate::review`]) answers more: pieces of its video,
//! previews and comments.

use crate::review;
use crate::state::SharedState;
use nexus_common::time::now_ms;
use nexus_common::types::FileEntry;
use nexus_database::Share;
use nexus_network::{Connection, RecvStream, SendStream};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::Semaphore;

pub use nexus_network::LINK_ALPN;

/// `expires_at` of a link that never expires (the last moment of 9999).
pub const NEVER: i64 = 253_402_300_799_000;

/// The page links open unless another is set in Settings.
pub const DEFAULT_PAGE: &str = "https://mohdjey123.github.io/hearthdrive/link/";

/// Room for the longest comment.
const MAX_REQUEST: usize = 48 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// A download whose recipient stops reading is given up after this long.
const STALL_TIMEOUT: Duration = Duration::from_secs(120);
const BUF: usize = 256 * 1024;
/// Downloads served at once, over every link.
const MAX_DOWNLOADS: usize = 8;
/// Pieces, previews and files being viewed through review links at once.
const MAX_VIEWS: usize = 24;
/// Wrong passwords allowed per link in [`PASSWORD_WINDOW`].
const MAX_WRONG: u32 = 10;
const PASSWORD_WINDOW: Duration = Duration::from_secs(600);

/// BLAKE3 of a link token, as stored.
pub fn token_hash(token: &str) -> String {
    blake3::hash(token.as_bytes()).to_hex().to_string()
}

/// The full link: `page#1.<node>.<link>.<token>[.<relay>]`.
pub fn link_url(page: &str, node: &str, id: &str, token: &str, relay: Option<&str>) -> String {
    let relay = relay.map(|r| format!(".{}", crate::share::b64(r.as_bytes()))).unwrap_or_default();
    format!("{page}#1.{node}.{id}.{token}{relay}")
}

/// Checks a link page address set in Settings. Returns it ending in `/`
/// unless it names a file (`…/link.html`).
pub fn page_url(url: &str) -> nexus_common::Result<String> {
    let url = crate::share::service_url(url)?;
    let last = url.rsplit('/').next().unwrap_or("");
    Ok(if last.contains('.') && url.matches('/').count() > 2 { url } else { format!("{url}/") })
}

#[derive(Deserialize)]
struct Req {
    link: String,
    token: String,
    op: String,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    offset: u64,
    /// Only this many bytes.
    #[serde(default)]
    length: Option<u64>,
    /// Review links: to show the file on the page, not to keep it.
    #[serde(default)]
    view: bool,
    /// Review links: the quality and number of a piece of the video.
    #[serde(default)]
    v: u32,
    #[serde(default)]
    n: u32,
    /// Review links: the key a guest is known by.
    #[serde(default)]
    guest: String,
    #[serde(flatten)]
    written: review::Written,
}

/// Why a request was refused: a code for the page and words for people.
pub(crate) struct Refusal(pub &'static str, pub &'static str);

const NOT_FOUND: Refusal = Refusal("not_found", "This link does not work. It may have been taken down, or it is not complete.");

/// What a request may download.
struct Ready {
    share: Share,
    /// The file, unless it is a folder's zip.
    file: Option<FileEntry>,
    path: PathBuf,
    size: u64,
    mime: String,
}

fn downloads() -> &'static Arc<Semaphore> {
    static SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
    SEM.get_or_init(|| Arc::new(Semaphore::new(MAX_DOWNLOADS)))
}

fn views() -> &'static Arc<Semaphore> {
    static SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
    SEM.get_or_init(|| Arc::new(Semaphore::new(MAX_VIEWS)))
}

/// Passwords found right on one connection, so that not every piece of a
/// video costs a slow check. Kept as hashes, with the link's own.
type Known = Arc<Mutex<HashSet<blake3::Hash>>>;

/// Wrong passwords per link: (count, since).
fn wrong_passwords() -> &'static Mutex<HashMap<String, (u32, Instant)>> {
    static WRONG: OnceLock<Mutex<HashMap<String, (u32, Instant)>>> = OnceLock::new();
    WRONG.get_or_init(|| Mutex::new(HashMap::new()))
}

fn too_many_wrong(id: &str) -> bool {
    let mut map = wrong_passwords().lock().unwrap_or_else(|e| e.into_inner());
    map.retain(|_, (_, since)| since.elapsed() < PASSWORD_WINDOW);
    map.get(id).is_some_and(|(n, _)| *n >= MAX_WRONG)
}

fn note_wrong(id: &str) {
    let mut map = wrong_passwords().lock().unwrap_or_else(|e| e.into_inner());
    let entry = map.entry(id.to_string()).or_insert((0, Instant::now()));
    entry.0 += 1;
}

async fn check(s: &SharedState, req: &Req, known: &Known) -> Result<Ready, Refusal> {
    let share = s.db.get_share(&req.link).await.map_err(|_| NOT_FOUND)?;
    // `blake3::Hash` compares in constant time.
    let token_ok = share
        .token_hash
        .as_deref()
        .and_then(|h| blake3::Hash::from_hex(h).ok())
        .is_some_and(|h| h == blake3::hash(req.token.as_bytes()));
    if share.provider != "pc" || !token_ok {
        return Err(NOT_FOUND);
    }
    match share.status.as_str() {
        "active" => {}
        "uploading" => return Err(Refusal("preparing", "This link is still being prepared. Try again in a minute.")),
        "expired" => return Err(Refusal("expired", "This link has expired or has been used up.")),
        _ => return Err(NOT_FOUND),
    }
    if share.expires_at <= now_ms() || share.downloads.is_some_and(|n| share.downloaded >= n) {
        return Err(Refusal("expired", "This link has expired or has been used up."));
    }
    if let Some(hash) = &share.password_hash {
        let given = req.password.as_deref().unwrap_or("");
        if given.is_empty() {
            return Err(Refusal("password", "This link needs a password."));
        }
        let mark = blake3::hash(format!("{}\0{hash}\0{given}", share.id).as_bytes());
        if !known.lock().unwrap_or_else(|e| e.into_inner()).contains(&mark) {
            if too_many_wrong(&share.id) {
                return Err(Refusal("too_many", "Too many wrong passwords. Try again in a few minutes."));
            }
            let (hash, given) = (hash.clone(), given.to_string());
            let ok = tokio::task::spawn_blocking(move || nexus_security::verify_password(&given, &hash)).await.unwrap_or(false);
            if !ok {
                note_wrong(&share.id);
                return Err(Refusal("wrong_password", "That password is not right."));
            }
            known.lock().unwrap_or_else(|e| e.into_inner()).insert(mark);
        }
    }

    let gone = Refusal("gone", "The shared file is no longer on this computer.");
    let (path, mime, file) = match &share.local_path {
        Some(p) => (PathBuf::from(p), "application/zip".to_string(), None),
        None => {
            let file = s.db.get_file(&share.file_id).await.map_err(|_| gone)?;
            let root = s.db.get_root(&file.root_id).await.map_err(|_| Refusal("gone", "The shared file is no longer on this computer."))?;
            s.storage
                .ensure_online(&root)
                .map_err(|_| Refusal("offline", "The drive with this file is not connected to the computer right now."))?;
            let path = s.storage.resolve(&root, &file.relative_path).map_err(|_| Refusal("gone", "The shared file is no longer on this computer."))?;
            (path, file.mime_type.clone().unwrap_or_else(|| "application/octet-stream".into()), Some(file))
        }
    };
    let meta = tokio::fs::metadata(&path).await.map_err(|_| Refusal("gone", "The shared file is no longer on this computer."))?;
    if !meta.is_file() {
        return Err(Refusal("gone", "The shared file is no longer on this computer."));
    }
    Ok(Ready { size: meta.len(), share, file, path, mime })
}

async fn read_request(recv: &mut RecvStream) -> Option<Req> {
    let read = async {
        let mut len = [0u8; 4];
        recv.read_exact(&mut len).await.ok()?;
        let len = u32::from_be_bytes(len) as usize;
        if len > MAX_REQUEST {
            return None;
        }
        let mut body = vec![0u8; len];
        recv.read_exact(&mut body).await.ok()?;
        serde_json::from_slice(&body).ok()
    };
    tokio::time::timeout(REQUEST_TIMEOUT, read).await.ok().flatten()
}

async fn write_header(send: &mut SendStream, header: &Value) -> bool {
    let body = header.to_string();
    let mut out = (body.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(body.as_bytes());
    tokio::time::timeout(STALL_TIMEOUT, send.write_all(&out)).await.is_ok_and(|r| r.is_ok())
}

fn refused(r: Refusal) -> Value {
    json!({ "ok": false, "error": r.0, "message": r.1 })
}

async fn refuse(send: &mut SendStream, r: Refusal) {
    let _ = write_header(send, &refused(r)).await;
    let _ = send.finish();
}

/// A header saying how many bytes follow, and those bytes.
async fn write_bytes(send: &mut SendStream, bytes: &[u8]) {
    if write_header(send, &json!({ "ok": true, "length": bytes.len() })).await
        && tokio::time::timeout(STALL_TIMEOUT, send.write_all(bytes)).await.is_ok_and(|r| r.is_ok())
    {
        let _ = send.finish();
        let _ = tokio::time::timeout(STALL_TIMEOUT, send.stopped()).await;
    }
}

/// What only review links answer.
async fn serve_review(s: &SharedState, send: &mut SendStream, req: &Req, ready: &Ready, file: &FileEntry) {
    let busy = Refusal("busy", "The computer is busy sending to others. Try again shortly.");
    let done = match req.op.as_str() {
        "piece" => {
            let Ok(_slot) = views().clone().try_acquire_owned() else { return refuse(send, busy).await };
            let made = match crate::video::piece(s, file, req.v, req.n).await {
                Ok(path) => tokio::fs::read(path).await.ok(),
                Err(e) => {
                    tracing::debug!(link = %ready.share.id, error = %e, "could not make a piece of a video");
                    None
                }
            };
            match made {
                Some(bytes) => return write_bytes(send, &bytes).await,
                None => Err(Refusal("failed", "The computer could not prepare this part of the video.")),
            }
        }
        "preview" => {
            let Ok(_slot) = views().clone().try_acquire_owned() else { return refuse(send, busy).await };
            match review::preview(s, file, &ready.path).await {
                Some(path) => match tokio::fs::read(path).await {
                    Ok(bytes) => return write_bytes(send, &bytes).await,
                    Err(_) => Err(Refusal("failed", "The computer could not draw this picture.")),
                },
                None => Err(Refusal("failed", "The computer could not draw this picture.")),
            }
        }
        "comments" => match review::comments(s, &ready.share, &req.guest).await {
            Ok(list) => return write_bytes(send, list.to_string().as_bytes()).await,
            Err(r) => Err(r),
        },
        "comment" => review::add(s, &ready.share, file, &req.guest, &req.written).await,
        "uncomment" => review::delete(s, &ready.share, &req.guest, &req.written).await,
        _ => Err(Refusal("bad_request", "The page sent something this computer does not understand.")),
    };
    match done {
        Ok(()) => {
            let _ = write_header(send, &json!({ "ok": true })).await;
            let _ = send.finish();
        }
        Err(r) => refuse(send, r).await,
    }
}

async fn serve_stream(s: SharedState, mut send: SendStream, mut recv: RecvStream, known: Known) {
    let Some(req) = read_request(&mut recv).await else {
        let _ = write_header(&mut send, &refused(Refusal("bad_request", "The page sent something this computer does not understand."))).await;
        let _ = send.finish();
        return;
    };
    let ready = match check(&s, &req, &known).await {
        Ok(r) => r,
        Err(r) => {
            let _ = write_header(&mut send, &refused(r)).await;
            let _ = send.finish();
            return;
        }
    };
    let reviewed = ready.file.as_ref().filter(|_| ready.share.review);
    if let Some(file) = reviewed
        && !matches!(req.op.as_str(), "info" | "get")
    {
        return serve_review(&s, &mut send, &req, &ready, file).await;
    }
    let mut header = json!({
        "ok": true,
        "name": ready.share.name,
        "size": ready.size,
        "mime": ready.mime,
        "is_dir": ready.share.is_dir,
        "expires_at": (ready.share.expires_at != NEVER).then_some(ready.share.expires_at),
    });
    match req.op.as_str() {
        "info" => {
            if let Some(file) = reviewed {
                header["review"] = review::describe(&s, &ready.share, file).await;
            }
            let _ = write_header(&mut send, &header).await;
            let _ = send.finish();
        }
        "get" => {
            if req.offset > ready.size {
                let _ = write_header(&mut send, &refused(Refusal("bad_request", "The download cannot continue from there."))).await;
                let _ = send.finish();
                return;
            }
            let viewing = req.view && reviewed.is_some();
            if let Some(file) = reviewed
                && !ready.share.can_download
                && !(viewing && review::shown_whole(file))
            {
                return refuse(&mut send, Refusal("view_only", "This link is for viewing only: the original cannot be downloaded with it.")).await;
            }
            // Parts only for showing the file: a download is always to its end,
            // which is what counts it.
            let length = (ready.size - req.offset).min(req.length.filter(|_| viewing).unwrap_or(u64::MAX));
            header["length"] = json!(length);
            let slots = if viewing { views() } else { downloads() };
            let Ok(_slot) = slots.clone().try_acquire_owned() else {
                let _ = write_header(&mut send, &refused(Refusal("busy", "The computer is busy with other downloads. Try again shortly."))).await;
                let _ = send.finish();
                return;
            };
            if !write_header(&mut send, &header).await {
                return;
            }
            match stream_file(&mut send, &ready, req.offset, length).await {
                Ok(()) => {
                    let _ = send.finish();
                    let _ = send.stopped().await;
                    // Only one that reached the end is a download.
                    if !viewing
                        && req.offset + length == ready.size
                        && let Err(e) = s.db.count_share_download(&ready.share.id).await {
                        tracing::warn!(error = %e, "could not count a link download");
                    }
                }
                Err(e) => {
                    tracing::debug!(link = %ready.share.id, error = %e, "link download stopped");
                    let _ = send.reset(1u32.into());
                }
            }
        }
        _ => {
            let _ = write_header(&mut send, &refused(Refusal("bad_request", "The page sent something this computer does not understand."))).await;
            let _ = send.finish();
        }
    }
}

async fn stream_file(send: &mut SendStream, ready: &Ready, offset: u64, length: u64) -> std::io::Result<()> {
    let mut file = tokio::fs::File::open(&ready.path).await?;
    file.seek(std::io::SeekFrom::Start(offset)).await?;
    // Only the size announced: a file growing meanwhile is cut there.
    let mut left = length;
    let mut buf = vec![0u8; BUF];
    while left > 0 {
        let want = left.min(BUF as u64) as usize;
        let n = file.read(&mut buf[..want]).await?;
        if n == 0 {
            return Err(std::io::Error::other("the file got shorter while it was being sent"));
        }
        tokio::time::timeout(STALL_TIMEOUT, send.write_all(&buf[..n]))
            .await
            .map_err(|_| std::io::Error::other("the download stalled"))?
            .map_err(std::io::Error::other)?;
        left -= n as u64;
    }
    Ok(())
}

/// Serves a browser's connection until it closes or remote access is
/// turned off.
pub async fn serve(s: SharedState, conn: Connection) {
    s.net.p2p.track(&conn);
    let mut enabled = s.net.watch_enabled();
    let known = Known::default();
    loop {
        tokio::select! {
            stream = conn.accept_bi() => {
                let Ok((send, recv)) = stream else { break };
                tokio::spawn(serve_stream(s.clone(), send, recv, known.clone()));
            }
            _ = enabled.wait_for(|on| !*on) => {
                conn.close(1u32.into(), b"remote access is off");
                break;
            }
        }
    }
    s.net.p2p.untrack(&conn);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_and_pages() {
        let url = link_url("https://x.example/link/", "KEY", "id-1", "tok", None);
        assert_eq!(url, "https://x.example/link/#1.KEY.id-1.tok");
        let with_relay = link_url("https://x.example/link/", "KEY", "id-1", "tok", Some("https://relay.example/"));
        assert!(with_relay.starts_with("https://x.example/link/#1.KEY.id-1.tok."));
        assert_eq!(page_url("https://me.github.io/link").unwrap(), "https://me.github.io/link/");
        assert_eq!(page_url("https://me.github.io").unwrap(), "https://me.github.io/");
        assert_eq!(page_url("https://me.example/files/link.html").unwrap(), "https://me.example/files/link.html");
        assert!(page_url("http://me.example/").is_err());
        assert_eq!(token_hash("a"), token_hash("a"));
        assert_ne!(token_hash("a"), token_hash("b"));
    }
}
