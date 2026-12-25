//! SQLite access for a single HearthDrive node.
//!
//! Every node owns its own database file. The database is never shared over
//! the network; nodes exchange metadata events instead.

mod activity;
mod api_tokens;
mod backup;
mod devices;
mod pairing;
mod files;
mod groups;
mod health;
mod disk;
mod docs;
mod media;
mod roots;
mod rules;
mod security;
mod sessions;
mod settings;
mod shares;
mod sharing;
mod snapshots;
mod sync;
mod trash;
mod upload_links;
mod users;
mod video;

pub use api_tokens::ApiToken;
pub use disk::{SeenRows, Walk};
pub use backup::{Backup, NewBackup};
pub use devices::NewPeer;
pub use pairing::NewPairingRequest;
pub use files::{RootStats, Scope, SearchFilter, SortField, UnhashedFile, Visible};
pub use groups::Group;
pub use health::{DamagedFile, HashedFile, RootCheck};
pub use docs::{Count, DOCUMENT_EXTENSIONS, DOCUMENT_TAGS, DocEdit, DocFilter, DocFound, DocRead, DocMeta, DocRow, DocState, FileTag, TagCount};
pub use rules::{Rule, RuleScope};
pub use media::{Album, AlbumMember, LibraryFilter, MediaInfo, MediaItem, MonthCount, MusicAlbum, PhotoFilter, PhotoHash, Place, Playback};
pub use security::{Passkey, SessionInfo, TotpState, UserSecurity};
pub use activity::{ActivityFilter, OnlyBy};
pub use shares::{NewReview, NewShare, Share};
pub use sharing::{Comment, NewComment, FolderAccess, FolderGrant, FolderMember, SharedFolder};
pub use upload_links::{NewUploadLink, UploadLink};
pub use snapshots::{NewSnapshotSet, Schedule, Snapshot, SnapshotFile, SnapshotSet};
pub use video::{COPIES_FOLDER, OptimizeCounts, OptimizeFolder, OptimizedCopy};
pub use sync::{FileVersion, Fingerprints, HeldFile, NewSyncPair, StateChange, SyncPair, SyncState, UploadSession};

use nexus_common::Result;
use sqlx::ConnectOptions;
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteSynchronous,
};
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// A storage root's totals and how long they stay fresh.
type StatsCache = std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, (crate::files::RootStats, std::time::Instant)>>>;

#[derive(Clone)]
pub struct Database {
    pool: SqlitePool,
    /// One connection for changes. SQLite lets one write at a time anyway:
    /// here they wait for their turn in order, not by asking again and again,
    /// and not behind everyone who is only reading.
    writer: SqlitePool,
    /// Totals per storage root. Counting millions of rows takes seconds, so
    /// results are reused for a while (longer the slower the count was).
    stats_cache: StatsCache,
    disks: disk::Disks,
    /// Whether `file_names` holds every file's name yet.
    names_ready: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// How much of the database each connection keeps in memory, in KB. SQLite's
/// own 2 MB is less than one page of results needs once there are a million
/// files. There are up to eight readers; phones have less memory.
const READ_CACHE: &str = if cfg!(target_os = "android") { "-4000" } else { "-8000" };
const WRITE_CACHE: &str = if cfg!(target_os = "android") { "-8000" } else { "-32000" };

/// The log is worth shrinking from here on, and looked at more often.
const LARGE_LOG: u64 = 256 * 1024 * 1024;

impl Database {
    /// Opens (creating if needed) the node database and applies migrations.
    pub async fn open(path: &Path) -> Result<Self> {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(15))
            // Each time the write-ahead log starts over it is cut back to
            // 64 MB. The periodic checkpoint cannot shrink it while long reads
            // run, so on a big index it otherwise stays gigabytes large.
            .pragma("journal_size_limit", "67108864");
        let log = std::fs::metadata(path.with_extension("db-wal")).map(|m| m.len()).unwrap_or(0);
        if log > LARGE_LOG {
            tracing::warn!(megabytes = log / 1024 / 1024, "the database has a large write-ahead log; opening it can take minutes");
        }
        // The first connection after a sudden stop reads the whole write-ahead
        // log, which can be gigabytes. The pool gives up after 30 seconds, so
        // this one is opened without it, and kept until the pool has its own.
        let first = options.clone().connect().await?;
        let writer = SqlitePoolOptions::new().max_connections(1).connect_with(options.clone().pragma("cache_size", WRITE_CACHE)).await?;
        let pool = SqlitePoolOptions::new()
            .max_connections(8)
            .connect_with(options.pragma("cache_size", READ_CACHE))
            .await?;
        drop(first);
        Self::init(pool, writer).await
    }

