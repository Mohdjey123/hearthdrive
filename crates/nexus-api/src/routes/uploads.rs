//! Resumable uploads.
//!
//! An upload is started with its destination and size, then its bytes are
//! sent in one or more pieces, each at the offset the server already has.
//! When a connection drops, the sender asks how much arrived and continues
//! from there. Finishing places the file atomically.
//!
//! Pieces may be sent several at a time: one that is early waits for its
//! turn. A new version of a file can be sent as changes to the one that is
//! there ([`crate::delta`]). The file is hashed as it arrives; only when the
//! service restarted in between is it read again.
//!
//! The same functions serve the HTTP routes (browsers, paired devices) and
//! copies and syncs this node runs itself.

use super::files::{FileDetails, details, upload_policy};
use crate::auth::{AuthUser, Need};
use crate::delta;
use crate::error::ApiResult;
use crate::state::{AppState, SharedState};
use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use futures_util::StreamExt;
use nexus_common::{Code, NexusError};
use nexus_common::time::now_ms;
use nexus_common::types::FileEntry;
use nexus_database::UploadSession;
use nexus_security::Action;
use nexus_storage::{ConflictPolicy, paths};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::{Notify, OwnedMutexGuard, mpsc};

/// Uploads not continued for this long are abandoned and cleaned up.
pub const ABANDONED_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
/// The file of an upload nothing arrives for is closed after this long, so
/// its drive can be taken out.
const CLOSE_AFTER: Duration = Duration::from_secs(30);
/// The largest piece that may wait for its turn, in memory.
pub const MAX_PIECE: usize = 8 * 1024 * 1024;
/// How long it waits for the pieces before it.
const TURN_TIMEOUT: Duration = Duration::from_secs(60);
/// How often the disk is told to keep what arrived: it takes some disks a
/// while, and nothing is written meanwhile.
const KEEP_EVERY_MS: i64 = 5000;
/// Bytes written to the disk at once.
const WRITE: usize = 1024 * 1024;
/// The BLAKE3 of the file that the changes in a reply lead to.
pub const HDR_HASH: &str = "x-hearthdrive-hash";

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct NewUpload {
    pub root_id: String,
    #[serde(default)]
    pub path: String,
    pub name: String,
    pub size: u64,
    /// `rename` (default), `fail` or `replace` (the old content is kept as a version).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_conflict: Option<String>,
    /// Modification time to give the finished file, in ms since the epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<i64>,
    /// Create missing folders on the way to `path`.
    #[serde(default)]
    pub make_parents: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadProgress {
    pub id: String,
    /// Bytes received so far: send the rest from here.
    pub offset: u64,
    pub size: u64,
    /// Whether pieces may be sent several at a time, and a new version as
    /// changes. Devices before 1.1 do not say so.
    #[serde(default)]
    pub pieces: bool,
}

/// The uploads that arrived since this service started, by id.
#[derive(Default)]
pub struct Uploads(Mutex<HashMap<String, Arc<Arriving>>>);

/// What is known of an upload besides its staging file. Held while it is
/// written, so only one request writes at a time.
#[derive(Default)]
struct Writer {
    file: Option<File>,
    /// The hash of everything received, unless the service restarted.
    hasher: Option<blake3::Hasher>,
    used: Option<Instant>,
}

#[derive(Default)]
struct Arriving {
    writer: Arc<tokio::sync::Mutex<Writer>>,
    /// Bytes received. Pieces wait until it reaches them.
    at: AtomicU64,
    turn: Notify,
    /// Whether the disk is being told to keep what was written, and when it
    /// last was (ms).
    keeping: AtomicBool,
    kept: AtomicI64,
}

impl Uploads {
    fn get(&self, id: &str) -> Arc<Arriving> {
        self.0.lock().unwrap().entry(id.to_string()).or_default().clone()
    }

    fn forget(&self, id: &str) {
        self.0.lock().unwrap().remove(id);
    }

    /// Closes the files of uploads nothing arrived for lately.
    pub fn close_idle(&self) {
        for upload in self.0.lock().unwrap().values() {
            if let Ok(mut w) = upload.writer.try_lock()
                && w.used.is_some_and(|at| at.elapsed() > CLOSE_AFTER)
            {
                w.file = None;
            }
        }
    }
}

impl Arriving {
    /// `Conflict` if another request is writing this upload.
    fn claim(&self) -> Result<OwnedMutexGuard<Writer>, NexusError> {
        self.writer.clone().try_lock_owned().map_err(|_| NexusError::Conflict("This upload is already being written".into()))
    }

    /// Has the disk keep what was written so far, without waiting for it: a
    /// power cut then loses little, and finishing is quick.
    fn keep(self: &Arc<Self>, file: &File) {
        if now_ms() - self.kept.load(Ordering::Relaxed) < KEEP_EVERY_MS || self.keeping.swap(true, Ordering::Relaxed) {
            return;
        }
        self.kept.store(now_ms(), Ordering::Relaxed);
        if let Ok(file) = file.try_clone() {
            let this = self.clone();
            tokio::task::spawn_blocking(move || {
                let _ = file.sync_data();
                this.keeping.store(false, Ordering::Relaxed);
            });
        } else {
            self.keeping.store(false, Ordering::Relaxed);
        }
    }
}

/// Writes and hashes what comes through `rx`. Returns how much that was.
fn write_all(w: &mut Writer, mut rx: mpsc::Receiver<Bytes>, at: &AtomicU64) -> std::io::Result<()> {
    let Writer { file: Some(file), hasher, .. } = w else { return Err(std::io::Error::other("the upload is not open")) };
    let mut out = std::io::BufWriter::with_capacity(WRITE, file);
    let mut result = Ok(());
    while let Some(bytes) = rx.blocking_recv() {
        result = out.write_all(&bytes);
        if result.is_err() {
            break;
        }
        if let Some(h) = hasher {
            h.update(&bytes);
        }
        at.fetch_add(bytes.len() as u64, Ordering::Relaxed);
    }
    result.and(out.flush())
}

async fn owned(s: &AppState, user: &AuthUser, id: &str) -> Result<UploadSession, NexusError> {
    let session = s.db.get_upload(id).await?;
    if session.owner != user.owner_key() || !user.may(&session.root_id, &session.parent_path, Need::Add) {
        return Err(NexusError::NotFound("Upload".into()));
    }
    Ok(session)
}

async fn received(s: &AppState, session: &UploadSession) -> Result<u64, NexusError> {
    let root = s.db.get_root(&session.root_id).await?;
    let path = s.storage.staging_path(&root, &session.id)?;
    Ok(tokio::fs::metadata(&path).await.map(|m| m.len()).unwrap_or(0))
}

pub(crate) async fn begin(s: &AppState, user: &AuthUser, req: &NewUpload) -> Result<UploadProgress, NexusError> {
    user.require(Action::Write).map_err(|e| e.0)?;
    let policy = upload_policy(user, &req.root_id, &req.path, ConflictPolicy::parse(req.on_conflict.as_deref())).map_err(|e| e.0)?;
    // Validates the name, the folder and the free space before any byte is sent.
    let target = s
        .storage
        .prepare_upload_at(&req.root_id, &req.path, &req.name, Some(req.size), None, req.make_parents)
        .await?;
    let session = s
        .db
        .create_upload(
            &target.root.id,
            &target.parent,
            &target.name,
            req.size,
            policy.as_str(),
            req.modified_at,
            req.make_parents,
            &user.owner_key(),
        )
        .await?;
    Ok(UploadProgress { id: session.id, offset: 0, size: req.size, pieces: true })
}

pub(crate) async fn progress(s: &AppState, user: &AuthUser, id: &str) -> Result<UploadProgress, NexusError> {
    let session = owned(s, user, id).await?;
    let offset = received(s, &session).await?;
    Ok(UploadProgress { id: session.id, offset, size: session.size as u64, pieces: true })
}

/// Appends `body` at `offset`, which must be exactly the number of bytes
/// already received. Whatever arrives before a connection drops is kept.
pub(crate) async fn append(s: &AppState, user: &AuthUser, id: &str, offset: u64, body: Body) -> Result<UploadProgress, NexusError> {
    user.require(Action::Write).map_err(|e| e.0)?;
    let session = owned(s, user, id).await?;
    let upload = s.uploads.get(id);
    let mut writer = upload.claim()?;
    let root = s.db.get_root(&session.root_id).await?;
    s.storage.ensure_online(&root)?;
    let path = s.storage.staging_path(&root, &session.id)?;
    if writer.file.is_none() {
        if let Some(dir) = path.parent() {
            tokio::fs::create_dir_all(dir).await?;
        }
        writer.file = Some(tokio::fs::OpenOptions::new().create(true).append(true).open(&path).await?.into_std().await);
    }
    let have = writer.file.as_ref().map_or(Ok(0), |f| f.metadata().map(|m| m.len()))?;
    if have != upload.at.load(Ordering::Relaxed) {
        // The service restarted, or something else changed the file.
        writer.hasher = None;
        upload.at.store(have, Ordering::Relaxed);
    }
    if have == 0 {
        writer.hasher = Some(blake3::Hasher::new());
    }
    if have != offset {
        return Err(NexusError::Conflict(format!("The upload is at byte {have}, not {offset}")));
    }
    let size = session.size as u64;
    let (tx, rx) = mpsc::channel::<Bytes>(16);
    let writing = {
        let upload = upload.clone();
        tokio::task::spawn_blocking(move || {
            let result = write_all(&mut writer, rx, &upload.at);
            if result.is_err() {
                // Look at the disk again: some of it may be there.
                writer.hasher = None;
            }
            writer.used = Some(Instant::now());
            if let Some(file) = &writer.file {
                upload.keep(file);
            }
            drop(writer);
            upload.turn.notify_waiters();
            result
        })
    };
    let mut written = have;
    let mut stream = body.into_data_stream();
    let mut failure = None;
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) => {
                failure = Some(NexusError::PeerUnreachable(format!("Upload interrupted: {e}")));
                break;
            }
        };
        if written + chunk.len() as u64 > size {
            failure = Some(NexusError::invalid("More data was sent than the upload's size"));
            break;
        }
        written += chunk.len() as u64;
        if tx.send(chunk).await.is_err() {
            break; // writing failed: the reason follows
        }
    }
    // What arrived is kept, even when the connection dropped: that is what
    // makes the upload resumable.
    drop(tx);
    writing.await.map_err(NexusError::internal)??;
    if now_ms() - session.updated_at > 60_000 {
        let _ = s.db.touch_upload(&session.id).await;
    }
    if let Some(e) = failure {
        return Err(e);
    }
    Ok(UploadProgress { id: session.id, offset: written, size, pieces: true })
}

