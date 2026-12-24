//! Many small files in one request.
//!
//! A file of its own takes several requests, each a round trip: between
//! devices far apart that is most of the time. A bundle is a row of files,
//! each a length (4 bytes), that much JSON about it, and its content. Each
//! is stored, or refused, on its own.

use super::files::upload_policy;
use super::uploads::{NewUpload, old_version, placed_together, seal};
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, SharedState};
use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use bytes::{Buf, BytesMut};
use futures_util::stream::FuturesUnordered;
use futures_util::{Stream, StreamExt};
use nexus_common::types::{FileEntry, StorageRoot};
use nexus_common::{Code, NexusError, Result};
use nexus_security::Action;
use nexus_storage::{ConflictPolicy, paths};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write;

/// The largest file that may be in a bundle.
pub const MAX_FILE: u64 = 4 * 1024 * 1024;
/// The most files in one bundle.
pub const MAX_FILES: usize = 256;
const MAX_HEAD: usize = 64 * 1024;
/// Files written to the disk at once: most of the time goes to waiting for it.
pub const WRITERS: usize = if cfg!(target_os = "android") { 4 } else { 16 };

/// A file sent to be stored.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Put {
    #[serde(flatten)]
    pub file: NewUpload,
    /// Its BLAKE3, to check what arrives (browsers do not know it).
    #[serde(default)]
    pub hash: Option<String>,
    /// It may have been stored already, by a request whose answer was lost.
    #[serde(default)]
    pub again: bool,
}

/// A file asked for. Without a hash it could not be read, and has no content.
#[derive(Debug, Serialize, Deserialize)]
pub struct Got {
    pub id: String,
    pub size: u64,
    #[serde(default)]
    pub hash: Option<String>,
}

pub fn frame(head: &impl Serialize) -> Result<Bytes> {
    let json = serde_json::to_vec(head).map_err(NexusError::internal)?;
    let mut out = Vec::with_capacity(4 + json.len());
    out.extend((json.len() as u32).to_le_bytes());
    out.extend(json);
    Ok(out.into())
}

/// Reads a bundle file by file.
pub struct Reader<S> {
    stream: S,
    buf: BytesMut,
}

impl<S, E> Reader<S>
where
    S: Stream<Item = std::result::Result<Bytes, E>> + Unpin,
    E: std::fmt::Display,
{
    pub fn new(stream: S) -> Self {
        Self { stream, buf: BytesMut::new() }
    }

    /// Whether at least `n` bytes are there now. `false` at the end.
    async fn fill(&mut self, n: usize) -> Result<bool> {
        self.buf.reserve(n.saturating_sub(self.buf.len()));
        while self.buf.len() < n {
            match self.stream.next().await {
                Some(chunk) => self.buf.extend_from_slice(&chunk.map_err(|e| NexusError::PeerUnreachable(format!("Upload interrupted: {e}")))?),
                None if self.buf.is_empty() => return Ok(false),
                None => return Err(NexusError::PeerUnreachable("The files ended early".into())),
            }
        }
        Ok(true)
    }

    pub async fn head<T: DeserializeOwned>(&mut self) -> Result<Option<T>> {
        if !self.fill(4).await? {
            return Ok(None);
        }
        let len = self.buf.get_u32_le() as usize;
        if len > MAX_HEAD {
            return Err(NexusError::invalid("Not a bundle of files"));
        }
        if !self.fill(len).await? {
            return Err(NexusError::PeerUnreachable("The files ended early".into()));
        }
        serde_json::from_slice(&self.buf.split_to(len)).map(Some).map_err(|e| NexusError::invalid(format!("Not a bundle of files: {e}")))
    }

    pub async fn content(&mut self, size: u64) -> Result<Bytes> {
        if size > MAX_FILE {
            return Err(NexusError::invalid("This file is too large for a bundle"));
        }
        if size > 0 && !self.fill(size as usize).await? {
            return Err(NexusError::PeerUnreachable("The files ended early".into()));
        }
        Ok(self.buf.split_to(size as usize).freeze())
    }
}

/// A file of a bundle that is in place, or was before.
pub enum Stored {
    New { root: StorageRoot, rel: String, hash: String },
    There(Box<FileEntry>),
}

