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

use crate::state::SharedState;
use nexus_common::time::now_ms;
use nexus_database::Share;
use nexus_network::{Connection, RecvStream, SendStream};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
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

const MAX_REQUEST: usize = 8 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// A download whose recipient stops reading is given up after this long.
const STALL_TIMEOUT: Duration = Duration::from_secs(120);
const BUF: usize = 256 * 1024;
/// Downloads served at once, over every link.
const MAX_DOWNLOADS: usize = 8;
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
}

/// Why a request was refused: a code for the page and words for people.
struct Refusal(&'static str, &'static str);

const NOT_FOUND: Refusal = Refusal("not_found", "This link does not work. It may have been taken down, or it is not complete.");

/// What a request may download.
struct Ready {
    share: Share,
    path: PathBuf,
    size: u64,
    mime: String,
}

fn downloads() -> &'static Arc<Semaphore> {
    static SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
    SEM.get_or_init(|| Arc::new(Semaphore::new(MAX_DOWNLOADS)))
}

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

async fn check(s: &SharedState, req: &Req) -> Result<Ready, Refusal> {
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
        if too_many_wrong(&share.id) {
            return Err(Refusal("too_many", "Too many wrong passwords. Try again in a few minutes."));
        }
        let (hash, given) = (hash.clone(), given.to_string());
        let ok = tokio::task::spawn_blocking(move || nexus_security::verify_password(&given, &hash)).await.unwrap_or(false);
        if !ok {
            note_wrong(&share.id);
            return Err(Refusal("wrong_password", "That password is not right."));
        }
    }

    let gone = Refusal("gone", "The shared file is no longer on this computer.");
    let (path, mime) = match &share.local_path {
        Some(p) => (PathBuf::from(p), "application/zip".to_string()),
        None => {
            let file = s.db.get_file(&share.file_id).await.map_err(|_| gone)?;
            let root = s.db.get_root(&file.root_id).await.map_err(|_| Refusal("gone", "The shared file is no longer on this computer."))?;
            s.storage
                .ensure_online(&root)
                .map_err(|_| Refusal("offline", "The drive with this file is not connected to the computer right now."))?;
            let path = s.storage.resolve(&root, &file.relative_path).map_err(|_| Refusal("gone", "The shared file is no longer on this computer."))?;
            (path, file.mime_type.unwrap_or_else(|| "application/octet-stream".into()))
        }
    };
    let meta = tokio::fs::metadata(&path).await.map_err(|_| Refusal("gone", "The shared file is no longer on this computer."))?;
    if !meta.is_file() {
        return Err(Refusal("gone", "The shared file is no longer on this computer."));
    }
    Ok(Ready { size: meta.len(), share, path, mime })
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

async fn serve_stream(s: SharedState, mut send: SendStream, mut recv: RecvStream) {
    let Some(req) = read_request(&mut recv).await else {
        let _ = write_header(&mut send, &refused(Refusal("bad_request", "The page sent something this computer does not understand."))).await;
        let _ = send.finish();
        return;
    };
    let ready = match check(&s, &req).await {
        Ok(r) => r,
        Err(r) => {
            let _ = write_header(&mut send, &refused(r)).await;
            let _ = send.finish();
            return;
        }
    };
    let header = json!({
        "ok": true,
        "name": ready.share.name,
        "size": ready.size,
        "mime": ready.mime,
        "is_dir": ready.share.is_dir,
        "expires_at": (ready.share.expires_at != NEVER).then_some(ready.share.expires_at),
    });
    match req.op.as_str() {
        "info" => {
            let _ = write_header(&mut send, &header).await;
            let _ = send.finish();
        }
        "get" => {
            if req.offset > ready.size {
                let _ = write_header(&mut send, &refused(Refusal("bad_request", "The download cannot continue from there."))).await;
                let _ = send.finish();
                return;
            }
            let Ok(_slot) = downloads().clone().try_acquire_owned() else {
                let _ = write_header(&mut send, &refused(Refusal("busy", "The computer is busy with other downloads. Try again shortly."))).await;
                let _ = send.finish();
                return;
            };
            if !write_header(&mut send, &header).await {
                return;
            }
            match stream_file(&mut send, &ready, req.offset).await {
                Ok(()) => {
                    let _ = send.finish();
                    let _ = send.stopped().await;
                    if let Err(e) = s.db.count_share_download(&ready.share.id).await {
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

async fn stream_file(send: &mut SendStream, ready: &Ready, offset: u64) -> std::io::Result<()> {
    let mut file = tokio::fs::File::open(&ready.path).await?;
    file.seek(std::io::SeekFrom::Start(offset)).await?;
    // Only the size announced: a file growing meanwhile is cut there.
    let mut left = ready.size - offset;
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
    loop {
        tokio::select! {
            stream = conn.accept_bi() => {
                let Ok((send, recv)) = stream else { break };
                tokio::spawn(serve_stream(s.clone(), send, recv));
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
