//! Brag sheet: collect from GitHub, summarize sessions, review, digest, export.
use super::export;
use super::store;
use super::types::*;
use crate::gh::{GhPr, GitHub, PrState};
use crate::model::{clip, extract_json, CheapModel};
use crate::transcript::{self, Item, Transcript};
use anyhow::{Context, Result};
use chrono::{Duration, NaiveDate, Utc};
use cockpit_core::hook::HookEvent;
use cockpit_core::inbox::{InboxService, NewInboxItem};
use cockpit_core::types::{InboxKind, InboxState, SessionOrigin};
use cockpit_core::Db;
use serde_json::{json, Value};
use std::path::Path;

/// Characters of rendered session the model is given.
const RENDER_MAX: usize = 14_000;
const RENDER_HEAD: usize = 4_000;
/// Repos checked for releases per collect run.
const RELEASE_REPOS_MAX: usize = 10;
const CLEANUP_DEFAULT_DAYS: u32 = 30;

fn day(ts: &str) -> String {
    ts.chars().take(10).collect()
}

/// Conventional-commit prefixes are the only tag evidence a PR title carries.
fn tags_from_title(title: &str) -> Vec<BragTag> {
    let prefix: String = title.chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_lowercase();
    if !title[prefix.len()..].starts_with([':', '(', '!']) {
        return vec![];
    }
    match prefix.as_str() {
        "feat" | "feature" => vec![BragTag::Feature],
        "fix" | "bugfix" | "hotfix" | "revert" | "test" | "tests" => vec![BragTag::Reliability],
        "perf" => vec![BragTag::Perf],
        "docs" | "doc" => vec![BragTag::Docs],
        "chore" | "ci" | "build" | "infra" | "refactor" => vec![BragTag::Infra],
        _ => vec![],
    }
}

fn pr_entry(pr: &GhPr) -> NewBragEntry {
    let closed = pr.closed_at.as_deref().map(day);
    let (result, confidence, date) = match (pr.state, closed) {
        (PrState::Merged, Some(d)) => (format!("Merged {d}"), 0.9, d),
        (PrState::Merged, None) => ("Merged".to_owned(), 0.9, day(&pr.created_at)),
        (PrState::Closed, d) => ("Closed without merging".to_owned(), 0.3, d.unwrap_or_else(|| day(&pr.created_at))),
        (PrState::Open, _) => ("Open, not merged yet".to_owned(), 0.5, day(&pr.created_at)),
    };
    NewBragEntry {
        source_ref: format!("gh:pr:{}#{}", pr.repo, pr.number),
        source: BragSource::GithubPr,
        date,
        title: pr.title.clone(),
        problem: String::new(),
        action: format!("Authored PR #{}", pr.number),
        result,
        links: vec![pr.url.clone()],
        tags: tags_from_title(&pr.title),
        repo: Some(pr.repo.clone()),
        confidence,
        credited: Credited::Own,
        status: BragStatus::Candidate,
        session_id: None,
    }
}

/// A compact, readable rendering of a session for the summarizer: prompts, what the agent
/// said, one line per tool call. Long sessions keep their start and their end.
pub fn render_session(t: &Transcript) -> String {
    let mut lines: Vec<String> = vec![];
    let last_text = t.items.iter().rposition(|i| matches!(i, Item::AssistantText { .. }));
    for (i, item) in t.items.iter().enumerate() {
        match item {
            Item::Prompt { text, .. } => lines.push(format!("USER: {}", clip(text, 600))),
            Item::Interrupt { .. } => lines.push("USER interrupted the agent.".to_owned()),
            Item::AssistantText { text, .. } => lines.push(format!("AGENT: {}", clip(text, if Some(i) == last_text { 2000 } else { 300 }))),
            Item::ToolUse { name, input, .. } => {
                let what = ["description", "file_path", "command", "skill", "pattern", "prompt", "url", "query"].iter().find_map(|k| input.get(k).and_then(Value::as_str)).unwrap_or_default();
                lines.push(format!("  tool {name}: {}", clip(&what.replace('\n', " "), 120)));
            }
            Item::ToolResult { fault: Some(_), text, .. } => lines.push(format!("    failed: {}", clip(&text.replace('\n', " "), 120))),
            Item::ToolResult { .. } => {}
        }
    }
    let full = lines.join("\n");
    if full.chars().count() <= RENDER_MAX {
        return full;
    }
    let chars: Vec<char> = full.chars().collect();
    let head: String = chars[..RENDER_HEAD].iter().collect();
    let tail: String = chars[chars.len() - (RENDER_MAX - RENDER_HEAD)..].iter().collect();
    format!("{head}\n[... middle of the session left out ...]\n{tail}")
}

fn summary_prompt(t: &Transcript, repo: Option<&str>, rendered: &str) -> String {
    format!(
        "You write entries for an engineer's brag document from the log of one coding-agent session.\n\
         Say what was accomplished and why it mattered, not what the session looked like.\n\
         Rules: plain words, past tense, no inflation. Only claim what the log shows was finished. Use numbers only if they appear in the log. \
         If nothing of lasting value was finished (questions, exploration, abandoned or failed work), set worth_recording to false.\n\n\
         Answer with JSON only:\n\
         {{\"worth_recording\": true|false, \"title\": \"at most 80 characters\", \"problem\": \"the problem or need, one sentence\", \
         \"action\": \"what was done, one or two sentences\", \"result\": \"the outcome and why it mattered, one sentence; empty if the log does not show one\", \
         \"tags\": [any of \"feature\", \"reliability\", \"perf\", \"mentoring\", \"review\", \"infra\", \"docs\", \"learning\"], \
         \"confidence\": 0.0 to 1.0, how sure you are the work was completed}}\n\n\
         Repository: {}\nBranch: {}\nPull requests opened: {}\n\nSession log:\n{}",
        repo.unwrap_or("unknown"),
        t.branch.as_deref().unwrap_or("unknown"),
        if t.pr_urls.is_empty() { "none".to_owned() } else { t.pr_urls.join(", ") },
        rendered
    )
}

