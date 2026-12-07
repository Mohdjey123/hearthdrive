use crate::{Database, SeenRows, Walk, like_escape};
use sqlx::{AssertSqlSafe, QueryBuilder, Sqlite};
use std::collections::HashMap;
use nexus_common::types::{FileEntry, NewEntry};
use nexus_common::{NexusError, Result};
use serde::Serialize;

pub(crate) const FILE_COLUMNS: &str = "id, root_id, relative_path, parent_path, filename, is_dir, \
     extension, mime_type, size, created_at, modified_at, content_hash, indexed_at, availability";

/// Insert-or-update keyed on (root_id, relative_path) so a file keeps its id
/// across rescans. The content hash is kept only while size and mtime match.
/// `indexed_at` never moves backwards, which lets concurrent scans and watcher
/// updates use it as a "seen since" marker.
const UPSERT: &str = "INSERT INTO files (id, root_id, relative_path, parent_path, filename, is_dir, \
        extension, mime_type, size, created_at, modified_at, indexed_at, availability) \
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'online') \
     ON CONFLICT (root_id, relative_path) DO UPDATE SET \
        relative_path = excluded.relative_path, \
        parent_path = excluded.parent_path, \
        filename = excluded.filename, \
        is_dir = excluded.is_dir, \
        extension = excluded.extension, \
        mime_type = excluded.mime_type, \
        content_hash = CASE WHEN files.size = excluded.size AND files.modified_at IS excluded.modified_at \
            AND files.is_dir = excluded.is_dir THEN files.content_hash ELSE NULL END, \
        hashed_at = CASE WHEN files.size = excluded.size AND files.modified_at IS excluded.modified_at \
            AND files.is_dir = excluded.is_dir THEN files.hashed_at ELSE NULL END, \
        size = excluded.size, \
        created_at = excluded.created_at, \
        modified_at = excluded.modified_at, \
        indexed_at = MAX(files.indexed_at, excluded.indexed_at), \
        availability = 'online'";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortField {
    Name,
    Size,
    Modified,
    Type,
}

impl SortField {
    pub fn parse(s: Option<&str>) -> Self {
        match s.unwrap_or("name") {
            "size" => Self::Size,
            "modified" => Self::Modified,
            "type" => Self::Type,
            _ => Self::Name,
        }
    }

