use crate::Database;
use nexus_common::types::ActivityEntry;
use nexus_common::{Result, new_id, time::now_ms};
use sqlx::{AssertSqlSafe, QueryBuilder, Sqlite};

/// Who did it: the account, the name kept with the entry, or the device.
const WHO: &str = "COALESCE(a.actor, u.username, CASE WHEN d.is_local = 0 THEN d.name END)";
const FROM: &str = "FROM activity_log a LEFT JOIN users u ON u.id = a.user_id LEFT JOIN devices d ON d.id = a.device_id";

/// Actions about signing in, accounts and devices: for owners and
/// administrators.
const SECURITY: &[&str] = &["auth.", "user.", "device.", "devices.", "pairing.", "setup.", "token.", "group.", "backup.key_shown"];

/// Whose entries someone may see, when not everyone's.
#[derive(Debug, Clone)]
pub enum OnlyBy {
    /// An account here.
    User(String),
    /// Someone on a paired device, by the name kept with the entry.
    Device { id: String, actor: String },
}

/// What to look for in the history. Newest first, `limit` at a time.
#[derive(Debug, Clone, Default)]
pub struct ActivityFilter {
    /// Words in what it is about or who did it.
    pub text: Option<String>,
    /// Actions to count as a match for the words too (what the app calls
    /// them is not known here).
    pub or_actions: Vec<String>,
    /// Only actions starting with one of these.
    pub kinds: Vec<String>,
    pub from: Option<i64>,
    pub until: Option<i64>,
    /// Go on after this entry (its time and id).
    pub after: Option<(i64, String)>,
    pub only_by: Option<OnlyBy>,
    /// Then others' entries as well, except about signing in, accounts and
    /// devices.
    pub others_files: bool,
    pub limit: i64,
}

