//! Folders whose videos get a small copy, and the copies made.

use crate::Database;
use crate::files::FILE_COLUMNS;
use nexus_common::types::FileEntry;
use nexus_common::Result;
use sqlx::AssertSqlSafe;

/// The folder, inside the one that was chosen, that holds the copies.
pub const COPIES_FOLDER: &str = "Optimized";

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct OptimizeFolder {
    pub folder_id: String,
    pub root_id: String,
    /// Where the folder is now (it follows renames).
    pub path: String,
    pub height: i64,
    pub created_by: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct OptimizedCopy {
    pub file_id: String,
    pub modified_at: Option<i64>,
    /// `done` | `small` (the video is small already) | `failed`
    pub status: String,
    pub copy_id: Option<String>,
    pub height: Option<i64>,
    pub error: Option<String>,
}

/// How far a folder's copies are.
#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct OptimizeCounts {
    pub videos: i64,
    pub done: i64,
    pub small: i64,
    pub failed: i64,
    /// Bytes of the videos that have a copy, and of the copies.
    pub video_bytes: i64,
    pub copy_bytes: i64,
}

const FOLDER_COLUMNS: &str = "o.folder_id, o.root_id, d.relative_path AS path, o.height, o.created_by";

/// The videos of a folder, everywhere below it except among its own copies.
/// Bind: root, folder path (six times).
const VIDEOS_BELOW: &str = "f.root_id = ? AND f.is_dir = 0 AND f.availability = 'online' \
     AND (f.parent_path = ? OR (f.parent_path >= ? || '/' AND f.parent_path < ? || '0')) \
     AND f.parent_path <> ? || '/Optimized' \
     AND NOT (f.parent_path >= ? || '/Optimized/' AND f.parent_path < ? || '/Optimized0') \
     AND f.id NOT IN (SELECT copy_id FROM optimized WHERE copy_id IS NOT NULL)";

/// Extensions are the caller's own constants, never what someone typed.
fn extension_list(extensions: &[&str]) -> String {
    extensions.iter().map(|e| format!("'{e}'")).collect::<Vec<_>>().join(", ")
}