pub struct BragService<'a> {
    db: &'a Db,
}

impl<'a> BragService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// `Stop` / `SessionEnd`: queue a summary. The model runs later, in `process`.
    pub fn on_hook(&self, e: &HookEvent) -> Result<()> {
        if matches!(e.name.as_str(), "Stop" | "SessionEnd") {
            store::enqueue_job(&self.db.conn()?, &e.session_id, e.transcript_path.as_deref(), e.cwd.as_deref())?;
        }
        Ok(())
    }

    /// Queues a transcript by hand (session id = file name), e.g. to summarize an old session.
    pub fn enqueue_transcript(&self, path: &Path) -> Result<String> {
        anyhow::ensure!(path.is_file(), "no transcript at {}", path.display());
        let session_id = path.file_stem().context("transcript path has no file name")?.to_string_lossy().into_owned();
        store::enqueue_job(&self.db.conn()?, &session_id, Some(&path.to_string_lossy()), None)?;
        Ok(session_id)
    }

    /// Pulls the user's GitHub activity of the last `since_days` into candidate entries.
    /// One failing source does not stop the others; failures are listed in the summary.
    pub fn collect(&self, gh: &dyn GitHub, since_days: u32) -> Result<CollectSummary> {
        let since = (Utc::now() - Duration::days(i64::from(since_days))).format("%Y-%m-%d").to_string();
        let mut summary = CollectSummary { since: since.clone(), ..Default::default() };
        let mut entries: Vec<NewBragEntry> = vec![];
        let mut repos: Vec<String> = vec![];

        match gh.authored_prs(&since) {
            Ok(prs) => {
                summary.prs = prs.len() as u32;
                for pr in &prs {
                    if !repos.contains(&pr.repo) {
                        repos.push(pr.repo.clone());
                    }
                    entries.push(pr_entry(pr));
                }
            }
            Err(e) => summary.errors.push(format!("pull requests: {e:#}")),
        }
        match gh.reviews_given(&since) {
            Ok(reviews) => {
                summary.reviews = reviews.len() as u32;
                entries.extend(reviews.iter().map(|r| NewBragEntry {
                    source_ref: format!("gh:review:{}#{}", r.pr.repo, r.pr.number),
                    source: BragSource::GithubReview,
                    date: day(&r.last_at),
                    title: format!("Reviewed PR #{}: {}", r.pr.number, r.pr.title),
                    problem: String::new(),
                    action: format!("Submitted {} review{} on @{}'s PR, {} with written feedback or requested changes", r.count, if r.count == 1 { "" } else { "s" }, r.author, r.substantive),
                    result: String::new(),
                    links: vec![r.pr.url.clone()],
                    tags: vec![BragTag::Review],
                    repo: Some(r.pr.repo.clone()),
                    confidence: if r.substantive > 0 { 0.7 } else { 0.5 },
                    credited: Credited::Own,
                    status: BragStatus::Candidate,
                    session_id: None,
                }));
            }
            Err(e) => summary.errors.push(format!("reviews: {e:#}")),
        }
        match gh.issues_closed(&since) {
            Ok(issues) => {
                summary.issues = issues.len() as u32;
                entries.extend(issues.iter().map(|i| NewBragEntry {
                    source_ref: format!("gh:issue:{}#{}", i.repo, i.number),
                    source: BragSource::GithubIssue,
                    date: day(&i.closed_at),
                    title: format!("Closed issue #{}: {}", i.number, i.title),
                    problem: String::new(),
                    action: String::new(),
                    result: format!("Closed {}", day(&i.closed_at)),
                    links: vec![i.url.clone()],
                    tags: vec![],
                    repo: Some(i.repo.clone()),
                    confidence: 0.6,
                    credited: Credited::Own,
                    status: BragStatus::Candidate,
                    session_id: None,
                }));
            }
            Err(e) => summary.errors.push(format!("issues: {e:#}")),
        }
        for repo in repos.iter().take(RELEASE_REPOS_MAX) {
            match gh.releases(repo, &since) {
                Ok(releases) => {
                    summary.releases += releases.len() as u32;
                    entries.extend(releases.iter().map(|r| NewBragEntry {
                        source_ref: format!("gh:release:{}@{}", r.repo, r.tag),
                        source: BragSource::GithubRelease,
                        date: day(&r.published_at),
                        title: format!("Released {} {}", r.repo, if r.name.is_empty() { &r.tag } else { &r.name }),
                        problem: String::new(),
                        action: String::new(),
                        result: format!("Published {}", day(&r.published_at)),
                        links: vec![r.url.clone()],
                        tags: vec![],
                        repo: Some(r.repo.clone()),
                        confidence: 0.8,
                        credited: Credited::Own,
                        status: BragStatus::Candidate,
                        session_id: None,
                    }));
                }
                Err(e) => summary.errors.push(format!("releases of {repo}: {e:#}")),
            }
        }

        let conn = self.db.conn()?;
        let tx = conn.unchecked_transaction()?;
        for entry in &entries {
            match store::upsert_entry(&tx, entry)?.1 {
                Upserted::Inserted => summary.new_entries += 1,
                Upserted::Refreshed => summary.refreshed_entries += 1,
                Upserted::Kept => {}
            }
        }
        tx.commit()?;
        Ok(summary)
    }

    /// Drains queued session summaries through the cheap model.
    pub fn process(&self, model: &dyn CheapModel, opts: &ProcessOptions) -> Result<ProcessSummary> {
        let conn = self.db.conn()?;
        let jobs = match &opts.session {
            Some(id) => vec![store::job(&conn, id)?.with_context(|| format!("no queued summary for session {id}"))?],
            None => {
                let quiet_since = (Utc::now() - Duration::minutes(opts.idle_minutes)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
                store::pending_jobs(&conn, &quiet_since, opts.limit)?
            }
        };
        let mut summary = ProcessSummary::default();
        for job in jobs {
            match self.summarize(&conn, model, &job) {
                Ok(Some(id)) => {
                    store::finish_job(&conn, &job.session_id, JobState::Done, None)?;
                    summary.entries.push(id);
                }
                Ok(None) => {
                    store::finish_job(&conn, &job.session_id, JobState::Skipped, None)?;
                    summary.skipped.push(job.session_id);
                }
                Err(e) => {
                    let message = format!("{e:#}");
                    store::finish_job(&conn, &job.session_id, JobState::Failed, Some(&message))?;
                    summary.failed.push((job.session_id, message));
                }
            }
        }
        Ok(summary)
    }

    /// One session → at most one candidate entry. `None` when there is nothing to record.
    fn summarize(&self, conn: &rusqlite::Connection, model: &dyn CheapModel, job: &BragJob) -> Result<Option<String>> {
        let path = job.transcript_path.as_deref().context("the hook did not report a transcript path")?;
        anyhow::ensure!(Path::new(path).is_file(), "transcript {path} is gone (Claude Code deletes transcripts after cleanupPeriodDays; see `cockpit brag doctor`)");
        let t = transcript::parse_file(Path::new(path), false)?;
        let prompts = t.items.iter().filter(|i| matches!(i, Item::Prompt { .. })).count();
        let tool_calls = t.items.iter().filter(|i| matches!(i, Item::ToolUse { .. })).count();
        // A session where the agent did nothing but talk has no accomplishment to record.
        if prompts == 0 || tool_calls == 0 {
            return Ok(None);
        }
        let cwd = t.cwd.clone().or_else(|| job.cwd.clone());
        let repo = cwd.as_deref().and_then(|c| crate::telemetry::inventory::repo_for_cwd(Path::new(c)));
        let answer = model.complete(&summary_prompt(&t, repo.as_deref(), &render_session(&t)))?;
        let s: SessionSummary = serde_json::from_value(extract_json(&answer)?).context("model answer does not have the expected fields")?;
        if !s.worth_recording || s.title.trim().is_empty() {
            return Ok(None);
        }
        let delegated = store::session_origin(conn, &job.session_id)?.as_deref() == Some(&SessionOrigin::Workflow.to_string());
        let mut links = t.pr_urls.clone();
        links.push(format!("file://{path}"));
        let entry = NewBragEntry {
            source_ref: format!("session:{}", job.session_id),
            source: BragSource::Session,
            date: day(t.last_ts.as_deref().unwrap_or(&job.enqueued_at)),
            title: clip(s.title.trim(), 120),
            problem: s.problem.trim().to_owned(),
            action: s.action.trim().to_owned(),
            result: s.result.trim().to_owned(),
            links,
            tags: s.tags.iter().filter_map(|t| t.parse().ok()).collect(),
            repo,
            // A model's reading of a log is never as sure as a merged PR.
            confidence: (s.confidence.clamp(0.0, 1.0) * if t.pr_urls.is_empty() { 0.7 } else { 0.9 } * 100.0).round() / 100.0,
            credited: if delegated { Credited::Delegated } else { Credited::Own },
            status: BragStatus::Candidate,
            session_id: Some(job.session_id.clone()),
        };
        Ok(Some(store::upsert_entry(conn, &entry)?.0))
    }

    /// A manual entry: the user's own words, approved as written.
    pub fn add(&self, mut entry: NewBragEntry) -> Result<BragEntry> {
        anyhow::ensure!(!entry.title.trim().is_empty(), "an entry needs a title");
        anyhow::ensure!(NaiveDate::parse_from_str(&entry.date, "%Y-%m-%d").is_ok(), "date must be YYYY-MM-DD, got {}", entry.date);
        entry.source = BragSource::Manual;
        entry.source_ref = format!("manual:{}", cockpit_core::new_id());
        let conn = self.db.conn()?;
        let (id, _) = store::upsert_entry(&conn, &entry)?;
        store::resolve(&conn, &id)
    }

    pub fn list(&self, status: Option<BragStatus>, from: Option<&str>, to: Option<&str>) -> Result<Vec<BragEntry>> {
        store::list(&self.db.conn()?, status, from, to)
    }

    /// Sets the status of entries given by id or unique id prefix. All ids are checked first.
    pub fn set_status(&self, ids: &[String], status: BragStatus) -> Result<Vec<BragEntry>> {
        let conn = self.db.conn()?;
        let entries = ids.iter().map(|id| store::resolve(&conn, id)).collect::<Result<Vec<_>>>()?;
        for e in &entries {
            store::set_status(&conn, &e.id, status)?;
        }
        Ok(entries)
    }

    /// Changes the text of the entry with this id or unique id prefix. A title cannot be emptied.
    pub fn edit(&self, id: &str, edit: &BragEdit) -> Result<BragEntry> {
        anyhow::ensure!(!edit.title.as_deref().is_some_and(|t| t.trim().is_empty()), "an entry needs a title");
        let conn = self.db.conn()?;
        let entry = store::resolve(&conn, id)?;
        for (column, value) in [("title", &edit.title), ("problem", &edit.problem), ("action", &edit.action), ("result", &edit.result)] {
            if let Some(value) = value {
                store::set_text(&conn, &entry.id, column, value.trim())?;
            }
        }
        store::resolve(&conn, &entry.id)
    }

    /// Puts the week's entries in the inbox as one digest to edit and approve. Replaces an
    /// unanswered digest of the same week. `None` when the week has no entries.
    pub fn digest_week(&self, today: NaiveDate) -> Result<Option<String>> {
        let (from, to) = export::period_range(Period::Week, today);
        let conn = self.db.conn()?;
        let entries: Vec<BragEntry> = store::list(&conn, None, Some(&from.to_string()), Some(&to.to_string()))?.into_iter().filter(|e| e.entry.status != BragStatus::Hidden).collect();
        if entries.is_empty() {
            return Ok(None);
        }
        let ids: Vec<String> = entries.iter().map(|e| e.id.clone()).collect();
        let inbox = InboxService::new(self.db);
        let inbox_id = inbox.create(NewInboxItem {
            kind: InboxKind::Digest,
            session_id: None,
            work_item_id: None,
            title: format!("Brag digest: week of {from}"),
            body: export::digest_body(from, to, &entries),
            payload: json!({
                "kind": "brag_weekly", "period_start": from.to_string(), "period_end": to.to_string(), "entries": entries,
                "answer": {"approve": "list of entry ids, or \"all\"", "hide": "list of entry ids", "edits": "{entry id: {title|problem|action|result: text}}"},
            }),
        })?;
        if let Some(old) = store::record_digest(&conn, &inbox_id, &from.to_string(), &ids)? {
            if inbox.get(&old)?.is_some_and(|i| i.state == InboxState::Open) {
                inbox.dismiss(&old)?;
            }
        }
        Ok(Some(inbox_id))
    }

    /// Applies answered digests: `{"approve": [ids]|"all", "hide": [ids], "edits": {id: {field: text}}}`.
    /// Returns how many entries changed.
    pub fn apply_digests(&self) -> Result<u32> {
        let conn = self.db.conn()?;
        let inbox = InboxService::new(self.db);
        let mut changed = 0;
        for (inbox_id, entry_ids) in store::open_digests(&conn)? {
            let Some(item) = inbox.get(&inbox_id)? else { continue };
            if item.state == InboxState::Open {
                continue;
            }
            let answer = item.answer.unwrap_or(Value::Null);
            let id_list = |key: &str| -> Vec<String> {
                match answer.get(key) {
                    Some(Value::String(s)) if s == "all" => entry_ids.clone(),
                    Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
                    _ => vec![],
                }
            };
            // Edits first, so an edited entry is approved as edited. Ids outside this digest are refused.
            for (id, fields) in answer.get("edits").and_then(Value::as_object).into_iter().flatten() {
                let entry = store::resolve(&conn, id)?;
                anyhow::ensure!(entry_ids.contains(&entry.id), "digest {inbox_id} does not contain entry {id}");
                for (column, value) in fields.as_object().into_iter().flatten() {
                    store::set_text(&conn, &entry.id, column, value.as_str().context("an edit must be text")?)?;
                    changed += 1;
                }
            }
            for (key, status) in [("approve", BragStatus::Approved), ("hide", BragStatus::Hidden)] {
                for id in id_list(key) {
                    let entry = store::resolve(&conn, &id)?;
                    anyhow::ensure!(entry_ids.contains(&entry.id), "digest {inbox_id} does not contain entry {id}");
                    store::set_status(&conn, &entry.id, status)?;
                    changed += 1;
                }
            }
            store::mark_digest_applied(&conn, &inbox_id)?;
        }
        Ok(changed)
    }

    /// The brag document for the period containing `anchor`. Approved entries only, unless
    /// candidates are asked for (they are then marked as unreviewed).
    pub fn export(&self, period: Period, format: ExportFormat, anchor: NaiveDate, include_candidates: bool, today: NaiveDate) -> Result<String> {
        self.apply_digests()?;
        let (from, to) = export::period_range(period, anchor);
        let entries: Vec<BragEntry> = store::list(&self.db.conn()?, None, Some(&from.to_string()), Some(&to.to_string()))?
            .into_iter()
            .filter(|e| e.entry.status == BragStatus::Approved || (include_candidates && e.entry.status == BragStatus::Candidate))
            .collect();
        match format {
            ExportFormat::Md => Ok(export::render_md(period, from, to, &entries, today)),
        }
    }

    /// Checks what the brag sheet depends on. The main gotcha: Claude Code deletes transcripts
    /// after `cleanupPeriodDays` (default 30), so sessions must be summarized before that.
    pub fn doctor(&self, claude_home: &Path) -> Result<DoctorReport> {
        let settings_path = claude_home.join("settings.json");
        let settings: Option<Value> = std::fs::read_to_string(&settings_path).ok().and_then(|s| serde_json::from_str(&s).ok());
        let configured = settings.as_ref().and_then(|s| s.get("cleanupPeriodDays")).and_then(Value::as_u64);
        let cleanup = configured.map_or(CLEANUP_DEFAULT_DAYS, |d| d as u32);
        let conn = self.db.conn()?;
        let (pending, oldest) = store::job_stats(&conn, JobState::Pending)?;
        let (failed, _) = store::job_stats(&conn, JobState::Failed)?;
        let missing = store::pending_jobs(&conn, "9999", u32::MAX)?.iter().filter(|j| !j.transcript_path.as_deref().is_some_and(|p| Path::new(p).is_file())).count() as u32;
        let oldest_days = oldest.as_deref().and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()).map(|t| (Utc::now() - t.with_timezone(&Utc)).num_days());
        let runs = |program: &str, arg: &str| std::process::Command::new(program).arg(arg).output().is_ok_and(|o| o.status.success());
        let (gh_ok, claude_ok) = (std::process::Command::new("gh").args(["auth", "token"]).output().is_ok_and(|o| o.status.success()), runs("claude", "--version"));

        let mut warnings = vec![];
        if settings.is_none() {
            warnings.push(format!("Could not read {}; assuming the default cleanupPeriodDays of {CLEANUP_DEFAULT_DAYS}.", settings_path.display()));
        }
        warnings.push(format!(
            "Claude Code deletes session transcripts after cleanupPeriodDays = {cleanup}{}. A session not summarized by `cockpit brag process` before then is lost to the brag sheet. \
             Run `brag process` on a schedule, or raise \"cleanupPeriodDays\" in {} (the lead applies settings changes).",
            if configured.is_none() { " (the default; not set in settings.json)" } else { "" },
            settings_path.display()
        ));
        if oldest_days.is_some_and(|d| d + 7 >= i64::from(cleanup)) {
            warnings.push(format!("The oldest queued session is {} days old: its transcript is about to be deleted. Run `cockpit brag process` now.", oldest_days.unwrap_or(0)));
        }
        if missing > 0 {
            warnings.push(format!("{missing} queued sessions have no transcript on disk any more and cannot be summarized."));
        }
        if !gh_ok {
            warnings.push("`gh` is missing or not logged in: `brag collect` and `skills outcomes` will fail (`gh auth login`).".to_owned());
        }
        if !claude_ok {
            warnings.push("`claude` is not on PATH: `brag process` cannot summarize sessions.".to_owned());
        }
        Ok(DoctorReport {
            settings_path: settings_path.to_string_lossy().into_owned(),
            cleanup_period_days: cleanup,
            cleanup_is_default: configured.is_none(),
            pending_jobs: pending,
            pending_missing_transcript: missing,
            oldest_pending_days: oldest_days,
            failed_jobs: failed,
            gh_ok,
            claude_ok,
            warnings,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gh::fake::{pr, FakeGitHub};
    use crate::gh::{GhIssue, GhRelease, GhReview};
    use crate::model::fake::FakeModel;
    use crate::transcript::fixtures;
    use cockpit_core::sessions::{SessionSeen, SessionService};
    use cockpit_core::types::{Harness, SessionState};
    use std::path::PathBuf;

    fn db() -> (tempfile::TempDir, Db) {
        let tmp = tempfile::tempdir().unwrap();
        let db = Db::open(&tmp.path().join("cockpit.db")).unwrap();
        crate::init(&db).unwrap();
        (tmp, db)
    }

    fn github() -> FakeGitHub {
        FakeGitHub {
            prs: vec![pr("o/app", 7, "feat: live rating updates", PrState::Merged), pr("o/app", 8, "wip thing", PrState::Open)],
            reviews: vec![GhReview { pr: pr("o/lib", 3, "fix parser", PrState::Open), author: "sam".into(), count: 2, substantive: 1, last_at: "2026-12-03T09:00:00Z".into() }],
            issues: vec![GhIssue { repo: "o/app".into(), number: 28, title: "crash when logged out".into(), url: "https://github.com/o/app/issues/28".into(), closed_at: "2026-12-02T03:00:00Z".into() }],
            releases: vec![GhRelease { repo: "o/app".into(), tag: "v1.2".into(), name: String::new(), url: "https://github.com/o/app/releases/tag/v1.2".into(), published_at: "2026-12-04T00:00:00Z".into() }],
            ..Default::default()
        }
    }

    fn stop(svc: &BragService, session: &str, transcript: &Path) {
        let payload = json!({"hook_event_name": "Stop", "session_id": session, "transcript_path": transcript, "cwd": "/work/app"});
        svc.on_hook(&HookEvent::parse(Harness::ClaudeCode, &payload.to_string()).unwrap()).unwrap();
    }

    fn transcript(tmp: &tempfile::TempDir, name: &str) -> PathBuf {
        let path = tmp.path().join(format!("{name}.jsonl"));
        std::fs::write(&path, fixtures::SESSION).unwrap();
        path
    }

    const GOOD: &str = r#"Here is the entry:
```json
{"worth_recording": true, "title": "Reviewed and committed the staged diff", "problem": "The staged diff needed an independent review before commit.",
 "action": "Ran a codex review limited to staged files and committed them.", "result": "The change was committed and a PR opened.",
 "tags": ["review", "nonsense"], "confidence": 0.8}
```"#;

    fn now_opts(session: Option<&str>) -> ProcessOptions {
        ProcessOptions { limit: 10, session: session.map(str::to_owned), idle_minutes: 0 }
    }

    #[test]
    fn collect_is_idempotent_and_keeps_reviewed_entries() {
        let (_tmp, db) = db();
        let svc = BragService::new(&db);
        let mut gh = github();
        let s = svc.collect(&gh, 14).unwrap();
        assert_eq!((s.prs, s.reviews, s.issues, s.releases, s.new_entries, s.refreshed_entries), (2, 1, 1, 1, 5, 0));
        assert!(s.errors.is_empty());

        let entries = svc.list(None, None, None).unwrap();
        let merged = entries.iter().find(|e| e.entry.source_ref == "gh:pr:o/app#7").unwrap();
        assert_eq!((merged.entry.date.as_str(), merged.entry.result.as_str(), merged.entry.tags.clone(), merged.entry.confidence), ("2026-12-02", "Merged 2026-12-02", vec![BragTag::Feature], 0.9));
        assert_eq!((merged.entry.status, merged.entry.credited, merged.entry.links.clone()), (BragStatus::Candidate, Credited::Own, vec!["https://github.com/o/app/pull/7".to_owned()]));
        let review = entries.iter().find(|e| e.entry.source == BragSource::GithubReview).unwrap();
        assert!(review.entry.action.contains("2 reviews on @sam's PR, 1 with written feedback"));

        // Approve one, then the PR gets merged and both titles change upstream.
        svc.set_status(&[merged.id[..8].to_owned()], BragStatus::Approved).unwrap();
        gh.prs[0].title = "feat: renamed".into();
        gh.prs[1] = pr("o/app", 8, "wip thing", PrState::Merged);
        let s = svc.collect(&gh, 14).unwrap();
        assert_eq!((s.new_entries, s.refreshed_entries), (0, 4));
        let entries = svc.list(None, None, None).unwrap();
        assert_eq!(entries.len(), 5);
        assert_eq!(entries.iter().find(|e| e.entry.source_ref == "gh:pr:o/app#7").unwrap().entry.title, "feat: live rating updates");
        assert_eq!(entries.iter().find(|e| e.entry.source_ref == "gh:pr:o/app#8").unwrap().entry.result, "Merged 2026-12-02");
        assert_eq!(svc.list(Some(BragStatus::Approved), None, None).unwrap().len(), 1);
    }

    #[test]
    fn stop_hook_queues_and_process_writes_a_candidate() {
        let (tmp, db) = db();
        let svc = BragService::new(&db);
        let path = transcript(&tmp, "sess-1");
        stop(&svc, "sess-1", &path);
        stop(&svc, "sess-1", &path);

        // Still inside the idle window: left alone, the model is not called.
        let idle = FakeModel::new(vec![]);
        let waiting = svc.process(&idle, &ProcessOptions { limit: 10, session: None, idle_minutes: 10 }).unwrap();
        assert_eq!(waiting, ProcessSummary::default());

        let model = FakeModel::new(vec![Ok(GOOD.into())]);
        let s = svc.process(&model, &now_opts(None)).unwrap();
        assert_eq!((s.entries.len(), s.skipped.len(), s.failed.len()), (1, 0, 0));
        let prompt = model.prompts.borrow()[0].clone();
        assert!(prompt.contains("USER: please review my diff with codex") && prompt.contains("tool Bash: Run codex review") && prompt.contains("failed: Exit code 1"));
        assert!(prompt.contains("Pull requests opened: https://github.com/o/app/pull/7") && prompt.contains("AGENT: Committed the staged files"));

        let e = &svc.list(None, None, None).unwrap()[0];
        assert_eq!((e.entry.source, e.entry.source_ref.as_str(), e.entry.date.as_str()), (BragSource::Session, "session:sess-1", "2026-12-01"));
        assert_eq!((e.entry.tags.clone(), e.entry.credited, e.entry.status, e.entry.confidence), (vec![BragTag::Review], Credited::Own, BragStatus::Candidate, 0.72));
        assert_eq!(e.entry.links, vec!["https://github.com/o/app/pull/7".to_owned(), format!("file://{}", path.display())]);
        assert_eq!(e.entry.session_id.as_deref(), Some("sess-1"));

        // Nothing is pending now; a later Stop queues the session again and refreshes the same entry.
        assert_eq!(svc.process(&FakeModel::new(vec![]), &now_opts(None)).unwrap(), ProcessSummary::default());
        stop(&svc, "sess-1", &path);
        svc.process(&FakeModel::new(vec![Ok(GOOD.replace("Reviewed and committed", "Reviewed, fixed and committed"))]), &now_opts(None)).unwrap();
        let entries = svc.list(None, None, None).unwrap();
        assert_eq!((entries.len(), entries[0].entry.title.as_str()), (1, "Reviewed, fixed and committed the staged diff"));
    }

    #[test]
    fn workflow_sessions_are_credited_as_delegated() {
        let (tmp, db) = db();
        let svc = BragService::new(&db);
        let path = transcript(&tmp, "wf-1");
        SessionService::new(&db).seen(&SessionSeen { id: "wf-1", harness: Harness::ClaudeCode, origin: SessionOrigin::Workflow, state: SessionState::Done, cwd: None, transcript_path: None }).unwrap();
        stop(&svc, "wf-1", &path);
        svc.process(&FakeModel::new(vec![Ok(GOOD.into())]), &now_opts(Some("wf-1"))).unwrap();
        assert_eq!(svc.list(None, None, None).unwrap()[0].entry.credited, Credited::Delegated);
    }

    #[test]
    fn process_skips_and_fails_loudly() {
        let (tmp, db) = db();
        let svc = BragService::new(&db);
        stop(&svc, "a", &transcript(&tmp, "a"));
        stop(&svc, "b", &transcript(&tmp, "b"));
        stop(&svc, "c", &tmp.path().join("gone.jsonl"));
        let talk = tmp.path().join("d.jsonl");
        std::fs::write(&talk, r#"{"type":"user","message":{"role":"user","content":"what is a monad"},"uuid":"u1","timestamp":"2026-12-01T10:00:00Z"}"#).unwrap();
        stop(&svc, "d", &talk);
        assert_eq!(svc.enqueue_transcript(&transcript(&tmp, "e")).unwrap(), "e");

        let model = FakeModel::new(vec![Ok(r#"{"worth_recording": false}"#.into()), Err(anyhow::anyhow!("`claude -p` failed: not logged in")), Ok("I cannot help".into())]);
        let s = svc.process(&model, &now_opts(None)).unwrap();
        assert!(s.entries.is_empty());
        assert_eq!(s.skipped, vec!["a".to_owned(), "d".to_owned()]);
        let failed: Vec<(&str, bool)> = s.failed.iter().map(|(id, e)| (id.as_str(), e.contains("not logged in") || e.contains("is gone") || e.contains("no JSON object"))).collect();
        assert_eq!(failed, vec![("b", true), ("c", true), ("e", true)]);
        assert!(svc.process(&model, &now_opts(Some("nope"))).is_err());
        let r = svc.doctor(tmp.path()).unwrap();
        assert_eq!((r.pending_jobs, r.failed_jobs), (0, 3));
    }

    #[test]
    fn digest_goes_to_the_inbox_and_answers_are_applied() {
        let (_tmp, db) = db();
        let svc = BragService::new(&db);
        let today: NaiveDate = "2026-12-06".parse().unwrap();
        assert_eq!(svc.digest_week(today).unwrap(), None);
        svc.collect(&github(), 14).unwrap();
        let entries = svc.list(None, None, None).unwrap();
        svc.set_status(&[entries[0].id.clone()], BragStatus::Hidden).unwrap();

        let first = svc.digest_week(today).unwrap().unwrap();
        let second = svc.digest_week(today).unwrap().unwrap();
        let inbox = InboxService::new(&db);
        assert_eq!(inbox.get(&first).unwrap().unwrap().state, InboxState::Dismissed);
        let item = inbox.get(&second).unwrap().unwrap();
        assert_eq!((item.kind, item.title.as_str()), (InboxKind::Digest, "Brag digest: week of 2026-11-30"));
        assert_eq!(item.payload["entries"].as_array().unwrap().len(), 4);
        assert!(item.body.contains("## Your work") && item.body.contains(&entries[1].id[..8]) && !item.body.contains(&entries[0].id[..8]));

        assert_eq!(svc.apply_digests().unwrap(), 0);
        let (edit, hide) = (&entries[1].id, &entries[2].id);
        inbox.answer(&second, &json!({"approve": "all", "hide": [hide], "edits": {(&edit[..8]): {"result": "Shipped to all users"}}})).unwrap();
        assert_eq!(svc.apply_digests().unwrap(), 6);
        assert_eq!(svc.apply_digests().unwrap(), 0);
        let after = svc.list(None, None, None).unwrap();
        let get = |id: &str| after.iter().find(|e| e.id == id).unwrap();
        assert_eq!((get(edit).entry.status, get(edit).entry.result.as_str()), (BragStatus::Approved, "Shipped to all users"));
        assert_eq!(get(hide).entry.status, BragStatus::Hidden);
        assert_eq!(get(&entries[0].id).entry.status, BragStatus::Hidden);
    }

    #[test]
    fn export_uses_brag_document_sections_and_requires_evidence() {
        let (tmp, db) = db();
        let svc = BragService::new(&db);
        let today: NaiveDate = "2026-12-06".parse().unwrap();
        svc.collect(&github(), 14).unwrap();
        SessionService::new(&db).seen(&SessionSeen { id: "wf-1", harness: Harness::ClaudeCode, origin: SessionOrigin::Workflow, state: SessionState::Done, cwd: None, transcript_path: None }).unwrap();
        stop(&svc, "wf-1", &transcript(&tmp, "wf-1"));
        svc.process(&FakeModel::new(vec![Ok(GOOD.into())]), &now_opts(None)).unwrap();
        let manual = |title: &str, links: Vec<String>| NewBragEntry {
            source_ref: String::new(),
            source: BragSource::Manual,
            date: "2026-12-05".into(),
            title: title.into(),
            problem: "Onboarding took a week".into(),
            action: "Wrote the setup guide".into(),
            result: "New hires are productive on day two".into(),
            links,
            tags: vec![BragTag::Docs],
            repo: None,
            confidence: 1.0,
            credited: Credited::Own,
            status: BragStatus::Approved,
            session_id: None,
        };
        svc.add(manual("Setup guide", vec!["https://wiki.example.com/setup guide".into()])).unwrap();
        let unlinked = svc.add(manual("No proof", vec![])).unwrap();
        assert!(svc.add(NewBragEntry { date: "yesterday".into(), ..manual("x", vec![]) }).is_err());

        // Candidates stay out until approved or asked for.
        let doc = svc.export(Period::Month, ExportFormat::Md, today, false, today).unwrap();
        assert!(doc.starts_with("# Brag document: month of 2026-12-01 to 2026-12-31"));
        assert!(doc.contains("1 items, 1 approved") && !doc.contains("live rating updates"));
        assert!(doc.contains("- **New hires are productive on day two.** Wrote the setup guide. Problem: Onboarding took a week. Evidence: [wiki.example.com/setup guide](https://wiki.example.com/setup%20guide). (2026-12-05)"));
        assert!(doc.contains(&format!("1 entries left out because they have no evidence link: {}.", &unlinked.id[..8])));

        let doc = svc.export(Period::Quarter, ExportFormat::Md, today, true, today).unwrap();
        let order: Vec<usize> = ["## Goals for this quarter", "## Projects", "### o/app", "## Collaboration & mentorship", "## Design & documentation", "## Company building", "## What you learned", "## Outside of work", "## Delegated to agents", "## Goals for next quarter"]
            .iter()
            .map(|h| doc.find(h).unwrap_or_else(|| panic!("missing {h}")))
            .collect();
        assert!(order.windows(2).all(|w| w[0] < w[1]));
        assert!(doc.contains("- **feat: live rating updates.** Merged 2026-12-02. Authored PR #7. Evidence: [o/app#7](https://github.com/o/app/pull/7). (2026-12-02) _unreviewed_"));
        let collaboration = &doc[order[3]..order[4]];
        assert!(collaboration.contains("Reviewed PR #3: fix parser"));
        let delegated = &doc[order[8]..order[9]];
        assert!(delegated.contains("The change was committed and a PR opened.") && delegated.contains("[session transcript](file://"));
        assert!(doc[order[6]..order[7]].contains("_Nothing recorded."));

        // Outside the period: nothing but the skeleton.
        let empty = svc.export(Period::Week, ExportFormat::Md, "2026-01-05".parse().unwrap(), true, today).unwrap();
        assert!(empty.contains("0 items") && !empty.contains("Evidence:"));
    }

    #[test]
    fn doctor_reports_transcript_retention() {
        let (tmp, db) = db();
        let svc = BragService::new(&db);
        let home = tmp.path().join("claude");
        std::fs::create_dir_all(&home).unwrap();
        let r = svc.doctor(&home).unwrap();
        assert_eq!((r.cleanup_period_days, r.cleanup_is_default), (30, true));
        assert!(r.warnings.iter().any(|w| w.contains("Could not read")));

        std::fs::write(home.join("settings.json"), r#"{"cleanupPeriodDays": 90, "env": {}}"#).unwrap();
        stop(&svc, "s", &tmp.path().join("missing.jsonl"));
        let r = svc.doctor(&home).unwrap();
        assert_eq!((r.cleanup_period_days, r.cleanup_is_default, r.pending_jobs, r.pending_missing_transcript), (90, false, 1, 1));
        assert!(r.warnings.iter().any(|w| w.contains("cleanupPeriodDays = 90")));
    }

    #[test]
    fn edit_changes_only_the_given_text_and_keeps_a_title() {
        let (_tmp, db) = db();
        let svc = BragService::new(&db);
        let entry = svc
            .add(NewBragEntry {
                source_ref: String::new(), source: BragSource::Manual, date: "2026-12-04".into(), title: "Ran the incident review".into(), problem: "p".into(), action: "a".into(),
                result: "r".into(), links: vec![], tags: vec![], repo: None, confidence: 1.0, credited: Credited::Own, status: BragStatus::Approved, session_id: None,
            })
            .unwrap();
        let edited = svc.edit(&entry.id[..8], &BragEdit { title: Some("  Led the incident review ".into()), result: Some(String::new()), ..Default::default() }).unwrap();
        assert_eq!((edited.entry.title.as_str(), edited.entry.problem.as_str(), edited.entry.action.as_str(), edited.entry.result.as_str()), ("Led the incident review", "p", "a", ""));
        assert_eq!(edited.entry.status, BragStatus::Approved);
        assert!(svc.edit(&entry.id, &BragEdit { title: Some(" ".into()), ..Default::default() }).is_err());
        assert!(svc.edit("nope-nope", &BragEdit::default()).is_err());
        assert_eq!(svc.list(None, None, None).unwrap()[0].entry.title, "Led the incident review");
    }

    #[test]
    fn long_sessions_keep_their_start_and_end() {
        let mut t = Transcript::default();
        for i in 0..400 {
            t.items.push(Item::Prompt { uuid: i.to_string(), ts: String::new(), text: format!("prompt number {i} {}", "x".repeat(80)), slash: None });
        }
        let out = render_session(&t);
        assert!(out.chars().count() < RENDER_MAX + 100);
        assert!(out.starts_with("USER: prompt number 0 ") && out.contains("left out") && out.contains("prompt number 399 "));
    }

    #[test]
    fn tags_only_from_conventional_prefixes() {
        assert_eq!(tags_from_title("fix(api): crash"), vec![BragTag::Reliability]);
        assert_eq!(tags_from_title("perf: faster"), vec![BragTag::Perf]);
        assert_eq!(tags_from_title("fixed the thing"), vec![]);
        assert_eq!(tags_from_title("a11y for every page"), vec![]);
        assert_eq!(tags_from_title("été: accents"), vec![]);
    }
}
