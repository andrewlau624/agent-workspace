//! The one "needs attention" feed. It stores no news of its own: every item is read from the table
//! that already holds the fact (an open inbox item, a session's stop record, a failed check, a failed
//! automation run, a recorded problem), through an `AttentionSource`. What the feed itself keeps is
//! when each place (`Subject`) was last looked at and which items already got a banner (migration 008).
//!
//! This crate holds the sources over its own tables (`InboxSource`, `StopSource`, `ProblemSource`);
//! the feature crates add theirs (GitHub and automations in `cockpit_ops::attention`, connector health
//! in `cockpit_agents::connectors`), and the app and the CLI pass the whole list to `AttentionService`.
use crate::inbox::{InboxItem, InboxService};
use crate::remedy::{Problem, Remedy};
use crate::types::{InboxKind, InboxState, NotifyLevel, SessionState, StopCause};
use crate::Db;
use anyhow::{bail, Context, Result};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use strum::{Display, EnumString};

crate::text_enum!(
    /// What an item is about; each comes from exactly one source. `Waiting`: the harness says a session waits
    /// for input (an inbox notice with `notification_type`). `AgentNotice`: an agent's `notify`. `SessionStopped`:
    /// a session stopped for a reason other than the user interrupting it. `NewActivity`: comments and reviews on
    /// the project's issues and pull requests since the user last looked. `Problem`: a failure recorded in `errors`.
    /// `CommandHeld`: a session's turn has waited a long time on one foreground command (`cockpit_agents::timing`).
    AttentionKind { Question, Permission, Decision, Waiting, AgentNotice, SessionStopped, ChecksFailed, ChangesRequested, OpenThreads, NewActivity, AutomationFailed, SyncFailed, ConnectorUnhealthy, Problem, CommandHeld }
);

impl AttentionKind {
    /// Whether this news is a chat asking for the user (or one that stopped). Only these fill "Needs you" and the
    /// Dock badge; the rest stays in the feed and shows at its own place (project marks, Automations, Settings).
    pub fn from_chat(self) -> bool {
        match self {
            AttentionKind::Question | AttentionKind::Permission | AttentionKind::Decision | AttentionKind::Waiting | AttentionKind::SessionStopped | AttentionKind::CommandHeld => true,
            AttentionKind::AgentNotice
            | AttentionKind::ChecksFailed
            | AttentionKind::ChangesRequested
            | AttentionKind::OpenThreads
            | AttentionKind::NewActivity
            | AttentionKind::AutomationFailed
            | AttentionKind::SyncFailed
            | AttentionKind::ConnectorUnhealthy
            | AttentionKind::Problem => false,
        }
    }
}

crate::text_enum!(
    /// How much it matters. `Blocking`: an agent waits for the user and keeps needing them until answered.
    Severity { Info, Warning, Error, Blocking }
);

impl Severity {
    fn rank(self) -> u8 {
        match self {
            Severity::Info => 0,
            Severity::Warning => 1,
            Severity::Error => 2,
            Severity::Blocking => 3,
        }
    }

    /// Whether news of this weight is worth a macOS banner. Information waits in the feed.
    pub fn banners(self) -> bool {
        match self {
            Severity::Info => false,
            Severity::Warning | Severity::Error | Severity::Blocking => true,
        }
    }
}

crate::text_enum!(
    /// Which news gets a macOS banner (Settings → Notifications). The Dock badge counts `needs_you` at every level.
    /// `NeedsMe`: only what blocks an agent until the user answers. `Everything`: all news heavy enough for one
    /// (`Severity::banners`).
    NotificationLevel { Off, NeedsMe, Everything }
);

impl NotificationLevel {
    /// What a store that never had the setting means: banners for all news worth one, as before the setting existed.
    pub const DEFAULT: NotificationLevel = NotificationLevel::Everything;

    pub fn banners(self, severity: Severity) -> bool {
        match self {
            NotificationLevel::Off => false,
            NotificationLevel::NeedsMe => severity == Severity::Blocking,
            NotificationLevel::Everything => severity.banners(),
        }
    }
}

crate::text_enum!(SettingsSection { Repositories, Connectors });

/// The place an item belongs to: opening it is what marks the item seen.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Subject {
    Session { id: String },
    /// A project's overview (its activity and pull requests).
    Project { id: String },
    Automation { name: String },
    Settings { section: SettingsSection },
    /// Nowhere in particular: the feed itself (Home) is its place.
    App,
}