impl Database {
    pub async fn optimize_folders(&self) -> Result<Vec<OptimizeFolder>> {
        Ok(sqlx::query_as(AssertSqlSafe(format!(
            "SELECT {FOLDER_COLUMNS} FROM optimize_folders o JOIN files d ON d.id = o.folder_id ORDER BY o.created_at"
        )))
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn optimize_folder(&self, folder_id: &str) -> Result<Option<OptimizeFolder>> {
        Ok(sqlx::query_as(AssertSqlSafe(format!(
            "SELECT {FOLDER_COLUMNS} FROM optimize_folders o JOIN files d ON d.id = o.folder_id WHERE o.folder_id = ?"
        )))
        .bind(folder_id)
        .fetch_optional(&self.pool)
        .await?)
    }

    pub async fn set_optimize_folder(&self, folder: &FileEntry, height: i64, by: &str, at: i64) -> Result<()> {
        sqlx::query(
            "INSERT INTO optimize_folders (folder_id, root_id, height, created_by, created_at) VALUES (?, ?, ?, ?, ?) \
             ON CONFLICT (folder_id) DO UPDATE SET height = excluded.height",
        )
        .bind(&folder.id)
        .bind(&folder.root_id)
        .bind(height)
        .bind(by)
        .bind(at)
        .execute(&self.writer)
        .await?;
        // Try the failed ones again, and make what is missing or has
        // another size. The row stays: it says which file is our own copy.
        sqlx::query(AssertSqlSafe(format!(
            "UPDATE optimized SET modified_at = -1 WHERE file_id IN (SELECT f.id FROM files f WHERE {VIDEOS_BELOW}) \
             AND (status <> 'done' OR height <> ? OR copy_id IS NULL OR copy_id NOT IN (SELECT id FROM files))"
        )))
        .bind(&folder.root_id)
        .bind(&folder.relative_path)
        .bind(&folder.relative_path)
        .bind(&folder.relative_path)
        .bind(&folder.relative_path)
        .bind(&folder.relative_path)
        .bind(&folder.relative_path)
        .bind(height)
        .execute(&self.writer)
        .await?;
        Ok(())
    }

    /// Stops making copies for a folder. The ones made stay.
    pub async fn remove_optimize_folder(&self, folder_id: &str) -> Result<bool> {
        let done = sqlx::query("DELETE FROM optimize_folders WHERE folder_id = ?").bind(folder_id).execute(&self.writer).await?;
        Ok(done.rows_affected() > 0)
    }

    /// The next video of a folder without a current copy, that has not
    /// changed since `settled` (a video still being copied here waits).
    pub async fn next_to_optimize(&self, folder: &OptimizeFolder, extensions: &[&str], settled: i64) -> Result<Option<FileEntry>> {
        let columns = FILE_COLUMNS.split(',').map(|c| format!("f.{}", c.trim())).collect::<Vec<_>>().join(", ");
        Ok(sqlx::query_as(AssertSqlSafe(format!(
            "SELECT {columns} FROM files f LEFT JOIN optimized c ON c.file_id = f.id WHERE {VIDEOS_BELOW} \
             AND lower(f.extension) IN ({}) AND (c.file_id IS NULL OR c.modified_at IS NOT f.modified_at) \
             AND f.indexed_at < ? AND COALESCE(f.modified_at, 0) < ? ORDER BY f.size LIMIT 1",
            extension_list(extensions)
        )))
        .bind(&folder.root_id)
        .bind(&folder.path)
        .bind(&folder.path)
        .bind(&folder.path)
        .bind(&folder.path)
        .bind(&folder.path)
        .bind(&folder.path)
        .bind(settled)
        .bind(settled)
        .fetch_optional(&self.pool)
        .await?)
    }

    pub async fn optimize_counts(&self, root_id: &str, path: &str, extensions: &[&str]) -> Result<OptimizeCounts> {
        Ok(sqlx::query_as(AssertSqlSafe(format!(
            "SELECT COUNT(*) AS videos, \
               COALESCE(SUM(c.status = 'done' AND c.modified_at IS f.modified_at AND k.id IS NOT NULL), 0) AS done, \
               COALESCE(SUM(c.status = 'small' AND c.modified_at IS f.modified_at), 0) AS small, \
               COALESCE(SUM(c.status = 'failed' AND c.modified_at IS f.modified_at), 0) AS failed, \
               COALESCE(SUM(CASE WHEN k.id IS NOT NULL THEN f.size END), 0) AS video_bytes, \
               COALESCE(SUM(k.size), 0) AS copy_bytes \
             FROM files f LEFT JOIN optimized c ON c.file_id = f.id LEFT JOIN files k ON k.id = c.copy_id \
             WHERE {VIDEOS_BELOW} AND lower(f.extension) IN ({})",
            extension_list(extensions)
        )))
        .bind(root_id)
        .bind(path)
        .bind(path)
        .bind(path)
        .bind(path)
        .bind(path)
        .bind(path)
        .fetch_one(&self.pool)
        .await?)
    }

    pub async fn optimized(&self, file_id: &str) -> Result<Option<OptimizedCopy>> {
        Ok(sqlx::query_as("SELECT file_id, modified_at, status, copy_id, height, error FROM optimized WHERE file_id = ?")
            .bind(file_id)
            .fetch_optional(&self.pool)
            .await?)
    }

    pub async fn save_optimized(&self, root_id: &str, c: &OptimizedCopy, at: i64) -> Result<()> {
        sqlx::query(
            "INSERT OR REPLACE INTO optimized (file_id, root_id, modified_at, status, copy_id, height, error, made_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&c.file_id)
        .bind(root_id)
        .bind(c.modified_at)
        .bind(&c.status)
        .bind(&c.copy_id)
        .bind(c.height)
        .bind(&c.error)
        .bind(at)
        .execute(&self.writer)
        .await?;
        Ok(())
    }
}
