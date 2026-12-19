//! Child sessions: the records, the cap and the nesting. Starting one (worktree + session) is `run.rs`.
use super::types::*;
use crate::profiles::store::{setting, set_setting};
use crate::profiles::ProfileService;
use crate::routing::service::harness_installed;
use crate::routing::types::{ModelChoice, ModelSource};
use crate::routing::RoutingService;
use anyhow::{Context, Result};
use cockpit_core::lifecycle::StopRecord;
use cockpit_core::project::Worktree;
use cockpit_core::sessions::SessionService;
use cockpit_core::types::ArchiveReason;
use cockpit_core::types::{Harness, SessionState};
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension, Row};
use std::collections::BTreeMap;

/// `errors.origin` of a child session that could not be started (the row's place is its parent session).
pub const CHILD_START_PROBLEM: &str = "children.start";

const MAX_KEY: &str = "children.max";
const APPROVAL_KEY: &str = "children.require_approval";
const DEFAULT_PROFILE_KEY: &str = "children.default_profile";
/// More than this many agent processes on one Mac is never what the user meant.
pub const MAX_CHILDREN_LIMIT: u32 = 8;

const SELECT: &str = "SELECT c.id, c.parent_session_id, c.session_id, c.task, c.profile_id,
    COALESCE(sp.profile_name, (SELECT name FROM agent_profiles p WHERE p.id = c.profile_id)),
    c.state, c.workspace_id, c.worktree_path, c.branch, c.error, c.worktree_removed_at IS NOT NULL,
    s.state, COALESCE(s.title, s.harness_title, s.first_prompt), s.summary, s.archived_at IS NOT NULL, c.created_at, c.updated_at,
    COALESCE(c.harness, s.harness, ap.harness), COALESCE(c.model, s.model, ap.model), c.images,
    s.stop_cause, s.stop_detail, s.stopped_at, s.retry_at, s.stop_acknowledged_at,
    c.model_source, c.routed_window, c.routed_percent
  FROM child_sessions c LEFT JOIN sessions s ON s.id = c.session_id LEFT JOIN session_profiles sp ON sp.session_id = c.session_id
  LEFT JOIN agent_profiles ap ON ap.id = c.profile_id";

fn from_row(r: &Row) -> rusqlite::Result<ChildSession> {
    let stop = match (r.get(21)?, r.get::<_, Option<String>>(23)?) {
        (Some(cause), Some(stopped_at)) => Some(StopRecord { cause, detail: r.get(22)?, stopped_at, retry_at: r.get(24)?, acknowledged_at: r.get(25)? }),
        _ => None,
    };
    let session_state: Option<SessionState> = r.get(12)?;
    let model_choice = match r.get::<_, Option<ModelSource>>(26)? {
        Some(source) => Some(ModelChoice { source, window: r.get(27)?, used_percent: r.get(28)? }),
        None => None,
    };
    Ok(ChildSession {
        id: r.get(0)?,
        parent_session_id: r.get(1)?,
        session_id: r.get(2)?,
        task: r.get(3)?,
        profile_id: r.get(4)?,
        profile_name: r.get(5)?,
        harness: r.get(18)?,
        model: r.get(19)?,
        images: r.get::<_, Option<String>>(20)?.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default(),
        model_choice,
        state: r.get(6)?,
        workspace_id: r.get(7)?,
        worktree_path: r.get(8)?,
        branch: r.get(9)?,
        error: r.get(10)?,
        worktree_removed: r.get(11)?,
        session_state,
        title: r.get(13)?,
        // The last message of a session that failed is from before the failure, not its result.
        result: if session_state == Some(SessionState::Failed) { None } else { r.get(14)? },
        stop,
        archived: r.get::<_, Option<bool>>(15)?.unwrap_or(false),
        created_at: r.get(16)?,
        updated_at: r.get(17)?,
    })
}

/// The harness a child runs on: the one asked for, else its profile's (by id), else its parent's.
pub fn child_harness(db: &Db, asked: Option<Harness>, profile_id: Option<&str>, parent: Harness) -> Result<Harness> {
    Ok(match (asked, profile_id) {
        (Some(harness), _) => harness,
        (None, Some(id)) => ProfileService::new(db).get(id)?.input.harness,
        (None, None) => parent,
    })
}