fn like(text: &str) -> String {
    text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

impl Database {
    pub async fn log_activity(
        &self,
        action: &str,
        resource: Option<&str>,
        user_id: Option<&str>,
        device_id: Option<&str>,
    ) -> Result<()> {
        self.log_activity_by(action, resource, user_id, device_id, None).await
    }

    /// With the name of someone who has no account here.
    pub async fn log_activity_by(
        &self,
        action: &str,
        resource: Option<&str>,
        user_id: Option<&str>,
        device_id: Option<&str>,
        actor: Option<&str>,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO activity_log (id, device_id, user_id, action, resource, timestamp, actor) VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new_id())
        .bind(device_id)
        .bind(user_id)
        .bind(action)
        .bind(resource)
        .bind(now_ms())
        .bind(actor)
        .execute(&self.writer)
        .await?;
        Ok(())
    }

    pub async fn recent_activity(&self, limit: i64) -> Result<Vec<ActivityEntry>> {
        Ok(sqlx::query_as::<_, ActivityEntry>(AssertSqlSafe(format!(
            "SELECT a.id, a.action, a.resource, {WHO} AS username, a.timestamp {FROM} ORDER BY a.timestamp DESC LIMIT ?"
        )))
        .bind(limit)
        .fetch_all(&self.pool)
        .await?)
    }

    /// The history, searched.
    pub async fn find_activity(&self, f: &ActivityFilter) -> Result<Vec<ActivityEntry>> {
        let mut q: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT a.id, a.action, a.resource, ");
        q.push(WHO).push(" AS username, a.timestamp ").push(FROM).push(" WHERE 1 = 1");
        for word in f.text.as_deref().unwrap_or_default().split_whitespace() {
            let word = format!("%{}%", like(word));
            q.push(" AND (a.resource LIKE ").push_bind(word.clone()).push(" ESCAPE '\\' OR ").push(WHO).push(" LIKE ").push_bind(word);
            q.push(" ESCAPE '\\'");
            if !f.or_actions.is_empty() {
                q.push(" OR a.action IN (");
                let mut list = q.separated(", ");
                for a in &f.or_actions {
                    list.push_bind(a.clone());
                }
                q.push(")");
            }
            q.push(")");
        }
        if !f.kinds.is_empty() {
            q.push(" AND (0 = 1");
            for k in &f.kinds {
                q.push(" OR a.action LIKE ").push_bind(format!("{}%", like(k))).push(" ESCAPE '\\'");
            }
            q.push(")");
        }
        if let Some(t) = f.from {
            q.push(" AND a.timestamp >= ").push_bind(t);
        }
        if let Some(t) = f.until {
            q.push(" AND a.timestamp < ").push_bind(t);
        }
        if let Some((t, id)) = &f.after {
            q.push(" AND (a.timestamp, a.id) < (").push_bind(*t).push(", ").push_bind(id.clone()).push(")");
        }
        if let Some(by) = &f.only_by {
            match by {
                OnlyBy::User(id) => q.push(" AND ((a.user_id = ").push_bind(id.clone()),
                OnlyBy::Device { id, actor } => {
                    q.push(" AND ((a.device_id = ").push_bind(id.clone()).push(" AND a.actor = ").push_bind(actor.clone())
                }
            };
            q.push(")");
            if f.others_files {
                q.push(" OR NOT (0 = 1");
                for prefix in SECURITY {
                    q.push(" OR a.action LIKE ").push_bind(format!("{}%", like(prefix))).push(" ESCAPE '\\'");
                }
                q.push(")");
            }
            q.push(")");
        }
        q.push(" ORDER BY a.timestamp DESC, a.id DESC LIMIT ").push_bind(f.limit);
        Ok(q.build_query_as::<ActivityEntry>().fetch_all(&self.pool).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_history_is_searched_and_paged() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("nexus.db")).await.unwrap();
        for i in 0..25 {
            db.log_activity("file.trashed", Some(&format!("Work/report {i}.txt")), None, None).await.unwrap();
        }
        db.log_activity_by("comment.added", Some("Work/100%_done.mp4"), None, Some("peer"), Some("anna on Laptop")).await.unwrap();
        // Many at the same moment: none is skipped or told twice.
        sqlx::query("UPDATE activity_log SET timestamp = 5").execute(&db.writer).await.unwrap();
        let mut seen = Vec::new();
        let mut f = ActivityFilter { limit: 7, ..Default::default() };
        loop {
            let page = db.find_activity(&f).await.unwrap();
            let Some(last) = page.last() else { break };
            f.after = Some((last.timestamp, last.id.clone()));
            seen.extend(page.into_iter().map(|e| e.id));
        }
        assert_eq!(seen.len(), 26);
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), 26);

        let find = async |f: ActivityFilter| db.find_activity(&ActivityFilter { limit: 100, ..f }).await.unwrap().len();
        let text = |t: &str| ActivityFilter { text: Some(t.into()), ..Default::default() };
        assert_eq!(find(text("REPORT 1")).await, 12, "1, 10 to 19 and 21");
        assert_eq!(find(text("100%_")).await, 1, "% and _ are only characters");
        assert_eq!(find(text("anna done")).await, 1, "who and what together");
        assert_eq!(find(text("nobody")).await, 0);
        assert_eq!(find(ActivityFilter { or_actions: vec!["comment.added".into()], ..text("commented") }).await, 1);
        assert_eq!(find(ActivityFilter { kinds: vec!["file.".into()], ..Default::default() }).await, 25);
        assert_eq!(find(ActivityFilter { from: Some(6), ..Default::default() }).await, 0);
        assert_eq!(find(ActivityFilter { until: Some(6), ..Default::default() }).await, 26);
        let by = |actor: &str| ActivityFilter { only_by: Some(OnlyBy::Device { id: "peer".into(), actor: actor.into() }), ..Default::default() };
        assert_eq!((find(by("anna on Laptop")).await, find(by("ben on Laptop")).await), (1, 0));
        assert_eq!(find(ActivityFilter { only_by: Some(OnlyBy::User("nobody".into())), ..Default::default() }).await, 0);
        db.log_activity("auth.login", None, None, None).await.unwrap();
        let files = ActivityFilter { others_files: true, ..by("ben on Laptop") };
        assert_eq!(find(files).await, 26, "others' files, but not who signed in");
        db.close().await;
    }
}
