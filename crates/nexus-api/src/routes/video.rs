//! Watching videos in a quality that fits the connection, and folders whose
//! videos get a small copy.

use super::audit;
use crate::auth::{AuthUser, Need, authenticate, bearer};
use crate::error::ApiResult;
use crate::state::SharedState;
use crate::video;
use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use nexus_common::time::now_ms;
use nexus_common::kinds;
use nexus_common::types::FileEntry;
use nexus_common::{Code, NexusError};
use nexus_security::Action;
use serde::{Deserialize, Serialize};

const TICKET_TTL_SECS: i64 = 6 * 60 * 60;

#[derive(Serialize)]
pub struct Quality {
    height: u32,
    kbps: u32,
}

#[derive(Serialize)]
pub struct SmallCopy {
    file_id: String,
    height: u32,
    size: i64,
    url: String,
}

/// How a video can be watched.
#[derive(Serialize)]
pub struct VideoView {
    size: i64,
    /// What is inside, when ffmpeg is here to say.
    duration_ms: Option<u64>,
    width: Option<u32>,
    height: Option<u32>,
    codec: Option<String>,
    pixels: Option<String>,
    audio: Option<String>,
    hdr: bool,
    kbps: Option<u32>,
    /// The file as it is.
    original: String,
    /// The same video in several qualities (HLS), when it can be converted.
    adaptive: Option<String>,
    qualities: Vec<Quality>,
    small: Option<SmallCopy>,
}

/// `GET /files/{id}/video`
pub async fn info(State(s): State<SharedState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Json<VideoView>> {
    user.require(Action::Read)?;
    let file = s.db.get_file(&id).await?;
    user.require_access(&file.root_id, &file.relative_path, Need::Read)?;
    if file.is_dir {
        return Err(NexusError::invalid("This is a folder").into());
    }
    let link = |id: &str, what: &str| format!("/api/v1/files/{id}/{what}?ticket={}", s.tickets.issue("content", id, TICKET_TTL_SECS));
    let probe = match video::ffmpeg() {
        Some(_) => video::probe(&s, &file).await.inspect_err(|e| tracing::debug!(error = %e, "could not read a video")).ok(),
        None => None,
    };
    let known = s.db.get_media(&file.id).await?.and_then(|m| m.duration_ms).map(|d| d as u64);
    let small = video::copy_of(&s, &file).await.map(|(copy, height)| SmallCopy {
        url: link(&copy.id, "content"),
        file_id: copy.id,
        height,
        size: copy.size,
    });
    let qualities = match &probe {
        Some(p) => p.qualities(video::hardware().await).into_iter().map(|h| Quality { height: h, kbps: p.kbps_at(h) + 128 }).collect(),
        None => Vec::new(),
    };
    Ok(Json(VideoView {
        size: file.size,
        duration_ms: probe.as_ref().map(|p| p.duration_ms).or(known),
        width: probe.as_ref().map(|p| p.width),
        height: probe.as_ref().map(|p| p.height),
        codec: probe.as_ref().map(|p| p.codec.clone()),
        pixels: probe.as_ref().map(|p| p.pixels.clone()),
        audio: probe.as_ref().and_then(|p| p.audio.clone()),
        hdr: probe.as_ref().is_some_and(|p| p.hdr),
        kbps: probe.as_ref().map(|p| p.kbps),
        original: link(&file.id, "content"),
        adaptive: probe.is_some().then(|| link(&file.id, "hls")),
        qualities,
        small,
    }))
}

#[derive(Deserialize)]
pub struct HlsQuery {
    ticket: Option<String>,
    /// The quality; without one, the list of them.
    v: Option<u32>,
    /// The piece; without one, the list of them.
    n: Option<u32>,
}

/// `GET /files/{id}/hls?v=&n=`: the video in pieces, in several qualities.
pub async fn hls(State(s): State<SharedState>, Path(id): Path<String>, Query(q): Query<HlsQuery>, req: Request) -> ApiResult<Response> {
    let caller = match q.ticket.as_deref() {
        Some(t) if s.tickets.verify(t, "content", &id) => None,
        Some(_) => return Err(NexusError::Unauthorized.into()),
        None => match bearer(req.headers()) {
            Some(token) => Some(authenticate(&s, token).await?),
            None => return Err(NexusError::Unauthorized.into()),
        },
    };
    let file = s.db.get_file(&id).await?;
    if let Some(user) = &caller {
        user.require(Action::Read)?;
        user.require_access(&file.root_id, &file.relative_path, Need::Read)?;
    }
    if video::ffmpeg().is_none() {
        return Err(Code::FfmpegMissing.error().into());
    }
    let ticket = q.ticket.unwrap_or_default();
    let (body, kind, cache) = match (q.v, q.n) {
        (Some(v), Some(n)) => {
            let path = video::piece(&s, &file, v, n).await?;
            let bytes = tokio::fs::read(path).await.map_err(NexusError::from)?;
            (Body::from(bytes), "video/mp2t", "private, max-age=3600")
        }
        (v, _) => {
            let p = video::probe(&s, &file).await?;
            let list = match v {
                Some(v) => video::quality_playlist(&p, v, &ticket),
                None => video::master_playlist(&p, video::hardware().await, &ticket),
            };
            (Body::from(list), "application/vnd.apple.mpegurl", "no-store")
        }
    };
    let mut res = Response::new(body);
    res.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    Ok(res)
}

// ---------------------------------------------------------------------------
// Small copies

#[derive(Serialize)]
pub struct OptimizeView {
    on: bool,
    height: u32,
    /// ffmpeg is here to make them.
    available: bool,
    /// The folder is inside another one that is on (its path, empty when the
    /// person may not open it).
    inside: Option<String>,
    videos: i64,
    done: i64,
    small: i64,
    failed: i64,
    video_bytes: i64,
    copy_bytes: i64,
    /// The video being copied now, if it is in this folder.
    working: Option<video::Working>,
}

async fn folder_of(s: &SharedState, user: &AuthUser, id: &str, need: Need) -> ApiResult<FileEntry> {
    let folder = s.db.get_file(id).await?;
    user.require_access(&folder.root_id, &folder.relative_path, need)?;
    if !folder.is_dir {
        return Err(NexusError::invalid("Choose a folder").into());
    }
    Ok(folder)
}

fn holds(folder: &str, path: &str) -> bool {
    path.get(..folder.len()).is_some_and(|p| p.eq_ignore_ascii_case(folder)) && path.as_bytes().get(folder.len()) == Some(&b'/')
}

/// A folder's path, for people who may open it; empty for others, who only
/// have a folder inside it shared with them.
fn seen<'a>(user: &AuthUser, root_id: &str, path: &'a str) -> &'a str {
    if user.require_access(root_id, path, Need::Read).is_ok() { path } else { "" }
}