    /// An isolated in-memory database, used by tests.
    pub async fn open_in_memory() -> Result<Self> {
        let options = SqliteConnectOptions::from_str("sqlite::memory:")?.foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_with(options)
            .await?;
        Self::init(pool.clone(), pool).await
    }

    async fn init(pool: SqlitePool, writer: SqlitePool) -> Result<Self> {
        MIGRATOR.run(&pool).await?;
        let filled: bool = sqlx::query_scalar("SELECT at >= until FROM file_names_fill").fetch_one(&pool).await?;
        Ok(Self {
            pool,
            writer,
            stats_cache: Default::default(),
            disks: Default::default(),
            names_ready: std::sync::Arc::new(filled.into()),
        })
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub async fn close(&self) {
        self.writer.close().await;
        self.pool.close().await;
    }

    /// Begins a transaction that will write. Taking the write lock at once is
    /// what makes it wait for its turn: one that reads first and writes later
    /// is refused instead ("database is locked") when another wrote meanwhile.
    pub(crate) async fn begin_write(&self) -> Result<sqlx::Transaction<'static, sqlx::Sqlite>> {
        Ok(self.writer.begin_with("BEGIN IMMEDIATE").await?)
    }

    /// Moves the write-ahead log back into the database file and shrinks it.
    /// Without this the log can grow without bound while readers are busy.
    /// Returns whether a large part is still to be moved.
    pub async fn checkpoint(&self) -> Result<bool> {
        // Waits for nobody, and nobody waits for it.
        let (_, log, moved): (i64, i64, i64) = sqlx::query_as("PRAGMA wal_checkpoint(PASSIVE)").fetch_one(&self.pool).await?;
        let page: i64 = sqlx::query_scalar("PRAGMA page_size").fetch_one(&self.pool).await?;
        let large = |pages: i64| pages.saturating_mul(page) as u64 > LARGE_LOG;
        if large(log - moved) {
            return Ok(true);
        }
        // Cutting it waits for readers and holds up writers meanwhile: only
        // when the rest is small, and not for long.
        let mut conn = self.pool.acquire().await?;
        sqlx::query("PRAGMA busy_timeout = 1000").execute(&mut *conn).await?;
        let cut = sqlx::query_as::<_, (i64, i64, i64)>("PRAGMA wal_checkpoint(TRUNCATE)").fetch_one(&mut *conn).await;
        sqlx::query("PRAGMA busy_timeout = 15000").execute(&mut *conn).await?;
        let (busy, log, _) = cut?;
        Ok(busy != 0 && large(log))
    }
}

/// Escapes `%`, `_` and `\` for use in a `LIKE ... ESCAPE '\'` pattern.
pub(crate) fn like_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod migration_bytes {
    /// Every database records a checksum of each migration's exact bytes, and
    /// the ones already out there were made from LF files. A migration checked
    /// out with CRLF line endings would build an app that refuses to open them.
    #[test]
    fn migrations_use_lf_line_endings() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let bytes = std::fs::read(&path).unwrap();
            assert!(!bytes.contains(&b'\r'), "{} has CRLF line endings", path.display());
        }
    }
}
