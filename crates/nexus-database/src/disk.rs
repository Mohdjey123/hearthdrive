//! Keeping the index and the disk in step.
//!
//! A change made by HearthDrive touches the disk first and the index second.
//! Whoever looks at the same place in between (the folder watcher, a scan)
//! would see a file that is "gone" or "new" and give it another id, losing
//! its tags, comments and versions. So both hold the storage location's lock
//! from the first to the last of the two.

use crate::Database;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::OwnedMutexGuard;

#[derive(Default)]
pub(crate) struct RootDisk {
    lock: Arc<tokio::sync::Mutex<()>>,
    gone: Mutex<Gone>,
}

/// Places that were emptied (moved, trashed, deleted) while a walk through
/// the folders was under way, so it does not bring them back.
#[derive(Default)]
struct Gone {
    walks: usize,
    step: u64,
    paths: HashMap<String, u64>,
}

pub(crate) type Disks = Arc<Mutex<HashMap<String, Arc<RootDisk>>>>;

fn lower(path: &str) -> String {
    path.to_ascii_lowercase()
}

/// A walk through the folders of a storage location. What it saw was true a
/// moment ago; [`is_gone`](Self::is_gone) says whether it still is.
pub struct Walk {
    disk: Arc<RootDisk>,
    since: u64,
}

impl Walk {
    /// Whether `path`, or a folder above it, left its place since the walk began.
    pub fn is_gone(&self, path: &str) -> bool {
        let gone = self.disk.gone.lock().unwrap_or_else(PoisonError::into_inner);
        if gone.paths.is_empty() {
            return false;
        }
        let path = lower(path);
        let mut at = path.as_str();
        loop {
            if gone.paths.get(at).is_some_and(|step| *step > self.since) {
                return true;
            }
            match at.rfind('/') {
                Some(end) => at = &at[..end],
                None => return false,
            }
        }
    }
}

impl Drop for Walk {
    fn drop(&mut self) {
        let mut gone = self.disk.gone.lock().unwrap_or_else(PoisonError::into_inner);
        gone.walks -= 1;
        if gone.walks == 0 {
            gone.paths = HashMap::new();
        }
    }
}

impl Database {
    fn disk(&self, root_id: &str) -> Arc<RootDisk> {
        self.disks.lock().unwrap_or_else(PoisonError::into_inner).entry(root_id.to_string()).or_default().clone()
    }

    /// Waits until nobody else changes this storage location on the disk and
    /// in the index together. Not to be taken twice by the same task.
    pub async fn lock_disk(&self, root_id: &str) -> OwnedMutexGuard<()> {
        let lock = self.disk(root_id).lock.clone();
        lock.lock_owned().await
    }

    pub fn start_walk(&self, root_id: &str) -> Walk {
        let disk = self.disk(root_id);
        let since = {
            let mut gone = disk.gone.lock().unwrap_or_else(PoisonError::into_inner);
            gone.walks += 1;
            gone.step
        };
        Walk { disk, since }
    }

    /// Remembers that nothing is at `path` any more, for walks under way.
    pub(crate) fn note_gone(&self, root_id: &str, path: &str) {
        let disk = self.disk(root_id);
        let mut gone = disk.gone.lock().unwrap_or_else(PoisonError::into_inner);
        if gone.walks > 0 {
            gone.step += 1;
            let step = gone.step;
            gone.paths.insert(lower(path), step);
        }
    }
}

/// Rows a walk has seen, by row number: a bit each, so millions fit.
#[derive(Default)]
pub struct SeenRows(Vec<u64>);

impl SeenRows {
    pub fn add(&mut self, row: i64) {
        let Ok(row) = usize::try_from(row) else { return };
        if self.0.len() <= row / 64 {
            self.0.resize(row / 64 + 1, 0);
        }
        self.0[row / 64] |= 1 << (row % 64);
    }

    pub fn count(&self) -> u64 {
        self.0.iter().map(|bits| u64::from(bits.count_ones())).sum()
    }

    pub fn has(&self, row: i64) -> bool {
        usize::try_from(row).is_ok_and(|row| self.0.get(row / 64).is_some_and(|bits| bits & (1 << (row % 64)) != 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_walk_knows_what_left_its_place_meanwhile() {
        let db = Database::open_in_memory().await.unwrap();
        db.note_gone("r", "before");
        let walk = db.start_walk("r");
        db.note_gone("r", "Photos/Old");
        assert!(!walk.is_gone("before"));
        assert!(walk.is_gone("photos/old"));
        assert!(walk.is_gone("Photos/Old/a.jpg"));
        assert!(!walk.is_gone("Photos"));
        assert!(!walk.is_gone("Photos/Older"));
        let later = db.start_walk("r");
        assert!(!later.is_gone("Photos/Old"));
        drop(walk);
        drop(later);
        assert!(db.disk("r").gone.lock().unwrap().paths.is_empty());
    }

    #[test]
    fn seen_rows_are_remembered() {
        let mut seen = SeenRows::default();
        for row in [0, 63, 64, 5_000_000] {
            assert!(!seen.has(row));
            seen.add(row);
            assert!(seen.has(row));
        }
        assert!(!seen.has(1) && !seen.has(65) && !seen.has(i64::MAX) && !seen.has(-1));
    }
}