/// Puts one small file in place. [`index`] is to follow.
pub async fn store(s: &AppState, user: &AuthUser, put: Put, content: Bytes) -> Result<Stored> {
    let Put { file, hash, again } = put;
    user.require(Action::Write).map_err(|e| e.0)?;
    let policy = upload_policy(user, &file.root_id, &file.path, ConflictPolicy::parse(file.on_conflict.as_deref())).map_err(|e| e.0)?;
    let target = s
        .storage
        .prepare_upload_at(&file.root_id, &file.path, &file.name, Some(file.size), None, file.make_parents)
        .await?;
    if again {
        let rel = paths::join(&target.parent, &target.name);
        if let Some(there) = s.db.get_file_by_path(&target.root.id, &rel).await?
            && there.size as u64 == file.size
            && match &hash {
                Some(hash) => there.content_hash.as_ref() == Some(hash),
                None => file.modified_at.is_some() && there.modified_at == file.modified_at,
            }
        {
            return Ok(Stored::There(Box::new(there)));
        }
    }
    let (staging, modified) = (target.staging.clone(), file.modified_at);
    let written = tokio::task::spawn_blocking(move || {
        let found = blake3::hash(&content).to_hex().to_string();
        let mut f = std::fs::File::create_new(&staging)?;
        f.write_all(&content)?;
        seal(&f, modified)?;
        Ok::<_, std::io::Error>(found)
    })
    .await
    .map_err(NexusError::internal)?;
    let stored = async {
        let found = written?;
        if hash.is_some_and(|hash| hash != found) {
            return Err(Code::CopyDiffers.error());
        }
        Ok((s.storage.commit_upload_by(&target, policy, Some(&user.username)).await?, found))
    }
    .await;
    match stored {
        Ok((rel, hash)) => Ok(Stored::New { root: target.root, rel, hash }),
        Err(e) => {
            let _ = tokio::fs::remove_file(&target.staging).await;
            Err(e)
        }
    }
}

/// Indexes the files of a bundle, all in one write.
pub async fn index(s: &AppState, user: &AuthUser, stored: Vec<(usize, Result<Stored>)>) -> Vec<(usize, Result<FileEntry>)> {
    let mut done = Vec::with_capacity(stored.len());
    let mut new: HashMap<String, (StorageRoot, Vec<usize>, Vec<(String, String)>)> = HashMap::new();
    for (i, stored) in stored {
        match stored {
            Ok(Stored::New { root, rel, hash }) => {
                let (_, at, files) = new.entry(root.id.clone()).or_insert_with(|| (root, Vec::new(), Vec::new()));
                at.push(i);
                files.push((rel, hash));
            }
            Ok(Stored::There(file)) => done.push((i, Ok(*file))),
            Err(e) => done.push((i, Err(e))),
        }
    }
    for (root, at, files) in new.into_values() {
        match placed_together(s, user, &root, files).await {
            Ok(files) => {
                let missing = || NexusError::internal("uploaded file missing from index");
                done.extend(at.into_iter().zip(files.into_iter().map(|f| f.ok_or_else(missing))));
            }
            Err(e) => done.extend(at.into_iter().map(|i| (i, Err(NexusError::internal(&e))))),
        }
    }
    done
}

/// `POST /files/bundle`: stores the files in the body. Answers with what
/// became of each: `{"file": ...}` or `{"error": ...}`.
pub async fn put(State(s): State<SharedState>, user: AuthUser, body: Body) -> ApiResult<Json<Vec<serde_json::Value>>> {
    user.require(Action::Write)?;
    // On its own, so that files already in place are indexed even if the
    // connection drops now.
    tokio::spawn(async move { put_all(&s, &user, body).await }).await.map_err(NexusError::internal)?
}

async fn put_all(s: &AppState, user: &AuthUser, body: Body) -> ApiResult<Json<Vec<serde_json::Value>>> {
    let mut reader = Reader::new(body.into_data_stream());
    let mut writing = FuturesUnordered::new();
    let mut stored = Vec::new();
    let mut count = 0;
    let store_one = |i: usize, put: Put, content: Bytes| async move { (i, store(s, user, put, content).await) };
    let mut failure = None;
    loop {
        let next = async {
            let Some(put) = reader.head::<Put>().await? else { return Ok::<_, NexusError>(None) };
            let content = reader.content(put.file.size).await?;
            Ok(Some((put, content)))
        };
        // Read the next file while others are being written.
        tokio::pin!(next);
        let read = loop {
            tokio::select! {
                read = &mut next, if writing.len() < WRITERS => break read,
                Some(done) = writing.next(), if !writing.is_empty() => stored.push(done),
            }
        };
        let (put, content) = match read {
            Ok(Some(next)) => next,
            Ok(None) => break,
            Err(e) => {
                failure = Some(e);
                break;
            }
        };
        if count == MAX_FILES {
            failure = Some(NexusError::invalid("Too many files in one bundle"));
            break;
        }
        writing.push(store_one(count, put, content));
        count += 1;
    }
    while let Some(done) = writing.next().await {
        stored.push(done);
    }
    let mut results = vec![serde_json::Value::Null; count];
    for (i, done) in index(s, user, stored).await {
        results[i] = outcome(done).await;
    }
    if let Some(e) = failure {
        return Err(e.into());
    }
    Ok(Json(results))
}

