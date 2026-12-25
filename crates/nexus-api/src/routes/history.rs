//! One history of what happened on all devices.
//!
//! Every device keeps its own log (`activity_log`). Asking for the history
//! asks this device and each paired one, as the person asking, and puts
//! their answers in order. Nothing is copied: a device that is off is named
//! in the answer instead, so that it is clear what is missing.
//!
//! Owners and administrators see everything on a device that lets this one
//! manage it. Others see what happened to files, but not who signed in or
//! what changed about accounts and devices; people limited to some storage
//! locations see only what they did themselves.

use super::audit;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::peers::{Acting, Target};
use crate::state::SharedState;
use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, Method, header};
use axum::response::Response;
use nexus_common::time::now_ms;
use nexus_common::types::{ActivityEntry, Role};
use nexus_common::{NexusError, catalog};
use nexus_database::{ActivityFilter, OnlyBy};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Entries asked of a device at a time.
const PAGE: i64 = 500;
/// The longest export.
const MAX_EXPORT: usize = 100_000;
const PEER_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a finished export waits to be fetched, and how many at once.
const EXPORT_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_WAITING: usize = 8;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Search {
    #[serde(default)]
    q: String,
    /// Starts of actions, with commas between: `file.,folder.`
    #[serde(default)]
    kinds: String,
    from: Option<i64>,
    until: Option<i64>,
    /// Go on after this entry.
    after_time: Option<i64>,
    after_id: Option<String>,
    limit: Option<i64>,
    /// Only this device (all of them without it).
    device: Option<String>,
}

/// How much of what happened here someone sees: `all`, `files` (their own
/// entries, and others' except about signing in, accounts and devices) or
/// `own`.
fn sees(user: &AuthUser) -> &'static str {
    match user.role {
        _ if user.is_limited() => "own",
        Role::Owner | Role::Administrator => "all",
        _ => "files",
    }
}

impl Search {
    fn filter(&self, user: &AuthUser) -> Result<ActivityFilter, NexusError> {
        let text: String = self.q.chars().take(200).collect();
        let kinds: Vec<String> = self.kinds.split(',').map(str::trim).filter(|k| !k.is_empty()).map(str::to_string).collect();
        if kinds.len() > 40 || kinds.iter().any(|k| k.len() > 40 || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_')) {
            return Err(NexusError::invalid("Unknown kind of entry"));
        }
        // "Moved" is what people see, `file.moved` what is kept.
        let wanted = text.trim().to_lowercase();
        let or_actions = if wanted.is_empty() {
            vec![]
        } else {
            catalog::actions().iter().filter(|(_, name)| name.to_lowercase().contains(&wanted)).map(|(a, _)| a.clone()).collect()
        };
        let only_by = match (&user.device_id, &user.user_id) {
            _ if sees(user) == "all" => None,
            (Some(id), _) => Some(OnlyBy::Device { id: id.clone(), actor: user.username.clone() }),
            (None, id) => Some(OnlyBy::User(id.clone().unwrap_or_default())),
        };
        Ok(ActivityFilter {
            text: (!text.trim().is_empty()).then_some(text),
            or_actions,
            kinds,
            from: self.from,
            until: self.until,
            after: self.after_time.zip(self.after_id.clone()),
            only_by,
            others_files: sees(user) == "files",
            limit: self.limit.unwrap_or(100).clamp(1, PAGE),
        })
    }

    /// The same search for another device, from `after` on.
    fn query(&self, after: &Option<(i64, String)>, limit: i64) -> String {
        let mut out = format!("limit={limit}");
        let mut add = |key: &str, value: &str| {
            out.push_str(&format!("&{key}={}", percent_encoding::utf8_percent_encode(value, percent_encoding::NON_ALPHANUMERIC)));
        };
        if !self.q.is_empty() {
            add("q", &self.q);
        }
        if !self.kinds.is_empty() {
            add("kinds", &self.kinds);
        }
        for (key, value) in [("from", self.from), ("until", self.until)] {
            if let Some(v) = value {
                add(key, &v.to_string());
            }
        }
        if let Some((time, id)) = after {
            add("after_time", &time.to_string());
            add("after_id", id);
        }
        out
    }
}