    fn sql(self) -> &'static str {
        match self {
            Self::Name => "filename COLLATE NOCASE",
            Self::Size => "size",
            Self::Modified => "modified_at",
            Self::Type => "extension COLLATE NOCASE",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct RootStats {
    pub files: i64,
    pub dirs: i64,
    pub bytes: i64,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct UnhashedFile {
    pub id: String,
    pub relative_path: String,
    pub size: i64,
    pub modified_at: Option<i64>,
}

/// What a search looks for. Every filter is optional.
#[derive(Debug, Clone, Default)]
pub struct SearchFilter {
    pub query: String,
    /// Also match text inside documents and tags.
    pub content: bool,
    pub root_id: Option<String>,
    /// Only these storage locations (the ones that are connected).
    pub roots: Option<Vec<String>>,
    /// `image`, `video`, `audio`, `document`, `archive`, `code`, `other` or `folder`.
    pub kind: Option<String>,
    pub modified_after: Option<i64>,
    pub modified_before: Option<i64>,
    pub min_size: Option<i64>,
    pub max_size: Option<i64>,
    pub tag: Option<String>,
    /// Only files that can be opened now.
    pub available: bool,
    /// What the person asking may see, `None` for everything.
    pub visible: Option<Visible>,
}

/// The part of the index someone may see: whole storage locations, and
/// folders shared with them (storage location and path).
#[derive(Debug, Clone, Default)]
pub struct Visible {
    pub roots: Vec<String>,
    pub folders: Vec<(String, String)>,
    /// Folders shared with them that only take new files. What is in one
    /// stays hidden even inside a folder they may read.
    pub closed: Vec<(String, String)>,
}

impl Visible {
    /// Adds it as a condition. Done here and not on the result, which would
    /// be cut to the limit first and could end up empty.
    fn push(&self, q: &mut QueryBuilder<Sqlite>) {
        self.push_for(q, "");
    }

    /// The same, for a query where the files table is `table` (`"f."`).
    pub(crate) fn push_for(&self, q: &mut QueryBuilder<Sqlite>, table: &str) {
        q.push(" AND (0");
        for root in &self.roots {
            q.push(format!(" OR {table}root_id = ")).push_bind(root.clone());
        }
        for (root, path) in &self.folders {
            q.push(format!(" OR ({table}root_id = ")).push_bind(root.clone());
            if !path.is_empty() {
                push_in_folder(q, table, path);
            }
            // A drop folder inside this one; one inside that is its own entry.
            for (_, inner) in self.closed.iter().filter(|(r, inner)| r == root && strictly_inside(inner, path)) {
                q.push(" AND NOT (1");
                push_in_folder(q, table, inner);
                q.push(")");
            }
            q.push(")");
        }
        q.push(")");
    }
}

/// ` AND` the path is `folder` or beneath it.
fn push_in_folder(q: &mut QueryBuilder<Sqlite>, table: &str, folder: &str) {
    let (from, to) = subtree_range(folder);
    q.push(format!(" AND ({table}relative_path = ")).push_bind(folder.to_string());
    q.push(format!(" OR ({table}relative_path >= ")).push_bind(from).push(format!(" AND {table}relative_path < ")).push_bind(to).push("))");
}

/// Whether `inner` is beneath `outer` (not the same folder), case ignored.
fn strictly_inside(inner: &str, outer: &str) -> bool {
    let (inner, outer) = (inner.to_lowercase(), outer.to_lowercase());
    !inner.is_empty() && (outer.is_empty() || inner.strip_prefix(&outer).is_some_and(|rest| rest.starts_with('/')))
}

/// A search for a path (`Photos/2024`, `Main\Documents\inv`,
/// `2024/*.jpg`) as a LIKE pattern, or `None` for a search by name. Either
/// slash works; `*` stands for any run of characters and `?` for one; the
/// path may start or end anywhere, at any depth.
pub fn path_pattern(text: &str) -> Option<String> {
    if !text.contains(['/', '\\']) {
        return None;
    }
    let path = text.replace('\\', "/");
    let path = path.trim_matches('/');
    if path.is_empty() {
        return None;
    }
    let mut out = String::from("%");
    for c in path.chars() {
        match c {
            '*' => out.push('%'),
            '?' => out.push('_'),
            '%' | '_' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push('%');
    Some(out)
}

/// Words typed in a search box as an FTS5 query: every word must appear,
/// each as a prefix. Quotes keep FTS syntax characters harmless.
pub fn fts_query(text: &str) -> String {
    text.split_whitespace()
        .map(|w| format!("\"{}\"*", w.replace('"', "")))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn subtree_pattern(rel: &str) -> String {
    format!("{}/%", like_escape(rel))
}

/// Everything beneath `rel`: from `rel/` up to (not including) `rel0`, as `0`
/// follows `/`. Unlike LIKE this finds it in the index, without reading every
/// path of the storage location.
fn subtree_range(rel: &str) -> (String, String) {
    (format!("{rel}/"), format!("{rel}0"))
}

/// A part of the index that a walk went through.
#[derive(Debug, Clone, Copy)]
pub enum Scope<'a> {
    /// The whole storage location.
    Root,
    /// Everything beneath a folder.
    Beneath(&'a str),
    /// Only what is directly in a folder.
    Directly(&'a str),
}

/// What the index knows about a path, to tell whether it changed.
#[derive(sqlx::FromRow)]
struct Known {
    row: i64,
    at: i64,
    relative_path: String,
    parent_path: String,
    filename: String,
    is_dir: bool,
    extension: Option<String>,
    mime_type: Option<String>,
    size: i64,
    created_at: Option<i64>,
    modified_at: Option<i64>,
    indexed_at: i64,
}

impl Known {
    fn is(&self, e: &NewEntry) -> bool {
        self.relative_path == e.relative_path
            && self.parent_path == e.parent_path
            && self.filename == e.filename
            && self.is_dir == e.is_dir
            && self.extension == e.extension
            && self.mime_type == e.mime_type
            && self.size == e.size
            && self.created_at == e.created_at
            && self.modified_at == e.modified_at
    }
}

impl Database {
    pub async fn upsert_entries(&self, root_id: &str, entries: &[NewEntry], indexed_at: i64) -> Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let mut tx = self.begin_write().await?;
        for e in entries {
            sqlx::query(UPSERT)
                .bind(nexus_common::new_id())
                .bind(root_id)
                .bind(&e.relative_path)
                .bind(&e.parent_path)
                .bind(&e.filename)
                .bind(e.is_dir)
                .bind(&e.extension)
                .bind(&e.mime_type)
                .bind(e.size)
                .bind(e.created_at)
                .bind(e.modified_at)
                .bind(indexed_at)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Takes in what a walk saw, writing only what is new or different: a
    /// scan of millions of unchanged files writes nothing. `indexed_at` is
    /// when the walk began and `saw_at` when it began to look at these.
    /// Returns the folders that were not known before.
    pub async fn take_in(
        &self,
        root_id: &str,
        entries: &[NewEntry],
        indexed_at: i64,
        saw_at: i64,
        walk: &Walk,
        seen: &mut SeenRows,
    ) -> Result<Vec<String>> {
        let paths: Vec<&str> = entries.iter().map(|e| e.relative_path.as_str()).collect();
        let paths = serde_json::to_string(&paths).map_err(NexusError::internal)?;
        let _disk = self.lock_disk(root_id).await;
        let known = sqlx::query_as::<_, Known>(
            "SELECT f.rowid AS row, j.key AS at, f.relative_path, f.parent_path, f.filename, f.is_dir, f.extension, \
                    f.mime_type, f.size, f.created_at, f.modified_at, f.indexed_at \
             FROM json_each(?) j CROSS JOIN files f ON f.root_id = ? AND f.relative_path = j.value",
        )
        .bind(paths)
        .bind(root_id)
        .fetch_all(&self.writer)
        .await?;
        let now = nexus_common::time::now_ms();
        let mut by_entry: Vec<Option<Known>> = Vec::new();
        by_entry.resize_with(entries.len(), || None);
        for k in known {
            seen.add(k.row);
            let at = k.at as usize;
            by_entry[at] = Some(k);
        }
        let (mut write, mut folders) = (Vec::new(), Vec::new());
        for (e, known) in entries.iter().zip(&by_entry) {
            let leave = match known {
                // Looked at again since: that is newer than what the walk saw.
                Some(k) => k.is(e) || (saw_at..=now).contains(&k.indexed_at),
                None => walk.is_gone(&e.relative_path),
            };
            if leave {
                continue;
            }
            if e.is_dir && known.is_none() {
                folders.push(e.relative_path.clone());
            }
            write.push(e.clone());
        }
        self.upsert_entries(root_id, &write, indexed_at).await?;
        Ok(folders)
    }

    /// Removes what is in the index but was not seen by a walk that began at
    /// `started`. What was added or changed since then stays.
    pub async fn remove_unseen(&self, root_id: &str, scope: Scope<'_>, started: i64, seen: &SeenRows) -> Result<u64> {
        // "Not since": also what a wrong clock put far into the future. What
        // is added while this runs is only a little later than `now`.
        const OLD: &str = "(indexed_at < ? OR indexed_at > ?)";
        const PAGE: usize = 50_000;
        let now = nexus_common::time::now_ms().saturating_add(24 * 60 * 60 * 1000);
        let mut removed = 0;
        let mut after = 0i64;
        loop {
            let (more, rows): (bool, Vec<(i64, String)>) = match scope {
                Scope::Root => {
                    let rows: Vec<(i64,)> = sqlx::query_as(AssertSqlSafe(format!(
                        "SELECT rowid FROM files NOT INDEXED WHERE rowid > ? AND root_id = ? AND {OLD} ORDER BY rowid LIMIT {PAGE}"
                    )))
                    .bind(after)
                    .bind(root_id)
                    .bind(started)
                    .bind(now)
                    .fetch_all(&self.pool)
                    .await?;
                    after = rows.last().map(|r| r.0).unwrap_or(after);
                    (rows.len() == PAGE, rows.into_iter().map(|r| (r.0, String::new())).collect())
                }
                Scope::Beneath(rel) => {
                    let (from, to) = subtree_range(rel);
                    let rows: Vec<(i64,)> = sqlx::query_as(AssertSqlSafe(format!(
                        "SELECT rowid FROM files WHERE root_id = ? AND relative_path >= ? AND relative_path < ? AND {OLD}"
                    )))
                    .bind(root_id)
                    .bind(from)
                    .bind(to)
                    .bind(started)
                    .bind(now)
                    .fetch_all(&self.pool)
                    .await?;
                    (false, rows.into_iter().map(|r| (r.0, String::new())).collect())
                }
                Scope::Directly(rel) => {
                    let rows = sqlx::query_as(AssertSqlSafe(format!(
                        "SELECT rowid, relative_path FROM files WHERE root_id = ? AND parent_path = ? AND {OLD}"
                    )))
                    .bind(root_id)
                    .bind(rel)
                    .bind(started)
                    .bind(now)
                    .fetch_all(&self.pool)
                    .await?;
                    (false, rows)
                }
            };
            let unseen: Vec<(i64, String)> = rows.into_iter().filter(|(row, _)| !seen.has(*row)).collect();
            for part in unseen.chunks(500) {
                let _disk = self.lock_disk(root_id).await;
                let list = serde_json::to_string(&part.iter().map(|(row, _)| row).collect::<Vec<_>>()).map_err(NexusError::internal)?;
                let still: Vec<(i64, String, bool)> = sqlx::query_as(AssertSqlSafe(format!(
                    "SELECT rowid, relative_path, is_dir FROM files \
                     WHERE rowid IN (SELECT value FROM json_each(?)) AND root_id = ? AND {OLD}"
                )))
                .bind(list)
                .bind(root_id)
                .bind(started)
                .bind(now)
                .fetch_all(&self.writer)
                .await?;
                if matches!(scope, Scope::Directly(_)) {
                    for (_, path, _) in &still {
                        removed += self.delete_subtree(root_id, path).await?;
                    }
                } else {
                    let list = serde_json::to_string(&still.iter().map(|(row, ..)| row).collect::<Vec<_>>()).map_err(NexusError::internal)?;
                    removed += sqlx::query("DELETE FROM files WHERE rowid IN (SELECT value FROM json_each(?))")
                        .bind(list)
                        .execute(&self.writer)
                        .await?
                        .rows_affected();
                }
            }
            if !more {
                return Ok(removed);
            }
        }
    }

    /// Removes an entry and, for folders, everything beneath it.
    pub async fn delete_subtree(&self, root_id: &str, rel: &str) -> Result<u64> {
        self.note_gone(root_id, rel);
        // Most paths that vanish were never in the index (temporary files) or
        // are files: no transaction, and no search beneath, for those.
        let is_dir: Option<bool> = sqlx::query_scalar("SELECT is_dir FROM files WHERE root_id = ? AND relative_path = ?")
            .bind(root_id)
            .bind(rel)
            .fetch_optional(&self.writer)
            .await?;
        let (from, to) = subtree_range(rel);
        let beneath = if is_dir == Some(false) {
            0
        } else {
            sqlx::query("DELETE FROM files WHERE root_id = ? AND relative_path >= ? AND relative_path < ?")
                .bind(root_id)
                .bind(from)
                .bind(to)
                .execute(&self.writer)
                .await?
                .rows_affected()
        };
        if is_dir.is_none() {
            return Ok(beneath);
        }
        let own = sqlx::query("DELETE FROM files WHERE root_id = ? AND relative_path = ?")
            .bind(root_id)
            .bind(rel)
            .execute(&self.writer)
            .await?;
        Ok(beneath + own.rows_affected())
    }

    pub async fn subtree_size(&self, root_id: &str, rel: &str) -> Result<i64> {
        let (from, to) = subtree_range(rel);
        let size: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(size), 0) FROM files WHERE root_id = ? AND relative_path >= ? AND relative_path < ?",
        )
        .bind(root_id)
        .bind(from)
        .bind(to)
        .fetch_one(&self.pool)
        .await?;
        Ok(size)
    }

    pub async fn list_children(
        &self,
        root_id: &str,
        parent: &str,
        sort: SortField,
        descending: bool,
        offset: i64,
        limit: i64,
    ) -> Result<(Vec<FileEntry>, i64)> {
        let direction = if descending { "DESC" } else { "ASC" };
        let sql = format!(
            "SELECT {FILE_COLUMNS} FROM files WHERE root_id = ? AND parent_path = ? \
             ORDER BY is_dir DESC, {} {direction}, filename COLLATE NOCASE ASC LIMIT ? OFFSET ?",
            sort.sql()
        );
        let items = sqlx::query_as::<_, FileEntry>(AssertSqlSafe(sql))
            .bind(root_id)
            .bind(parent)
            .bind(limit)
            .bind(offset)
            .fetch_all(&self.pool)
            .await?;
        let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM files WHERE root_id = ? AND parent_path = ?")
            .bind(root_id)
            .bind(parent)
            .fetch_one(&self.pool)
            .await?;
        Ok((items, total))
    }

    pub async fn get_file(&self, id: &str) -> Result<FileEntry> {
        sqlx::query_as::<_, FileEntry>(AssertSqlSafe(format!("SELECT {FILE_COLUMNS} FROM files WHERE id = ?")))
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| NexusError::NotFound("file".into()))
    }

    /// [`get_file`](Self::get_file) for who is about to change it and holds
    /// its storage location's lock: not behind everyone who is only reading.
    pub async fn get_file_to_change(&self, id: &str) -> Result<FileEntry> {
        sqlx::query_as::<_, FileEntry>(AssertSqlSafe(format!("SELECT {FILE_COLUMNS} FROM files WHERE id = ?")))
            .bind(id)
            .fetch_optional(&self.writer)
            .await?
            .ok_or_else(|| NexusError::NotFound("file".into()))
    }

    /// Which of these paths are in the index, and whether they are folders.
    pub async fn known_paths(&self, root_id: &str, paths: &[String]) -> Result<Vec<(String, bool)>> {
        let list = serde_json::to_string(paths).map_err(NexusError::internal)?;
        Ok(sqlx::query_as(
            "SELECT j.value, f.is_dir FROM json_each(?) j CROSS JOIN files f ON f.root_id = ? AND f.relative_path = j.value",
        )
        .bind(list)
        .bind(root_id)
        .fetch_all(&self.writer)
        .await?)
    }

    /// The ids of these folders, by their path as given (folders not there are left out).
    pub async fn folder_ids(&self, root_id: &str, paths: &[String]) -> Result<Vec<(String, String)>> {
        let list = serde_json::to_string(paths).map_err(NexusError::internal)?;
        Ok(sqlx::query_as(
            "SELECT j.value, f.id FROM json_each(?) j CROSS JOIN files f ON f.root_id = ? AND f.relative_path = j.value AND f.is_dir = 1",
        )
        .bind(list)
        .bind(root_id)
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn get_file_by_path(&self, root_id: &str, rel: &str) -> Result<Option<FileEntry>> {
        Ok(sqlx::query_as::<_, FileEntry>(AssertSqlSafe(format!(
            "SELECT {FILE_COLUMNS} FROM files WHERE root_id = ? AND relative_path = ?"
        )))
        .bind(root_id)
        .bind(rel)
        .fetch_optional(&self.pool)
        .await?)
    }

    /// Case-insensitive filename search with filters. Returns up to `limit` items.
    /// Text with a `/` or `\` is a path instead (see [`path_pattern`]).
    pub async fn search(&self, f: &SearchFilter, offset: i64, limit: i64) -> Result<Vec<FileEntry>> {
        let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(format!("SELECT {FILE_COLUMNS} FROM files WHERE 1 = 1"));
        let text = f.query.trim();
        let path = path_pattern(text);
        if let Some(pattern) = &path {
            // Inside a storage location, or starting with its name.
            q.push(" AND (relative_path LIKE ").push_bind(pattern.clone()).push(" ESCAPE '\\'");
            q.push(" OR (SELECT r.name FROM storage_roots r WHERE r.id = files.root_id) || '/' || relative_path LIKE ")
                .push_bind(pattern.clone())
                .push(" ESCAPE '\\')");
        } else if !text.is_empty() {
            q.push(" AND (filename LIKE ").push_bind(format!("%{}%", like_escape(text))).push(" ESCAPE '\\'");
            if f.content {
                q.push(" OR id IN (SELECT file_id FROM doc_text WHERE doc_text MATCH ")
                    .push_bind(fts_query(text))
                    .push(")");
                q.push(" OR id IN (SELECT file_id FROM file_tags WHERE tag LIKE ")
                    .push_bind(format!("%{}%", like_escape(text)))
                    .push(" ESCAPE '\\')");
            }
            q.push(")");
        }
        if let Some(root) = &f.root_id {
            q.push(" AND root_id = ").push_bind(root.clone());
        }
        if let Some(roots) = &f.roots {
            if roots.is_empty() {
                return Ok(Vec::new());
            }
            q.push(" AND root_id IN (");
            let mut sep = q.separated(", ");
            for r in roots {
                sep.push_bind(r.clone());
            }
            q.push(")");
        }
        if let Some(kind) = &f.kind {
            let (list, negate) = match nexus_common::kinds::extensions(kind) {
                Some(list) => (list, false),
                None if kind == "folder" => {
                    q.push(" AND is_dir = 1");
                    (Vec::new(), false)
                }
                None => (nexus_common::kinds::known(), true),
            };
            if !list.is_empty() {
                q.push(if negate { " AND is_dir = 0 AND (extension IS NULL OR extension NOT IN (" } else { " AND is_dir = 0 AND extension IN (" });
                let mut sep = q.separated(", ");
                for e in list {
                    sep.push_bind(e);
                }
                q.push(if negate { "))" } else { ")" });
            }
        }
        if let Some(t) = f.modified_after {
            q.push(" AND modified_at >= ").push_bind(t);
        }
        if let Some(t) = f.modified_before {
            q.push(" AND modified_at < ").push_bind(t);
        }
        if let Some(n) = f.min_size {
            q.push(" AND is_dir = 0 AND size >= ").push_bind(n);
        }
        if let Some(n) = f.max_size {
            q.push(" AND is_dir = 0 AND size <= ").push_bind(n);
        }
        if let Some(tag) = &f.tag {
            q.push(" AND id IN (SELECT file_id FROM file_tags WHERE tag = ").push_bind(tag.clone()).push(")");
        }
        if f.available {
            q.push(" AND availability = 'online'");
        }
        if let Some(visible) = &f.visible {
            visible.push(&mut q);
        }
        if text.is_empty() {
            q.push(" ORDER BY is_dir DESC, modified_at DESC");
        } else if path.is_some() {
            q.push(" ORDER BY relative_path COLLATE NOCASE");
        } else {
            q.push(" ORDER BY is_dir DESC, filename COLLATE NOCASE");
        }
        q.push(" LIMIT ").push_bind(limit).push(" OFFSET ").push_bind(offset);
        Ok(q.build_query_as::<FileEntry>().fetch_all(&self.pool).await?)
    }

    /// Files with this content (BLAKE3 hash and size).
    pub async fn files_with_hash(&self, hash: &str, size: i64, limit: i64) -> Result<Vec<FileEntry>> {
        Ok(sqlx::query_as::<_, FileEntry>(AssertSqlSafe(format!(
            "SELECT {FILE_COLUMNS} FROM files WHERE is_dir = 0 AND content_hash = ? AND size = ? LIMIT ?"
        )))
        .bind(hash)
        .bind(size)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?)
    }

    /// Files with the same content (same hash), biggest savings first.
    pub async fn duplicate_groups(&self, root_id: Option<&str>, min_size: i64, limit: i64) -> Result<Vec<Vec<FileEntry>>> {
        let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(
            "SELECT content_hash FROM files WHERE is_dir = 0 AND content_hash IS NOT NULL AND size >= ",
        );
        q.push_bind(min_size.max(1));
        if let Some(root) = root_id {
            q.push(" AND root_id = ").push_bind(root.to_string());
        }
        q.push(" GROUP BY content_hash HAVING COUNT(*) > 1 ORDER BY MAX(size) * (COUNT(*) - 1) DESC LIMIT ")
            .push_bind(limit);
        let hashes: Vec<String> = q.build_query_scalar().fetch_all(&self.pool).await?;
        // All copies at once: one query per group kept the connections busy
        // for seconds when many people looked at the same time.
        let mut by_hash: HashMap<String, Vec<FileEntry>> = HashMap::with_capacity(hashes.len());
        for part in hashes.chunks(500) {
            let mut q: QueryBuilder<Sqlite> =
                QueryBuilder::new(format!("SELECT {FILE_COLUMNS} FROM files WHERE is_dir = 0 AND content_hash IN ("));
            let mut sep = q.separated(", ");
            for hash in part {
                sep.push_bind(hash.clone());
            }
            sep.push_unseparated(")");
            if let Some(root) = root_id {
                q.push(" AND root_id = ").push_bind(root.to_string());
            }
            q.push(" ORDER BY modified_at ASC");
            for f in q.build_query_as::<FileEntry>().fetch_all(&self.pool).await? {
                by_hash.entry(f.content_hash.clone().unwrap_or_default()).or_default().push(f);
            }
        }
        Ok(hashes.iter().filter_map(|h| by_hash.remove(h)).collect())
    }

    pub async fn recent_files(&self, visible: Option<&Visible>, offset: i64, limit: i64) -> Result<Vec<FileEntry>> {
        let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(format!("SELECT {FILE_COLUMNS} FROM files WHERE is_dir = 0"));
        if let Some(visible) = visible {
            visible.push(&mut q);
        }
        q.push(" ORDER BY modified_at DESC LIMIT ").push_bind(limit).push(" OFFSET ").push_bind(offset);
        Ok(q.build_query_as::<FileEntry>().fetch_all(&self.pool).await?)
    }

    pub async fn root_stats(&self, root_id: &str) -> Result<RootStats> {
        if let Some((stats, fresh_until)) = self.stats_cache.lock().unwrap_or_else(|e| e.into_inner()).get(root_id)
            && std::time::Instant::now() < *fresh_until {
                return Ok(*stats);
            }
        let started = std::time::Instant::now();
        let (files, dirs, bytes): (i64, i64, i64) = sqlx::query_as(
            "SELECT COALESCE(SUM(1 - is_dir), 0), COALESCE(SUM(is_dir), 0), COALESCE(SUM(size), 0) \
             FROM files WHERE root_id = ?",
        )
        .bind(root_id)
        .fetch_one(&self.pool)
        .await?;
        let stats = RootStats { files, dirs, bytes };
        // A small root is counted in a millisecond and stays live. A root
        // with millions of files takes seconds, so its totals are reused for
        // up to a minute instead of being recounted on every request.
        let ttl = (started.elapsed() * 20).min(std::time::Duration::from_secs(60));
        self.stats_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(root_id.to_string(), (stats, std::time::Instant::now() + ttl));
        Ok(stats)
    }

    pub async fn unhashed_files(&self, root_id: &str, limit: i64) -> Result<Vec<UnhashedFile>> {
        Ok(sqlx::query_as::<_, UnhashedFile>(
            "SELECT id, relative_path, size, modified_at FROM files \
             WHERE root_id = ? AND hashed_at IS NULL AND is_dir = 0 LIMIT ?",
        )
        .bind(root_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?)
    }

    /// Records a content hash, unless the file changed since it was read.
    /// `None` marks the file as unhashable so it is not retried endlessly.
    pub async fn set_hash(&self, id: &str, hash: Option<&str>, expected_modified: Option<i64>, at: i64) -> Result<()> {
        sqlx::query("UPDATE files SET content_hash = ?, hashed_at = ? WHERE id = ? AND modified_at IS ?")
            .bind(hash)
            .bind(at)
            .bind(id)
            .bind(expected_modified)
            .execute(&self.writer)
            .await?;
        Ok(())
    }

    /// Updates the index after a rename or move, keeping every file id. To be
    /// called with the storage location's lock held since before the change
    /// on the disk ([`lock_disk`](Self::lock_disk)).
    #[allow(clippy::too_many_arguments)]
    pub async fn move_entry(
        &self,
        root_id: &str,
        old_rel: &str,
        new_rel: &str,
        new_parent: &str,
        new_name: &str,
        extension: Option<String>,
        mime_type: Option<String>,
        is_dir: bool,
    ) -> Result<()> {
        let now = nexus_common::time::now_ms();
        let (from, to) = subtree_range(old_rel);
        let mut tx = self.begin_write().await?;
        if !new_rel.eq_ignore_ascii_case(old_rel) {
            // Nothing was there on the disk: what the index still has there
            // is left over from an earlier file.
            let (new_from, new_to) = subtree_range(new_rel);
            sqlx::query(
                "DELETE FROM files WHERE root_id = ?1 AND relative_path >= ?2 AND relative_path < ?3 \
                 AND NOT (relative_path >= ?4 AND relative_path < ?5)",
            )
            .bind(root_id)
            .bind(new_from)
            .bind(new_to)
            .bind(&from)
            .bind(&to)
            .execute(&mut *tx)
            .await?;
            sqlx::query("DELETE FROM files WHERE root_id = ? AND relative_path = ?")
                .bind(root_id)
                .bind(new_rel)
                .execute(&mut *tx)
                .await?;
        }
        if is_dir {
            let old_len = old_rel.chars().count() as i64;
            sqlx::query(
                "UPDATE files SET \
                    relative_path = ?1 || substr(relative_path, ?2 + 1), \
                    parent_path = ?1 || substr(parent_path, ?2 + 1), \
                    indexed_at = ?6 \
                 WHERE root_id = ?3 AND relative_path >= ?4 AND relative_path < ?5",
            )
            .bind(new_rel)
            .bind(old_len)
            .bind(root_id)
            .bind(&from)
            .bind(&to)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "UPDATE files SET relative_path = ?, parent_path = ?, filename = ?, extension = ?, mime_type = ?, \
                indexed_at = ? \
             WHERE root_id = ? AND relative_path = ?",
        )
        .bind(new_rel)
        .bind(new_parent)
        .bind(new_name)
        .bind(extension)
        .bind(mime_type)
        .bind(now)
        .bind(root_id)
        .bind(old_rel)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        if !new_rel.eq_ignore_ascii_case(old_rel) {
            self.note_gone(root_id, old_rel);
        }
        Ok(())
    }

    /// Re-attaches a previous id to an entry (used when restoring from trash).
    pub async fn set_id_for_path(&self, root_id: &str, rel: &str, id: &str) -> Result<()> {
        sqlx::query("UPDATE files SET id = ? WHERE root_id = ? AND relative_path = ?")
            .bind(id)
            .bind(root_id)
            .bind(rel)
            .execute(&self.writer)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::path_pattern;

    #[test]
    fn a_path_search_becomes_a_like_pattern() {
        assert_eq!(path_pattern("report"), None, "no slash: a search by name");
        assert_eq!(path_pattern("/"), None);
        assert_eq!(path_pattern("Photos/2024").as_deref(), Some("%Photos/2024%"));
        assert_eq!(path_pattern(r"Main\Documents\inv").as_deref(), Some("%Main/Documents/inv%"));
        assert_eq!(path_pattern("/docs/").as_deref(), Some("%docs%"));
        assert_eq!(path_pattern("2024/*.jpg").as_deref(), Some("%2024/%.jpg%"));
        assert_eq!(path_pattern("a/b?c").as_deref(), Some("%a/b_c%"));
        assert_eq!(path_pattern("50%_off/x").as_deref(), Some(r"%50\%\_off/x%"));
    }
}

#[cfg(test)]
mod index_tests {
    use super::*;

    async fn database() -> Database {
        let db = Database::open_in_memory().await.unwrap();
        sqlx::query("PRAGMA foreign_keys = OFF").execute(&db.pool).await.unwrap();
        sqlx::query(
            "INSERT INTO storage_roots (id, device_id, name, absolute_path, root_type, created_at) \
             VALUES ('r', 'd', 'Root', 'C:/root', 'existing', 0)",
        )
        .execute(&db.pool)
        .await
        .unwrap();
        db
    }

    fn entry(path: &str, is_dir: bool, size: i64) -> NewEntry {
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        NewEntry {
            relative_path: path.into(),
            parent_path: parent.into(),
            filename: name.into(),
            is_dir,
            extension: None,
            mime_type: None,
            size,
            created_at: Some(1),
            modified_at: Some(size),
        }
    }

    async fn paths(db: &Database) -> Vec<(String, i64)> {
        sqlx::query_as("SELECT relative_path, indexed_at FROM files ORDER BY relative_path").fetch_all(&db.pool).await.unwrap()
    }

    #[tokio::test]
    async fn a_scan_writes_only_what_changed_and_drops_what_is_gone() {
        let db = database().await;
        let all = [entry("a", true, 0), entry("a/same", false, 1), entry("a/changed", false, 1), entry("a/gone", false, 1), entry("a0", false, 1)];
        db.upsert_entries("r", &all, 10).await.unwrap();
        let id = db.get_file_by_path("r", "a/changed").await.unwrap().unwrap().id;

        let (walk, mut seen) = (db.start_walk("r"), SeenRows::default());
        // Moved away after the walk had seen it: not to be brought back.
        db.delete_subtree("r", "left").await.unwrap();
        let now = [entry("a", true, 0), entry("a/same", false, 1), entry("a/changed", false, 2), entry("a/new", true, 0), entry("left/x", false, 1)];
        let folders = db.take_in("r", &now, 20, 20, &walk, &mut seen).await.unwrap();
        assert_eq!(folders, ["a/new"]);
        // Added by someone else during the walk: to be kept.
        db.upsert_entries("r", &[entry("a/during", false, 1)], 21).await.unwrap();
        assert_eq!(db.remove_unseen("r", Scope::Beneath("A"), 20, &seen).await.unwrap(), 1);
        let left = [("a", 10), ("a/changed", 20), ("a/during", 21), ("a/new", 20), ("a/same", 10), ("a0", 10)];
        assert_eq!(paths(&db).await, left.map(|(p, t)| (p.to_string(), t)));
        assert_eq!(db.get_file_by_path("r", "a/changed").await.unwrap().unwrap().id, id, "the id stays");
        assert_eq!(db.remove_unseen("r", Scope::Root, 20, &seen).await.unwrap(), 1, "a0");
        // Added while the rest is being removed, or with the clock years ahead.
        let soon = nexus_common::time::now_ms() + 5_000;
        db.upsert_entries("r", &[entry("a/soon", false, 1)], soon).await.unwrap();
        db.upsert_entries("r", &[entry("a/wrong clock", false, 1)], soon * 2).await.unwrap();
        assert_eq!(db.remove_unseen("r", Scope::Root, 20, &seen).await.unwrap(), 1);
        assert!(db.get_file_by_path("r", "a/soon").await.unwrap().is_some());
    }

    #[tokio::test]
    async fn looking_directly_in_a_folder_removes_whole_folders_that_are_gone() {
        let db = database().await;
        let all = [entry("a", true, 0), entry("a/b", true, 0), entry("a/b/c", false, 1), entry("a/d", true, 0), entry("a/d/e", false, 1)];
        db.upsert_entries("r", &all, 10).await.unwrap();
        let (walk, mut seen) = (db.start_walk("r"), SeenRows::default());
        db.take_in("r", &[entry("a/d", true, 0)], 20, 20, &walk, &mut seen).await.unwrap();
        db.remove_unseen("r", Scope::Directly("a"), 20, &seen).await.unwrap();
        assert_eq!(paths(&db).await.into_iter().map(|p| p.0).collect::<Vec<_>>(), ["a", "a/d", "a/d/e"]);
    }

    #[tokio::test]
    async fn a_move_replaces_what_the_index_wrongly_has_there() {
        let db = database().await;
        let all = [entry("a", true, 0), entry("a/%x", false, 1), entry("a.txt", false, 1), entry("b", true, 0), entry("b/old", false, 1), entry("b2", false, 1)];
        db.upsert_entries("r", &all, 10).await.unwrap();
        let id = db.get_file_by_path("r", "a/%x").await.unwrap().unwrap().id;
        db.move_entry("r", "a", "B", "", "B", None, None, true).await.unwrap();
        assert_eq!(paths(&db).await.into_iter().map(|p| p.0).collect::<Vec<_>>(), ["a.txt", "B", "B/%x", "b2"]);
        assert_eq!(db.get_file(&id).await.unwrap().parent_path, "B");
        assert!(db.get_file(&id).await.unwrap().indexed_at > 10, "a scan under way must not drop it");
        // Only the case: the same rows, nothing removed.
        db.move_entry("r", "B", "b", "", "b", None, None, true).await.unwrap();
        assert_eq!(db.get_file(&id).await.unwrap().relative_path, "b/%x");
    }

    #[tokio::test]
    async fn searches_count_only_what_may_be_seen() {
        let db = database().await;
        let mut all: Vec<_> = (0..50).map(|i| entry(&format!("others/note {i}"), false, 1000 + i)).collect();
        all.extend([entry("mine", true, 0), entry("mine/note", false, 1), entry("mine too/note", false, 1)]);
        db.upsert_entries("r", &all, 10).await.unwrap();
        let visible = Visible { folders: vec![("r".into(), "Mine".into())], ..Default::default() };
        let f = SearchFilter { query: "note".into(), visible: Some(visible.clone()), ..Default::default() };
        let found = db.search(&f, 0, 5).await.unwrap();
        assert_eq!(found.iter().map(|f| f.relative_path.as_str()).collect::<Vec<_>>(), ["mine/note"]);
        assert_eq!(db.recent_files(Some(&visible), 0, 5).await.unwrap().len(), 1);
        assert_eq!(db.recent_files(Some(&Visible::default()), 0, 5).await.unwrap().len(), 0);
        assert_eq!(db.recent_files(None, 0, 5).await.unwrap().len(), 5);
    }
}
