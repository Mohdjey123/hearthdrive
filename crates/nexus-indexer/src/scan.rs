use crate::Indexer;
use nexus_common::events::Event;
use nexus_common::time::now_ms;
use nexus_common::types::{FileEntry, NewEntry, ScanState, StorageRoot};
use nexus_common::{Code, NexusError, Result};
use nexus_database::{Scope, SeenRows};
use nexus_storage::paths;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use walkdir::WalkDir;

const BATCH_SIZE: usize = 2000;

#[derive(Debug, Clone, Copy, Default)]
pub struct ScanSummary {
    pub files: u64,
    pub bytes: u64,
    pub removed: u64,
    pub unreadable: u64,
}

/// How much of a folder to look through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Depth {
    /// Everything beneath it.
    All,
    /// What is directly in it, and everything beneath folders that are new.
    Direct,
}

/// What a walk saw, and since when it was looking.
type Batch = (i64, Vec<NewEntry>);

struct ActiveGuard<'a> {
    set: &'a Mutex<std::collections::HashSet<String>>,
    id: String,
}

impl Drop for ActiveGuard<'_> {
    fn drop(&mut self) {
        self.set.lock().unwrap().remove(&self.id);
    }
}

pub(crate) fn path_of(base: &Path, rel: &str) -> PathBuf {
    let mut p = base.to_path_buf();
    for part in rel.split('/').filter(|s| !s.is_empty()) {
        p.push(part);
    }
    p
}

/// Walks `start` (inside `base`) on a blocking thread, streaming batches of
/// entries. Never follows symlinks or junctions. Returns unreadable count.
fn walk(base: &Path, start: &Path, depth: Depth, ignored: &[PathBuf], tx: &mpsc::Sender<Batch>) -> u64 {
    let mut saw_at = now_ms();
    let mut batch = Vec::with_capacity(BATCH_SIZE);
    let mut unreadable = 0;
    let mut it = WalkDir::new(start)
        .min_depth(1)
        .max_depth(if depth == Depth::All { usize::MAX } else { 1 })
        .follow_links(false)
        .into_iter();
    while let Some(next) = it.next() {
        let entry = match next {
            Ok(e) => e,
            Err(err) => {
                unreadable += 1;
                tracing::trace!(error = %err, "skipping unreadable entry");
                continue;
            }
        };
        let path = entry.path();
        let file_type = entry.file_type();
        let Some(rel) = paths::relative_of(base, path) else { continue };
        if paths::is_hidden_internal(&rel) || ignored.iter().any(|i| crate::within(path, i)) {
            if file_type.is_dir() {
                it.skip_current_dir();
            }
            continue;
        }
        if file_type.is_symlink() {
            continue;
        }
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => {
                unreadable += 1;
                continue;
            }
        };
        batch.push(paths::entry(rel, &meta));
        if batch.len() >= BATCH_SIZE {
            if tx.blocking_send((saw_at, std::mem::take(&mut batch))).is_err() {
                return unreadable;
            }
            saw_at = now_ms();
        }
    }
    if !batch.is_empty() {
        let _ = tx.blocking_send((saw_at, batch));
    }
    unreadable
}