/// What one device answers.
#[derive(Serialize, Deserialize)]
pub struct Found {
    entries: Vec<ActivityEntry>,
    /// See [`sees`].
    sees: String,
}

/// `GET /activity/find`: this device's own history, searched. Paired
/// devices ask for it too.
pub async fn find(State(s): State<SharedState>, user: AuthUser, Query(q): Query<Search>) -> ApiResult<Json<Found>> {
    Ok(Json(Found { entries: s.db.find_activity(&q.filter(&user)?).await?, sees: sees(&user).into() }))
}

/// An entry, and the device it is from.
#[derive(Debug, Clone, Serialize)]
pub struct HistoryEntry {
    #[serde(flatten)]
    entry: ActivityEntry,
    device_id: String,
    device: String,
}

/// A device that was asked.
#[derive(Debug, Clone, Serialize)]
pub struct Asked {
    id: String,
    name: String,
    /// `ok`, `offline`, `old` (its HearthDrive cannot be searched yet) or
    /// `refused`.
    state: &'static str,
    /// How much of its history the person asking sees: `all`, `files` or
    /// `own`.
    sees: String,
}

struct Source {
    asked: Asked,
    /// `None` for this device.
    target: Option<Target>,
    got: VecDeque<ActivityEntry>,
    after: Option<(i64, String)>,
    /// Nothing older is left there.
    end: bool,
}

impl Source {
    async fn fill(&mut self, s: &SharedState, user: &AuthUser, q: &Search, page: i64) -> Result<(), ApiError> {
        if self.end || !self.got.is_empty() {
            return Ok(());
        }
        let list = match &self.target {
            None => {
                let mut f = q.filter(user)?;
                f.after = self.after.clone();
                f.limit = page;
                self.asked.sees = sees(user).into();
                s.db.find_activity(&f).await?
            }
            Some(target) => {
                let path = format!("/api/v1/activity/find?{}", q.query(&self.after, page));
                let asked = s
                    .peers
                    .call_limited::<Found>(target, Method::GET, &path, None::<&()>, Some(Acting::of(user)), PEER_TIMEOUT, 8 * 1024 * 1024)
                    .await;
                match asked {
                    Ok((found, _)) => {
                        self.asked.sees = found.sees;
                        found.entries
                    }
                    Err(e) => {
                        self.asked.state = match &e {
                            // Not known there, or not open to devices yet.
                            _ if matches!(e.id().as_str(), "HD-9014" | "HD-1005" | "HD-3015") => "old",
                            NexusError::PermissionDenied(_) => "refused",
                            _ => "offline",
                        };
                        tracing::debug!(device = %target.name, error = %e, "no history from a device");
                        vec![]
                    }
                }
            }
        };
        self.end = (list.len() as i64) < page;
        if let Some(last) = list.last() {
            self.after = Some((last.timestamp, last.id.clone()));
        }
        self.got = list.into();
        Ok(())
    }
}