impl Subject {
    /// The stored form, `attention_seen.subject`.
    pub fn key(&self) -> String {
        match self {
            Subject::Session { id } => format!("session:{id}"),
            Subject::Project { id } => format!("project:{id}"),
            Subject::Automation { name } => format!("automation:{name}"),
            Subject::Settings { section } => format!("settings:{section}"),
            Subject::App => "app".to_owned(),
        }
    }

    /// A session's place, else its project's, else the app's.
    pub fn of(session_id: Option<&str>, work_item_id: Option<&str>) -> Self {
        match (session_id, work_item_id) {
            (Some(id), _) => Subject::Session { id: id.to_owned() },
            (None, Some(id)) => Subject::Project { id: id.to_owned() },
            (None, None) => Subject::App,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttentionItem {
    /// Stable for the same fact: a recurring one (a check failing again) keeps its key and moves `created_at`.
    pub key: String,
    pub kind: AttentionKind,
    pub subject: Subject,
    pub title: String,
    /// Why, in the source's own words.
    pub reason: String,
    pub severity: Severity,
    /// When it (last) happened.
    pub created_at: String,
    /// When its place was opened after it happened; `None`: not seen yet.
    pub seen_at: Option<String>,
    /// Counts toward the dot and the dock badge: unseen, or blocking until it is resolved.
    pub needs_you: bool,
    /// `kind.from_chat()`: only these fill "Needs you" and the Dock badge.
    pub from_chat: bool,
    /// The inbox item to answer, for the inbox's kinds.
    pub inbox_item_id: Option<String>,
    pub remedy: Option<Remedy>,
}

impl AttentionItem {
    pub fn new(key: String, kind: AttentionKind, subject: Subject, severity: Severity, title: String, reason: String, created_at: String) -> Self {
        AttentionItem { key, kind, subject, title, reason, severity, created_at, seen_at: None, needs_you: false, from_chat: kind.from_chat(), inbox_item_id: None, remedy: None }
    }
}

/// What "Needs you" and the Dock badge show: the chats waiting on the user.
pub fn needs_you_in_chats(items: &[AttentionItem]) -> usize {
    items.iter().filter(|i| i.needs_you && i.from_chat).count()
}

/// One table's news, as items. `seen_at` and `needs_you` are filled in by `AttentionService`.
pub trait AttentionSource: Send + Sync {
    fn items(&self, db: &Db) -> Result<Vec<AttentionItem>>;
}

/// News older than the first banner pass is history: kv key of when banners started.
const BANNERS_SINCE: &str = "attention.banners_since";
/// kv key of the user's `NotificationLevel`.
const NOTIFICATION_LEVEL: &str = "attention.notification_level";

pub struct AttentionService<'a> {
    db: &'a Db,
    sources: &'a [&'a dyn AttentionSource],
}

impl<'a> AttentionService<'a> {
    pub fn new(db: &'a Db, sources: &'a [&'a dyn AttentionSource]) -> Self {
        Self { db, sources }
    }

    /// Everything that needs attention, without what the user dismissed: what needs the user first, then by weight,
    /// newest first.
    pub fn list(&self) -> Result<Vec<AttentionItem>> {
        let seen = self.seen()?;
        let dismissed = self.dismissed()?;
        let mut items = vec![];
        // One source that cannot be read must not blank the feed (a question waiting on the user is in another one).
        for (index, source) in self.sources.iter().enumerate() {
            match source.items(self.db) {
                Ok(news) => items.extend(news),
                Err(e) => self.db.log_error("attention.source", &format!("source {index} could not be read: {e:#}")),
            }
        }
        items.retain(|item| !dismissed.get(&item.key).is_some_and(|at| *at >= item.created_at));
        for item in &mut items {
            item.seen_at = seen.get(&item.subject.key()).filter(|at| **at >= item.created_at).cloned();
            item.needs_you = item.severity == Severity::Blocking || item.seen_at.is_none();
        }
        items.sort_by(|a, b| b.needs_you.cmp(&a.needs_you).then(b.severity.rank().cmp(&a.severity.rank())).then(b.created_at.cmp(&a.created_at)).then(a.key.cmp(&b.key)));
        Ok(items)
    }

    /// The user has `subject` open: everything that happened there until now is seen.
    pub fn mark_seen(&self, subject: &Subject) -> Result<()> {
        self.db.conn()?.execute(
            "INSERT INTO attention_seen (subject, seen_at) VALUES (?1, ?2) ON CONFLICT(subject) DO UPDATE SET seen_at = excluded.seen_at",
            params![subject.key(), crate::now()],
        )?;
        Ok(())
    }

    /// The user cleared these items: each leaves the feed until it happens again (its `created_at` moves past now).
    /// One that blocks an agent is answered, not dismissed: dismissing it, or a key the feed does not list, fails.
    pub fn dismiss(&self, keys: &[String]) -> Result<()> {
        let items = self.list()?;
        let now = crate::now();
        let mut conn = self.db.conn()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for key in keys {
            let Some(item) = items.iter().find(|i| &i.key == key) else { bail!("no attention item {key} to dismiss") };
            if item.severity == Severity::Blocking {
                bail!("{key} waits for an answer; it cannot be dismissed");
            }
            tx.execute("INSERT INTO attention_dismissed (key, dismissed_at) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET dismissed_at = excluded.dismissed_at", params![key, now])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The items to show a banner for: unseen, heavy enough (`Severity::banners`), newer than the first
    /// pass, and not announced yet. A recurring item (same key) is announced again only after the user
    /// looked at it since the last banner, so a failure that repeats every minute banners once.
    pub fn unannounced(&self) -> Result<Vec<AttentionItem>> {
        let conn = self.db.conn()?;
        let since: Option<String> = conn.query_row("SELECT v FROM kv WHERE k = ?1", [BANNERS_SINCE], |r| r.get(0)).optional()?;
        let Some(since) = since else {
            conn.execute("INSERT INTO kv (k, v) VALUES (?1, ?2)", params![BANNERS_SINCE, crate::now()])?;
            return Ok(vec![]);
        };
        let notified: HashMap<String, String> = conn.prepare("SELECT key, notified_at FROM attention_notified")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        let seen = self.seen()?;
        Ok(self
            .list()?
            .into_iter()
            .filter(|i| i.severity.banners() && i.seen_at.is_none() && i.created_at >= since)
            .filter(|i| match notified.get(&i.key) {
                None => true,
                Some(at) => *at < i.created_at && seen.get(&i.subject.key()).is_some_and(|looked| looked >= at),
            })
            .collect())
    }

    pub fn mark_notified(&self, key: &str) -> Result<()> {
        self.db.conn()?.execute(
            "INSERT INTO attention_notified (key, notified_at) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET notified_at = excluded.notified_at",
            params![key, crate::now()],
        )?;
        Ok(())
    }

    /// Which news gets a banner; `NotificationLevel::DEFAULT` until the user picks one.
    pub fn notification_level(&self) -> Result<NotificationLevel> {
        let stored: Option<NotificationLevel> = self.db.conn()?.query_row("SELECT v FROM kv WHERE k = ?1", [NOTIFICATION_LEVEL], |r| r.get(0)).optional()?;
        Ok(stored.unwrap_or(NotificationLevel::DEFAULT))
    }

    pub fn set_notification_level(&self, level: NotificationLevel) -> Result<()> {
        self.db.conn()?.execute("INSERT INTO kv (k, v) VALUES (?1, ?2) ON CONFLICT(k) DO UPDATE SET v = excluded.v", params![NOTIFICATION_LEVEL, level])?;
        Ok(())
    }

    fn seen(&self) -> Result<HashMap<String, String>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare("SELECT subject, seen_at FROM attention_seen")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    fn dismissed(&self) -> Result<HashMap<String, String>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare("SELECT key, dismissed_at FROM attention_dismissed")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }
}

/// What a notice's payload says about it: the harness's notices carry `notification_type` (and a level of
/// their own), an agent's carry a `NotifyLevel`.
#[derive(Debug, Deserialize)]
struct NoticePayload {
    notification_type: Option<String>,
}
#[derive(Debug, Deserialize)]
struct AgentNoticePayload {
    level: Option<NotifyLevel>,
}

/// Open inbox items. Learnings and digests have their own pages and are not news here.
pub struct InboxSource;

impl InboxSource {
    fn classify(item: &InboxItem) -> Result<Option<(AttentionKind, Severity, String)>> {
        Ok(Some(match item.kind {
            InboxKind::Question => (AttentionKind::Question, Severity::Blocking, format!("Question: {}", item.title)),
            InboxKind::Permission => (AttentionKind::Permission, Severity::Blocking, format!("Permission needed: {}", item.title)),
            InboxKind::Decision => (AttentionKind::Decision, Severity::Blocking, format!("Decision needed: {}", item.title)),
            InboxKind::Notice => {
                let malformed = || format!("inbox item {} has a malformed notice payload", item.id);
                let notice: NoticePayload = serde_json::from_value(item.payload.clone()).with_context(malformed)?;
                match (&item.session_id, notice.notification_type) {
                    (Some(_), Some(_)) => (AttentionKind::Waiting, Severity::Blocking, item.title.clone()),
                    _ => {
                        let agent: AgentNoticePayload = serde_json::from_value(item.payload.clone()).with_context(malformed)?;
                        // A notice that names no level is information.
                        (AttentionKind::AgentNotice, agent.level.map_or(Severity::Info, level_severity), item.title.clone())
                    }
                }
            }
            InboxKind::Learning | InboxKind::Digest => return Ok(None),
        }))
    }
}

fn level_severity(level: NotifyLevel) -> Severity {
    match level {
        NotifyLevel::Info | NotifyLevel::Success => Severity::Info,
        NotifyLevel::Warning => Severity::Warning,
        NotifyLevel::Error => Severity::Error,
    }
}

impl AttentionSource for InboxSource {
    fn items(&self, db: &Db) -> Result<Vec<AttentionItem>> {
        let mut out = vec![];
        for item in InboxService::new(db).list(Some(InboxState::Open), None)? {
            let Some((kind, severity, title)) = Self::classify(&item)? else { continue };
            let subject = Subject::of(item.session_id.as_deref(), item.work_item_id.as_deref());
            let mut news = AttentionItem::new(format!("inbox:{}", item.id), kind, subject, severity, title, item.body.clone(), item.created_at.clone());
            news.inbox_item_id = Some(item.id);
            out.push(news);
        }
        Ok(out)
    }
}

/// Sessions that stopped on their own (not the user's interrupt) and whose stop was not acknowledged.
/// A session still working in the background has not stopped.
pub struct StopSource;

impl AttentionSource for StopSource {
    fn items(&self, db: &Db) -> Result<Vec<AttentionItem>> {
        let conn = db.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, COALESCE(title, harness_title, first_prompt), stop_cause, stop_detail, stopped_at, retry_at FROM sessions
             WHERE stop_cause IS NOT NULL AND stop_cause <> ?1 AND stop_acknowledged_at IS NULL AND archived_at IS NULL AND state <> ?2",
        )?;
        let rows = stmt.query_map(params![StopCause::UserInterrupt, SessionState::Background], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, StopCause>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, String>(4)?, r.get::<_, Option<String>>(5)?))
        })?;
        let mut out = vec![];
        for row in rows {
            let (id, name, cause, detail, stopped_at, retry_at) = row?;
            let (severity, what) = match cause {
                StopCause::TurnFailed => (Severity::Error, "failed"),
                StopCause::ProcessLost => (Severity::Error, "lost its agent process"),
                StopCause::RateLimited => (Severity::Warning, "hit a rate limit"),
                StopCause::AppStopped => (Severity::Warning, "was stopped when the app quit"),
                StopCause::UserInterrupt => bail!("session {id}: an interrupt by the user is not news (filtered in SQL)"),
            };
            let mut reason = detail.unwrap_or_default();
            if let Some(at) = retry_at {
                reason = format!("{reason}{}Retries at {at}.", if reason.is_empty() { "" } else { " " });
            }
            let title = format!("{} {what}", name.as_deref().map(|n| first_line(n, 80)).unwrap_or_else(|| "A session".to_owned()));
            out.push(AttentionItem::new(format!("stop:{id}"), AttentionKind::SessionStopped, Subject::Session { id }, severity, title, reason, stopped_at));
        }
        Ok(out)
    }
}