/// [`append`] for one of several pieces sent at once: it is received whole,
/// and written when the pieces before it are.
async fn append_piece(s: &AppState, user: &AuthUser, id: &str, offset: u64, body: Body) -> Result<UploadProgress, NexusError> {
    let session = owned(s, user, id).await?;
    let upload = s.uploads.get(id);
    if upload.at.load(Ordering::Relaxed) == 0 && offset > 0 {
        // The first since the service started: see what is there.
        let have = received(s, &session).await?;
        let _ = upload.at.compare_exchange(0, have, Ordering::Relaxed, Ordering::Relaxed);
    }
    let bytes = axum::body::to_bytes(body, MAX_PIECE)
        .await
        .map_err(|e| NexusError::PeerUnreachable(format!("Upload interrupted: {e}")))?;
    let deadline = tokio::time::Instant::now() + TURN_TIMEOUT;
    loop {
        let turn = upload.turn.notified();
        tokio::pin!(turn);
        turn.as_mut().enable();
        let at = upload.at.load(Ordering::Relaxed);
        if at >= offset {
            // The last bytes before it may still be on their way to the disk.
            drop(upload.writer.lock().await);
            return append(s, user, id, offset, Body::from(bytes)).await;
        }
        if tokio::time::timeout_at(deadline, turn).await.is_err() {
            return Err(NexusError::Conflict(format!("The upload is at byte {at}, not {offset}")));
        }
    }
}