/// Up to `limit` entries of all devices, newest first, whether there are
/// more, and how each device answered.
async fn gather(s: &SharedState, user: &AuthUser, q: &Search, limit: usize) -> ApiResult<(Vec<HistoryEntry>, bool, Vec<Asked>)> {
    let after = q.after_time.zip(q.after_id.clone());
    let own = s.db.get_device(&s.node.device_id).await?;
    let source = |id: &str, name: &str, target: Option<Target>, state: &'static str| Source {
        asked: Asked { id: id.to_string(), name: name.to_string(), state, sees: String::new() },
        target,
        got: VecDeque::new(),
        after: after.clone(),
        end: state != "ok",
    };
    let mut sources = vec![source(&own.id, &own.name, None, "ok")];
    for d in s.db.list_peer_devices().await? {
        if d.blocked_at.is_some() {
            continue;
        }
        let target = Target::of(&d).ok().filter(|_| d.status == "online");
        let state = if target.is_some() { "ok" } else { "offline" };
        sources.push(source(&d.id, &d.name, target, state));
    }
    if let Some(only) = q.device.as_deref().filter(|d| !d.is_empty()) {
        sources.retain(|x| x.asked.id == only);
        if sources.is_empty() {
            return Err(NexusError::NotFound("Device".into()).into());
        }
    }
    let page = (limit as i64 + 1).clamp(1, PAGE);
    let mut out = Vec::new();
    loop {
        let filled = futures_util::future::join_all(sources.iter_mut().map(|x| x.fill(s, user, q, page))).await;
        filled.into_iter().collect::<Result<Vec<_>, _>>()?;
        // The newest of all, until one device's page is used up.
        loop {
            let newest = (0..sources.len()).filter(|i| !sources[*i].got.is_empty()).max_by(|a, b| {
                let key = |i: usize| sources[i].got.front().map(|e| (e.timestamp, e.id.clone()));
                key(*a).cmp(&key(*b))
            });
            let Some(i) = newest else { break };
            if out.len() == limit {
                return Ok((out, true, sources.into_iter().map(|x| x.asked).collect()));
            }
            let from = &mut sources[i];
            if let Some(entry) = from.got.pop_front() {
                out.push(HistoryEntry { entry, device_id: from.asked.id.clone(), device: from.asked.name.clone() });
            }
            if from.got.is_empty() && !from.end {
                break;
            }
        }
        if sources.iter().all(|x| x.end && x.got.is_empty()) {
            return Ok((out, false, sources.into_iter().map(|x| x.asked).collect()));
        }
    }
}

#[derive(Serialize)]
pub struct HistoryPage {
    entries: Vec<HistoryEntry>,
    more: bool,
    devices: Vec<Asked>,
}

/// `GET /history`: the history of this and all paired devices.
pub async fn list(State(s): State<SharedState>, user: AuthUser, Query(q): Query<Search>) -> ApiResult<Json<HistoryPage>> {
    user.require_person()?;
    let limit = q.limit.unwrap_or(100).clamp(1, PAGE) as usize;
    let (entries, more, devices) = gather(&s, &user, &q, limit).await?;
    Ok(Json(HistoryPage { entries, more, devices }))
}

// ---------------------------------------------------------------------------
// Export

/// Finished exports, fetched once each through an address nobody can guess.
type Waiting = Mutex<HashMap<String, (Instant, &'static str, String)>>;

fn waiting() -> &'static Waiting {
    static WAITING: OnceLock<Waiting> = OnceLock::new();
    WAITING.get_or_init(Waiting::default)
}

fn time_text(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms).map(|t| t.format("%Y-%m-%dT%H:%M:%SZ").to_string()).unwrap_or_default()
}

/// A cell of a CSV file. Spreadsheets run cells that begin like a formula,
/// and file names come from anyone: those get an apostrophe in front.
fn cell(text: &str) -> String {
    let risky = text.trim_start().starts_with(['=', '+', '-', '@']) || text.starts_with(['\t', '\r', '\n']);
    format!("\"{}{}\"", if risky { "'" } else { "" }, text.replace('"', "\"\""))
}

fn name_of(action: &str) -> &str {
    catalog::actions().get(action).map(String::as_str).unwrap_or(action)
}

fn csv(entries: &[HistoryEntry]) -> String {
    // The mark at the start tells Excel that it is UTF-8.
    let mut out = String::from("\u{feff}Time (UTC),Device,Who,What,About,Action\r\n");
    for e in entries {
        let a = &e.entry;
        let row = [
            &time_text(a.timestamp),
            &e.device,
            a.username.as_deref().unwrap_or(""),
            name_of(&a.action),
            a.resource.as_deref().unwrap_or(""),
            &a.action,
        ];
        out.push_str(&row.map(cell).join(","));
        out.push_str("\r\n");
    }
    out
}

#[derive(Deserialize)]
pub struct ExportBody {
    /// `csv` or `json`.
    format: String,
    #[serde(flatten)]
    search: Search,
}

#[derive(Serialize)]
pub struct Exported {
    url: String,
    filename: String,
    entries: usize,
    /// There were more than one export holds.
    cut: bool,
    devices: Vec<Asked>,
}