async fn view(s: &SharedState, user: &AuthUser, folder: &FileEntry) -> ApiResult<OptimizeView> {
    let all = s.db.optimize_folders().await?;
    let own = all.iter().find(|f| f.folder_id == folder.id);
    let inside = all.iter().find(|f| f.root_id == folder.root_id && holds(&f.path, &folder.relative_path)).map(|f| seen(user, &f.root_id, &f.path).to_string());
    let c = s.db.optimize_counts(&folder.root_id, &folder.relative_path, kinds::VIDEO).await?;
    Ok(OptimizeView {
        on: own.is_some(),
        height: own.map(|f| f.height as u32).unwrap_or(1080),
        available: video::ffmpeg().is_some(),
        inside,
        videos: c.videos,
        done: c.done,
        small: c.small,
        failed: c.failed,
        video_bytes: c.video_bytes,
        copy_bytes: c.copy_bytes,
        working: s.video.working().filter(|w| w.root_id == folder.root_id && holds(&folder.relative_path, &w.path)),
    })
}

/// `GET /files/{id}/optimize`
pub async fn optimize(State(s): State<SharedState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Json<OptimizeView>> {
    user.require(Action::Read)?;
    let folder = folder_of(&s, &user, &id, Need::Read).await?;
    Ok(Json(view(&s, &user, &folder).await?))
}

#[derive(Deserialize)]
pub struct OptimizeBody {
    height: u32,
}

/// `PUT /files/{id}/optimize`: makes a small copy of every video in the
/// folder, now and as new ones arrive.
pub async fn set_optimize(
    State(s): State<SharedState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(b): Json<OptimizeBody>,
) -> ApiResult<Json<OptimizeView>> {
    user.require(Action::Write)?;
    let folder = folder_of(&s, &user, &id, Need::Change).await?;
    if video::ffmpeg().is_none() {
        return Err(Code::FfmpegMissing.error().into());
    }
    if !video::COPY_HEIGHTS.contains(&b.height) {
        return Err(NexusError::invalid("Choose 540, 720 or 1080").into());
    }
    for other in s.db.optimize_folders().await?.iter().filter(|f| f.root_id == folder.root_id && f.folder_id != folder.id) {
        if holds(&other.path, &folder.relative_path) {
            let name = match seen(&user, &other.root_id, &other.path) {
                "" => "A folder above this one".to_string(),
                path => format!("\"{path}\""),
            };
            return Err(NexusError::Conflict(format!("{name} makes small copies of these videos already")).into());
        }
        if holds(&folder.relative_path, &other.path) {
            return Err(NexusError::Conflict(format!("Turn it off for \"{}\" first, which is inside this folder", other.path)).into());
        }
    }
    s.db.set_optimize_folder(&folder, b.height as i64, &user.username, now_ms()).await?;
    s.video.wake.notify_one();
    audit(&s, &user, "video.optimize_on", Some(&folder.relative_path)).await;
    Ok(Json(view(&s, &user, &folder).await?))
}

/// `DELETE /files/{id}/optimize`: makes no more. The copies stay.
pub async fn stop_optimize(State(s): State<SharedState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<StatusCode> {
    user.require(Action::Write)?;
    let folder = folder_of(&s, &user, &id, Need::Change).await?;
    if s.db.remove_optimize_folder(&folder.id).await? {
        audit(&s, &user, "video.optimize_off", Some(&folder.relative_path)).await;
    }
    Ok(StatusCode::NO_CONTENT)
}
