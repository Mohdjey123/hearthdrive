//! Text read from inside documents, and tags on files.

use crate::Database;
use crate::files::FILE_COLUMNS;
use nexus_common::Result;
use nexus_common::types::FileEntry;
use serde::Serialize;
use sqlx::{QueryBuilder, Sqlite};

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct FileTag {
    pub tag: String,
    /// Given by HearthDrive from what the document says, not by a person.
    pub auto: bool,
    pub added_by: String,
    pub added_at: i64,
}

/// What was read from one file, to keep with [`Database::save_doc_reads`].
#[derive(Debug, Clone)]
pub struct DocRead {
    pub file: FileEntry,
    pub method: String,
    pub text: String,
    pub error: Option<String>,
    /// Tags found in the text, replacing the ones found earlier; `None`
    /// leaves the file's tags alone.
    pub tags: Option<Vec<String>>,
    /// Date, sender and amount found in a document.
    pub found: Option<DocFound>,
}

#[derive(Debug, Clone, Default)]
pub struct DocFound {
    pub date: Option<String>,
    pub sender: Option<String>,
    pub amount: Option<String>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct TagCount {
    pub tag: String,
    pub files: i64,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct DocState {
    pub method: Option<String>,
    pub chars: i64,
    pub read_at: i64,
    pub error: Option<String>,
}

/// Extensions that are documents whatever they say.
pub const DOCUMENT_EXTENSIONS: &[&str] = &["pdf", "doc", "docx", "odt", "rtf", "xls", "xlsx", "ods", "ppt", "pptx", "odp"];
/// Tags that make a picture a document (a photo of a receipt, say).
pub const DOCUMENT_TAGS: &[&str] =
    &["invoice", "receipt", "contract", "bank statement", "tax", "payslip", "insurance", "medical", "utility"];

/// A document's details: what was found in its text and what people typed.
#[derive(Debug, Clone, Default, Serialize, sqlx::FromRow)]
pub struct DocMeta {
    pub found_date: Option<String>,
    pub found_sender: Option<String>,
    pub found_amount: Option<String>,
    pub title: Option<String>,
    pub doc_date: Option<String>,
    pub sender: Option<String>,
    pub amount: Option<String>,
    pub note: Option<String>,
    pub edited_by: Option<String>,
    pub edited_at: Option<i64>,
}

/// What people can set on a document; `None` clears a value.
#[derive(Debug, Clone, Default)]
pub struct DocEdit {
    pub title: Option<String>,
    pub doc_date: Option<String>,
    pub sender: Option<String>,
    pub amount: Option<String>,
    pub note: Option<String>,
}

/// One document in a list: the file and the details to show.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct DocRow {
    #[sqlx(flatten)]
    #[serde(flatten)]
    pub file: FileEntry,
    pub title: Option<String>,
    /// Typed, else found in the text (`YYYY-MM-DD`).
    pub doc_date: Option<String>,
    pub sender: Option<String>,
    pub amount: Option<String>,
    pub has_note: bool,
    /// Tags separated by `|`.
    pub tags: Option<String>,
    pub method: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct DocFilter {
    /// Only these storage locations (`None`: all).
    pub roots: Option<Vec<String>>,
    /// Words in the document's text, name, title, sender or note.
    pub query: Option<String>,
    pub tag: Option<String>,
    /// `YYYY`.
    pub year: Option<String>,
    pub sender: Option<String>,
    /// Only what this person may see (`None`: everything).
    pub visible: Option<crate::Visible>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Count {
    pub value: String,
    pub count: i64,
}

/// A document's date: typed, found, or else the file's own.
const DOC_DATE: &str = "COALESCE(dm.doc_date, dm.found_date, date(f.modified_at / 1000, 'unixepoch'))";

impl Database {
    fn document_query(&self, select: &str, f: &DocFilter) -> QueryBuilder<Sqlite> {
        self.document_query_joined(select, "", f)
    }

    fn document_query_joined(&self, select: &str, join: &str, f: &DocFilter) -> QueryBuilder<Sqlite> {
        let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(format!(
            "SELECT {select} FROM files f LEFT JOIN doc_meta dm ON dm.file_id = f.id \
             LEFT JOIN doc_state ds ON ds.file_id = f.id{join} WHERE f.is_dir = 0 AND f.id IN ("
        ));
        // Documents by their kind or by a tag, each found through its index.
        // Written as "kind OR tag" it read every file instead: seconds per
        // page with many people at once.
        q.push("SELECT id FROM files WHERE is_dir = 0 AND lower(extension) IN (");
        let mut sep = q.separated(", ");
        for e in DOCUMENT_EXTENSIONS {
            sep.push_bind(*e);
        }
        sep.push_unseparated(") UNION SELECT file_id FROM file_tags WHERE tag IN (");
        let mut sep = q.separated(", ");
        for t in DOCUMENT_TAGS {
            sep.push_bind(*t);
        }
        sep.push_unseparated("))");
        if let Some(roots) = &f.roots {
            if roots.is_empty() {
                q.push(" AND 0");
            } else {
                q.push(" AND f.root_id IN (");
                let mut sep = q.separated(", ");
                for r in roots {
                    sep.push_bind(r.clone());
                }
                sep.push_unseparated(")");
            }
        }
        if let Some(visible) = &f.visible {
            visible.push_for(&mut q, "f.");
        }
        if let Some(text) = f.query.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            let like = format!("%{}%", text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
            q.push(" AND (f.id IN (SELECT file_id FROM doc_text WHERE doc_text MATCH ")
                .push_bind(crate::files::fts_query(text))
                .push(")");
            for col in ["f.filename", "dm.title", "COALESCE(dm.sender, dm.found_sender)", "dm.note"] {
                q.push(format!(" OR {col} LIKE ")).push_bind(like.clone()).push(" ESCAPE '\\'");
            }
            q.push(")");
        }
        if let Some(tag) = &f.tag {
            q.push(" AND f.id IN (SELECT file_id FROM file_tags WHERE tag = ").push_bind(tag.clone()).push(")");
        }
        if let Some(year) = &f.year {
            q.push(format!(" AND substr({DOC_DATE}, 1, 4) = ")).push_bind(year.clone());
        }
        if let Some(sender) = &f.sender {
            q.push(" AND COALESCE(dm.sender, dm.found_sender) = ").push_bind(sender.clone());
        }
        q
    }

    /// Documents, newest first by their date.
    pub async fn documents(&self, f: &DocFilter, offset: i64, limit: i64) -> Result<Vec<DocRow>> {
        let cols = FILE_COLUMNS.split(',').map(|c| format!("f.{}", c.trim())).collect::<Vec<_>>().join(", ");
        let select = format!(
            "{cols}, dm.title, {DOC_DATE} AS doc_date, COALESCE(dm.sender, dm.found_sender) AS sender, \
             COALESCE(dm.amount, dm.found_amount) AS amount, (dm.note IS NOT NULL AND dm.note != '') AS has_note, \
             (SELECT group_concat(tag, '|') FROM file_tags t WHERE t.file_id = f.id) AS tags, ds.method"
        );
        let mut q = self.document_query(&select, f);
        q.push(format!(" ORDER BY {DOC_DATE} DESC, f.filename LIMIT "))
            .push_bind(limit)
            .push(" OFFSET ")
            .push_bind(offset);
        Ok(q.build_query_as::<DocRow>().fetch_all(&self.pool).await?)
    }

    /// How many documents there are per year, per sender and per tag, for filters.
    pub async fn document_counts(&self, f: &DocFilter) -> Result<(Vec<Count>, Vec<Count>, Vec<Count>)> {
        let base = DocFilter { year: None, sender: None, tag: None, ..f.clone() };
        let mut q = self.document_query(&format!("substr({DOC_DATE}, 1, 4) AS value, COUNT(*) AS count"), &base);
        q.push(" GROUP BY value ORDER BY value DESC");
        let years = q.build_query_as::<Count>().fetch_all(&self.pool).await?;
        let mut q = self.document_query("COALESCE(dm.sender, dm.found_sender) AS value, COUNT(*) AS count", &base);
        q.push(" AND COALESCE(dm.sender, dm.found_sender) IS NOT NULL GROUP BY value ORDER BY count DESC, value LIMIT 30");
        let senders = q.build_query_as::<Count>().fetch_all(&self.pool).await?;
        let mut q = self.document_query_joined(
            "t.tag AS value, COUNT(DISTINCT f.id) AS count",
            " JOIN file_tags t ON t.file_id = f.id",
            &base,
        );
        q.push(" GROUP BY t.tag COLLATE NOCASE ORDER BY count DESC, t.tag LIMIT 40");
        let tags = q.build_query_as::<Count>().fetch_all(&self.pool).await?;
        Ok((years, senders, tags))
    }

    pub async fn doc_meta(&self, file_id: &str) -> Result<Option<DocMeta>> {
        Ok(sqlx::query_as::<_, DocMeta>(
            "SELECT found_date, found_sender, found_amount, title, doc_date, sender, amount, note, edited_by, edited_at \
             FROM doc_meta WHERE file_id = ?",
        )
        .bind(file_id)
        .fetch_optional(&self.pool)
        .await?)
    }

    /// Keeps what was found in a document's text, leaving what people typed.
    pub async fn save_doc_found(
        &self,
        file: &FileEntry,
        date: Option<&str>,
        sender: Option<&str>,
        amount: Option<&str>,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO doc_meta (file_id, root_id, found_date, found_sender, found_amount) VALUES (?, ?, ?, ?, ?) \
             ON CONFLICT (file_id) DO UPDATE SET found_date = excluded.found_date, found_sender = excluded.found_sender, \
             found_amount = excluded.found_amount",
        )
        .bind(&file.id)
        .bind(&file.root_id)
        .bind(date)
        .bind(sender)
        .bind(amount)
        .execute(&self.writer)
        .await?;
        Ok(())
    }

    /// Sets what people typed about a document.
    pub async fn set_doc_meta(&self, file: &FileEntry, e: &DocEdit, by: &str, at: i64) -> Result<()> {
        sqlx::query(
            "INSERT INTO doc_meta (file_id, root_id, title, doc_date, sender, amount, note, edited_by, edited_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT (file_id) DO UPDATE SET title = excluded.title, \
             doc_date = excluded.doc_date, sender = excluded.sender, amount = excluded.amount, note = excluded.note, \
             edited_by = excluded.edited_by, edited_at = excluded.edited_at",
        )
        .bind(&file.id)
        .bind(&file.root_id)
        .bind(&e.title)
        .bind(&e.doc_date)
        .bind(&e.sender)
        .bind(&e.amount)
        .bind(&e.note)
        .bind(by)
        .bind(at)
        .execute(&self.writer)
        .await?;
        Ok(())
    }

    /// Documents read before their date, sender and amount were looked for,
    /// with their text.
    pub async fn doc_meta_todo(&self, limit: i64) -> Result<Vec<(FileEntry, String)>> {
        let cols = FILE_COLUMNS.split(',').map(|c| format!("f.{}", c.trim())).collect::<Vec<_>>().join(", ");
        let mut q = self.document_query(&format!("{cols}"), &DocFilter::default());
        q.push(" AND ds.chars > 0 AND dm.file_id IS NULL LIMIT ").push_bind(limit);
        let files = q.build_query_as::<FileEntry>().fetch_all(&self.pool).await?;
        let mut out = Vec::with_capacity(files.len());
        for f in files {
            let body = sqlx::query_scalar::<_, String>(
                "SELECT body FROM doc_text WHERE rowid = (SELECT row FROM doc_text_rows WHERE file_id = ?)",
            )
                .bind(&f.id)
                .fetch_optional(&self.pool)
                .await?
                .unwrap_or_default();
            out.push((f, body));
        }
        Ok(out)
    }

    /// Whether a file counts as a document (for the Documents page).
    pub async fn is_document(&self, file_id: &str) -> Result<bool> {
        let mut q = self.document_query("COUNT(*)", &DocFilter::default());
        q.push(" AND f.id = ").push_bind(file_id.to_string());
        Ok(q.build_query_scalar::<i64>().fetch_one(&self.pool).await? > 0)
    }

    /// Documents of these extensions not read yet, or changed since.
    pub async fn doc_todo(&self, extensions: &[&str], limit: i64) -> Result<Vec<FileEntry>> {
        let cols = FILE_COLUMNS.split(',').map(|c| format!("f.{}", c.trim())).collect::<Vec<_>>().join(", ");
        let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(format!(
            "SELECT {cols} FROM files f LEFT JOIN doc_state d ON d.file_id = f.id \
             WHERE f.is_dir = 0 AND f.availability = 'online' AND (d.file_id IS NULL OR d.modified_at IS NOT f.modified_at) \
             AND lower(f.extension) IN ("
        ));
        let mut sep = q.separated(", ");
        for e in extensions {
            sep.push_bind(e.to_string());
        }
        sep.push_unseparated(")");
        q.push(" ORDER BY f.modified_at DESC LIMIT ").push_bind(limit);
        Ok(q.build_query_as::<FileEntry>().fetch_all(&self.pool).await?)
    }

    /// Keeps the text read from a file (replacing earlier text).
    pub async fn save_doc_text(
        &self,
        file: &FileEntry,
        method: &str,
        text: &str,
        error: Option<&str>,
        at: i64,
    ) -> Result<()> {
        let read = DocRead { file: file.clone(), method: method.into(), text: text.into(), error: error.map(Into::into), tags: None, found: None };
        self.save_doc_reads(std::slice::from_ref(&read), at).await
    }

    /// Keeps what was read from several files, in one write. Each file
    /// written on its own waited its turn behind everyone's changes, so with
    /// many people at once new text was searchable only minutes later.
    pub async fn save_doc_reads(&self, reads: &[DocRead], at: i64) -> Result<()> {
        if reads.is_empty() {
            return Ok(());
        }
        // Text is found through doc_text_rows: doc_text's file_id is not
        // indexed, so looking it up there reads every document's text. The
        // first statement writes, so the transaction waits for the write
        // lock instead of failing when another write lands in between.
        let mut tx = self.begin_write().await?;
        for r in reads {
            let file = &r.file;
            // Gone, moved or changed since it was read: what was read is not
            // its text (a file renamed while being read failed with "not
            // found", and was never read again). It is read anew instead.
            let here: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM files WHERE id = ? AND relative_path = ? AND modified_at IS ? AND size = ?",
            )
            .bind(&file.id)
            .bind(&file.relative_path)
            .bind(file.modified_at)
            .bind(file.size)
            .fetch_optional(&mut *tx)
            .await?;
            if here.is_none() {
                continue;
            }
            let old = sqlx::query_scalar::<_, i64>("DELETE FROM doc_text_rows WHERE file_id = ? RETURNING row")
                .bind(&file.id)
                .fetch_optional(&mut *tx)
                .await?;
            if let Some(row) = old {
                sqlx::query("DELETE FROM doc_text WHERE rowid = ?").bind(row).execute(&mut *tx).await?;
            }
            if !r.text.trim().is_empty() {
                let row = sqlx::query("INSERT INTO doc_text (file_id, body) VALUES (?, ?)")
                    .bind(&file.id)
                    .bind(&r.text)
                    .execute(&mut *tx)
                    .await?
                    .last_insert_rowid();
                sqlx::query("INSERT INTO doc_text_rows (file_id, row) VALUES (?, ?)")
                    .bind(&file.id)
                    .bind(row)
                    .execute(&mut *tx)
                    .await?;
            }
            sqlx::query(
                "INSERT OR REPLACE INTO doc_state (file_id, root_id, modified_at, method, chars, read_at, error) VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&file.id)
            .bind(&file.root_id)
            .bind(file.modified_at)
            .bind(&r.method)
            .bind(r.text.chars().count() as i64)
            .bind(at)
            .bind(&r.error)
            .execute(&mut *tx)
            .await?;
            if let Some(tags) = &r.tags {
                sqlx::query("DELETE FROM file_tags WHERE file_id = ? AND auto = 1").bind(&file.id).execute(&mut *tx).await?;
                for tag in tags {
                    sqlx::query(
                        "INSERT OR IGNORE INTO file_tags (file_id, root_id, tag, added_by, auto, added_at) VALUES (?, ?, ?, 'nexus', 1, ?)",
                    )
                    .bind(&file.id)
                    .bind(&file.root_id)
                    .bind(tag)
                    .bind(at)
                    .execute(&mut *tx)
                    .await?;
                }
            }
            if let Some(found) = &r.found {
                sqlx::query(
                    "INSERT INTO doc_meta (file_id, root_id, found_date, found_sender, found_amount) VALUES (?, ?, ?, ?, ?) \
                     ON CONFLICT (file_id) DO UPDATE SET found_date = excluded.found_date, found_sender = excluded.found_sender, \
                     found_amount = excluded.found_amount",
                )
                .bind(&file.id)
                .bind(&file.root_id)
                .bind(&found.date)
                .bind(&found.sender)
                .bind(&found.amount)
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }

    /// Which of these files are documents (by their kind or their tags).
    pub async fn which_are_documents(&self, ids: &[String]) -> Result<std::collections::HashSet<String>> {
        let mut out = std::collections::HashSet::new();
        for part in ids.chunks(500) {
            let mut q = self.document_query("f.id", &DocFilter::default());
            q.push(" AND f.id IN (");
            let mut sep = q.separated(", ");
            for id in part {
                sep.push_bind(id.clone());
            }
            sep.push_unseparated(")");
            out.extend(q.build_query_scalar::<String>().fetch_all(&self.pool).await?);
        }
        Ok(out)
    }

    pub async fn doc_state(&self, file_id: &str) -> Result<Option<DocState>> {
        Ok(sqlx::query_as::<_, DocState>("SELECT method, chars, read_at, error FROM doc_state WHERE file_id = ?")
            .bind(file_id)
            .fetch_optional(&self.pool)
            .await?)
    }

    /// The start of a document's text, for showing where a search matched.
    pub async fn doc_snippet(&self, file_id: &str, query: &str) -> Result<Option<String>> {
        Ok(sqlx::query_scalar::<_, String>(
            "SELECT snippet(doc_text, 1, '[', ']', ' … ', 24) FROM doc_text WHERE doc_text MATCH ? \
             AND rowid = (SELECT row FROM doc_text_rows WHERE file_id = ?)",
        )
        .bind(crate::files::fts_query(query))
        .bind(file_id)
        .fetch_optional(&self.pool)
        .await
        .unwrap_or(None))
    }

    pub async fn file_tags(&self, file_id: &str) -> Result<Vec<FileTag>> {
        Ok(sqlx::query_as::<_, FileTag>(
            "SELECT tag, auto, added_by, added_at FROM file_tags WHERE file_id = ? ORDER BY auto, tag COLLATE NOCASE",
        )
        .bind(file_id)
        .fetch_all(&self.pool)
        .await?)
    }

    /// Replaces the tags people gave a file (`auto` false) or the ones HearthDrive
    /// gave it (`auto` true).
    pub async fn set_file_tags(&self, file: &FileEntry, tags: &[String], auto: bool, by: &str, at: i64) -> Result<()> {
        let mut tx = self.begin_write().await?;
        sqlx::query("DELETE FROM file_tags WHERE file_id = ? AND auto = ?")
            .bind(&file.id)
            .bind(auto)
            .execute(&mut *tx)
            .await?;
        for tag in tags {
            sqlx::query(
                "INSERT OR IGNORE INTO file_tags (file_id, root_id, tag, added_by, auto, added_at) VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(&file.id)
            .bind(&file.root_id)
            .bind(tag)
            .bind(by)
            .bind(auto)
            .bind(at)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Adds tags to a file, keeping the ones it has. They stay when the
    /// document is read again (unlike the tags it gets from its text).
    pub async fn add_file_tags(&self, file: &FileEntry, tags: &[String], by: &str, at: i64) -> Result<()> {
        for tag in tags {
            sqlx::query(
                "INSERT OR IGNORE INTO file_tags (file_id, root_id, tag, added_by, auto, added_at) VALUES (?, ?, ?, ?, 0, ?)",
            )
            .bind(&file.id)
            .bind(&file.root_id)
            .bind(tag)
            .bind(by)
            .bind(at)
            .execute(&self.writer)
            .await?;
        }
        Ok(())
    }

    /// Every tag in use, most used first (only in `roots`, if given).
    pub async fn all_tags(&self, roots: Option<&[String]>) -> Result<Vec<TagCount>> {
        let mut q: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT tag, COUNT(DISTINCT file_id) AS files FROM file_tags WHERE 1 = 1");
        if let Some(roots) = roots {
            if roots.is_empty() {
                return Ok(Vec::new());
            }
            q.push(" AND root_id IN (");
            let mut sep = q.separated(", ");
            for r in roots {
                sep.push_bind(r.clone());
            }
            sep.push_unseparated(")");
        }
        q.push(" GROUP BY tag COLLATE NOCASE ORDER BY files DESC, tag LIMIT 500");
        Ok(q.build_query_as::<TagCount>().fetch_all(&self.pool).await?)
    }
}

#[cfg(test)]
mod tests {
    use crate::{Database, DocRead};

    async fn count(db: &Database, sql: &'static str) -> i64 {
        sqlx::query_scalar::<_, i64>(sql).fetch_one(db.pool()).await.unwrap()
    }

    #[tokio::test]
    async fn document_text_is_replaced_and_removed_by_file() {
        let db = Database::open_in_memory().await.unwrap();
        sqlx::query("PRAGMA foreign_keys = OFF").execute(db.pool()).await.unwrap();
        sqlx::query(
            "INSERT INTO storage_roots (id, device_id, name, absolute_path, root_type, created_at) \
             VALUES ('r', 'd', 'Root', 'C:/root', 'existing', 0)",
        )
        .execute(db.pool())
        .await
        .unwrap();
        for id in ["a", "b"] {
            sqlx::query(
                "INSERT INTO files (id, root_id, relative_path, parent_path, filename, extension, modified_at, indexed_at) \
                 VALUES (?, 'r', ?, '', ?, 'pdf', 1, 0)",
            )
            .bind(id)
            .bind(format!("{id}.pdf"))
            .bind(format!("{id}.pdf"))
            .execute(db.pool())
            .await
            .unwrap();
        }
        sqlx::query("PRAGMA foreign_keys = ON").execute(db.pool()).await.unwrap();
        let a = db.get_file("a").await.unwrap();
        let b = db.get_file("b").await.unwrap();

        db.save_doc_text(&a, "pdf", "quarterly numbers", None, 1).await.unwrap();
        db.save_doc_text(&b, "pdf", "holiday plans", None, 1).await.unwrap();
        assert!(db.doc_snippet("a", "quarterly").await.unwrap().is_some());
        assert!(db.doc_snippet("b", "quarterly").await.unwrap().is_none());

        // Reading a file again replaces its text.
        db.save_doc_text(&a, "pdf", "annual report", None, 2).await.unwrap();
        assert_eq!(count(&db, "SELECT COUNT(*) FROM doc_text WHERE file_id = 'a'").await, 1);
        assert!(db.doc_snippet("a", "quarterly").await.unwrap().is_none());
        assert!(db.doc_snippet("a", "annual").await.unwrap().is_some());
        let todo = db.doc_meta_todo(10).await.unwrap();
        assert!(todo.iter().any(|(f, body)| f.id == "a" && body == "annual report"));

        // No text leaves nothing behind.
        db.save_doc_text(&a, "none", "  ", None, 3).await.unwrap();
        assert_eq!(count(&db, "SELECT COUNT(*) FROM doc_text WHERE file_id = 'a'").await, 0);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM doc_text_rows WHERE file_id = 'a'").await, 0);

        // Removing a file removes its text, and only its text.
        db.save_doc_text(&a, "pdf", "annual report", None, 4).await.unwrap();
        sqlx::query("DELETE FROM files WHERE id = 'a'").execute(db.pool()).await.unwrap();
        assert_eq!(count(&db, "SELECT COUNT(*) FROM doc_text WHERE file_id = 'a'").await, 0);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM doc_text_rows").await, 1);
        assert!(db.doc_snippet("b", "holiday").await.unwrap().is_some());
    }

    #[tokio::test]
    async fn text_read_before_a_rename_is_read_again() {
        let db = Database::open_in_memory().await.unwrap();
        sqlx::query("PRAGMA foreign_keys = OFF").execute(db.pool()).await.unwrap();
        sqlx::query(
            "INSERT INTO storage_roots (id, device_id, name, absolute_path, root_type, created_at) \
             VALUES ('r', 'd', 'Root', 'C:/root', 'existing', 0)",
        )
        .execute(db.pool())
        .await
        .unwrap();
        for id in ["a", "b"] {
            sqlx::query(
                "INSERT INTO files (id, root_id, relative_path, parent_path, filename, extension, modified_at, indexed_at) \
                 VALUES (?, 'r', ?, '', ?, 'txt', 1, 0)",
            )
            .bind(id)
            .bind(format!("{id}.txt"))
            .bind(format!("{id}.txt"))
            .execute(db.pool())
            .await
            .unwrap();
        }
        sqlx::query("PRAGMA foreign_keys = ON").execute(db.pool()).await.unwrap();
        let todo = db.doc_todo(&["txt"], 10).await.unwrap();
        assert_eq!(todo.len(), 2);
        // "a" is renamed while it is being read, so reading it failed.
        sqlx::query("UPDATE files SET relative_path = 'c.txt', filename = 'c.txt' WHERE id = 'a'").execute(db.pool()).await.unwrap();
        let reads: Vec<DocRead> = todo
            .into_iter()
            .map(|file| {
                let gone = file.id == "a";
                DocRead {
                    text: if gone { String::new() } else { "garden plans".into() },
                    error: gone.then(|| "The system cannot find the file specified. (os error 2)".into()),
                    method: "text".into(),
                    tags: Some(vec!["plans".into()]),
                    found: None,
                    file,
                }
            })
            .collect();
        db.save_doc_reads(&reads, 5).await.unwrap();
        // "b" is kept, with its tags; "a" is to be read again, under its new name.
        assert!(db.doc_snippet("b", "garden").await.unwrap().is_some());
        assert_eq!(count(&db, "SELECT COUNT(*) FROM file_tags WHERE file_id = 'b' AND auto = 1").await, 1);
        let again = db.doc_todo(&["txt"], 10).await.unwrap();
        assert_eq!(again.iter().map(|f| f.relative_path.as_str()).collect::<Vec<_>>(), ["c.txt"]);
    }

    #[tokio::test]
    async fn documents_and_their_counts_are_only_what_may_be_seen() {
        let db = Database::open_in_memory().await.unwrap();
        sqlx::query("PRAGMA foreign_keys = OFF").execute(db.pool()).await.unwrap();
        sqlx::query(
            "INSERT INTO storage_roots (id, device_id, name, absolute_path, root_type, created_at) \
             VALUES ('r', 'd', 'Root', 'C:/root', 'existing', 0)",
        )
        .execute(db.pool())
        .await
        .unwrap();
        // Shared is theirs to read, Shared/Drop only takes new files, and
        // Shared/Drop/Open is theirs to read again.
        for (id, path, sender) in [
            ("a", "Shared/a.pdf", "Bank"),
            ("b", "Shared/Drop/b.pdf", "Doctor"),
            ("c", "Shared/Drop/Open/c.pdf", "School"),
            ("d", "Other/d.pdf", "Lawyer"),
            ("e", "shared/e.pdf", "Bank"),
        ] {
            let (parent, name) = path.rsplit_once('/').unwrap();
            sqlx::query(
                "INSERT INTO files (id, root_id, relative_path, parent_path, filename, extension, modified_at, indexed_at) \
                 VALUES (?, 'r', ?, ?, ?, 'pdf', 1, 0)",
            )
            .bind(id)
            .bind(path)
            .bind(parent)
            .bind(name)
            .execute(db.pool())
            .await
            .unwrap();
            sqlx::query("INSERT INTO doc_meta (file_id, root_id, found_sender) VALUES (?, 'r', ?)")
                .bind(id)
                .bind(sender)
                .execute(db.pool())
                .await
                .unwrap();
        }
        let visible = crate::Visible {
            roots: vec![],
            folders: vec![("r".into(), "Shared".into()), ("r".into(), "Shared/Drop/Open".into())],
            closed: vec![("r".into(), "Shared/Drop".into())],
        };
        let f = super::DocFilter { visible: Some(visible), ..Default::default() };
        let mut ids: Vec<_> = db.documents(&f, 0, 50).await.unwrap().into_iter().map(|d| d.file.id).collect();
        ids.sort();
        assert_eq!(ids, ["a", "c", "e"]);
        let (years, senders, _) = db.document_counts(&f).await.unwrap();
        assert_eq!(years.iter().map(|y| y.count).sum::<i64>(), 3);
        let senders: Vec<_> = senders.iter().map(|c| (c.value.as_str(), c.count)).collect();
        assert_eq!(senders, [("Bank", 2), ("School", 1)]);
        // Everyone else sees all five.
        let (years, ..) = db.document_counts(&super::DocFilter::default()).await.unwrap();
        assert_eq!(years.iter().map(|y| y.count).sum::<i64>(), 5);
    }
}
