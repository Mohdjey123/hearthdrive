//! Share links made on this node.

use crate::Database;
use nexus_common::{NexusError, Result, new_id, time::now_ms};
use serde::Serialize;
use sqlx::AssertSqlSafe;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Share {
    pub id: String,
    pub file_id: String,
    pub root_id: String,
    pub name: String,
    pub is_dir: bool,
    pub size: i64,
    pub provider: String,
    pub service: String,
    pub url: Option<String>,
    #[serde(skip)]
    pub remote_id: Option<String>,
    #[serde(skip)]
    pub owner_token: Option<String>,
    pub expires_at: i64,
    pub downloads: Option<i64>,
    pub downloaded: i64,
    pub has_password: bool,
    pub status: String,
    pub error: Option<String>,
    pub job_id: Option<String>,
    #[serde(skip)]
    pub owner_key: String,
    pub created_by: String,
    pub created_at: i64,
    /// "Link from this PC" only: BLAKE3 of the link's token (hex).
    #[serde(skip)]
    pub token_hash: Option<String>,
    #[serde(skip)]
    pub password_hash: Option<String>,
    /// A shared folder's zip, served while the link lasts.
    #[serde(skip)]
    pub local_path: Option<String>,
    /// People watch or view the file and comment on it.
    pub review: bool,
    /// Review links: whether the original is offered too.
    pub can_download: bool,
    /// Review links: comments from before this are not shown.
    #[serde(skip)]
    pub comments_since: i64,
}

pub struct NewShare<'a> {
    pub file_id: &'a str,
    pub root_id: &'a str,
    pub name: &'a str,
    pub is_dir: bool,
    pub size: i64,
    pub provider: &'a str,
    pub service: &'a str,
    pub expires_at: i64,
    pub downloads: Option<i64>,
    pub has_password: bool,
    pub job_id: Option<&'a str>,
    pub owner_key: &'a str,
    pub created_by: &'a str,
    /// A review link, and how.
    pub review: Option<NewReview>,
}

#[derive(Debug, Clone, Copy)]
pub struct NewReview {
    pub can_download: bool,
    /// Show the comments already there.
    pub earlier_comments: bool,
}

const COLUMNS: &str = "id, file_id, root_id, name, is_dir, size, provider, service, url, remote_id, owner_token, \
                       expires_at, downloads, downloaded, has_password, status, error, job_id, owner_key, created_by, created_at, \
                       token_hash, password_hash, local_path, review, can_download, comments_since";

impl Database {
    pub async fn create_share(&self, s: &NewShare<'_>) -> Result<Share> {
        let id = new_id();
        let now = now_ms();
        sqlx::query(
            "INSERT INTO shares (id, file_id, root_id, name, is_dir, size, provider, service, expires_at, downloads, \
             has_password, status, job_id, owner_key, created_by, created_at, review, can_download, comments_since) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'uploading', ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(s.file_id)
        .bind(s.root_id)
        .bind(s.name)
        .bind(s.is_dir)
        .bind(s.size)
        .bind(s.provider)
        .bind(s.service)
        .bind(s.expires_at)
        .bind(s.downloads)
        .bind(s.has_password)
        .bind(s.job_id)
        .bind(s.owner_key)
        .bind(s.created_by)
        .bind(now)
        .bind(s.review.is_some())
        .bind(s.review.is_none_or(|r| r.can_download))
        .bind(if s.review.is_some_and(|r| !r.earlier_comments) { now } else { 0 })
        .execute(&self.writer)
        .await?;
        self.get_share(&id).await
    }

    pub async fn get_share(&self, id: &str) -> Result<Share> {
        sqlx::query_as::<_, Share>(AssertSqlSafe(format!("SELECT {COLUMNS} FROM shares WHERE id = ?")))
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| NexusError::NotFound("Link".into()))
    }

    /// Links newest first: everyone's, or one person's.
    pub async fn list_shares(&self, owner_key: Option<&str>) -> Result<Vec<Share>> {
        let rows = match owner_key {
            Some(key) => {
                sqlx::query_as::<_, Share>(AssertSqlSafe(format!(
                    "SELECT {COLUMNS} FROM shares WHERE owner_key = ? AND status != 'deleted' ORDER BY created_at DESC LIMIT 500"
                )))
                .bind(key)
                .fetch_all(&self.pool)
                .await?
            }
            None => {
                sqlx::query_as::<_, Share>(AssertSqlSafe(format!(
                    "SELECT {COLUMNS} FROM shares WHERE status != 'deleted' ORDER BY created_at DESC LIMIT 500"
                )))
                .fetch_all(&self.pool)
                .await?
            }
        };
        Ok(rows)
    }

