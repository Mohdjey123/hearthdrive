//! Review links: a "link from this PC" ([`crate::links`]) for watching a
//! video or viewing a file and commenting on it, without an account.
//!
//! Videos are sent as the pieces ffmpeg makes for playback, in a quality
//! the connection can take, and photos as a preview first: relays are slow.
//! A link can leave out the original. What a browser needs to show other
//! kinds (a PDF, a song) is still the file itself, so for those that only
//! hides the button, as the app says when the link is made.
//!
//! Guests give a name and get a random key of their own, with which they
//! can delete what they wrote. They see the comments of their own link and
//! the ordinary ones people here write. Private comments never leave
//! [`nexus_database::Database::comments_for_review`]'s query, and one
//! link's guests do not see another's.

use crate::links::Refusal;
use crate::state::SharedState;
use crate::video;
use nexus_common::events::Event;
use nexus_common::kinds;
use nexus_common::time::now_ms;
use nexus_common::types::FileEntry;
use nexus_database::{NewComment, Share};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const MAX_NAME: usize = 60;
const MAX_COMMENT: usize = 4000;
/// Comments one link may collect, and within ten minutes.
const MAX_PER_LINK: i64 = 2000;
const MAX_PER_TEN_MINUTES: i64 = 60;

/// Photos every browser shows by itself.
const PLAIN_IMAGES: &[&str] = &["jpg", "jpeg", "jfif", "png", "gif", "webp", "bmp", "avif", "svg", "ico"];

/// How the page shows a file: `video`, `image`, `audio`, `pdf`, `text` or
/// `other` (nothing to show, only to download).
pub fn kind(file: &FileEntry) -> &'static str {
    let ext = file.extension.as_deref().unwrap_or_default().to_ascii_lowercase();
    match kinds::kind_of(Some(&ext)) {
        "video" => "video",
        "image" => "image",
        "audio" => "audio",
        "code" => "text",
        _ if ext == "pdf" => "pdf",
        _ if matches!(ext.as_str(), "txt" | "md" | "csv" | "tex" | "log" | "srt" | "vtt") => "text",
        _ => "other",
    }
}

/// Whether a browser is sent the file itself to show it, on a link that
/// does not offer the original.
pub fn shown_whole(file: &FileEntry) -> bool {
    match kind(file) {
        "video" => video::ffmpeg().is_none(),
        "audio" | "pdf" | "text" => true,
        "image" => !has_preview(file),
        _ => false,
    }
}

fn has_preview(file: &FileEntry) -> bool {
    crate::media::has_preview(&file.extension.as_deref().unwrap_or_default().to_ascii_lowercase())
}

/// What the page needs to know to show the file.
pub(crate) async fn describe(s: &SharedState, share: &Share, file: &FileEntry) -> Value {
    let kind = kind(file);
    let ext = file.extension.as_deref().unwrap_or_default().to_ascii_lowercase();
    let probe = if kind == "video" && video::ffmpeg().is_some() { video::probe(s, file).await.ok() } else { None };
    let qualities: Vec<Value> = match &probe {
        Some(p) => p
            .link_qualities(video::hardware().await)
            .into_iter()
            .map(|class| {
                let (width, height) = p.size_at(class);
                json!({ "name": class, "kbps": p.kbps_at(class) + p.sound_kbps(class), "width": width, "height": height })
            })
            .collect(),
        None => vec![],
    };
    json!({
        "kind": kind,
        "can_download": share.can_download,
        "preview": kind == "image" && has_preview(file),
        "whole": share.can_download || shown_whole(file),
        "plain": kind != "image" || PLAIN_IMAGES.contains(&ext.as_str()),
        "duration_ms": probe.as_ref().map(|p| p.duration_ms),
        "pieces": probe.as_ref().map(|p| p.pieces()),
        "piece_secs": video::PIECE_SECS,
        "qualities": qualities,
        "by": share.created_by,
    })
}

/// A photo's preview, as a JPEG file.
pub(crate) async fn preview(s: &SharedState, file: &FileEntry, path: &Path) -> Option<PathBuf> {
    if kind(file) != "image" || !has_preview(file) {
        return None;
    }
    let (dir, file, path) = (s.data_dir.clone(), file.clone(), path.to_path_buf());
    tokio::task::spawn_blocking(move || crate::media::preview(&dir, &file, &path, 1024).ok()).await.ok().flatten()
}