/// Appends the bytes from `offset` on of a new version sent as changes to
/// the file it will replace.
async fn append_changes(s: &AppState, user: &AuthUser, id: &str, offset: u64, body: Body) -> Result<UploadProgress, NexusError> {
    let session = owned(s, user, id).await?;
    let old = old_version(s, user, &session.root_id, &paths::join(&session.parent_path, &session.filename)).await?;
    append(s, user, id, offset, delta::expand(body, old)).await
}

/// Where the file at `rel` is on the disk, for someone who may read it.
pub(crate) async fn old_version(s: &AppState, user: &AuthUser, root_id: &str, rel: &str) -> Result<std::path::PathBuf, NexusError> {
    user.require(Action::Read).map_err(|e| e.0)?;
    let rel = paths::normalize_relative(rel)?;
    user.require_access(root_id, &rel, Need::Read).map_err(|e| e.0)?;
    let root = s.db.get_root(root_id).await?;
    s.storage.ensure_online(&root)?;
    if paths::is_hidden_internal(&rel) {
        return Err(NexusError::NotFound("File".into()));
    }
    let path = s.storage.resolve(&root, &rel)?;
    match tokio::fs::symlink_metadata(&path).await {
        Ok(m) if m.is_file() => Ok(path),
        _ => Err(NexusError::NotFound("File".into())),
    }
}