    /// The upload finished: the link works from now on.
    pub async fn share_ready(&self, id: &str, url: &str, remote_id: Option<&str>, owner_token: Option<&str>, size: i64) -> Result<()> {
        sqlx::query("UPDATE shares SET status = 'active', url = ?, remote_id = ?, owner_token = ?, size = ?, error = NULL WHERE id = ?")
            .bind(url)
            .bind(remote_id)
            .bind(owner_token)
            .bind(size)
            .bind(id)
            .execute(&self.writer)
            .await?;
        Ok(())
    }

    pub async fn set_share_status(&self, id: &str, status: &str, error: Option<&str>) -> Result<()> {
        sqlx::query("UPDATE shares SET status = ?, error = ? WHERE id = ?")
            .bind(status)
            .bind(error)
            .bind(id)
            .execute(&self.writer)
            .await?;
        Ok(())
    }

    /// What the service last said about downloads and time left.
    pub async fn set_share_usage(&self, id: &str, downloaded: i64, expires_at: i64) -> Result<()> {
        sqlx::query("UPDATE shares SET downloaded = ?, expires_at = ? WHERE id = ?")
            .bind(downloaded)
            .bind(expires_at)
            .bind(id)
            .execute(&self.writer)
            .await?;
        Ok(())
    }

    /// Forgets a link, its key with it.
    pub async fn forget_share(&self, id: &str) -> Result<()> {
        sqlx::query("DELETE FROM shares WHERE id = ?").bind(id).execute(&self.writer).await?;
        Ok(())
    }

    /// Links that were still uploading when the node stopped.
    pub async fn fail_unfinished_shares(&self) -> Result<u64> {
        let r = sqlx::query("UPDATE shares SET status = 'failed', error = 'Stopped before the upload finished' WHERE status = 'uploading'")
            .execute(&self.writer)
            .await?;
        Ok(r.rows_affected())
    }

    /// The secrets of a "Link from this PC": its token's hash and the
    /// password's, if it has one.
    pub async fn set_share_secrets(&self, id: &str, token_hash: &str, password_hash: Option<&str>) -> Result<()> {
        sqlx::query("UPDATE shares SET token_hash = ?, password_hash = ? WHERE id = ?")
            .bind(token_hash)
            .bind(password_hash)
            .bind(id)
            .execute(&self.writer)
            .await?;
        Ok(())
    }

    pub async fn set_share_local_path(&self, id: &str, path: Option<&str>) -> Result<()> {
        sqlx::query("UPDATE shares SET local_path = ? WHERE id = ?").bind(path).bind(id).execute(&self.writer).await?;
        Ok(())
    }

    /// Counts a finished download of a "Link from this PC". A link whose
    /// downloads are all used stops working.
    pub async fn count_share_download(&self, id: &str) -> Result<()> {
        sqlx::query(
            "UPDATE shares SET downloaded = downloaded + 1, \
             status = CASE WHEN downloads IS NOT NULL AND downloaded + 1 >= downloads THEN 'expired' ELSE status END \
             WHERE id = ?",
        )
        .bind(id)
        .execute(&self.writer)
        .await?;
        Ok(())
    }

    /// How many comments came through each review link.
    pub async fn review_comment_counts(&self) -> Result<std::collections::HashMap<String, i64>> {
        let rows: Vec<(String, i64)> = sqlx::query_as("SELECT share_id, COUNT(*) FROM file_comments WHERE share_id IS NOT NULL GROUP BY share_id")
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.into_iter().collect())
    }

    /// Review links to a file that still work.
    pub async fn review_links_of(&self, file_id: &str) -> Result<i64> {
        Ok(sqlx::query_scalar("SELECT COUNT(*) FROM shares WHERE file_id = ? AND review = 1 AND status = 'active' AND expires_at > ?")
            .bind(file_id)
            .bind(now_ms())
            .fetch_one(&self.pool)
            .await?)
    }

    /// Kept folder zips of links that no longer work, as `(id, path)`.
    pub async fn stale_share_files(&self) -> Result<Vec<(String, String)>> {
        Ok(sqlx::query_as("SELECT id, local_path FROM shares WHERE local_path IS NOT NULL AND status != 'active' AND status != 'uploading'")
            .fetch_all(&self.pool)
            .await?)
    }

    /// Marks links whose time is up as expired, and drops the key.
    pub async fn expire_shares(&self) -> Result<u64> {
        let r = sqlx::query("UPDATE shares SET status = 'expired', owner_token = NULL WHERE status = 'active' AND expires_at <= ?")
            .bind(now_ms())
            .execute(&self.writer)
            .await?;
        Ok(r.rows_affected())
    }
}