impl Indexer {
    /// Incremental full scan: takes in what is new or changed, then drops
    /// entries that were not seen. Metadata only; hashing happens later.
    pub async fn scan_root(self: &Arc<Self>, root: &StorageRoot) -> Result<ScanSummary> {
        if !self.active_scans.lock().unwrap().insert(root.id.clone()) {
            return Err(Code::ScanRunning.error());
        }
        let _guard = ActiveGuard { set: &self.active_scans, id: root.id.clone() };

        let started = now_ms();
        let clock = Instant::now();
        let base = PathBuf::from(&root.absolute_path);
        let mut state = ScanState {
            root_id: root.id.clone(),
            status: "scanning".into(),
            files_seen: 0,
            bytes_seen: 0,
            started_at: Some(started),
            completed_at: None,
            error: None,
        };

        if !root.enabled || !base.is_dir() {
            state.status = "offline".into();
            state.error = Some("The storage location is not connected".into());
            self.db.set_scan_state(&state).await?;
            self.events.emit(Event::StorageChanged { root_id: root.id.clone() });
            return Err(Code::StorageOffline.with(&[("storage", &root.name)]));
        }

        self.db.set_scan_state(&state).await?;
        self.events.emit(Event::ScanStarted { root_id: root.id.clone() });

        let (tx, mut rx) = mpsc::channel::<Batch>(4);
        let ignored = self.ignored_now();
        let walk_base = base.clone();
        let under_way = self.db.start_walk(&root.id);
        let mut seen = SeenRows::default();
        let walker = tokio::task::spawn_blocking(move || walk(&walk_base, &walk_base, Depth::All, &ignored, &tx));

        let mut summary = ScanSummary::default();
        let mut last_progress = Instant::now();
        let mut failure: Option<NexusError> = None;
        while let Some((saw_at, batch)) = rx.recv().await {
            summary.files += batch.len() as u64;
            summary.bytes += batch.iter().map(|e| e.size.max(0) as u64).sum::<u64>();
            if let Err(e) = self.db.take_in(&root.id, &batch, started, saw_at, &under_way, &mut seen).await {
                failure = Some(e);
                break;
            }
            if last_progress.elapsed() > Duration::from_millis(500) {
                last_progress = Instant::now();
                state.files_seen = summary.files as i64;
                state.bytes_seen = summary.bytes as i64;
                let _ = self.db.set_scan_state(&state).await;
                self.events.emit(Event::ScanProgress {
                    root_id: root.id.clone(),
                    files_seen: summary.files,
                    bytes_seen: summary.bytes,
                });
            }
        }
        drop(rx);
        summary.unreadable = walker.await.map_err(NexusError::internal)?;

        // A drive unplugged mid-scan looks like "everything vanished": keep the index.
        if failure.is_none() && !base.is_dir() {
            failure = Some(NexusError::Unavailable(format!("{} went offline during the scan", root.name)));
        }
        if let Some(e) = failure {
            state.status = "error".into();
            state.error = Some(e.to_string());
            self.db.set_scan_state(&state).await?;
            self.events.emit(Event::ScanFailed { root_id: root.id.clone(), error: e.to_string() });
            return Err(e);
        }

        summary.removed = self.db.remove_unseen(&root.id, Scope::Root, started, &seen).await?;
        let _ = self.db.count_root(&root.id).await;
        state.status = "idle".into();
        state.files_seen = summary.files as i64;
        state.bytes_seen = summary.bytes as i64;
        state.completed_at = Some(now_ms());
        state.error = (summary.unreadable > 0)
            .then(|| format!("{} items could not be read (permissions)", summary.unreadable));
        self.db.set_scan_state(&state).await?;
        self.events.emit(Event::ScanCompleted {
            root_id: root.id.clone(),
            files: summary.files,
            bytes: summary.bytes,
            removed: summary.removed,
            duration_ms: clock.elapsed().as_millis() as u64,
        });
        tracing::info!(root = %root.name, files = summary.files, removed = summary.removed,
            ms = clock.elapsed().as_millis() as u64, "scan completed");
        Ok(summary)
    }

    /// Brings one path (and, for folders, its subtree) up to date.
    pub async fn reindex_path(self: &Arc<Self>, root: &StorageRoot, rel: &str) -> Result<()> {
        self.reindex(root, rel, Depth::All).await
    }