/// The first line of `text`, at most `max` characters.
fn first_line(text: &str, max: usize) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    if line.chars().count() <= max {
        return line.to_owned();
    }
    format!("{}…", line.chars().take(max - 1).collect::<String>())
}

/// How far back recorded failures are news.
const PROBLEM_DAYS: i64 = 7;

/// Failures recorded for the user this week (`record_problem`: they name a place or carry a remedy), one item per
/// origin, place and message, and how often. A failure that repeats unchanged is dated from its first time this week,
/// like a lasting condition: once seen or dismissed it stays so while it repeats; a different message is new news.
/// What `Db::log_error` records (a background job's or a hook's fault, with neither place nor remedy) is a diagnostic,
/// not news: the user can do nothing about it, and the jobs retry on their own.
pub struct ProblemSource;

impl AttentionSource for ProblemSource {
    fn items(&self, db: &Db) -> Result<Vec<AttentionItem>> {
        let since = (chrono::Utc::now() - chrono::Duration::days(PROBLEM_DAYS)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let conn = db.conn()?;
        let mut stmt = conn.prepare(
            "SELECT e.origin, e.session_id, e.work_item_id, e.message, e.ts, e.remedy, g.n, g.first FROM errors e
             JOIN (SELECT MIN(id) AS first, COUNT(*) AS n FROM errors WHERE ts >= ?1 AND (session_id IS NOT NULL OR work_item_id IS NOT NULL OR remedy IS NOT NULL) GROUP BY origin, session_id, work_item_id, message) g ON g.first = e.id",
        )?;
        let rows = stmt.query_map([since], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, Option<String>>(5)?, r.get::<_, i64>(6)?, r.get::<_, i64>(7)?))
        })?;
        let mut out = vec![];
        for row in rows {
            let (origin, session_id, work_item_id, message, ts, remedy, n, first) = row?;
            let key = format!("problem:{origin}:{}:{}:{first}", session_id.as_deref().unwrap_or_default(), work_item_id.as_deref().unwrap_or_default());
            let reason = if n > 1 { format!("{message} ({n} times this week)") } else { message.clone() };
            let subject = Subject::of(session_id.as_deref(), work_item_id.as_deref());
            let mut item = AttentionItem::new(key, AttentionKind::Problem, subject, Severity::Warning, first_line(&message, 120), reason, ts);
            item.remedy = remedy.map(|r| serde_json::from_str(&r)).transpose().with_context(|| format!("errors row of {origin} has a malformed remedy"))?;
            out.push(item);
        }
        Ok(out)
    }
}

