use crate::Indexer;
use crate::scan::Depth;
use nexus_common::events::Event;
use nexus_common::types::ScanState;
use nexus_common::{NexusError, Result, time::now_ms};
use nexus_common::types::StorageRoot;
use nexus_storage::{StorageManager, paths};
use notify::event::{AccessKind, AccessMode, EventKind, ModifyKind};
use notify::{RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

const DEBOUNCE: Duration = Duration::from_millis(750);
/// Beyond this many changed paths in one window, a full rescan is cheaper.
const MAX_PATHS_PER_WINDOW: usize = 2000;
const AVAILABILITY_INTERVAL: Duration = Duration::from_secs(15);

pub(crate) enum WatchMsg {
    Path(String, PathBuf, Depth),
    Rescan(String),
}

/// How much to look at after an event, `None` for nothing. A folder is also
/// "modified" whenever something directly in it changes, and that says
/// nothing about what is deeper: looking through all of it each time would
/// keep a computer with many files busy for good.
fn depth_for(kind: &EventKind) -> Option<Depth> {
    match kind {
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => Some(Depth::Direct),
        EventKind::Access(_) => None,
        EventKind::Modify(ModifyKind::Name(_)) => Some(Depth::All),
        EventKind::Modify(_) => Some(Depth::Direct),
        _ => Some(Depth::All),
    }
}

impl Indexer {
    pub fn watch_root(self: &Arc<Self>, root: &StorageRoot) -> Result<()> {
        let tx = self.watch_tx.clone();
        let root_id = root.id.clone();
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| match res {
            Ok(event) => {
                if event.need_rescan() {
                    let _ = tx.send(WatchMsg::Rescan(root_id.clone()));
                }
                let Some(depth) = depth_for(&event.kind) else { return };
                for path in event.paths {
                    let _ = tx.send(WatchMsg::Path(root_id.clone(), path, depth));
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "filesystem watcher error; scheduling rescan");
                let _ = tx.send(WatchMsg::Rescan(root_id.clone()));
            }
        })
        .map_err(NexusError::internal)?;
        watcher
            .watch(Path::new(&root.absolute_path), RecursiveMode::Recursive)
            .map_err(NexusError::internal)?;
        self.watchers.lock().unwrap().insert(root.id.clone(), watcher);
        Ok(())
    }

    pub fn unwatch_root(&self, root_id: &str) {
        self.watchers.lock().unwrap().remove(root_id);
    }

    pub(crate) async fn run_watch_loop(self: Arc<Self>, mut rx: mpsc::UnboundedReceiver<WatchMsg>) {
        while let Some(first) = rx.recv().await {
            let mut pending: HashMap<String, HashMap<PathBuf, Depth>> = HashMap::new();
            let mut rescans: HashSet<String> = HashSet::new();
            let mut add = |msg: WatchMsg| match msg {
                WatchMsg::Path(root, path, depth) => {
                    let known = pending.entry(root).or_default().entry(path).or_insert(depth);
                    if depth == Depth::All {
                        *known = depth;
                    }
                }
                WatchMsg::Rescan(root) => {
                    rescans.insert(root);
                }
            };
            add(first);
            let deadline = tokio::time::Instant::now() + DEBOUNCE;
            while let Ok(Some(msg)) = tokio::time::timeout_at(deadline, rx.recv()).await {
                add(msg);
            }

            for (root_id, paths_changed) in &pending {
                if paths_changed.len() > MAX_PATHS_PER_WINDOW {
                    rescans.insert(root_id.clone());
                }
            }
            for root_id in &rescans {
                if let Ok(root) = self.db.get_root(root_id).await {
                    self.spawn_scan(root);
                }
            }
            for (root_id, changed) in pending {
                if rescans.contains(&root_id) {
                    continue;
                }
                let Ok(root) = self.db.get_root(&root_id).await else { continue };
                let base = PathBuf::from(&root.absolute_path);
                let rels = collapse(
                    changed
                        .iter()
                        .filter(|(p, _)| !self.is_ignored(p))
                        .filter_map(|(p, depth)| Some((paths::relative_of(&base, p)?, *depth)))
                        .filter(|(r, _)| !r.is_empty() && !paths::is_hidden_internal(r))
                        .collect(),
                );
                let rels = match self.leave_known(&root, rels.clone()).await {
                    Ok(new) => new,
                    Err(_) => rels,
                };
                for (rel, depth) in rels {
                    if let Err(e) = self.reindex(&root, &rel, depth).await {
                        tracing::debug!(path = %rel, error = %e, "reindex failed");
                    }
                }
            }
        }
    }

    /// Notices drives being unplugged or reconnected.
    pub(crate) async fn run_availability_monitor(self: Arc<Self>) {
        let mut tick = tokio::time::interval(AVAILABILITY_INTERVAL);
        loop {
            tick.tick().await;
            let Ok(roots) = self.db.list_roots().await else { continue };
            for root in roots.into_iter().filter(|r| r.enabled) {
                let online = StorageManager::is_online(&root);
                let previous = self.online.lock().unwrap().insert(root.id.clone(), online);
                match (previous, online) {
                    (Some(false), true) => {
                        tracing::info!(root = %root.name, "storage root reconnected");
                        if let Err(e) = self.watch_root(&root) {
                            tracing::warn!(error = %e, "could not watch reconnected root");
                        }
                        self.events.emit(Event::StorageChanged { root_id: root.id.clone() });
                        self.spawn_scan(root);
                    }
                    (Some(true), false) => {
                        tracing::info!(root = %root.name, "storage root went offline");
                        self.unwatch_root(&root.id);
                        let _ = self
                            .db
                            .set_scan_state(&ScanState {
                                root_id: root.id.clone(),
                                status: "offline".into(),
                                files_seen: 0,
                                bytes_seen: 0,
                                started_at: Some(now_ms()),
                                completed_at: None,
                                error: Some("The storage location is not connected".into()),
                            })
                            .await;
                        self.events.emit(Event::StorageChanged { root_id: root.id.clone() });
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Drops paths with an ancestor in the set whose whole subtree is looked
/// through anyway. Shorter paths, so folders, come first.
fn collapse(mut rels: Vec<(String, Depth)>) -> Vec<(String, Depth)> {
    rels.sort_by_key(|(r, _)| r.len());
    let deep: HashSet<String> = rels.iter().filter(|(_, d)| *d == Depth::All).map(|(r, _)| r.to_ascii_lowercase()).collect();
    rels.retain(|(rel, _)| {
        let rel = rel.to_ascii_lowercase();
        !rel.match_indices('/').any(|(end, _)| deep.contains(&rel[..end]))
    });
    rels
}

#[cfg(test)]
mod tests {
    use super::{Depth, collapse, depth_for};
    use notify::event::{AccessKind, AccessMode, CreateKind, EventKind, ModifyKind, RenameMode};

    #[test]
    fn within_ignores_case_on_windows_and_needs_a_whole_folder_name() {
        use crate::within;
        use std::path::Path;
        let dir = Path::new(if cfg!(windows) { r"C:\Users\me\HearthDrive" } else { "/home/me/HearthDrive" });
        let inside = if cfg!(windows) { r"c:\users\ME\hearthdrive\My Files\a.txt" } else { "/home/me/HearthDrive/My Files/a.txt" };
        assert!(within(Path::new(inside), dir));
        assert!(within(dir, dir));
        let sibling = if cfg!(windows) { r"C:\Users\me\HearthDrive2\a.txt" } else { "/home/me/HearthDrive2/a.txt" };
        assert!(!within(Path::new(sibling), dir));
        let parent = if cfg!(windows) { r"C:\Users\me" } else { "/home/me" };
        assert!(!within(Path::new(parent), dir));
    }

    #[test]
    fn collapse_keeps_only_top_most_paths() {
        let all = |paths: &[&str]| paths.iter().map(|p| (p.to_string(), Depth::All)).collect::<Vec<_>>();
        assert_eq!(collapse(all(&["a/b/c", "a", "ab", "x/y", "A/z"])), all(&["a", "ab", "x/y"]));
    }

    #[test]
    fn a_changed_folder_does_not_stand_for_what_is_deeper() {
        let list = vec![("a".to_string(), Depth::Direct), ("a/b/c".to_string(), Depth::Direct), ("a/n".to_string(), Depth::All), ("a/n/x".to_string(), Depth::Direct)];
        assert_eq!(collapse(list.clone()), list[..1].iter().chain(&list[2..3]).chain(&list[1..2]).cloned().collect::<Vec<_>>());
    }

    #[test]
    fn only_new_and_renamed_paths_are_looked_through_entirely() {
        assert_eq!(depth_for(&EventKind::Create(CreateKind::Any)), Some(Depth::All));
        assert_eq!(depth_for(&EventKind::Modify(ModifyKind::Name(RenameMode::To))), Some(Depth::All));
        assert_eq!(depth_for(&EventKind::Modify(ModifyKind::Any)), Some(Depth::Direct));
        assert_eq!(depth_for(&EventKind::Access(AccessKind::Open(AccessMode::Any))), None);
        assert_eq!(depth_for(&EventKind::Access(AccessKind::Close(AccessMode::Write))), Some(Depth::Direct));
    }
}