/// Places the received file and indexes it. `want`: the BLAKE3 it must
/// have, or it is thrown away.
pub(crate) async fn finish(s: &AppState, user: &AuthUser, id: &str, want: Option<&str>) -> Result<FileEntry, NexusError> {
    user.require(Action::Write).map_err(|e| e.0)?;
    let session = owned(s, user, id).await?;
    let upload = s.uploads.get(id);
    let mut writer = upload.claim()?;
    let target = s
        .storage
        .prepare_upload_at(
            &session.root_id,
            &session.parent_path,
            &session.filename,
            None,
            Some(&session.id),
            session.make_parents,
        )
        .await?;
    let have = tokio::fs::metadata(&target.staging).await.map(|m| m.len()).unwrap_or(0);
    if have != session.size as u64 {
        return Err(NexusError::Conflict(format!(
            "The upload is incomplete: {have} of {} bytes arrived",
            session.size
        )));
    }

    let staging = target.staging.clone();
    let modified = session.modified_at;
    let known = (upload.at.load(Ordering::Relaxed) == have).then(|| writer.hasher.take()).flatten();
    let file = writer.file.take();
    let hash = tokio::task::spawn_blocking(move || -> std::io::Result<String> {
        let file = match file {
            Some(file) => file,
            None => File::options().create(true).append(true).open(&staging)?,
        };
        let hash = match known {
            Some(hasher) => hasher.finalize().to_hex().to_string(),
            None => delta::hash_of(&staging)?,
        };
        seal(&file, modified)?;
        Ok(hash)
    })
    .await
    .map_err(NexusError::internal)??;
    if want.is_some_and(|want| want != hash) {
        let _ = tokio::fs::remove_file(&target.staging).await;
        s.db.delete_upload(&session.id).await?;
        s.uploads.forget(id);
        return Err(Code::CopyDiffers.error());
    }

    let policy = ConflictPolicy::parse(Some(&session.on_conflict));
    let rel = s.storage.commit_upload_by(&target, policy, Some(&user.username)).await?;
    s.db.delete_upload(&session.id).await?;
    s.uploads.forget(id);
    placed(s, user, &target.root, &rel, &hash).await
}

/// Gives a finished file its time and has the disk keep it.
pub(crate) fn seal(file: &File, modified: Option<i64>) -> std::io::Result<()> {
    if let Some(ms) = modified.filter(|ms| *ms > 0) {
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_millis(ms as u64))?;
    }
    file.sync_all()
}

/// Indexes a file that was just put at `rel`.
pub(crate) async fn placed(
    s: &AppState,
    user: &AuthUser,
    root: &nexus_common::types::StorageRoot,
    rel: &str,
    hash: &str,
) -> Result<FileEntry, NexusError> {
    placed_together(s, user, root, vec![(rel.to_string(), hash.to_string())]).await?.pop().flatten().ok_or_else(missing)
}

fn missing() -> NexusError {
    NexusError::internal("uploaded file missing from index")
}

/// [`placed`] for several files, (path, hash) each, in one write.
pub(crate) async fn placed_together(
    s: &AppState,
    user: &AuthUser,
    root: &nexus_common::types::StorageRoot,
    files: Vec<(String, String)>,
) -> Result<Vec<Option<FileEntry>>, NexusError> {
    let files: Vec<_> = files
        .into_iter()
        .map(|(rel, hash)| {
            let said = format!("{}/{rel}", root.name);
            (rel, hash, said)
        })
        .collect();
    let device = user.device_id.as_deref().unwrap_or(&s.node.device_id);
    s.indexer.index_placed(root, &files, user.user_id.as_deref(), device).await
}

pub(crate) async fn cancel(s: &AppState, user: &AuthUser, id: &str) -> Result<(), NexusError> {
    let session = owned(s, user, id).await?;
    let mut writer = s.uploads.get(id).claim()?;
    writer.file = None;
    s.uploads.forget(id);
    if let Ok(root) = s.db.get_root(&session.root_id).await
        && let Ok(path) = s.storage.staging_path(&root, &session.id) {
            let _ = tokio::fs::remove_file(path).await;
        }
    s.db.delete_upload(&session.id).await?;
    Ok(())
}

/// Deletes uploads nobody continued for a day, with their staging files.
pub async fn clean_abandoned(s: &AppState) {
    let Ok(stale) = s.db.stale_uploads(ABANDONED_AFTER.as_millis() as i64).await else { return };
    for session in stale {
        s.uploads.forget(&session.id);
        if let Ok(root) = s.db.get_root(&session.root_id).await
            && let Ok(path) = s.storage.staging_path(&root, &session.id) {
                let _ = tokio::fs::remove_file(path).await;
            }
        let _ = s.db.delete_upload(&session.id).await;
    }
}