    pub(crate) async fn reindex(self: &Arc<Self>, root: &StorageRoot, rel: &str, depth: Depth) -> Result<()> {
        let rel = paths::normalize_relative(rel)?;
        if rel.is_empty() {
            self.spawn_scan(root.clone());
            return Ok(());
        }
        if paths::is_hidden_internal(&rel) {
            return Ok(());
        }
        let base = PathBuf::from(&root.absolute_path);
        let full = path_of(&base, &rel);
        if self.is_ignored(&full) {
            // Indexed before it was left out (the virtual drive inside a
            // storage location): forget it.
            self.db.delete_subtree(&root.id, &rel).await?;
            return Ok(());
        }
        // From looking at the disk to writing the index nobody may change
        // both, or a file being replaced or moved would look gone.
        let disk = self.db.lock_disk(&root.id).await;
        let now = now_ms();

        match tokio::fs::symlink_metadata(&full).await {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if !base.is_dir() {
                    return Ok(()); // root offline: keep its index intact
                }
                if self.db.delete_subtree(&root.id, &rel).await? > 0 {
                    self.events.emit(Event::FileDeleted { root_id: root.id.clone(), path: rel });
                }
            }
            Err(e) => return Err(e.into()),
            Ok(meta) if meta.file_type().is_symlink() => {
                self.db.delete_subtree(&root.id, &rel).await?;
            }
            Ok(meta) => {
                // The folders above it too, when they are not known yet.
                let mut places: Vec<String> = rel.match_indices('/').map(|(end, _)| rel[..end].to_string()).collect();
                places.push(rel.clone());
                let known = self.db.known_paths(&root.id, &places).await?;
                let was_folder = known.iter().find(|(path, _)| *path == rel).map(|(_, is_dir)| *is_dir);
                let existed = was_folder.is_some();
                places.pop();
                let mut entries = Vec::new();
                for above in places.into_iter().filter(|p| !known.iter().any(|(path, _)| path == p)) {
                    if let Ok(meta) = tokio::fs::metadata(path_of(&base, &above)).await {
                        entries.push(paths::entry(above, &meta));
                    }
                }
                entries.push(paths::entry(rel.clone(), &meta));
                self.db.upsert_entries(&root.id, &entries, now).await?;
                drop(disk);
                if meta.is_dir() {
                    let depth = if was_folder == Some(true) { depth } else { Depth::All };
                    for folder in self.look_through(root, &base, &rel, depth, now).await? {
                        if depth == Depth::Direct {
                            self.look_through(root, &base, &folder, Depth::All, now).await?;
                        }
                    }
                }
                let root_id = root.id.clone();
                self.events.emit(if existed {
                    Event::FileModified { root_id, path: rel }
                } else {
                    Event::FileCreated { root_id, path: rel }
                });
            }
        }
        Ok(())
    }

    /// Indexes files this service just put in place: (path, hash, what the
    /// activity log says). `None` for one that is gone again.
    pub async fn index_placed(
        &self,
        root: &StorageRoot,
        files: &[(String, String, String)],
        user_id: Option<&str>,
        device_id: &str,
    ) -> Result<Vec<Option<FileEntry>>> {
        let base = PathBuf::from(&root.absolute_path);
        // The folders they are in too, when they are not known yet.
        let mut folders: Vec<String> =
            files.iter().flat_map(|(rel, ..)| rel.match_indices('/').map(|(end, _)| rel[..end].to_string())).collect();
        folders.sort();
        folders.dedup();
        let disk = self.db.lock_disk(&root.id).await;
        let look: Vec<String> = folders.iter().cloned().chain(files.iter().map(|(rel, ..)| rel.clone())).collect();
        let known: HashSet<String> = self.db.known_paths(&root.id, &look).await?.into_iter().map(|(path, _)| path).collect();
        folders.retain(|f| !known.contains(f));
        let paths: Vec<String> = folders.into_iter().chain(files.iter().map(|(rel, ..)| rel.clone())).collect();
        let entries = tokio::task::spawn_blocking(move || {
            let look = |rel: String| std::fs::symlink_metadata(path_of(&base, &rel)).ok().map(|meta| paths::entry(rel, &meta));
            paths.into_iter().filter_map(look).collect::<Vec<_>>()
        })
        .await
        .map_err(NexusError::internal)?;
        let placed = self.db.record_placed(&root.id, &entries, files, user_id, device_id).await?;
        drop(disk);
        for (rel, ..) in files {
            let (root_id, path) = (root.id.clone(), rel.clone());
            self.events.emit(if known.contains(rel) { Event::FileModified { root_id, path } } else { Event::FileCreated { root_id, path } });
        }
        Ok(placed)
    }

    /// Leaves out files the index has exactly as they are on the disk: this
    /// service stored them itself, a moment ago.
    pub(crate) async fn leave_known(&self, root: &StorageRoot, rels: Vec<(String, Depth)>) -> Result<Vec<(String, Depth)>> {
        let base = PathBuf::from(&root.absolute_path);
        let (rels, entries) = tokio::task::spawn_blocking(move || {
            let entries: Vec<Option<NewEntry>> = rels
                .iter()
                .map(|(rel, _)| std::fs::symlink_metadata(path_of(&base, rel)).ok().filter(|m| m.is_file()).map(|m| paths::entry(rel.clone(), &m)))
                .collect();
            (rels, entries)
        })
        .await
        .map_err(NexusError::internal)?;
        let files: Vec<NewEntry> = entries.iter().flatten().cloned().collect();
        let mut same = self.db.unchanged(&root.id, &files).await?.into_iter();
        let known: Vec<bool> = entries.iter().map(|e| e.is_some() && same.next().unwrap_or(false)).collect();
        Ok(rels.into_iter().zip(known).filter(|(_, known)| !known).map(|(rel, _)| rel).collect())
    }

    /// Brings what is inside a folder up to date. Returns the folders in it
    /// that were not known before.
    async fn look_through(&self, root: &StorageRoot, base: &Path, rel: &str, depth: Depth, started: i64) -> Result<Vec<String>> {
        let (tx, mut rx) = mpsc::channel::<Batch>(4);
        let ignored = self.ignored_now();
        let (walk_base, walk_start) = (base.to_path_buf(), path_of(base, rel));
        let under_way = self.db.start_walk(&root.id);
        let mut seen = SeenRows::default();
        let mut new_folders = Vec::new();
        let walker = tokio::task::spawn_blocking(move || walk(&walk_base, &walk_start, depth, &ignored, &tx));
        while let Some((saw_at, batch)) = rx.recv().await {
            new_folders.extend(self.db.take_in(&root.id, &batch, started, saw_at, &under_way, &mut seen).await?);
        }
        walker.await.map_err(NexusError::internal)?;
        // The folder itself gone meanwhile (or its drive): that is another
        // event's business, and nothing was seen here.
        if path_of(base, rel).is_dir() {
            let scope = if depth == Depth::All { Scope::Beneath(rel) } else { Scope::Directly(rel) };
            self.db.remove_unseen(&root.id, scope, started, &seen).await?;
        }
        Ok(new_folders)
    }
}