/// What a spawn request will run as, worked out before anything is asked or recorded.
#[derive(Debug, Clone)]
pub struct Runtime {
    /// The profile named, else the default child profile when nothing at all was named.
    pub profile: Option<crate::profiles::types::Profile>,
    pub harness: Harness,
    /// The model asked for (trimmed), or the fallback routing chose; recorded on the row. The
    /// profile's model is applied at start.
    pub model: Option<String>,
    /// Who chose the model it runs.
    pub choice: ModelChoice,
}

impl Runtime {
    /// The model that will actually run: the one asked for, else the profile's.
    pub fn shown_model(&self) -> Option<&str> {
        self.model.as_deref().or_else(|| self.profile.as_ref().and_then(|p| p.input.model.as_deref()))
    }

    /// `(Reviewer) on Claude Code with model opus`, for the decision card.
    pub fn describe(&self) -> String {
        let name = self.profile.as_ref().map(|p| format!(" ({})", p.input.name)).unwrap_or_default();
        let harness = self.harness.label();
        let model = self.shown_model().map(|m| format!(" with model {m}")).unwrap_or_default();
        format!("{name} on {harness}{model}")
    }
}

/// Checks a request's harness, model and images. Images must be absolute paths of readable png,
/// jpg, gif, webp or pdf files; Claude Code takes them all, Codex the images, OpenCode none.
fn check_runtime(new: &NewChild, runtime: &Runtime) -> Result<()> {
    if let (Harness::Opencode, Some(model)) = (runtime.harness, &runtime.model) {
        anyhow::ensure!(model.split_once('/').is_some_and(|(p, m)| !p.is_empty() && !m.is_empty()), "an OpenCode model is providerID/modelID (e.g. opencode-go/deepseek-v4.1), got {model:?}");
    }
    if let (Some(profile), None) = (&runtime.profile, &runtime.model) {
        // The profile's model would be applied to a harness it was not written for.
        if let (Some(model), true) = (&profile.input.model, profile.input.harness != runtime.harness) {
            anyhow::bail!("profile {} uses model {model} on {}; name a model for {} too", profile.input.name, profile.input.harness, runtime.harness);
        }
    }
    if !new.images.is_empty() {
        anyhow::ensure!(runtime.harness != Harness::Opencode, "images can only be sent to a Claude Code or Codex child; OpenCode children do not take attachments yet. Leave images out, or use harness claude_code");
        for image in &new.images {
            let path = std::path::Path::new(image);
            anyhow::ensure!(path.is_absolute(), "image path {image:?} must be absolute");
            anyhow::ensure!(path.is_file(), "image {image} does not exist or is not a file");
            let attachment = crate::types::read_attachment(path)?;
            anyhow::ensure!(runtime.harness != Harness::Codex || attachment.media_type.starts_with("image/"), "a Codex child takes images, not PDFs ({image})");
        }
    }
    Ok(())
}

pub struct ChildService<'a> {
    db: &'a Db,
    /// Whether a harness can run a child here (`routing::service::harness_installed`; tests pass their own).
    installed: &'a (dyn Fn(Harness) -> bool + Sync),
}