async fn outcome(done: Result<FileEntry>) -> serde_json::Value {
    match done {
        Ok(file) => serde_json::json!({ "file": file }),
        Err(e) => {
            // As it would have been answered on its own.
            let body = axum::body::to_bytes(ApiError(e).into_response().into_body(), MAX_HEAD).await.unwrap_or_default();
            serde_json::from_slice(&body).unwrap_or_default()
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct Wanted {
    pub ids: Vec<String>,
}

/// `POST /files/bundle/get`: the files with these ids, in this order.
pub async fn get(State(s): State<SharedState>, user: AuthUser, Json(want): Json<Wanted>) -> ApiResult<axum::response::Response> {
    user.require(Action::Read)?;
    if want.ids.len() > MAX_FILES {
        return Err(NexusError::invalid("Too many files in one bundle").into());
    }
    let state = s.clone();
    let files = futures_util::stream::iter(want.ids)
        .map(move |id| {
            let (s, user) = (state.clone(), user.clone());
            async move {
                let read = read_small(&s, &user, &id).await;
                let (content, hash) = match read {
                    Ok((content, hash)) => (content, Some(hash)),
                    // Asked for on its own next, which says what is wrong.
                    Err(_) => (Bytes::new(), None),
                };
                let head = frame(&Got { id, size: content.len() as u64, hash }).map_err(std::io::Error::other);
                [head, Ok(content)]
            }
        })
        .buffered(WRITERS)
        .flat_map(futures_util::stream::iter);
    Ok((StatusCode::OK, [(axum::http::header::CONTENT_TYPE, "application/octet-stream")], Body::from_stream(files)).into_response())
}

async fn read_small(s: &AppState, user: &AuthUser, id: &str) -> Result<(Bytes, String)> {
    let file = s.db.get_file(id).await?;
    let path = old_version(s, user, &file.root_id, &file.relative_path).await?;
    read_disk(path).await
}

/// A small file's content, and its BLAKE3.
pub async fn read_disk(path: std::path::PathBuf) -> Result<(Bytes, String)> {
    tokio::task::spawn_blocking(move || {
        use std::io::Read;
        let mut content = Vec::new();
        std::fs::File::open(&path)?.take(MAX_FILE + 1).read_to_end(&mut content)?;
        if content.len() as u64 > MAX_FILE {
            return Err(NexusError::invalid("This file is too large for a bundle"));
        }
        let hash = blake3::hash(&content).to_hex().to_string();
        Ok((Bytes::from(content), hash))
    })
    .await
    .map_err(NexusError::internal)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bundles_are_read_back() {
        let mut bytes = Vec::new();
        for (id, content) in [("a", &b"hello"[..]), ("empty", b""), ("b", &[7; 5000])] {
            bytes.extend(frame(&Got { id: id.into(), size: content.len() as u64, hash: Some("h".into()) }).unwrap());
            bytes.extend(content);
        }
        for step in [1, 3, 10_000] {
            let parts: Vec<std::result::Result<Bytes, String>> = bytes.chunks(step).map(|c| Ok(Bytes::copy_from_slice(c))).collect();
            let mut r = Reader::new(futures_util::stream::iter(parts));
            let mut seen = Vec::new();
            while let Some(got) = r.head::<Got>().await.unwrap() {
                let content = r.content(got.size).await.unwrap();
                seen.push((got.id, content.len()));
            }
            assert_eq!(seen, [("a".to_string(), 5), ("empty".to_string(), 0), ("b".to_string(), 5000)]);
        }
        // Cut off, and not a bundle.
        let one = |b: &[u8]| Reader::new(futures_util::stream::iter([Ok::<_, String>(Bytes::copy_from_slice(b))]));
        let mut r = one(&bytes[..bytes.len() - 1]);
        r.head::<Got>().await.unwrap();
        r.content(5).await.unwrap();
        r.head::<Got>().await.unwrap();
        r.head::<Got>().await.unwrap();
        assert!(r.content(5000).await.is_err());
        assert!(one(&[255; 100]).head::<Got>().await.is_err());
        assert!(one(b"").head::<Got>().await.unwrap().is_none());
    }
}