// -- routes ---------------------------------------------------------------

pub async fn create(
    State(s): State<SharedState>,
    user: AuthUser,
    Json(req): Json<NewUpload>,
) -> ApiResult<(StatusCode, Json<UploadProgress>)> {
    Ok((StatusCode::CREATED, Json(begin(&s, &user, &req).await?)))
}

pub async fn status(State(s): State<SharedState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Json<UploadProgress>> {
    Ok(Json(progress(&s, &user, &id).await?))
}

#[derive(Deserialize)]
pub struct AppendQuery {
    offset: u64,
    /// Set for one of several pieces sent at once.
    #[serde(default)]
    piece: Option<u8>,
}

pub async fn put(
    State(s): State<SharedState>,
    user: AuthUser,
    Path(id): Path<String>,
    Query(q): Query<AppendQuery>,
    body: Body,
) -> ApiResult<Json<UploadProgress>> {
    Ok(Json(match q.piece {
        Some(1) => append_piece(&s, &user, &id, q.offset, body).await?,
        _ => append(&s, &user, &id, q.offset, body).await?,
    }))
}

/// `PUT /files/uploads/{id}/changes?offset=`: the rest of the file, as
/// changes to the version it replaces.
pub async fn put_changes(
    State(s): State<SharedState>,
    user: AuthUser,
    Path(id): Path<String>,
    Query(q): Query<AppendQuery>,
    body: Body,
) -> ApiResult<Json<UploadProgress>> {
    Ok(Json(append_changes(&s, &user, &id, q.offset, body).await?))
}

#[derive(Deserialize)]
pub struct ChunksQuery {
    root_id: String,
    path: String,
    bits: u32,
}

/// `GET /files/chunks`: the chunks of a file here, so that only the others
/// of its new version need to be sent.
pub async fn chunks(State(s): State<SharedState>, user: AuthUser, Query(q): Query<ChunksQuery>) -> ApiResult<Bytes> {
    let path = old_version(&s, &user, &q.root_id, &q.path).await?;
    Ok(list_chunks(path, q.bits).await?.into())
}

pub(crate) async fn list_chunks(path: std::path::PathBuf, bits: u32) -> Result<Vec<u8>, NexusError> {
    if !delta::valid_bits(bits) {
        return Err(NexusError::invalid("Invalid chunk size"));
    }
    tokio::task::spawn_blocking(move || {
        let size = std::fs::metadata(&path)?.len();
        Ok(delta::write_list(&delta::chunks_of(&path, size, bits)?))
    })
    .await
    .map_err(NexusError::internal)?
}

#[derive(Deserialize)]
pub struct ChangesQuery {
    offset: u64,
    bits: u32,
}

/// `POST /files/{id}/changes`: this file from `offset` on, as changes to a
/// version whose chunks are in the body. 204 if they are too different.
pub async fn changes(
    State(s): State<SharedState>,
    user: AuthUser,
    Path(id): Path<String>,
    Query(q): Query<ChangesQuery>,
    list: Bytes,
) -> ApiResult<Response> {
    let file = s.db.get_file(&id).await?;
    let path = old_version(&s, &user, &file.root_id, &file.relative_path).await?;
    let list = delta::read_list(&list).filter(|_| delta::valid_bits(q.bits)).ok_or_else(|| NexusError::invalid("Invalid list of chunks"))?;
    let from = path.clone();
    let plan = tokio::task::spawn_blocking(move || delta::plan(&from, q.bits, &list, None)).await.map_err(NexusError::internal)??;
    let Some(plan) = plan else { return Ok(StatusCode::NO_CONTENT.into_response()) };
    let mut headers = HeaderMap::new();
    headers.insert(HDR_HASH, HeaderValue::from_str(&plan.hash).map_err(NexusError::internal)?);
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
    Ok((headers, plan.send(path, q.offset)).into_response())
}

#[derive(Deserialize)]
pub struct CompleteQuery {
    /// The BLAKE3 the file must have.
    #[serde(default)]
    hash: Option<String>,
}

pub async fn complete(
    State(s): State<SharedState>,
    user: AuthUser,
    Path(id): Path<String>,
    Query(q): Query<CompleteQuery>,
) -> ApiResult<(StatusCode, Json<FileDetails>)> {
    let entry = finish(&s, &user, &id, q.hash.as_deref()).await?;
    Ok((StatusCode::CREATED, Json(details(&s, entry).await?)))
}

pub async fn remove(State(s): State<SharedState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<StatusCode> {
    cancel(&s, &user, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