impl<'a> ChildService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db, installed: &harness_installed }
    }

    pub fn with_installed(mut self, installed: &'a (dyn Fn(Harness) -> bool + Sync)) -> Self {
        self.installed = installed;
        self
    }

    pub fn settings(&self) -> Result<ChildSettings> {
        let default = ChildSettings::default();
        Ok(ChildSettings {
            max_children: setting(self.db, MAX_KEY)?.and_then(|v| v.parse().ok()).unwrap_or(default.max_children),
            require_approval: setting(self.db, APPROVAL_KEY)?.map(|v| v != "false").unwrap_or(default.require_approval),
            default_profile: setting(self.db, DEFAULT_PROFILE_KEY)?.filter(|v| !v.is_empty()),
        })
    }

    pub fn set_settings(&self, settings: ChildSettings) -> Result<ChildSettings> {
        anyhow::ensure!((1..=MAX_CHILDREN_LIMIT).contains(&settings.max_children), "children at once must be between 1 and {MAX_CHILDREN_LIMIT}");
        set_setting(self.db, MAX_KEY, &settings.max_children.to_string())?;
        let default_profile = match settings.default_profile.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            Some(id) => ProfileService::new(self.db).get(id)?.id,
            None => String::new(),
        };
        set_setting(self.db, APPROVAL_KEY, &settings.require_approval.to_string())?;
        set_setting(self.db, DEFAULT_PROFILE_KEY, &default_profile)?;
        self.settings()
    }

    /// Children of `parent` that hold a slot: asked for or being started, or started and still at work (background work included).
    pub fn running(&self, parent: &str) -> Result<u32> {
        Ok(self.db.conn()?.query_row(
            "SELECT COUNT(*) FROM child_sessions c LEFT JOIN sessions s ON s.id = c.session_id
             WHERE c.parent_session_id = ?1 AND (c.state IN (?2, ?3, ?4) OR (c.state = ?5 AND s.state IN (?6, ?7, ?8) AND s.archived_at IS NULL))",
            params![parent, ChildState::AwaitingApproval, ChildState::Queued, ChildState::Starting, ChildState::Started, SessionState::Working, SessionState::Waiting, SessionState::Background],
            |r| r.get(0),
        )?)
    }

    /// Fails with the message the agent or the user reads when the parent has no free slot.
    pub fn ensure_slot(&self, parent: &str) -> Result<()> {
        let (running, max) = (self.running(parent)?, self.settings()?.max_children);
        anyhow::ensure!(running < max, "this session already has {running} child session{} running or waiting to start, and the limit is {max}. Wait for one to finish (list_child_sessions shows them), or raise \"Child sessions at once\" in Agent Cockpit's Settings → New sessions.", if running == 1 { "" } else { "s" });
        Ok(())
    }

    /// What `new` will run as, checked: harness and model asked for > the profile named > the
    /// default child profile (only when nothing was named) > the parent's harness. When no model was
    /// named and routing is active (`RoutingService`), the first fallback model that can run the
    /// request (on the harness asked for, if one was) replaces the profile's or the default model.
    /// `named_by`: who named a model, when one was.
    pub fn runtime(&self, new: &NewChild, parent: Harness, named_by: ModelSource) -> Result<Runtime> {
        let model = new.model.as_deref().map(str::trim).filter(|m| !m.is_empty()).map(str::to_owned);
        let profiles = ProfileService::new(self.db);
        let profile = match new.profile.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            Some(profile) => Some(profiles.find(profile)?),
            // A default that was deleted since is no default.
            None if new.harness.is_none() && model.is_none() => self.settings()?.default_profile.and_then(|id| profiles.get(&id).ok()),
            None => None,
        };
        let harness = new.harness.or(profile.as_ref().map(|p| p.input.harness)).unwrap_or(parent);
        if model.is_none() {
            let routing = RoutingService::new(self.db).state(chrono::Utc::now(), self.installed, None)?;
            for (fallback, choice) in routing.routed_choices() {
                // A harness the request named stands; a fallback that cannot take the request (its images) is skipped.
                if new.harness.is_some_and(|h| h != fallback.harness) {
                    continue;
                }
                let routed = Runtime { profile: profile.clone(), harness: fallback.harness, model: Some(fallback.model.clone()), choice };
                if check_runtime(new, &routed).is_ok() {
                    return Ok(routed);
                }
            }
        }
        let source = match (&model, profile.as_ref().and_then(|p| p.input.model.as_ref())) {
            (Some(_), _) => named_by,
            (None, Some(_)) => ModelSource::Profile,
            (None, None) => ModelSource::Default,
        };
        let runtime = Runtime { profile, harness, model, choice: ModelChoice::by(source) };
        check_runtime(new, &runtime)?;
        Ok(runtime)
    }

    /// Records a spawn request after checking the parent, the profile and the cap. With
    /// `inbox_item` it waits for that decision card (`AwaitingApproval`); without, it is `Queued`.
    /// `named_by`: who named the model, when `new` names one (the agent, or the user from the app).
    pub fn request(&self, new: &NewChild, inbox_item: Option<&str>, named_by: ModelSource) -> Result<ChildSession> {
        let task = new.task.trim();
        anyhow::ensure!(!task.is_empty(), "a child session needs a task prompt");
        let parent = SessionService::new(self.db).get(&new.parent_session_id)?.with_context(|| format!("no session {}", new.parent_session_id))?;
        anyhow::ensure!(parent.cwd.is_some(), "session {} has no folder, so a child cannot get a worktree of its repository", parent.id);
        let runtime = self.runtime(new, parent.harness, named_by)?;
        // A routed child runs on the fallback's harness; otherwise the harness asked for (`None`: the profile's, else the parent's).
        let harness = if runtime.choice.source == ModelSource::Routed { Some(runtime.harness) } else { new.harness };
        let (profile_id, model, choice) = (runtime.profile.map(|p| p.id), runtime.model, runtime.choice);
        self.ensure_slot(&parent.id)?;
        let id = cockpit_core::new_id();
        let state = if inbox_item.is_some() { ChildState::AwaitingApproval } else { ChildState::Queued };
        let images = (!new.images.is_empty()).then(|| serde_json::to_string(&new.images)).transpose()?;
        self.db.conn()?.execute(
            "INSERT INTO child_sessions (id, parent_session_id, task, profile_id, state, inbox_item_id, created_at, updated_at, harness, model, images, model_source, routed_window, routed_percent)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![id, parent.id, task, profile_id, state, inbox_item, cockpit_core::now(), harness, model, images, choice.source, choice.window, choice.used_percent],
        )?;
        self.get(&id)
    }

    pub fn get(&self, id: &str) -> Result<ChildSession> {
        self.db.conn()?.query_row(&format!("{SELECT} WHERE c.id = ?1"), [id], from_row).optional()?.with_context(|| format!("no child session {id}"))
    }

    /// The record of a session that was started as a child (by its session id).
    pub fn of_session(&self, session_id: &str) -> Result<Option<ChildSession>> {
        Ok(self.db.conn()?.query_row(&format!("{SELECT} WHERE c.session_id = ?1"), [session_id], from_row).optional()?)
    }

    /// A parent's children, oldest first, each with its session's state and last message.
    pub fn list(&self, parent: &str) -> Result<Vec<ChildSession>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("{SELECT} WHERE c.parent_session_id = ?1 ORDER BY c.rowid"))?;
        let rows = stmt.query_map([parent], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    fn set_state(&self, id: &str, from: ChildState, to: ChildState, error: Option<&str>) -> Result<bool> {
        let n = self.db.conn()?.execute("UPDATE child_sessions SET state = ?3, error = ?4, updated_at = ?5 WHERE id = ?1 AND state = ?2", params![id, from, to, error, cockpit_core::now()])?;
        Ok(n == 1)
    }

    /// The decision card was answered: approved children queue, the others are denied.
    pub fn decide(&self, id: &str, approved: bool) -> Result<ChildSession> {
        let to = if approved { ChildState::Queued } else { ChildState::Denied };
        anyhow::ensure!(self.set_state(id, ChildState::AwaitingApproval, to, None)?, "child session {id} is not waiting for approval");
        self.get(id)
    }

    /// The decision card was approved with another agent picked on it: `new` (what the user chose in
    /// place of what the agent asked for) is checked like a request, recorded, and the child queues.
    pub fn approve_as(&self, id: &str, new: &NewChild, parent: Harness) -> Result<(ChildSession, Runtime)> {
        let runtime = self.runtime(new, parent, ModelSource::User)?;
        let harness = if runtime.choice.source == ModelSource::Routed { Some(runtime.harness) } else { new.harness };
        let choice = &runtime.choice;
        let n = self.db.conn()?.execute(
            "UPDATE child_sessions SET profile_id = ?3, harness = ?4, model = ?5, state = ?6, error = NULL, updated_at = ?7, model_source = ?8, routed_window = ?9, routed_percent = ?10 WHERE id = ?1 AND state = ?2",
            params![id, ChildState::AwaitingApproval, runtime.profile.as_ref().map(|p| &p.id), harness, runtime.model, ChildState::Queued, cockpit_core::now(), choice.source, choice.window, choice.used_percent],
        )?;
        anyhow::ensure!(n == 1, "child session {id} is not waiting for approval");
        Ok((self.get(id)?, runtime))
    }

    /// Takes one queued child to start (`id` = that one, else the oldest). `None` when there is none;
    /// two processes draining at once never get the same child.
    pub fn claim(&self, id: Option<&str>) -> Result<Option<ChildSession>> {
        let candidates: Vec<String> = {
            let conn = self.db.conn()?;
            let mut stmt = conn.prepare("SELECT id FROM child_sessions WHERE state = ?1 AND (?2 IS NULL OR id = ?2) ORDER BY rowid")?;
            let rows = stmt.query_map(params![ChildState::Queued, id], |r| r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        for candidate in candidates {
            if self.set_state(&candidate, ChildState::Queued, ChildState::Starting, None)? {
                return self.get(&candidate).map(Some);
            }
        }
        Ok(None)
    }

    /// The claimed child's session is running. Only a child still `Starting` becomes `Started`: one that took so long
    /// that `reclaim_stale` failed it (and its parent was told so) stays failed.
    pub fn started(&self, id: &str, session_id: &str, worktree: &Worktree) -> Result<ChildSession> {
        let n = self.db.conn()?.execute(
            "UPDATE child_sessions SET state = ?2, session_id = ?3, workspace_id = ?4, worktree_path = ?5, branch = ?6, error = NULL, updated_at = ?7 WHERE id = ?1 AND state = ?8",
            params![id, ChildState::Started, session_id, worktree.workspace_id, worktree.path, worktree.branch, cockpit_core::now(), ChildState::Starting],
        )?;
        anyhow::ensure!(n == 1, "child session {id} was no longer being started when its session {session_id} began (its start took too long and was given up)");
        self.get(id)
    }

    /// Children left `Starting` since before `cutoff` (RFC3339): whoever was starting them stopped
    /// (the app quit or crashed mid-start). They are failed, so they free their slot. Returns them.
    pub fn reclaim_stale(&self, cutoff: &str) -> Result<Vec<ChildSession>> {
        let ids: Vec<String> = {
            let conn = self.db.conn()?;
            let mut stmt = conn.prepare("SELECT id FROM child_sessions WHERE state = ?1 AND updated_at < ?2 ORDER BY rowid")?;
            let rows = stmt.query_map(params![ChildState::Starting, cutoff], |r| r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        let mut reclaimed = Vec::new();
        for id in ids {
            if self.set_state(&id, ChildState::Starting, ChildState::Failed, Some("Agent Workspace stopped while this child session was being started"))? {
                reclaimed.push(self.get(&id)?);
            }
        }
        Ok(reclaimed)
    }

    pub fn failed(&self, id: &str, error: &str) -> Result<ChildSession> {
        self.db.conn()?.execute("UPDATE child_sessions SET state = ?2, error = ?3, updated_at = ?4 WHERE id = ?1", params![id, ChildState::Failed, error, cockpit_core::now()])?;
        self.get(id)
    }

    /// Archived children whose worktree is still there.
    pub fn to_clean(&self) -> Result<Vec<ChildSession>> {
        let conn = self.db.conn()?;
        // A removal that failed (uncommitted work) is not retried by the sweep: `error` holds why until the user decides.
        // A chat a rule archived because it went quiet keeps its worktree: nothing says its work is merged. (`archive_reason`
        // is set by a rule only; the user's archive and a merged-and-untouched one are the removal's cases.)
        let mut stmt = conn.prepare(&format!("{SELECT} WHERE c.workspace_id IS NOT NULL AND c.worktree_removed_at IS NULL AND c.error IS NULL AND s.archived_at IS NOT NULL AND s.archive_reason IS NOT ?1 ORDER BY c.rowid"))?;
        let rows = stmt.query_map([ArchiveReason::FinishedStale], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn cleaned(&self, id: &str) -> Result<()> {
        self.db.conn()?.execute("UPDATE child_sessions SET worktree_removed_at = ?2, error = NULL, updated_at = ?2 WHERE id = ?1", params![id, cockpit_core::now()])?;
        Ok(())
    }

    pub fn clean_failed(&self, id: &str, error: &str) -> Result<()> {
        self.db.conn()?.execute("UPDATE child_sessions SET error = ?2, updated_at = ?3 WHERE id = ?1", params![id, error, cockpit_core::now()])?;
        Ok(())
    }

    /// The nesting and the profiles of the sessions that have either: what a session list joins
    /// with its rows to indent children under their parent and show each session's agent.
    pub fn links(&self) -> Result<Vec<SessionLink>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(
            "SELECT s.id, s.parent_session_id, EXISTS (SELECT 1 FROM child_sessions c WHERE c.session_id = s.id), sp.profile_id, sp.profile_name
             FROM sessions s LEFT JOIN session_profiles sp ON sp.session_id = s.id
             WHERE s.parent_session_id IS NOT NULL OR sp.session_id IS NOT NULL
                OR s.id IN (SELECT parent_session_id FROM sessions WHERE parent_session_id IS NOT NULL)
             ORDER BY s.started_at, s.rowid",
        )?;
        let mut links: Vec<SessionLink> = stmt
            .query_map([], |r| {
                let parent: Option<String> = r.get(1)?;
                let spawned: bool = r.get(2)?;
                let kind = parent.as_ref().map(|_| if spawned { LinkKind::Child } else { LinkKind::Fork });
                Ok(SessionLink { session_id: r.get(0)?, parent_session_id: parent, kind, child_ids: vec![], profile_id: r.get(3)?, profile_name: r.get(4)? })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut children: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for link in &links {
            if let Some(parent) = &link.parent_session_id {
                children.entry(parent.clone()).or_default().push(link.session_id.clone());
            }
        }
        for link in &mut links {
            link.child_ids = children.remove(&link.session_id).unwrap_or_default();
        }
        Ok(links)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::routing::UsageWindowService;
    use cockpit_core::sessions::SessionSeen;
    use cockpit_core::types::{Harness, SessionOrigin};

    pub(crate) fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        db.migrate(crate::NAMESPACE, crate::MIGRATIONS).unwrap();
        (dir, db)
    }

    pub(crate) fn session(db: &Db, id: &str, state: SessionState, cwd: Option<&str>) {
        SessionService::new(db).seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin: SessionOrigin::App, state, cwd, transcript_path: None }).unwrap();
    }

    fn new(task: &str) -> NewChild {
        NewChild { parent_session_id: "parent".into(), task: task.into(), ..Default::default() }
    }

    fn worktree(n: &str) -> cockpit_core::project::Worktree {
        cockpit_core::project::Worktree { workspace_id: format!("ws-{n}"), path: format!("/wt/{n}"), branch: format!("child/{n}") }
    }

    #[test]
    fn the_cap_counts_children_still_at_work_and_says_so() {
        let (_dir, db) = db();
        let svc = ChildService::new(&db);
        session(&db, "parent", SessionState::Working, Some("/repo"));
        assert_eq!(svc.settings().unwrap(), ChildSettings { max_children: 3, require_approval: true, default_profile: None });
        assert!(svc.request(&new("  "), None, ModelSource::Agent).is_err());
        assert!(svc.request(&NewChild { parent_session_id: "ghost".into(), ..new("x") }, None, ModelSource::Agent).unwrap_err().to_string().contains("no session ghost"));
        assert!(svc.request(&NewChild { profile: Some("nobody".into()), ..new("x") }, None, ModelSource::Agent).unwrap_err().to_string().contains("no profile named"));
        let ids: Vec<String> = (1..=3).map(|n| svc.request(&new(&format!("task {n}")), None, ModelSource::Agent).unwrap().id).collect();
        let refused = svc.request(&new("task 4"), None, ModelSource::Agent).unwrap_err().to_string();
        assert!(refused.contains("already has 3 child sessions") && refused.contains("limit is 3"), "{refused}");
        // A child whose turn ended frees its slot; one still working does not.
        for (n, id) in ids.iter().enumerate() {
            let claimed = svc.claim(None).unwrap().unwrap();
            assert_eq!((&claimed.id, claimed.state), (id, ChildState::Starting));
            session(&db, &format!("c{n}"), SessionState::Working, Some("/wt"));
            svc.started(id, &format!("c{n}"), &worktree(&n.to_string())).unwrap();
        }
        assert!(svc.claim(None).unwrap().is_none());
        assert_eq!(svc.running("parent").unwrap(), 3);
        session(&db, "c0", SessionState::Idle, None);
        assert_eq!(svc.running("parent").unwrap(), 2);
        svc.request(&new("task 4"), None, ModelSource::Agent).unwrap();
        // The limit is the user's to change, within reason.
        assert!(svc.set_settings(ChildSettings { max_children: 0, require_approval: true, default_profile: None }).is_err());
        assert_eq!(svc.set_settings(ChildSettings { max_children: 5, require_approval: false, default_profile: None }).unwrap(), ChildSettings { max_children: 5, require_approval: false, default_profile: None });
        svc.request(&new("task 5"), None, ModelSource::Agent).unwrap();
    }

    #[test]
    fn routing_picks_the_first_installed_fallback_that_can_run_the_child_and_never_overrides_a_named_model() {
        use crate::routing::types::{ModelRef, RoutingSettings, UsageWindowKind};
        use crate::routing::windows::RateLimitReport;
        let (dir, db) = db();
        ProfileService::new(&db).seed().unwrap();
        let only_claude = |h: Harness| h == Harness::ClaudeCode;
        let every = |_: Harness| true;
        let svc = ChildService::new(&db).with_installed(&every);
        let builder = || NewChild { profile: Some("Builder".into()), ..new("build") };
        let run = |svc: &ChildService, n: &NewChild| {
            let r = svc.runtime(n, Harness::ClaudeCode, ModelSource::Agent).unwrap();
            (r.harness, r.model, r.choice.source)
        };
        let deepseek = ModelRef { harness: Harness::Opencode, model: "opencode-go/deepseek-v4.1".into() };
        let haiku = ModelRef { harness: Harness::ClaudeCode, model: "claude-haiku-5".into() };
        let report = |used: f64| UsageWindowService::new(&db).record_event(&RateLimitReport { status: "allowed", rate_limit_type: Some("seven_day"), resets_at: Some((chrono::Utc::now().timestamp() + 86_400) as u64), utilization: Some(used), is_using_overage: None }).unwrap();

        // No fallback configured: never routed, however much is used.
        report(0.99);
        assert_eq!(run(&svc, &builder()), (Harness::ClaudeCode, None, ModelSource::Profile));
        assert_eq!(run(&svc, &new("x")), (Harness::ClaudeCode, None, ModelSource::Default));

        RoutingService::new(&db).set_settings(&RoutingSettings { prefer_fallback_at: 80, fallback_models: vec![deepseek.clone(), haiku.clone()] }).unwrap();
        // Below the threshold: the profile's model, else the default.
        report(0.5);
        assert_eq!(run(&svc, &builder()), (Harness::ClaudeCode, None, ModelSource::Profile));
        // At or above it: the first installed fallback, and why.
        report(0.8);
        assert_eq!(run(&svc, &builder()), (Harness::Opencode, Some(deepseek.model.clone()), ModelSource::Routed));
        let choice = svc.runtime(&builder(), Harness::ClaudeCode, ModelSource::Agent).unwrap().choice;
        assert_eq!((choice.window, choice.used_percent.map(f64::round)), (Some(UsageWindowKind::SevenDay), Some(80.0)));
        // OpenCode not installed: the next fallback.
        assert_eq!(run(&ChildService::new(&db).with_installed(&only_claude), &builder()), (Harness::ClaudeCode, Some(haiku.model.clone()), ModelSource::Routed));
        // A harness the agent named stands: only a fallback on it is taken.
        assert_eq!(run(&svc, &NewChild { harness: Some(Harness::ClaudeCode), ..builder() }), (Harness::ClaudeCode, Some(haiku.model.clone()), ModelSource::Routed));
        assert_eq!(run(&svc, &NewChild { harness: Some(Harness::Codex), ..new("x") }), (Harness::Codex, None, ModelSource::Default));
        // A fallback that cannot take the request (OpenCode takes no images) is skipped.
        let png = dir.path().join("a.png");
        std::fs::write(&png, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]).unwrap();
        assert_eq!(run(&svc, &NewChild { images: vec![png.to_string_lossy().into_owned()], ..builder() }), (Harness::ClaudeCode, Some(haiku.model.clone()), ModelSource::Routed));
        // A named model always wins, and says who named it.
        assert_eq!(run(&svc, &NewChild { model: Some("opus".into()), ..builder() }), (Harness::ClaudeCode, Some("opus".into()), ModelSource::Agent));
        assert_eq!(svc.runtime(&NewChild { model: Some("opus".into()), ..builder() }, Harness::ClaudeCode, ModelSource::User).unwrap().choice.source, ModelSource::User);
    }

    #[test]
    fn a_child_whose_start_was_abandoned_is_failed_and_frees_its_slot() {
        let (_dir, db) = db();
        let svc = ChildService::new(&db);
        session(&db, "parent", SessionState::Working, Some("/repo"));
        let child = svc.request(&new("x"), None, ModelSource::Agent).unwrap();
        svc.claim(None).unwrap().unwrap();
        assert_eq!(svc.running("parent").unwrap(), 1);
        assert!(svc.reclaim_stale("2000-01-01T00:00:00Z").unwrap().is_empty(), "a start under way is left alone");
        let reclaimed = svc.reclaim_stale("2999-01-01T00:00:00Z").unwrap();
        assert_eq!((reclaimed.len(), reclaimed[0].id.as_str(), reclaimed[0].state), (1, child.id.as_str(), ChildState::Failed));
        assert!(reclaimed[0].error.as_deref().unwrap().contains("being started"));
        assert_eq!(svc.running("parent").unwrap(), 0);
        assert!(svc.started(&child.id, "late", &worktree("a")).unwrap_err().to_string().contains("no longer being started"));
        assert_eq!(svc.get(&child.id).unwrap().state, ChildState::Failed, "a failed child does not come back as started");
    }

    #[test]
    fn approval_queues_or_denies_and_the_parent_reads_state_and_result() {
        let (_dir, db) = db();
        let svc = ChildService::new(&db);
        ProfileService::new(&db).seed().unwrap();
        session(&db, "parent", SessionState::Working, Some("/repo"));
        let asked = svc.request(&NewChild { profile: Some("reviewer".into()), ..new("review the diff") }, Some("inbox-1"), ModelSource::Agent).unwrap();
        assert_eq!((asked.state, asked.profile_name.as_deref()), (ChildState::AwaitingApproval, Some("Reviewer")));
        assert!(svc.claim(None).unwrap().is_none(), "not started before it is approved");
        let denied = svc.request(&new("other"), Some("inbox-2"), ModelSource::Agent).unwrap();
        assert_eq!(svc.decide(&denied.id, false).unwrap().state, ChildState::Denied);
        assert!(svc.decide(&denied.id, true).is_err());
        assert_eq!(svc.decide(&asked.id, true).unwrap().state, ChildState::Queued);
        assert_eq!(svc.running("parent").unwrap(), 1);
        let claimed = svc.claim(Some(&asked.id)).unwrap().unwrap();
        session(&db, "child-1", SessionState::Working, Some("/wt/a"));
        SessionService::new(&db).set_field("child-1", "parent_session_id", Some("parent")).unwrap();
        svc.started(&claimed.id, "child-1", &worktree("a")).unwrap();
        session(&db, "child-1", SessionState::Idle, None);
        SessionService::new(&db).set_field("child-1", "summary", Some("Two issues found.")).unwrap();
        let listed = svc.list("parent").unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!((listed[0].state, listed[0].session_state, listed[0].result.as_deref(), listed[0].worktree_path.as_deref()), (ChildState::Started, Some(SessionState::Idle), Some("Two issues found."), Some("/wt/a")));
        assert_eq!(svc.of_session("child-1").unwrap().unwrap().id, asked.id);
        let failed = svc.request(&new("third"), None, ModelSource::Agent).unwrap();
        assert_eq!(svc.failed(&failed.id, "not a git repository").unwrap().error.as_deref(), Some("not a git repository"));

        // Nesting: the parent lists its child; a fork is told apart from a spawned child.
        session(&db, "fork-1", SessionState::Idle, None);
        SessionService::new(&db).set_field("fork-1", "parent_session_id", Some("parent")).unwrap();
        let links = svc.links().unwrap();
        let of = |id: &str| links.iter().find(|l| l.session_id == id).unwrap();
        assert_eq!(of("parent").child_ids, ["child-1", "fork-1"]);
        assert_eq!((of("child-1").kind, of("child-1").parent_session_id.as_deref(), of("fork-1").kind), (Some(LinkKind::Child), Some("parent"), Some(LinkKind::Fork)));

        // Archiving the child puts its worktree up for removal, once. A rule that archived it for being quiet leaves the worktree.
        assert!(svc.to_clean().unwrap().is_empty());
        let archive = cockpit_core::archive::ArchiveService::new(&db);
        archive.archive(cockpit_core::archive::Archivable::Session, "child-1", cockpit_core::types::ArchivedBy::Rule, Some(ArchiveReason::FinishedStale)).unwrap();
        assert!(svc.to_clean().unwrap().is_empty(), "quiet is not merged");
        archive.unarchive(cockpit_core::archive::Archivable::Session, "child-1").unwrap();
        cockpit_core::archive::ArchiveService::new(&db).archive(cockpit_core::archive::Archivable::Session, "child-1", cockpit_core::types::ArchivedBy::User, None).unwrap();
        assert_eq!(svc.to_clean().unwrap().len(), 1);
        svc.cleaned(&asked.id).unwrap();
        assert!(svc.to_clean().unwrap().is_empty() && svc.get(&asked.id).unwrap().worktree_removed);
    }
}
