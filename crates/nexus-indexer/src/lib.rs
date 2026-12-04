//! Keeps the metadata index in step with the filesystem.
//!
//! * **Scanner** – incremental full scans; metadata only, batched writes.
//! * **Watcher** – debounced filesystem notifications re-index changed paths.
//! * **Hasher** – BLAKE3 hashes computed slowly in the background, never
//!   during the initial scan of a large drive.
//! * **Availability monitor** – notices drives being removed or reconnected.

mod hasher;
mod scan;
mod watch;

use nexus_common::events::EventBus;
use nexus_common::types::StorageRoot;
use nexus_database::Database;
use notify::RecommendedWatcher;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use tokio::sync::mpsc;

pub use scan::ScanSummary;

pub struct Indexer {
    db: Database,
    events: EventBus,
    /// Paths never indexed even inside a root: HearthDrive's own data folder
    /// and its virtual drive (indexing the drive would index every device
    /// again, and reading its files would download them).
    ignored: RwLock<Vec<PathBuf>>,
    active_scans: Mutex<HashSet<String>>,
    /// Storage locations to look through again once the running scan ends.
    scan_again: Mutex<HashSet<String>>,
    watchers: Mutex<HashMap<String, RecommendedWatcher>>,
    online: Mutex<HashMap<String, bool>>,
    watch_tx: mpsc::UnboundedSender<watch::WatchMsg>,
    watch_rx: Mutex<Option<mpsc::UnboundedReceiver<watch::WatchMsg>>>,
}

impl Indexer {
    pub fn new(db: Database, events: EventBus, ignored: Vec<PathBuf>) -> Arc<Self> {
        let (watch_tx, watch_rx) = mpsc::unbounded_channel();
        let ignored = RwLock::new(ignored.into_iter().map(canonical).collect());
        Arc::new(Self {
            db,
            events,
            ignored,
            active_scans: Mutex::new(HashSet::new()),
            scan_again: Mutex::new(HashSet::new()),
            watchers: Mutex::new(HashMap::new()),
            online: Mutex::new(HashMap::new()),
            watch_tx,
            watch_rx: Mutex::new(Some(watch_rx)),
        })
    }

    /// Starts the watcher, hasher and availability background tasks.
    pub fn start(self: &Arc<Self>) {
        if let Some(rx) = self.watch_rx.lock().unwrap().take() {
            tokio::spawn(self.clone().run_watch_loop(rx));
        }
        tokio::spawn(self.clone().run_hasher());
        tokio::spawn(self.clone().run_availability_monitor());
    }

    /// Begins tracking a root: watch it and bring its index up to date.
    pub fn register_root(self: &Arc<Self>, root: &StorageRoot) {
        let online = nexus_storage::StorageManager::is_online(root);
        self.online.lock().unwrap().insert(root.id.clone(), online);
        if online
            && let Err(e) = self.watch_root(root) {
                tracing::warn!(root = %root.name, error = %e, "could not watch storage root");
            }
        self.spawn_scan(root.clone());
    }

    pub fn unregister_root(&self, root_id: &str) {
        self.unwatch_root(root_id);
        self.online.lock().unwrap().remove(root_id);
    }

    pub fn is_scanning(&self, root_id: &str) -> bool {
        self.active_scans.lock().unwrap().contains(root_id)
    }

    /// Looks through a storage location in the background. If it is being
    /// looked through already, that scan may be past what has changed since,
    /// so it is looked through once more afterwards (once, however often this
    /// is asked meanwhile).
    pub fn spawn_scan(self: &Arc<Self>, root: StorageRoot) {
        let this = self.clone();
        tokio::spawn(async move {
            while this.is_scanning(&root.id) {
                if !this.scan_again.lock().unwrap().insert(root.id.clone()) {
                    return; // another is waiting already
                }
                while this.is_scanning(&root.id) {
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
                this.scan_again.lock().unwrap().remove(&root.id);
            }
            if let Err(e) = this.scan_root(&root).await {
                tracing::debug!(root = %root.name, error = %e, "scan not completed");
            }
        });
    }

    /// Never indexes `path` from now on (the virtual drive's new folder).
    pub fn ignore(&self, path: PathBuf) {
        let path = canonical(path);
        let mut list = self.ignored.write().unwrap_or_else(|e| e.into_inner());
        if !list.iter().any(|p| within(&path, p)) {
            list.push(path);
        }
    }

    fn ignored_now(&self) -> Vec<PathBuf> {
        self.ignored.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn is_ignored(&self, path: &Path) -> bool {
        self.ignored.read().unwrap_or_else(|e| e.into_inner()).iter().any(|i| within(path, i))
    }
}

fn canonical(p: PathBuf) -> PathBuf {
    std::fs::canonicalize(&p).map(dunce_simplify).unwrap_or(p)
}

/// True when `path` is `dir` or inside it, ignoring case on Windows as the
/// file system does: a storage location added as `c:\users\me` still holds
/// `C:\Users\me\HearthDrive`.
pub(crate) fn within(path: &Path, dir: &Path) -> bool {
    #[cfg(windows)]
    {
        let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
        let (p, d) = (norm(path), norm(dir));
        p == d || (p.len() > d.len() && p.starts_with(&d) && p.as_bytes()[d.len()] == b'\\')
    }
    #[cfg(not(windows))]
    {
        path.starts_with(dir)
    }
}

/// Strips the `\\?\` verbatim prefix Windows canonicalisation adds.
fn dunce_simplify(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => p,
    }
}