/// `POST /history/export`: everything the search finds, as a file. Answers
/// with an address to fetch it from, once, within ten minutes.
pub async fn export(State(s): State<SharedState>, user: AuthUser, Json(b): Json<ExportBody>) -> ApiResult<Json<Exported>> {
    user.require_person()?;
    let kind = match b.format.as_str() {
        "csv" => "text/csv; charset=utf-8",
        "json" => "application/json",
        _ => return Err(NexusError::invalid("Choose CSV or JSON").into()),
    };
    let (entries, cut, devices) = gather(&s, &user, &b.search, MAX_EXPORT).await?;
    let text = match b.format.as_str() {
        "csv" => csv(&entries),
        _ => {
            let list: Vec<_> = entries
                .iter()
                .map(|e| {
                    serde_json::json!({
                        "time": time_text(e.entry.timestamp), "device": e.device, "who": e.entry.username,
                        "what": name_of(&e.entry.action), "about": e.entry.resource, "action": e.entry.action,
                    })
                })
                .collect();
            serde_json::to_string_pretty(&list).map_err(NexusError::internal)?
        }
    };
    let id = crate::tokens::random_string(32, crate::tokens::SECRET_ALPHABET);
    let filename = format!("hearthdrive-history-{}.{}", &time_text(now_ms())[..10], b.format);
    {
        let mut map = waiting().lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, (made, ..)| made.elapsed() < EXPORT_TTL);
        while map.len() >= MAX_WAITING {
            let Some(oldest) = map.iter().min_by_key(|(_, v)| v.0).map(|(k, _)| k.clone()) else { break };
            map.remove(&oldest);
        }
        map.insert(id.clone(), (Instant::now(), kind, text));
    }
    audit(&s, &user, "history.exported", Some(&format!("{} entries", entries.len()))).await;
    Ok(Json(Exported { url: format!("/api/v1/history/export/{id}/{filename}"), filename, entries: entries.len(), cut, devices }))
}

/// `GET /history/export/{id}/{filename}`
pub async fn exported(Path((id, filename)): Path<(String, String)>) -> ApiResult<Response> {
    let found = waiting().lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    let (_, kind, text) = found.filter(|(made, ..)| made.elapsed() < EXPORT_TTL).ok_or_else(|| NexusError::NotFound("Export".into()))?;
    let safe: String = filename.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.')).take(80).collect();
    let mut res = Response::new(Body::from(text));
    let headers = res.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{safe}\"")) {
        headers.insert(header::CONTENT_DISPOSITION, v);
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spreadsheet_gets_text_only() {
        assert_eq!(cell("a \"b\", c"), "\"a \"\"b\"\", c\"");
        assert_eq!(cell("=HYPERLINK(1)"), "\"'=HYPERLINK(1)\"");
        assert_eq!(cell("  @x"), "\"'  @x\"");
        assert_eq!(cell("report-1.txt"), "\"report-1.txt\"");
        assert_eq!(time_text(0), "1970-01-01T00:00:00Z");
    }

    /// Everything written to the log has a name people can read.
    #[test]
    fn every_action_in_the_code_has_a_name() {
        let mut dirs = vec![std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"))];
        let mut missing = std::collections::BTreeSet::new();
        let mut checked = 0;
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                let code = std::fs::read_to_string(&path).unwrap_or_default();
                for (at, call) in ["audit(", "log_activity(", "log_activity_by("].iter().flat_map(|c| code.match_indices(c)) {
                    let rest: String = code[at + call.len()..].chars().take(160).collect();
                    let rest = rest.split(';').next().unwrap_or_default();
                    let is_action = |t: &&str| t.contains('.') && t.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_'));
                    for action in rest.split('"').skip(1).step_by(2).filter(is_action) {
                        checked += 1;
                        if !catalog::actions().contains_key(action) {
                            missing.insert(action.to_string());
                        }
                    }
                }
            }
        }
        assert!(checked > 60, "only {checked} found");
        assert!(missing.is_empty(), "add to nexus-common/actions.json: {missing:?}");
    }
}
