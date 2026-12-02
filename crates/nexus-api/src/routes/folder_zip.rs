//! Downloading a folder: its files packed into a zip while they are read
//! and sent as they are packed, so nothing is staged on disk and a large
//! folder starts downloading at once.

use super::files::{TreeItem, content_disposition, tree_of};
use crate::auth::{Need, authenticate, bearer};
use crate::error::ApiResult;
use crate::state::SharedState;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderValue, header};
use axum::response::Response;
use chrono::{Datelike, TimeZone, Timelike};
use nexus_common::NexusError;
use nexus_security::Action;
use nexus_storage::paths;
use serde::Deserialize;
use std::io::{Read, Write};
use std::path::PathBuf;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// The ticket kind a folder download link carries.
pub const TICKET: &str = "folder-zip";

/// Bytes handed to the connection at a time.
const CHUNK: usize = 256 * 1024;

/// Kinds of file that are compressed already: stored as they are, which is
/// as small and much faster.
const PACKED: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "heic", "heif", "avif", "mp4", "m4v", "mov", "mkv", "avi", "webm", "mp3", "m4a",
    "aac", "ogg", "opus", "flac", "zip", "7z", "rar", "gz", "tgz", "bz2", "xz", "zst", "docx", "xlsx", "pptx", "odt",
    "ods", "odp", "epub", "apk", "jar",
];

#[derive(Deserialize)]
pub struct ZipQuery {
    ticket: Option<String>,
}

/// One entry to pack: where it goes in the zip, and the file on disk
/// (`None` for a folder, or a file that could not be found).
struct Entry {
    name: String,
    disk: Option<PathBuf>,
    is_dir: bool,
    modified_at: Option<i64>,
}

/// `GET /files/{id}/zip`: the folder and everything in it as one zip.
/// Authorised by a link ticket (`POST /files/{id}/link`) or a session.
pub async fn download(
    State(s): State<SharedState>,
    Path(id): Path<String>,
    Query(q): Query<ZipQuery>,
    req: Request,
) -> ApiResult<Response> {
    let caller = match q.ticket.as_deref() {
        Some(ticket) if s.tickets.verify(ticket, TICKET, &id) => None,
        Some(_) => return Err(NexusError::Unauthorized.into()),
        None => match bearer(req.headers()) {
            Some(token) => Some(authenticate(&s, token).await?),
            None => return Err(NexusError::Unauthorized.into()),
        },
    };
    let folder = s.db.get_file(&id).await?;
    if let Some(user) = &caller {
        user.require(Action::Read)?;
        user.require_access(&folder.root_id, &folder.relative_path, Need::Read)?;
    }
    if !folder.is_dir {
        return Err(NexusError::invalid("This is a file, not a folder").into());
    }
    let root = s.db.get_root(&folder.root_id).await?;
    s.storage.ensure_online(&root)?;

    let top = folder.filename.clone();
    let entries: Vec<Entry> = tree_of(&s, &folder.root_id, &folder.relative_path)
        .await?
        .into_iter()
        .map(|item: TreeItem| {
            let disk = (!item.is_dir)
                .then(|| s.storage.resolve(&root, &paths::join(&folder.relative_path, &item.path)).ok())
                .flatten();
            Entry { name: format!("{top}/{}", item.path), disk, is_dir: item.is_dir, modified_at: item.modified_at }
        })
        .collect();

    let (tx, mut rx) = tokio::sync::mpsc::channel::<std::io::Result<Bytes>>(4);
    let name = top.clone();
    tokio::task::spawn_blocking(move || {
        let failed = tx.clone();
        if let Err(e) = pack(Chunks { tx, buf: Vec::with_capacity(CHUNK) }, &name, entries) {
            // Ends the download with an error rather than a zip that looks
            // complete but is not (the reader is gone if it was a send).
            tracing::info!(folder = %name, error = %e, "folder download stopped");
            let _ = failed.blocking_send(Err(e));
        }
    });
    let body = Body::from_stream(futures_util::stream::poll_fn(move |cx| rx.poll_recv(cx)));

    let mut response = Response::new(body);
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/zip"));
    headers.insert(header::CONTENT_DISPOSITION, content_disposition(true, &format!("{top}.zip")));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    Ok(response)
}