/// Records a failure the user should hear about, where it happened, with its remedy. Shown by `ProblemSource`.
pub fn record_problem(db: &Db, origin: &str, problem: &Problem, session_id: Option<&str>, work_item_id: Option<&str>) -> Result<()> {
    let remedy = problem.remedy.as_ref().map(serde_json::to_string).transpose()?;
    db.conn()?.execute(
        "INSERT INTO errors (ts, origin, message, session_id, work_item_id, remedy) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![crate::now(), origin, problem.message, session_id, work_item_id, remedy],
    )?;
    Ok(())
}

/// The core sources, in the order the feed reads them.
pub const CORE_SOURCES: [&dyn AttentionSource; 3] = [&InboxSource, &StopSource, &ProblemSource];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbox::NewInboxItem;
    use crate::remedy::Remedy;
    use serde_json::json;

    #[test]
    fn only_chats_waiting_on_the_user_count_for_needs_you() {
        let chat = [AttentionKind::Question, AttentionKind::Permission, AttentionKind::Decision, AttentionKind::Waiting, AttentionKind::SessionStopped, AttentionKind::CommandHeld];
        let other = [AttentionKind::AgentNotice, AttentionKind::ChecksFailed, AttentionKind::ChangesRequested, AttentionKind::OpenThreads, AttentionKind::NewActivity, AttentionKind::AutomationFailed, AttentionKind::SyncFailed, AttentionKind::ConnectorUnhealthy, AttentionKind::Problem];
        for kind in chat {
            assert!(kind.from_chat(), "{kind:?}");
        }
        for kind in other {
            assert!(!kind.from_chat(), "{kind:?}");
        }
        let item = |kind: AttentionKind, needs_you: bool| AttentionItem { needs_you, ..AttentionItem::new(format!("{kind:?}"), kind, Subject::App, Severity::Info, "t".into(), "r".into(), "2026-01-01T00:00:00Z".into()) };
        let items: Vec<_> = chat.into_iter().chain(other).map(|k| item(k, true)).chain([item(AttentionKind::Question, false)]).collect();
        assert_eq!(needs_you_in_chats(&items), 6, "an AgentNotice or a failed check does not fill the Dock badge; a seen question does not either");
    }

    fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        (dir, db)
    }

    fn inbox(db: &Db, kind: InboxKind, session: Option<&str>, title: &str, payload: serde_json::Value) -> String {
        InboxService::new(db).create(NewInboxItem { kind, session_id: session.map(str::to_owned), work_item_id: None, title: title.into(), body: "why".into(), payload }).unwrap()
    }

    fn session(db: &Db, id: &str, title: &str) {
        let now = crate::now();
        db.conn().unwrap().execute("INSERT INTO sessions (id, harness, origin, state, title, started_at, updated_at) VALUES (?1, 'claude_code', 'app', 'idle', ?2, ?3, ?3)", params![id, title, now]).unwrap();
    }

    fn stop(db: &Db, id: &str, cause: StopCause, at: &str) {
        db.conn().unwrap().execute("UPDATE sessions SET stop_cause = ?2, stop_detail = 'overloaded', stopped_at = ?3 WHERE id = ?1", params![id, cause, at]).unwrap();
    }

    fn list(db: &Db) -> Vec<AttentionItem> {
        AttentionService::new(db, &CORE_SOURCES).list().unwrap()
    }

    #[test]
    fn each_inbox_kind_becomes_its_item_and_learnings_stay_out() {
        let (_dir, db) = db();
        let q = inbox(&db, InboxKind::Question, Some("s1"), "Which one?", json!({}));
        inbox(&db, InboxKind::Permission, Some("s1"), "Bash", json!({}));
        inbox(&db, InboxKind::Decision, None, "Ship?", json!({}));
        inbox(&db, InboxKind::Notice, Some("s1"), "Waiting for you", json!({"source": "hook", "notification_type": "idle_prompt", "level": "attention"}));
        inbox(&db, InboxKind::Notice, Some("s2"), "Build finished", json!({"source": "mcp", "level": "warning"}));
        inbox(&db, InboxKind::Notice, None, "FYI", json!({"source": "mcp"}));
        inbox(&db, InboxKind::Learning, None, "A rule", json!({}));
        inbox(&db, InboxKind::Digest, None, "Brag", json!({}));
        let items = list(&db);
        let mut got: Vec<(AttentionKind, Severity, &str)> = items.iter().map(|i| (i.kind, i.severity, i.title.as_str())).collect();
        got.sort_by_key(|(k, _, _)| k.to_string());
        assert_eq!(got, vec![
            (AttentionKind::AgentNotice, Severity::Warning, "Build finished"),
            (AttentionKind::AgentNotice, Severity::Info, "FYI"),
            (AttentionKind::Decision, Severity::Blocking, "Decision needed: Ship?"),
            (AttentionKind::Permission, Severity::Blocking, "Permission needed: Bash"),
            (AttentionKind::Question, Severity::Blocking, "Question: Which one?"),
            (AttentionKind::Waiting, Severity::Blocking, "Waiting for you"),
        ]);
        let question = items.iter().find(|i| i.kind == AttentionKind::Question).unwrap();
        assert_eq!((question.inbox_item_id.as_deref(), &question.subject, question.reason.as_str()), (Some(q.as_str()), &Subject::Session { id: "s1".into() }, "why"));
        assert_eq!(items.iter().find(|i| i.title == "FYI").unwrap().subject, Subject::App);
        // Blocking first, information last.
        assert_eq!((items[0].severity, items.last().unwrap().severity), (Severity::Blocking, Severity::Info));
        InboxService::new(&db).answer(&q, &json!({})).unwrap();
        assert!(list(&db).iter().all(|i| i.kind != AttentionKind::Question), "an answered item is no longer news");
    }

    #[test]
    fn a_stop_is_news_unless_the_user_interrupted_or_it_runs_in_the_background() {
        let (_dir, db) = db();
        for (id, cause) in [("failed", StopCause::TurnFailed), ("limited", StopCause::RateLimited), ("mine", StopCause::UserInterrupt), ("bg", StopCause::ProcessLost), ("acked", StopCause::ProcessLost)] {
            session(&db, id, &format!("Fix {id}"));
            stop(&db, id, cause, "2026-01-01T00:00:00Z");
        }
        db.conn().unwrap().execute("UPDATE sessions SET state = ?1 WHERE id = 'bg'", [SessionState::Background]).unwrap();
        db.conn().unwrap().execute("UPDATE sessions SET stop_acknowledged_at = '2026-01-01T00:01:00Z', retry_at = NULL WHERE id = 'acked'", []).unwrap();
        db.conn().unwrap().execute("UPDATE sessions SET retry_at = '2026-01-01T01:00:00Z' WHERE id = 'limited'", []).unwrap();
        let items = list(&db);
        let got: Vec<(&str, Severity, &str, &str)> = items.iter().map(|i| (i.key.as_str(), i.severity, i.title.as_str(), i.reason.as_str())).collect();
        assert_eq!(got, vec![
            ("stop:failed", Severity::Error, "Fix failed failed", "overloaded"),
            ("stop:limited", Severity::Warning, "Fix limited hit a rate limit", "overloaded Retries at 2026-01-01T01:00:00Z."),
        ]);
        assert_eq!(items[0].subject, Subject::Session { id: "failed".into() });
    }

    #[test]
    fn problems_group_by_origin_place_and_message_and_keep_their_remedy() {
        let (_dir, db) = db();
        let at = |id: i64, ts: &str| db.conn().unwrap().execute("UPDATE errors SET ts = ?2 WHERE id = ?1", params![id, ts]).unwrap();
        let recent = |minutes: i64| (chrono::Utc::now() - chrono::Duration::minutes(minutes)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let in_p1 = |message: &str| record_problem(&db, "build", &Problem::plain(message), None, Some("p1")).unwrap();
        in_p1("bad json");
        in_p1("bad json");
        in_p1("bad yaml");
        at(1, &recent(30));
        at(2, &recent(1));
        let link = Remedy::LinkRepository { repo: "acme/web".into() };
        record_problem(&db, "session.place", &Problem { message: "acme/web has no clone".into(), remedy: Some(link.clone()) }, Some("s1"), None).unwrap();
        record_problem(&db, "old", &Problem::plain("long ago"), None, Some("p1")).unwrap();
        at(5, "2020-01-01T00:00:00Z");
        // A background job's fault, with neither place nor remedy, is a diagnostic: never news.
        db.log_error("app.background.github", "gh api user: error connecting to api.github.com");
        let items = list(&db);
        assert_eq!(items.len(), 3, "{items:?}");
        // The same failure again is one item, dated from its first time; a different message is its own item.
        let json = items.iter().find(|i| i.key == "problem:build::p1:1").unwrap();
        assert_eq!((json.title.as_str(), json.reason.as_str(), &json.subject, json.kind, json.created_at.as_str()), ("bad json", "bad json (2 times this week)", &Subject::Project { id: "p1".into() }, AttentionKind::Problem, recent(30).as_str()));
        assert!(items.iter().any(|i| i.key == "problem:build::p1:3"));
        let place = items.iter().find(|i| i.key == "problem:session.place:s1::4").unwrap();
        assert_eq!((&place.subject, place.remedy.as_ref()), (&Subject::Session { id: "s1".into() }, Some(&link)));
    }

    #[test]
    fn a_source_that_fails_does_not_blank_the_feed() {
        struct Broken;
        impl AttentionSource for Broken {
            fn items(&self, _: &Db) -> Result<Vec<AttentionItem>> {
                anyhow::bail!("table gone")
            }
        }
        let (_dir, db) = db();
        inbox(&db, InboxKind::Decision, Some("s1"), "Pick one", json!({}));
        let sources: [&dyn AttentionSource; 2] = [&Broken, &InboxSource];
        let items = AttentionService::new(&db, &sources).list().unwrap();
        assert_eq!(items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["Decision needed: Pick one"]);
        let logged: String = db.conn().unwrap().query_row("SELECT message FROM errors WHERE origin = 'attention.source'", [], |r| r.get(0)).unwrap();
        assert!(logged.contains("table gone"), "{logged}");
    }

    #[test]
    fn a_problem_that_repeats_unchanged_stays_seen_once_its_place_was_looked_at() {
        let (_dir, db) = db();
        let svc = AttentionService::new(&db, &CORE_SOURCES);
        let fail = |message: &str| record_problem(&db, "session.place", &Problem::plain(message), Some("s1"), None).unwrap();
        fail("acme/web has no clone");
        assert!(svc.list().unwrap()[0].needs_you);
        svc.mark_seen(&Subject::Session { id: "s1".into() }).unwrap();
        fail("acme/web has no clone");
        assert!(!svc.list().unwrap()[0].needs_you, "the same failure again is not news");
        fail("gh is not logged in");
        db.conn().unwrap().execute("UPDATE errors SET ts = '2999-01-01T00:00:00Z' WHERE message = 'gh is not logged in'", []).unwrap();
        assert_eq!(svc.list().unwrap().iter().filter(|i| i.needs_you).map(|i| i.title.as_str()).collect::<Vec<_>>(), ["gh is not logged in"]);
    }

    #[test]
    fn a_dismissed_item_leaves_the_feed_until_it_happens_again_and_a_blocking_one_cannot_be_dismissed() {
        let (_dir, db) = db();
        let svc = AttentionService::new(&db, &CORE_SOURCES);
        inbox(&db, InboxKind::Notice, Some("s1"), "Built", json!({"level": "warning"}));
        let question = inbox(&db, InboxKind::Question, Some("s1"), "Which branch?", json!({}));
        let keys = |svc: &AttentionService| svc.list().unwrap().into_iter().map(|i| i.key).collect::<Vec<_>>();
        let notice = keys(&svc).into_iter().find(|k| !k.ends_with(&question)).unwrap();
        svc.dismiss(&[notice.clone()]).unwrap();
        assert_eq!(keys(&svc), [format!("inbox:{question}")]);
        assert!(svc.dismiss(&[format!("inbox:{question}")]).unwrap_err().to_string().contains("cannot be dismissed"));
        assert!(svc.dismiss(&["problem:nope".into()]).is_err(), "an unknown key fails loudly");
        // It happens again after the dismiss: back in the feed.
        db.conn().unwrap().execute("UPDATE inbox_items SET created_at = '2999-01-01T00:00:00Z' WHERE id <> ?1", [&question]).unwrap();
        assert!(keys(&svc).contains(&notice));
    }

    #[test]
    fn opening_the_place_marks_its_items_seen_and_only_those() {
        let (_dir, db) = db();
        let svc = AttentionService::new(&db, &CORE_SOURCES);
        inbox(&db, InboxKind::Notice, Some("s1"), "Done in s1", json!({"level": "error"}));
        inbox(&db, InboxKind::Notice, Some("s2"), "Done in s2", json!({"level": "error"}));
        inbox(&db, InboxKind::Question, Some("s1"), "Which?", json!({}));
        let unseen = |svc: &AttentionService| svc.list().unwrap().into_iter().filter(|i| i.seen_at.is_none()).map(|i| i.title).collect::<Vec<_>>();
        assert_eq!(unseen(&svc).len(), 3);
        svc.mark_seen(&Subject::Session { id: "s1".into() }).unwrap();
        let items = svc.list().unwrap();
        assert_eq!(unseen(&svc), vec!["Done in s2"]);
        // A blocker still needs the user after they saw it; seen news does not.
        let needs: Vec<&str> = items.iter().filter(|i| i.needs_you).map(|i| i.title.as_str()).collect();
        assert_eq!(needs, vec!["Question: Which?", "Done in s2"]);
        svc.mark_seen(&Subject::Project { id: "s2".into() }).unwrap();
        assert_eq!(unseen(&svc), vec!["Done in s2"], "another place's visit is not this one's");
    }

    #[test]
    fn banners_start_after_the_first_pass_and_repeat_only_after_a_look() {
        let (_dir, db) = db();
        let svc = AttentionService::new(&db, &CORE_SOURCES);
        record_problem(&db, "daemon.run", &Problem::plain("before the first pass"), Some("s1"), None).unwrap();
        assert!(svc.unannounced().unwrap().is_empty(), "the first pass only starts the clock");
        let back = "2000-01-01T00:00:00Z";
        db.conn().unwrap().execute("UPDATE kv SET v = ?1 WHERE k = ?2", params![back, BANNERS_SINCE]).unwrap();
        inbox(&db, InboxKind::Notice, None, "Just so you know", json!({"level": "info"}));
        let due = svc.unannounced().unwrap();
        assert_eq!(due.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), vec!["problem:daemon.run:s1::1"], "information gets no banner");
        svc.mark_notified("problem:daemon.run:s1::1").unwrap();
        assert!(svc.unannounced().unwrap().is_empty());
        // It fails again before the user looked: no second banner.
        db.conn().unwrap().execute("UPDATE errors SET ts = '2999-01-01T00:00:00Z'", []).unwrap();
        assert!(svc.unannounced().unwrap().is_empty());
        // The user looked (at the session), then it failed again: a new banner.
        db.conn().unwrap().execute("UPDATE attention_notified SET notified_at = '2001-01-01T00:00:00Z'", []).unwrap();
        svc.mark_seen(&Subject::Session { id: "s1".into() }).unwrap();
        assert_eq!(svc.unannounced().unwrap().len(), 1);
    }
}