fn guest_key(share: &Share, guest: &str) -> String {
    format!("guest:{}:{}", share.id, &blake3::hash(guest.as_bytes()).to_hex()[..32])
}

fn valid_guest(guest: &str) -> bool {
    (16..=64).contains(&guest.len()) && guest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The comments a guest sees, as JSON.
pub(crate) async fn comments(s: &SharedState, share: &Share, guest: &str) -> Result<Value, Refusal> {
    let own = guest_key(share, guest);
    let list = s.db.comments_for_review(&share.file_id, &share.id, share.comments_since).await.map_err(|_| BROKEN)?;
    Ok(list
        .into_iter()
        .map(|c| {
            json!({
                "id": c.id,
                "author": c.author,
                "guest": c.share_id.is_some(),
                "body": c.body,
                "at_ms": c.at_ms,
                "created_at": c.created_at,
                "mine": c.author_key == own,
            })
        })
        .collect())
}

const BROKEN: Refusal = Refusal("failed", "The computer could not do that. Try again.");

#[derive(Deserialize, Default)]
pub struct Written {
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    at_ms: Option<i64>,
    /// The comment to delete.
    #[serde(default)]
    comment: String,
}

pub(crate) async fn add(s: &SharedState, share: &Share, file: &FileEntry, guest: &str, w: &Written) -> Result<(), Refusal> {
    if !valid_guest(guest) {
        return Err(Refusal("bad_request", "Reload the page and try again."));
    }
    let name: String = w.name.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
    if name.is_empty() {
        return Err(Refusal("name", "Enter your name first."));
    }
    let body = w.body.trim();
    if body.is_empty() {
        return Err(Refusal("empty", "Write a comment first."));
    }
    if body.chars().count() > MAX_COMMENT {
        return Err(Refusal("too_long", "That comment is too long. Comments are at most 4,000 characters."));
    }
    if w.at_ms.is_some_and(|t| t < 0) {
        return Err(Refusal("bad_request", "That moment is not in the video."));
    }
    let (all, lately) = s.db.review_comments_since(&share.id, now_ms() - 600_000).await.map_err(|_| BROKEN)?;
    if all >= MAX_PER_LINK {
        return Err(Refusal("full", "This link has as many comments as it can take."));
    }
    if lately >= MAX_PER_TEN_MINUTES {
        return Err(Refusal("too_many", "Many comments came through this link just now. Try again in a few minutes."));
    }
    s.db.add_comment(&NewComment {
        file_id: &file.id,
        root_id: &file.root_id,
        author: &name,
        author_key: &guest_key(share, guest),
        body,
        at_ms: w.at_ms,
        share_id: Some(&share.id),
        visible_to: None,
    })
    .await
    .map_err(|_| BROKEN)?;
    s.events.emit(Event::CommentAdded {
        root_id: file.root_id.clone(),
        path: file.relative_path.clone(),
        file_id: file.id.clone(),
        author: name.clone(),
    });
    let who = format!("{name} (guest)");
    if let Err(e) = s.db.log_activity_by("comment.added", Some(&file.relative_path), None, Some(&s.node.device_id), Some(&who)).await {
        tracing::warn!(error = %e, "could not write activity log");
    }
    Ok(())
}

/// Guests delete only what they wrote themselves.
pub(crate) async fn delete(s: &SharedState, share: &Share, guest: &str, w: &Written) -> Result<(), Refusal> {
    let gone = Refusal("not_found", "That comment is no longer there.");
    let Ok(c) = s.db.get_comment(&w.comment).await else { return Err(gone) };
    if !valid_guest(guest) || c.share_id.as_deref() != Some(share.id.as_str()) || c.author_key != guest_key(share, guest) {
        return Err(gone);
    }
    s.db.delete_comment(&c.id).await.map_err(|_| BROKEN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guests_need_a_key_of_their_own() {
        assert!(valid_guest("0123456789abcdef0123456789abcdef"));
        assert!(!valid_guest(""));
        assert!(!valid_guest("short"));
        assert!(!valid_guest(&"x".repeat(65)));
        assert!(!valid_guest("0123456789abcdef/../"));
    }
}