/// Writes the zip. Files that cannot be opened are left out and listed in a
/// note inside the zip; a file that fails part-way stops the download.
fn pack(out: Chunks, top: &str, entries: Vec<Entry>) -> std::io::Result<()> {
    let mut zip = ZipWriter::new_stream(out);
    let base = SimpleFileOptions::default().unix_permissions(0o644);
    zip.add_directory(format!("{top}/"), base.last_modified_time(zip_time(None))).map_err(std::io::Error::other)?;
    let mut left_out: Vec<String> = Vec::new();
    for entry in entries {
        let when = zip_time(entry.modified_at);
        if entry.is_dir {
            zip.add_directory(format!("{}/", entry.name), base.unix_permissions(0o755).last_modified_time(when))
                .map_err(std::io::Error::other)?;
            continue;
        }
        let Some(mut file) = entry.disk.as_ref().and_then(|p| std::fs::File::open(p).ok()) else {
            left_out.push(entry.name);
            continue;
        };
        let size = file.metadata().map(|m| m.len()).unwrap_or(0);
        let packed = std::path::Path::new(&entry.name)
            .extension()
            .is_some_and(|e| PACKED.contains(&e.to_string_lossy().to_ascii_lowercase().as_str()));
        let options = if packed || size == 0 {
            base.compression_method(CompressionMethod::Stored)
        } else {
            base.compression_method(CompressionMethod::Deflated).compression_level(Some(1))
        };
        zip.start_file(&entry.name, options.large_file(size >= u32::MAX as u64).last_modified_time(when))
            .map_err(std::io::Error::other)?;
        copy(&mut file, &mut zip)?;
    }
    if !left_out.is_empty() {
        let note = format!(
            "These files could not be read when the folder was downloaded (moved, deleted or in use):\r\n\r\n{}\r\n",
            left_out.join("\r\n")
        );
        zip.start_file(format!("{top}/Not included.txt"), base.last_modified_time(zip_time(None)))
            .map_err(std::io::Error::other)?;
        zip.write_all(note.as_bytes())?;
    }
    let mut out = zip.finish().map_err(std::io::Error::other)?;
    out.flush()
}

fn copy(from: &mut std::fs::File, to: &mut impl Write) -> std::io::Result<()> {
    let mut buf = vec![0u8; CHUNK];
    loop {
        let n = from.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        to.write_all(&buf[..n])?;
    }
}

/// A file's time for the zip, in this computer's time zone (zips have no
/// zone). Out-of-range or unknown times become now.
fn zip_time(ms: Option<i64>) -> zip::DateTime {
    let local = ms
        .and_then(|ms| chrono::Local.timestamp_millis_opt(ms).single())
        .unwrap_or_else(chrono::Local::now);
    zip::DateTime::from_date_and_time(
        local.year().clamp(1980, 2107) as u16,
        local.month() as u8,
        local.day() as u8,
        local.hour() as u8,
        local.minute() as u8,
        local.second() as u8,
    )
    .unwrap_or_default()
}

/// Hands what is written to the connection in pieces. A closed connection
/// (the download was cancelled) makes the next write fail, which stops it.
struct Chunks {
    tx: tokio::sync::mpsc::Sender<std::io::Result<Bytes>>,
    buf: Vec<u8>,
}

impl Chunks {
    fn send(&mut self) -> std::io::Result<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let piece = Bytes::from(std::mem::replace(&mut self.buf, Vec::with_capacity(CHUNK)));
        self.tx
            .blocking_send(Ok(piece))
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "the download was cancelled"))
    }
}

impl Write for Chunks {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.buf.extend_from_slice(data);
        if self.buf.len() >= CHUNK {
            self.send()?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.send()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_folders_files_and_a_note_for_what_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "hello ".repeat(1000)).unwrap();
        std::fs::write(dir.path().join("b.jpg"), [0xFFu8, 0xD8, 1, 2, 3]).unwrap();
        let entries = vec![
            Entry { name: "Trip/a.txt".into(), disk: Some(dir.path().join("a.txt")), is_dir: false, modified_at: Some(1_700_000_000_000) },
            Entry { name: "Trip/Photos".into(), disk: None, is_dir: true, modified_at: None },
            Entry { name: "Trip/Photos/b.jpg".into(), disk: Some(dir.path().join("b.jpg")), is_dir: false, modified_at: None },
            Entry { name: "Trip/gone.txt".into(), disk: Some(dir.path().join("gone.txt")), is_dir: false, modified_at: None },
        ];
        let (tx, mut rx) = tokio::sync::mpsc::channel(1024);
        pack(Chunks { tx, buf: Vec::new() }, "Trip", entries).unwrap();
        let mut bytes = Vec::new();
        while let Ok(piece) = rx.try_recv() {
            bytes.extend_from_slice(&piece.unwrap());
        }
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut names: Vec<String> = zip.file_names().map(|n| n.unwrap().to_string()).collect();
        names.sort();
        assert_eq!(names, ["Trip/", "Trip/Not included.txt", "Trip/Photos/", "Trip/Photos/b.jpg", "Trip/a.txt"]);
        let mut text = String::new();
        zip.by_name("Trip/a.txt").unwrap().read_to_string(&mut text).unwrap();
        assert_eq!(text, "hello ".repeat(1000));
        assert_eq!(zip.by_name("Trip/a.txt").unwrap().compression(), CompressionMethod::Deflated);
        assert_eq!(zip.by_name("Trip/Photos/b.jpg").unwrap().compression(), CompressionMethod::Stored);
        let mut note = String::new();
        zip.by_name("Trip/Not included.txt").unwrap().read_to_string(&mut note).unwrap();
        assert!(note.contains("Trip/gone.txt"), "{note}");
    }
}
