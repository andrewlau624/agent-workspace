//! Skill telemetry: hook capture, transcript backfill, report, outcomes, discovery misses, ratings.
use super::inventory;
use super::store::{self, SessionFacts};
use super::types::*;
use crate::gh::{CiState, GitHub, PrNotFound, PrOutcome, PrState};
use crate::model::{clip, CheapModel};
use crate::transcript::{self, Item, ToolFault, Transcript};
use anyhow::{bail, ensure, Context, Result};
use chrono::{DateTime, Duration, Utc};
use cockpit_core::hook::HookEvent;
use cockpit_core::types::Harness;
use cockpit_core::Db;
use regex::Regex;
use rusqlite::Connection;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;

/// A user prompt this many prompts after a skill ran still counts as correcting it.
pub const CORRECTION_WINDOW_TURNS: i64 = 3;
/// Failures, denials and interrupts count against a skill in the turn it ran and the next one.
pub const FAILURE_WINDOW_TURNS: i64 = 1;
const PROMPT_SAMPLE_MAX: usize = 4000;
const WEEKS_RECENT: i64 = 4;
const UNUSED_DAYS: i64 = 30;

/// Claude Code commands that are not skills; a `/name` prompt outside this list is a skill run.
const BUILTIN_COMMANDS: &[&str] = &[
    "add-dir", "agents", "background", "bashes", "branch", "btw", "bug", "chrome", "clear", "color", "compact", "config", "context", "copy", "cost", "desktop",
    "doctor", "effort", "exit", "export", "fast", "feedback", "fork", "help", "hooks", "ide", "install-github-app", "keybindings", "login", "logout", "mcp",
    "memory", "mobile", "model", "output-style", "permissions", "plugin", "pr-comments", "privacy-settings", "quit", "release-notes", "remote-control", "rename",
    "resume", "rewind", "sandbox", "skills", "stats", "status", "statusline", "tasks", "teleport", "terminal-setup", "theme", "todos", "upgrade", "usage", "vim", "voice",
];

fn slash_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^/([A-Za-z][\w:.-]*)(?:\s+([\s\S]*))?$").unwrap())
}

/// A prompt that reads as the user correcting the agent. Lexical on purpose: it runs inside
/// hooks. `/learn` owns the richer capture classifier; this only attributes a correction to a skill.
fn correction_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?ix)
            ^\s*(no[,.!\s]|nope\b|wrong\b|stop\b|undo\b|revert\b|actually[,\s]|instead[,\s]|don'?t\s|do\s+not\s|why\s+did\s+you|
                 that'?s\s+(not|wrong)|that\s+is\s+(not|wrong)|still\s+(broken|wrong|failing|not)|you\s+(didn'?t|forgot|missed|broke|shouldn'?t))
            |\b(i\s+said|i\s+told\s+you|i\s+asked\s+(you\s+)?(for|to)|not\s+what\s+i\s+(asked|wanted|meant|said)|you\s+were\s+supposed\s+to|that'?s\s+wrong|undo\s+that|revert\s+that)\b",
        )
        .unwrap()
    })
}

pub fn is_correction(prompt: &str) -> bool {
    correction_re().is_match(&prompt.chars().take(300).collect::<String>())
}

/// `(skill, args)` when the prompt is a slash command that is not built into Claude Code.
pub fn slash_skill(prompt: &str) -> Option<(String, String)> {
    let caps = slash_re().captures(prompt.trim())?;
    let name = caps[1].to_owned();
    (!BUILTIN_COMMANDS.contains(&name.as_str())).then(|| (name, caps.get(2).map_or(String::new(), |m| m.as_str().trim().to_owned())))
}

fn bare(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn parse_ts(ts: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(ts).ok().map(|t| t.with_timezone(&Utc))
}

fn fmt_ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn fault_kind(fault: ToolFault) -> SignalKind {
    match fault {
        ToolFault::Failure => SignalKind::ToolFailure,
        ToolFault::Denied => SignalKind::PermissionDenied,
        ToolFault::Interrupted => SignalKind::Interrupt,
    }
}

/// Decides whether a session should have used a skill.
pub trait MissClassifier {
    fn classify(&self, skill: &SkillInfo, session: &SessionPrompts) -> Result<Option<Miss>>;
}

/// The cheap version: the session's prompts contain a phrase the description quotes as a
/// trigger ("second opinion"), or several words that only this skill's description uses.
pub struct LexicalClassifier {
    triggers: HashMap<String, (Vec<String>, Vec<String>)>,
}

const PHRASE_SCORE: f64 = 1.0;
const WORD_SCORE: f64 = 0.25;
const MISS_THRESHOLD: f64 = 0.75;

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric() && c != '-').map(|w| w.trim_matches('-').to_lowercase()).filter(|w| w.len() >= 5 && w.chars().all(|c| c.is_alphabetic() || c == '-'))
}

fn contains_phrase(haystack: &str, phrase: &str) -> bool {
    haystack.match_indices(phrase).any(|(i, _)| {
        let before = haystack[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let after = haystack[i + phrase.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        before && after
    })
}

impl LexicalClassifier {
    pub fn new(skills: &[SkillInfo]) -> Self {
        static QUOTED: OnceLock<Regex> = OnceLock::new();
        let quoted = QUOTED.get_or_init(|| Regex::new(r#"["“]([^"“”]{4,40})["”]"#).unwrap());
        let mut word_skills: HashMap<String, u32> = HashMap::new();
        let per_skill: Vec<BTreeSet<String>> = skills.iter().map(|s| words(&s.description).collect()).collect();
        for set in &per_skill {
            for w in set {
                *word_skills.entry(w.clone()).or_default() += 1;
            }
        }
        let triggers = skills
            .iter()
            .zip(&per_skill)
            .map(|(s, set)| {
                let phrases: BTreeSet<String> = quoted.captures_iter(&s.description).map(|c| c[1].trim().to_lowercase()).filter(|p| !p.starts_with('/') && p.contains(' ')).collect();
                // A word is distinctive when at most two installed skills mention it.
                let distinctive = set.iter().filter(|w| word_skills[*w] <= 2).cloned().collect();
                (s.name.clone(), (phrases.into_iter().collect(), distinctive))
            })
            .collect();
        Self { triggers }
    }
}

impl MissClassifier for LexicalClassifier {
    fn classify(&self, skill: &SkillInfo, session: &SessionPrompts) -> Result<Option<Miss>> {
        let Some((phrases, distinctive)) = self.triggers.get(&skill.name) else { return Ok(None) };
        let text = session.prompt_text.to_lowercase();
        let prompt_words: HashSet<String> = words(&text).collect();
        let hit_phrases: Vec<String> = phrases.iter().filter(|p| contains_phrase(&text, p)).cloned().collect();
        // A word inside a matched phrase is the same evidence, not more of it.
        let hit_words: Vec<String> = distinctive.iter().filter(|w| prompt_words.contains(*w) && !hit_phrases.iter().any(|p| p.contains(w.as_str()))).cloned().collect();
        let score = hit_phrases.len() as f64 * PHRASE_SCORE + hit_words.len() as f64 * WORD_SCORE;
        if score < MISS_THRESHOLD {
            return Ok(None);
        }
        let matched = hit_phrases.into_iter().chain(hit_words).collect();
        Ok(Some(Miss { skill: skill.name.clone(), session_id: session.session_id.clone(), matched, score, last_ts: session.last_ts.clone() }))
    }
}

/// Optional: asks the cheap model to confirm what the lexical pass found.
pub struct ModelClassifier<'a> {
    pub model: &'a dyn CheapModel,
    pub prefilter: LexicalClassifier,
}

impl MissClassifier for ModelClassifier<'_> {
    fn classify(&self, skill: &SkillInfo, session: &SessionPrompts) -> Result<Option<Miss>> {
        let Some(miss) = self.prefilter.classify(skill, session)? else { return Ok(None) };
        let prompt = format!(
            "A coding agent has a skill it can load.\nSkill: {}\nDescription: {}\n\nThe user's prompts in one session (the skill was NOT used):\n{}\n\n\
             Should the skill have been used in this session? Answer with JSON only: {{\"should_fire\": true|false, \"reason\": \"one short sentence\"}}",
            skill.name,
            clip(&skill.description, 1500),
            clip(&session.prompt_text, 3000)
        );
        let answer = crate::model::extract_json(&self.model.complete(&prompt)?)?;
        Ok(answer.get("should_fire").and_then(Value::as_bool).unwrap_or(false).then_some(miss))
    }
}

/// How long a merged pull request is read again after it was first seen merged: a revert is opened some days after
/// the merge, and `PrOutcome::reverted` is only looked up when GitHub is asked.
const MERGED_RECHECK_DAYS: i64 = 14;
/// A pull request GitHub answered 404 for is asked again after `2^attempts` days, at most this many.
const MISSING_RETRY_MAX_DAYS: i64 = 30;

/// What to do about a pull request whose outcome is on record.
enum Recheck {
    /// Cannot change any more: use what was read.
    Kept(PrOutcome),
    /// Ask GitHub now.
    Now,
    /// Asked too recently (a missing one): leave it for a later pass.
    Later,
}

fn recheck(row: &store::PrRow, now: DateTime<Utc>) -> Result<Recheck> {
    let at = |name: &str, text: &str| DateTime::parse_from_rfc3339(text).map(|t| t.with_timezone(&Utc)).with_context(|| format!("{name} `{text}`"));
    Ok(match (row.verdict, &row.outcome) {
        (PrVerdict::Closed, Some(outcome)) => Recheck::Kept(outcome.clone()),
        (PrVerdict::Merged, Some(outcome)) if now - at("settled_at", &row.settled_at)? >= Duration::days(MERGED_RECHECK_DAYS) => Recheck::Kept(outcome.clone()),
        (PrVerdict::Missing, _) => {
            let delay = Duration::days(2_i64.saturating_pow(row.attempts).min(MISSING_RETRY_MAX_DAYS));
            if now - at("checked_at", &row.checked_at)? >= delay { Recheck::Now } else { Recheck::Later }
        }
        // Merged inside the window, or a row from before the outcome was kept: ask.
        (PrVerdict::Merged | PrVerdict::Closed, _) => Recheck::Now,
    })
}

pub struct TelemetryService<'a> {
    db: &'a Db,
    claude_home: PathBuf,
}

impl<'a> TelemetryService<'a> {
    pub fn new(db: &'a Db, claude_home: PathBuf) -> Self {
        Self { db, claude_home }
    }

    // ---- hooks -------------------------------------------------------------------------

    /// Records what one hook event says about skills. No subprocess except one `git log` when
    /// the skill directory is tracked in git; no network, no model.
    pub fn on_hook(&self, e: &HookEvent) -> Result<()> {
        let tool = e.str_field("tool_name").unwrap_or_default();
        match e.name.as_str() {
            "UserPromptSubmit" => self.hook_prompt(e),
            "PreToolUse" if tool == "Skill" => self.hook_skill_start(e).map(|_| ()),
            "PostToolUse" if tool == "Skill" => self.hook_skill_end(e, true),
            "PostToolUseFailure" => {
                if tool == "Skill" {
                    self.hook_skill_end(e, false)?;
                }
                let error = e.str_field("error").unwrap_or_default();
                let interrupted = e.payload.get("is_interrupt").and_then(Value::as_bool).unwrap_or(false);
                let kind = if interrupted { SignalKind::Interrupt } else { fault_kind(transcript::classify_fault(error)) };
                self.hook_signal(e, kind, error)
            }
            "PermissionDenied" => self.hook_signal(e, SignalKind::PermissionDenied, e.str_field("reason").unwrap_or_default()),
            _ => Ok(()),
        }
    }

    fn skill_version(&self, conn: &Connection, cwd: Option<&str>, skill: &str) -> Result<Option<String>> {
        if let Some(dir) = inventory::find_skill_dir(&self.claude_home, cwd.map(Path::new), skill) {
            return Ok(inventory::version_of(&dir).0);
        }
        use rusqlite::OptionalExtension;
        Ok(conn.query_row("SELECT version FROM skills WHERE name = ?1", [skill], |r| r.get::<_, Option<String>>(0)).optional()?.flatten())
    }

    #[allow(clippy::too_many_arguments)] // one call site per trigger; a params struct would only restate NewInvocation
    fn hook_invocation(&self, conn: &Connection, e: &HookEvent, key: String, skill: String, args: Option<String>, trigger: SkillTrigger, prompt_index: i64) -> Result<NewInvocation> {
        Ok(NewInvocation {
            key,
            skill_version: self.skill_version(conn, e.cwd.as_deref(), &skill)?,
            skill,
            trigger,
            source: RecordSource::Hook,
            session_id: e.session_id.clone(),
            harness: e.harness,
            repo: e.cwd.as_deref().and_then(|c| inventory::repo_for_cwd(Path::new(c))),
            cwd: e.cwd.clone(),
            model: e.str_field("model").map(str::to_owned),
            args: args.filter(|a| !a.is_empty()).map(|a| clip(&a, 500)),
            subagent: e.payload.get("agent_id").is_some_and(|a| !a.is_null()),
            prompt_index,
            started_at: cockpit_core::now(),
            ended_at: None,
            duration_ms: None,
            success: None,
        })
    }

    fn hook_prompt(&self, e: &HookEvent) -> Result<()> {
        let prompt = e.str_field("prompt").unwrap_or_default().trim();
        let conn = self.db.conn()?;
        let repo = e.cwd.as_deref().and_then(|c| inventory::repo_for_cwd(Path::new(c)));
        let index = store::bump_prompt(&conn, &e.session_id, e.cwd.as_deref(), repo.as_deref(), e.transcript_path.as_deref(), &clip(prompt, 600), PROMPT_SAMPLE_MAX)?;
        if let Some((skill, args)) = slash_skill(prompt) {
            let inv = self.hook_invocation(&conn, e, format!("slash:{}:{index}", e.session_id), skill, Some(args), SkillTrigger::Slash, index)?;
            store::upsert_invocation(&conn, &inv)?;
        } else if is_correction(prompt) {
            let now = cockpit_core::now();
            if let Some((invocation, skill)) = store::attribute(&conn, &e.session_id, None, index, 1, CORRECTION_WINDOW_TURNS, &now)? {
                store::insert_signal(
                    &conn,
                    &NewSignal {
                        key: format!("corr:{}:{index}", e.session_id),
                        kind: SignalKind::Correction,
                        source: RecordSource::Hook,
                        session_id: e.session_id.clone(),
                        invocation_id: Some(invocation),
                        skill: Some(skill),
                        detail: Some(clip(prompt, 160)),
                        ts: now,
                    },
                )?;
            }
        }
        Ok(())
    }

    fn hook_skill_key(e: &HookEvent, skill: &str, prompt_index: i64) -> String {
        // Older builds do not send tool_use_id; one skill per turn is then the best key there is.
        e.str_field("tool_use_id").map_or_else(|| format!("hook:{}:{skill}:{prompt_index}", e.session_id), str::to_owned)
    }

    fn hook_skill_start(&self, e: &HookEvent) -> Result<(cockpit_core::db::Conn, String)> {
        let input = e.payload.get("tool_input").cloned().unwrap_or(Value::Null);
        let skill = input.get("skill").or(input.get("name")).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).context("Skill tool call without a skill name")?.to_owned();
        let conn = self.db.conn()?;
        let index = store::prompt_count(&conn, &e.session_id)?;
        let key = Self::hook_skill_key(e, &skill, index);
        let args = input.get("args").and_then(Value::as_str).map(str::to_owned);
        let inv = self.hook_invocation(&conn, e, key.clone(), skill, args, SkillTrigger::Model, index)?;
        store::upsert_invocation(&conn, &inv)?;
        Ok((conn, key))
    }

    fn hook_skill_end(&self, e: &HookEvent, ok: bool) -> Result<()> {
        // Upserting first also covers a hook that was installed between the Pre and the Post.
        let (conn, key) = self.hook_skill_start(e)?;
        let reported = e.payload.get("tool_response").and_then(|r| r.get("success")).and_then(Value::as_bool).unwrap_or(true);
        let duration = e.payload.get("duration_ms").and_then(Value::as_i64);
        store::finish_invocation(&conn, &key, &cockpit_core::now(), duration, ok && reported)?;
        Ok(())
    }

    fn hook_signal(&self, e: &HookEvent, kind: SignalKind, detail: &str) -> Result<()> {
        let conn = self.db.conn()?;
        let now = cockpit_core::now();
        let index = store::prompt_count(&conn, &e.session_id)?;
        let tool_use_id = e.str_field("tool_use_id");
        let owner = store::attribute(&conn, &e.session_id, tool_use_id, index, 0, FAILURE_WINDOW_TURNS, &now)?;
        let tool = e.str_field("tool_name").unwrap_or("tool");
        store::insert_signal(
            &conn,
            &NewSignal {
                key: tool_use_id.map_or_else(|| format!("tool:{}:{now}:{tool}", e.session_id), |id| format!("tool:{id}")),
                kind,
                source: RecordSource::Hook,
                session_id: e.session_id.clone(),
                invocation_id: owner.as_ref().map(|o| o.0.clone()),
                skill: owner.map(|o| o.1),
                detail: Some(format!("{tool}: {}", clip(detail, 160))),
                ts: now,
            },
        )?;
        Ok(())
    }

    // ---- transcripts -------------------------------------------------------------------

    /// Backfills from every `.jsonl` under `projects_dir`. Safe to re-run: unchanged files are
    /// skipped and every row has a unique key (tool_use id or line uuid).
    pub fn ingest(&self, projects_dir: &Path, since_days: Option<u32>) -> Result<IngestSummary> {
        ensure!(projects_dir.is_dir(), "no transcripts directory at {}", projects_dir.display());
        let cutoff = since_days.map(|d| (Utc::now() - Duration::days(i64::from(d))).timestamp());
        let mut conn = self.db.conn()?;
        let mut summary = IngestSummary::default();
        let mut touched: BTreeSet<String> = BTreeSet::new();
        let mut cwds: BTreeSet<PathBuf> = BTreeSet::new();
        let mut repos: HashMap<String, Option<String>> = HashMap::new();

        for path in transcript::find_files(projects_dir) {
            let Ok(meta) = std::fs::metadata(&path) else { continue };
            let mtime = meta.modified().ok().and_then(|m| m.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
            if cutoff.is_some_and(|c| mtime < c) {
                continue;
            }
            summary.files_found += 1;
            let path_text = path.to_string_lossy().into_owned();
            if store::file_state(&conn, &path_text)? == Some((mtime, meta.len() as i64)) {
                summary.files_unchanged += 1;
                continue;
            }
            // <project>/<session>.jsonl is a session; anything deeper belongs to the session directory above it.
            let rel: Vec<String> = path.strip_prefix(projects_dir).unwrap_or(&path).components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            let nested = rel.len() > 2;
            let parsed = match transcript::parse_file(&path, nested) {
                Ok(t) => t,
                Err(e) => {
                    summary.files_failed += 1;
                    self.db.log_error("insight.ingest", &format!("{path_text}: {e:#}"));
                    continue;
                }
            };
            let session_id = if nested { rel[1].clone() } else { path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() };
            if session_id.is_empty() {
                continue;
            }
            let repo = match &parsed.cwd {
                Some(cwd) => repos.entry(cwd.clone()).or_insert_with(|| inventory::repo_for_cwd(Path::new(cwd))).clone(),
                None => None,
            };
            let tx = store::begin_write(&mut conn)?;
            let (invocations, signals) = apply_transcript(&tx, &session_id, &path_text, &parsed, repo.as_deref())?;
            store::record_file(&tx, &path_text, &session_id, nested, mtime, meta.len() as i64, &parsed.tokens)?;
            tx.commit()?;
            summary.files_parsed += 1;
            summary.invocations_new += invocations;
            summary.signals_new += signals;
            summary.bad_lines += parsed.bad_lines as u32;
            touched.insert(session_id);
            cwds.extend(parsed.cwd.map(PathBuf::from));
        }
        for session in &touched {
            store::refresh_session_tokens(&conn, session)?;
        }
        summary.sessions = touched.len() as u32;
        drop(conn);
        summary.skills_installed = self.refresh_inventory(&cwds.into_iter().collect::<Vec<_>>())?.len() as u32;
        Ok(summary)
    }

    /// Rescans installed skills, plus the project skills that apply to the given directories.
    pub fn refresh_inventory(&self, project_dirs: &[PathBuf]) -> Result<Vec<SkillInfo>> {
        let skills = inventory::scan(&self.claude_home, project_dirs);
        let mut conn = self.db.conn()?;
        let tx = store::begin_write(&mut conn)?;
        store::replace_inventory(&tx, &skills)?;
        tx.commit()?;
        Ok(skills)
    }

    pub fn inventory(&self) -> Result<Vec<SkillInfo>> {
        store::inventory(&*self.db.conn()?)
    }

    // ---- views -------------------------------------------------------------------------

    pub fn invocations(&self, skill: Option<&str>, limit: u32) -> Result<Vec<Invocation>> {
        store::invocations(&*self.db.conn()?, skill, limit)
    }

    pub fn report(&self) -> Result<SkillReport> {
        let conn = self.db.conn()?;
        let now = Utc::now();
        let installed = store::inventory(&conn)?;
        let find = |skill: &str| installed.iter().find(|s| s.name == skill).or_else(|| installed.iter().find(|s| bare(&s.name) == bare(skill)));
        let rate = |n: u32, of: u32| (of > 0).then(|| f64::from(n) / f64::from(of));
        let counts = store::skill_counts(&conn, &fmt_ts(now - Duration::weeks(WEEKS_RECENT)))?;

        let mut skills = vec![];
        for c in &counts {
            let info = find(&c.skill);
            let trend = match info.and_then(|i| Some((i.version.clone()?, parse_ts(i.version_changed_at.as_deref()?)?))) {
                Some((version, changed)) if changed < now => {
                    let before_from = changed - Duration::weeks(WEEKS_RECENT);
                    let (before, before_corrected) = store::use_counts(&conn, &c.skill, &fmt_ts(before_from), &fmt_ts(changed))?;
                    let (after, after_corrected) = store::use_counts(&conn, &c.skill, &fmt_ts(changed), "9999")?;
                    let weeks_after = ((now - changed).num_seconds() as f64 / 604_800.0).max(1.0 / 7.0);
                    Some(Trend {
                        version,
                        changed_at: fmt_ts(changed),
                        uses_per_week_before: f64::from(before) / WEEKS_RECENT as f64,
                        uses_per_week_after: f64::from(after) / weeks_after,
                        correction_rate_before: rate(before_corrected, before),
                        correction_rate_after: rate(after_corrected, after),
                    })
                }
                _ => None,
            };
            skills.push(SkillReportRow {
                skill: c.skill.clone(),
                source: info.map(|i| i.source),
                uses: c.uses,
                uses_per_week: f64::from(c.recent) / WEEKS_RECENT as f64,
                last_used: c.last_used.clone(),
                correction_rate: rate(c.corrected, c.uses),
                failure_rate: rate(c.failed, c.uses),
                thumbs_up: c.up,
                thumbs_down: c.down,
                pr_merged: c.merged,
                trend,
            });
        }

        let unused_since = fmt_ts(now - Duration::days(UNUSED_DAYS));
        let used_recently: HashSet<&str> = counts.iter().filter(|c| c.last_used.as_deref().is_some_and(|t| t >= unused_since.as_str())).map(|c| bare(&c.skill)).collect();
        let is_unused = |s: &&SkillInfo| !used_recently.contains(bare(&s.name));
        let own = |s: &&SkillInfo| matches!(s.source, SkillSource::Project | SkillSource::User);
        let unused_30_days: Vec<String> = installed.iter().filter(own).filter(is_unused).map(|s| s.name.clone()).collect();
        let unused_bundled = installed.iter().filter(|s| !own(s)).filter(is_unused).count();

        let mut notes = vec![];
        if installed.is_empty() {
            notes.push("No skill inventory yet: run `cockpit skills ingest` (or `cockpit skills inventory`).".to_owned());
        }
        if unused_bundled > 0 {
            notes.push(format!("{unused_bundled} synced/plugin skills were also unused for {UNUSED_DAYS} days (see `cockpit skills inventory`)."));
        }
        notes.push("Complements: `/skill-doctor` in Claude Code audits skill descriptions and structure; `npx ccusage` prices usage. This report only counts tokens found in transcripts.".to_owned());
        Ok(SkillReport { generated_at: fmt_ts(now), skills, unused_30_days, installed: installed.len() as u32, tokens: store::token_totals(&conn)?, notes })
    }

    /// Thumbs up or down on one invocation (id or unique id prefix). A new rating replaces the old one.
    pub fn rate(&self, invocation: &str, rating: Rating) -> Result<String> {
        ensure!(invocation.len() >= 4, "give at least 4 characters of the invocation id");
        let conn = self.db.conn()?;
        let found = store::invocation_ids(&conn, invocation)?;
        let (id, skill, session_id) = match found.as_slice() {
            [one] => one.clone(),
            [] => bail!("no invocation with id {invocation} (see `cockpit skills invocations`)"),
            _ => bail!("id prefix {invocation} is ambiguous"),
        };
        let key = format!("rate:{id}");
        store::delete_signal(&conn, &key)?;
        let kind = if rating == Rating::Up { SignalKind::RatingUp } else { SignalKind::RatingDown };
        store::insert_signal(&conn, &NewSignal { key, kind, source: RecordSource::User, session_id, invocation_id: Some(id.clone()), skill: Some(skill), detail: None, ts: cockpit_core::now() })?;
        Ok(id)
    }

    /// Joins sessions to the outcome of their PR (merged, CI, reverted) and records it as
    /// quality signals on every skill invocation of the session. A pull request that cannot change any more
    /// (closed; merged and past `MERGED_RECHECK_DAYS`) is not asked about again: what was read is kept
    /// (`store::PrRow::outcome`) and still gives every session that links it its signals.
    pub fn outcomes(&self, gh: &dyn GitHub) -> Result<OutcomeSummary> {
        let conn = self.db.conn()?;
        let sessions = store::sessions_with_pr(&conn)?;
        let known = store::pr_rows(&conn)?;
        let now = Utc::now();
        let mut summary = OutcomeSummary { sessions_with_pr: sessions.len() as u32, ..Default::default() };
        let mut cache: HashMap<String, Option<PrOutcome>> = HashMap::new();
        for store::SessionPr { session_id, pr_url: url, invocations } in sessions {
            if !cache.contains_key(&url) {
                let outcome = match known.get(&url).map(|row| recheck(row, now)).transpose()? {
                    Some(Recheck::Kept(outcome)) => Some(outcome),
                    Some(Recheck::Later) => None,
                    Some(Recheck::Now) | None => match gh.pr_outcome(&url) {
                        Ok(outcome) => {
                            match outcome.state {
                                PrState::Merged => store::settle_pr(&conn, &url, PrVerdict::Merged, Some(&outcome))?,
                                PrState::Closed => store::settle_pr(&conn, &url, PrVerdict::Closed, Some(&outcome))?,
                                PrState::Open => store::unsettle_pr(&conn, &url)?,
                            }
                            summary.prs_checked += 1;
                            Some(outcome)
                        }
                        Err(e) => {
                            // A 404 is also what GitHub answers when the login lost access: retried later, with a growing delay.
                            if e.downcast_ref::<PrNotFound>().is_some() {
                                store::settle_pr(&conn, &url, PrVerdict::Missing, None)?;
                            }
                            summary.errors.push(format!("{url}: {e:#}"));
                            None
                        }
                    },
                };
                cache.insert(url.clone(), outcome);
            }
            let Some(outcome) = &cache[&url] else { continue };
            let mut kinds = vec![];
            match outcome.state {
                PrState::Merged => kinds.push(SignalKind::PrMerged),
                PrState::Closed => kinds.push(SignalKind::PrClosed),
                PrState::Open => {}
            }
            match outcome.ci {
                CiState::Green => kinds.push(SignalKind::CiGreen),
                CiState::Failed => kinds.push(SignalKind::CiFailed),
                CiState::Pending | CiState::None => {}
            }
            if outcome.reverted {
                kinds.push(SignalKind::Reverted);
            }
            // Session-level when no skill ran, so the outcome is still on record.
            let owners: Vec<(Option<String>, Option<String>)> =
                if invocations.is_empty() { vec![(None, None)] } else { invocations.into_iter().map(|(id, skill)| (Some(id), Some(skill))).collect() };
            for (invocation_id, skill) in owners {
                let owner = invocation_id.clone().unwrap_or_else(|| session_id.clone());
                // CI can flip between runs: keep only the current verdict.
                for stale in [SignalKind::CiGreen, SignalKind::CiFailed].iter().filter(|k| !kinds.contains(k)) {
                    store::delete_signal(&conn, &format!("pr:{url}:{stale}:{owner}"))?;
                }
                for kind in &kinds {
                    let signal = NewSignal {
                        key: format!("pr:{url}:{kind}:{owner}"),
                        kind: *kind,
                        source: RecordSource::Github,
                        session_id: session_id.clone(),
                        invocation_id: invocation_id.clone(),
                        skill: skill.clone(),
                        detail: Some(format!("{url} ({} reviews)", outcome.review_count)),
                        ts: cockpit_core::now(),
                    };
                    summary.signals_new += u32::from(store::insert_signal(&conn, &signal)?);
                }
            }
        }
        Ok(summary)
    }

    /// Sessions of the last `since_days` whose prompts match a skill's description while the
    /// skill never ran. Each miss is also stored as a `discovery_miss` signal.
    pub fn misses(&self, classifier: &dyn MissClassifier, skills: &[SkillInfo], since_days: u32, limit: usize) -> Result<Vec<Miss>> {
        let conn = self.db.conn()?;
        let since = fmt_ts(Utc::now() - Duration::days(i64::from(since_days)));
        let mut misses = vec![];
        for session in store::session_prompts(&conn, &since)? {
            let used: HashSet<&str> = session.skills_used.iter().map(|s| bare(s)).collect();
            for skill in skills.iter().filter(|s| !s.description.is_empty() && !used.contains(bare(&s.name))) {
                misses.extend(classifier.classify(skill, &session)?);
            }
        }
        misses.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| b.last_ts.cmp(&a.last_ts)));
        misses.truncate(limit);
        for m in &misses {
            let signal = NewSignal {
                key: format!("miss:{}:{}", m.session_id, m.skill),
                kind: SignalKind::DiscoveryMiss,
                source: RecordSource::Classifier,
                session_id: m.session_id.clone(),
                invocation_id: None,
                skill: Some(m.skill.clone()),
                detail: Some(m.matched.join(", ")),
                ts: m.last_ts.clone().unwrap_or_else(cockpit_core::now),
            };
            store::insert_signal(&conn, &signal)?;
        }
        Ok(misses)
    }
}

/// Writes what one parsed transcript says. Returns `(new invocations, new signals)`.
fn apply_transcript(conn: &Connection, session_id: &str, path: &str, t: &Transcript, repo: Option<&str>) -> Result<(u32, u32)> {
    let (mut invocations, mut signals) = (0u32, 0u32);
    let mut prompt_index = 0i64;
    let mut sample = String::new();
    let mut tools: HashMap<&str, &str> = HashMap::new();
    let mut skill_calls: HashSet<&str> = HashSet::new();
    let invocation = |key: String, skill: &str, trigger, args: &str, model: Option<&String>, prompt_index, ts: &str| NewInvocation {
        key,
        skill: skill.to_owned(),
        skill_version: None,
        trigger,
        source: RecordSource::Transcript,
        session_id: session_id.to_owned(),
        harness: Harness::ClaudeCode,
        cwd: t.cwd.clone(),
        repo: repo.map(str::to_owned),
        model: model.cloned().or_else(|| t.model.clone()),
        args: (!args.is_empty()).then(|| clip(args, 500)),
        subagent: t.is_subagent,
        prompt_index,
        started_at: ts.to_owned(),
        ended_at: None,
        duration_ms: None,
        success: None,
    };
    let signal = |key: String, kind, owner: Option<(String, String)>, detail: Option<String>, ts: &str| NewSignal {
        key,
        kind,
        source: RecordSource::Transcript,
        session_id: session_id.to_owned(),
        invocation_id: owner.as_ref().map(|o| o.0.clone()),
        skill: owner.map(|o| o.1),
        detail,
        ts: ts.to_owned(),
    };

    for item in &t.items {
        match item {
            Item::Prompt { uuid, ts, text, slash } => {
                prompt_index += 1;
                if sample.len() < PROMPT_SAMPLE_MAX {
                    sample.push_str(&clip(text, 600));
                    sample.push('\n');
                }
                match slash {
                    Some((name, args)) if !BUILTIN_COMMANDS.contains(&name.as_str()) => {
                        let inv = invocation(format!("slash:{uuid}"), name, SkillTrigger::Slash, args, None, prompt_index, ts);
                        invocations += u32::from(store::upsert_invocation(conn, &inv)?.1);
                    }
                    Some(_) => {}
                    None if is_correction(text) => {
                        if let Some(owner) = store::attribute(conn, session_id, None, prompt_index, 1, CORRECTION_WINDOW_TURNS, ts)? {
                            signals += u32::from(store::insert_signal(conn, &signal(format!("corr:{uuid}"), SignalKind::Correction, Some(owner), Some(clip(text, 160)), ts))?);
                        }
                    }
                    None => {}
                }
            }
            Item::ToolUse { id, ts, name, input, model } => {
                tools.insert(id, name);
                // Ported from AI-Engineering-Coach: the Skill tool's input is { skill, args }.
                let skill = input.get("skill").and_then(Value::as_str).map(str::trim).unwrap_or_default();
                if name == "Skill" && !skill.is_empty() {
                    skill_calls.insert(id);
                    let args = input.get("args").and_then(Value::as_str).unwrap_or_default();
                    let inv = invocation(id.clone(), skill, SkillTrigger::Model, args, model.as_ref(), prompt_index, ts);
                    invocations += u32::from(store::upsert_invocation(conn, &inv)?.1);
                }
            }
            Item::ToolResult { id, ts, fault, text } => {
                if skill_calls.contains(id.as_str()) {
                    store::finish_invocation(conn, id, ts, None, fault.is_none())?;
                }
                // Subagent transcripts only contribute skill calls and tokens.
                if let (Some(fault), false) = (fault, t.is_subagent) {
                    let owner = store::attribute(conn, session_id, Some(id), prompt_index, 0, FAILURE_WINDOW_TURNS, ts)?;
                    let detail = format!("{}: {}", tools.get(id.as_str()).unwrap_or(&"tool"), clip(text, 160));
                    signals += u32::from(store::insert_signal(conn, &signal(format!("tool:{id}"), fault_kind(*fault), owner, Some(detail), ts))?);
                }
            }
            Item::Interrupt { uuid, ts } => {
                let owner = store::attribute(conn, session_id, None, prompt_index, 0, FAILURE_WINDOW_TURNS, ts)?;
                signals += u32::from(store::insert_signal(conn, &signal(format!("int:{uuid}"), SignalKind::Interrupt, owner, None, ts))?);
            }
            Item::AssistantText { .. } => {}
        }
    }
    if !t.is_subagent {
        store::upsert_session_facts(
            conn,
            &SessionFacts {
                session_id,
                cwd: t.cwd.as_deref(),
                repo,
                branch: t.branch.as_deref(),
                title: t.title.as_deref(),
                model: t.model.as_deref(),
                prompt_count: prompt_index,
                prompt_text: &clip(&sample, PROMPT_SAMPLE_MAX),
                pr_url: t.pr_urls.last().map(String::as_str),
                transcript_path: path,
                first_ts: t.first_ts.as_deref(),
                last_ts: t.last_ts.as_deref(),
            },
        )?;
    }
    Ok((invocations, signals))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gh::fake::FakeGitHub;
    use crate::model::fake::FakeModel;
    use crate::transcript::fixtures;
    use serde_json::json;
    use std::fs;

    struct Env {
        _tmp: tempfile::TempDir,
        db: Db,
        home: PathBuf,
        projects: PathBuf,
    }

    fn env() -> Env {
        let tmp = tempfile::tempdir().unwrap();
        let db = Db::open(&tmp.path().join("cockpit.db")).unwrap();
        crate::init(&db).unwrap();
        let home = tmp.path().join("claude");
        for (name, description) in [("codex", "Second opinion. Use when asked for a \"second opinion\" or \"codex review\"."), ("idle", "Never used.")] {
            fs::create_dir_all(home.join("skills").join(name)).unwrap();
            fs::write(home.join("skills").join(name).join("SKILL.md"), format!("---\nname: {name}\ndescription: {description}\n---\n")).unwrap();
        }
        let projects = tmp.path().join("projects");
        fs::create_dir_all(projects.join("proj/sess-1/subagents")).unwrap();
        Env { db, home, projects, _tmp: tmp }
    }


    #[test]
    fn a_transcript_write_takes_the_write_lock_when_it_begins() {
        let e = env();
        let mut mine = e.db.conn().unwrap();
        let tx = store::begin_write(&mut mine).unwrap();
        // Another writer is kept out from the first statement, so nothing can commit between this one's read and write.
        let other = e.db.dedicated().unwrap();
        other.busy_timeout(std::time::Duration::ZERO).unwrap();
        let err = other.execute("INSERT INTO kv (k, v) VALUES ('x', 'y')", []).unwrap_err();
        assert!(err.to_string().contains("locked"), "{err}");
        tx.commit().unwrap();
        other.execute("INSERT INTO kv (k, v) VALUES ('x', 'y')", []).unwrap();
    }

    fn write_fixture(e: &Env) {
        fs::write(e.projects.join("proj/sess-1.jsonl"), fixtures::SESSION).unwrap();
        fs::write(e.projects.join("proj/sess-1/subagents/agent-a1.jsonl"), fixtures::SUBAGENT).unwrap();
    }

    fn hook(svc: &TelemetryService, payload: Value) {
        svc.on_hook(&HookEvent::parse(Harness::ClaudeCode, &payload.to_string()).unwrap()).unwrap();
    }

    fn signals(db: &Db) -> Vec<(String, Option<String>)> {
        let conn = db.conn().unwrap();
        let mut stmt = conn.prepare("SELECT kind, skill FROM quality_signals ORDER BY ts, kind").unwrap();
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap();
        rows
    }

    #[test]
    fn slash_and_correction_detection() {
        assert_eq!(slash_skill("/codex review this"), Some(("codex".into(), "review this".into())));
        assert_eq!(slash_skill("/plugin:skill"), Some(("plugin:skill".into(), String::new())));
        assert_eq!(slash_skill("/clear"), None);
        assert_eq!(slash_skill("/Users/me/file.rs is broken"), None);
        assert_eq!(slash_skill("please /codex"), None);
        assert!(is_correction("no, that's wrong"));
        assert!(is_correction("Hmm, that's not what I asked for"));
        assert!(is_correction("you forgot the tests"));
        assert!(!is_correction("now add a test for the parser"));
        assert!(!is_correction("great, ship it"));
    }

    #[test]
    fn hooks_record_invocations_and_signals() {
        let e = env();
        let svc = TelemetryService::new(&e.db, e.home.clone());
        let base = |name: &str| json!({"hook_event_name": name, "session_id": "s1", "cwd": "/nowhere"});
        let with = |name: &str, extra: Value| {
            let mut v = base(name);
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            v
        };
        hook(&svc, with("UserPromptSubmit", json!({"prompt": "review my diff"})));
        hook(&svc, with("PreToolUse", json!({"tool_name": "Skill", "tool_use_id": "toolu_1", "tool_input": {"skill": "codex", "args": "review"}})));
        hook(&svc, with("PreToolUse", json!({"tool_name": "Bash", "tool_use_id": "toolu_2", "tool_input": {"command": "ls"}})));
        hook(&svc, with("PostToolUse", json!({"tool_name": "Skill", "tool_use_id": "toolu_1", "tool_input": {"skill": "codex"}, "tool_response": {"success": true}})));
        hook(&svc, with("PostToolUseFailure", json!({"tool_name": "Bash", "tool_use_id": "toolu_2", "error": "Exit code 1"})));
        hook(&svc, with("PermissionDenied", json!({"tool_name": "Bash", "tool_use_id": "toolu_3", "reason": "destructive"})));
        hook(&svc, with("UserPromptSubmit", json!({"prompt": "no, that's wrong, only staged files"})));
        hook(&svc, with("UserPromptSubmit", json!({"prompt": "/idle now"})));
        hook(&svc, with("UserPromptSubmit", json!({"prompt": "/clear"})));
        // The same events again (a retried hook) change nothing.
        hook(&svc, with("PreToolUse", json!({"tool_name": "Skill", "tool_use_id": "toolu_1", "tool_input": {"skill": "codex"}})));
        hook(&svc, with("PostToolUseFailure", json!({"tool_name": "Bash", "tool_use_id": "toolu_2", "error": "Exit code 1"})));

        let rows = svc.invocations(None, 10).unwrap();
        assert_eq!(rows.len(), 2);
        let codex = rows.iter().find(|i| i.skill == "codex").unwrap();
        assert_eq!((codex.trigger, codex.source, codex.success), (SkillTrigger::Model, RecordSource::Hook, Some(true)));
        assert!(codex.skill_version.as_deref().unwrap().starts_with("mtime:"));
        assert!(codex.duration_ms.is_some());
        let mut kinds = codex.signals.clone();
        kinds.sort_by_key(|k| k.to_string());
        assert_eq!(kinds, vec![SignalKind::Correction, SignalKind::PermissionDenied, SignalKind::ToolFailure]);
        assert_eq!(rows.iter().find(|i| i.skill == "idle").unwrap().trigger, SkillTrigger::Slash);
    }

    #[test]
    fn corrections_outside_the_window_are_not_attributed() {
        let e = env();
        let svc = TelemetryService::new(&e.db, e.home.clone());
        let prompt = |p: &str| json!({"hook_event_name": "UserPromptSubmit", "session_id": "s1", "prompt": p});
        hook(&svc, prompt("/codex"));
        for _ in 0..CORRECTION_WINDOW_TURNS {
            hook(&svc, prompt("carry on"));
        }
        hook(&svc, prompt("no, that's wrong"));
        assert!(signals(&e.db).is_empty());
    }

    #[test]
    fn ingest_is_idempotent_and_attributes_signals() {
        let e = env();
        write_fixture(&e);
        let svc = TelemetryService::new(&e.db, e.home.clone());
        let first = svc.ingest(&e.projects, None).unwrap();
        assert_eq!((first.files_found, first.files_parsed, first.sessions, first.invocations_new, first.bad_lines), (2, 2, 1, 3, 1));
        assert_eq!(first.signals_new, 3);
        assert_eq!(first.skills_installed, 2);

        let rows = svc.invocations(None, 10).unwrap();
        let by = |skill: &str| rows.iter().find(|i| i.skill == skill).unwrap();
        assert_eq!((by("codex").trigger, by("codex").success, by("codex").subagent), (SkillTrigger::Model, Some(true), false));
        assert_eq!(by("codex").model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(by("fast-commit").trigger, SkillTrigger::Slash);
        assert!(by("research").subagent);
        assert_eq!(by("codex").signals.len(), 3);
        assert_eq!(
            signals(&e.db),
            vec![("tool_failure".into(), Some("codex".into())), ("correction".into(), Some("codex".into())), ("interrupt".into(), Some("codex".into()))]
        );

        let conn = e.db.conn().unwrap();
        let stats: (i64, i64, i64, i64, String, String) = conn
            .query_row("SELECT input_tokens, output_tokens, subagent_count, subagent_tokens, pr_url, title FROM session_stats WHERE session_id = 'sess-1'", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
            })
            .unwrap();
        assert_eq!(stats, (21, 149, 1, 77, "https://github.com/o/app/pull/7".into(), "Codex review of staged diff".into()));

        let again = svc.ingest(&e.projects, None).unwrap();
        assert_eq!((again.files_unchanged, again.files_parsed, again.invocations_new, again.signals_new), (2, 0, 0, 0));

        // A file that grew is parsed again without duplicating anything.
        let path = e.projects.join("proj/sess-1.jsonl");
        fs::write(&path, format!("{}{}\n", fixtures::SESSION, r#"{"type":"user","message":{"role":"user","content":"thanks"},"uuid":"u99","timestamp":"2026-12-01T10:05:00.000Z"}"#)).unwrap();
        let grown = svc.ingest(&e.projects, None).unwrap();
        assert_eq!((grown.files_parsed, grown.invocations_new, grown.signals_new), (1, 0, 0));
        assert_eq!(svc.invocations(None, 10).unwrap().len(), 3);

        // --since looks at when a file last changed.
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86_400);
        fs::File::options().write(true).open(e.projects.join("proj/sess-1/subagents/agent-a1.jsonl")).unwrap().set_modified(old).unwrap();
        assert_eq!(svc.ingest(&e.projects, Some(1)).unwrap().files_found, 1);
        assert_eq!(svc.ingest(&e.projects, Some(7)).unwrap().files_found, 2);
        assert!(svc.ingest(&e.projects.join("missing"), None).is_err());
    }

    #[test]
    fn hook_and_transcript_records_of_one_call_merge() {
        let e = env();
        write_fixture(&e);
        let svc = TelemetryService::new(&e.db, e.home.clone());
        hook(&svc, json!({"hook_event_name": "PreToolUse", "session_id": "sess-1", "tool_name": "Skill", "tool_use_id": "toolu_skill1", "tool_input": {"skill": "codex"}}));
        hook(&svc, json!({"hook_event_name": "PostToolUseFailure", "session_id": "sess-1", "tool_name": "Bash", "tool_use_id": "toolu_bash1", "error": "Exit code 1"}));
        let s = svc.ingest(&e.projects, None).unwrap();
        assert_eq!((s.invocations_new, s.signals_new), (2, 2));
        let rows = svc.invocations(Some("codex"), 10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].source, rows[0].model.as_deref()), (RecordSource::Hook, Some("claude-opus-5-5")));
    }

    #[test]
    fn report_rates_and_unused() {
        let e = env();
        write_fixture(&e);
        let svc = TelemetryService::new(&e.db, e.home.clone());
        svc.ingest(&e.projects, None).unwrap();
        let r = svc.report().unwrap();
        let codex = r.skills.iter().find(|s| s.skill == "codex").unwrap();
        assert_eq!((codex.uses, codex.correction_rate, codex.failure_rate, codex.source), (1, Some(1.0), Some(1.0), Some(SkillSource::User)));
        assert_eq!(codex.last_used.as_deref(), Some("2026-12-01T10:00:03Z"));
        let fast = r.skills.iter().find(|s| s.skill == "fast-commit").unwrap();
        assert_eq!((fast.correction_rate, fast.source), (Some(0.0), None));
        assert!(r.unused_30_days.contains(&"idle".to_owned()));
        assert_eq!((r.installed, r.tokens.sessions, r.tokens.subagent), (2, 1, 77));
        assert!(r.notes.iter().any(|n| n.contains("/skill-doctor") && n.contains("ccusage")));
    }

    #[test]
    fn trend_compares_before_and_after_the_version_change() {
        let e = env();
        let svc = TelemetryService::new(&e.db, e.home.clone());
        svc.refresh_inventory(&[]).unwrap();
        let conn = e.db.conn().unwrap();
        let changed = Utc::now() - Duration::days(7);
        conn.execute("UPDATE skills SET version_changed_at = ?1 WHERE name = 'codex'", [fmt_ts(changed)]).unwrap();
        for (n, days_ago) in [10i64, 9, 8, 8, 3].iter().enumerate() {
            let inv = NewInvocation {
                key: format!("k{n}"),
                skill: "codex".into(),
                skill_version: None,
                trigger: SkillTrigger::Model,
                source: RecordSource::Transcript,
                session_id: "s".into(),
                harness: Harness::ClaudeCode,
                cwd: None,
                repo: None,
                model: None,
                args: None,
                subagent: false,
                prompt_index: 0,
                started_at: fmt_ts(Utc::now() - Duration::days(*days_ago)),
                ended_at: None,
                duration_ms: None,
                success: None,
            };
            store::upsert_invocation(&conn, &inv).unwrap();
        }
        let r = svc.report().unwrap();
        let t = r.skills[0].trend.clone().unwrap();
        assert!(t.version.starts_with("mtime:"));
        assert_eq!(t.uses_per_week_before, 1.0);
        assert!((t.uses_per_week_after - 1.0).abs() < 0.01);
        assert_eq!(r.skills[0].uses_per_week, 1.25);
    }

    #[test]
    fn outcomes_become_signals_once() {
        let e = env();
        write_fixture(&e);
        let svc = TelemetryService::new(&e.db, e.home.clone());
        svc.ingest(&e.projects, None).unwrap();
        let mut gh = FakeGitHub::default();
        let url = "https://github.com/o/app/pull/7".to_owned();
        gh.outcomes.insert(url.clone(), PrOutcome { title: "t".into(), state: PrState::Merged, ci: CiState::Failed, review_count: 2, reverted: true });
        let s = svc.outcomes(&gh).unwrap();
        // Three invocations in the session, three kinds each.
        assert_eq!((s.sessions_with_pr, s.prs_checked, s.signals_new), (1, 1, 9));
        assert_eq!(svc.outcomes(&gh).unwrap().signals_new, 0);
        assert_eq!(svc.report().unwrap().skills.iter().find(|s| s.skill == "codex").unwrap().pr_merged, 1);

        // Within the recheck window a merged pull request is read again: CI went green, the failed verdict is replaced.
        gh.outcomes.get_mut(&url).unwrap().ci = CiState::Green;
        assert_eq!(svc.outcomes(&gh).unwrap().signals_new, 3);
        let kinds: Vec<String> = signals(&e.db).into_iter().map(|s| s.0).collect();
        assert!(kinds.contains(&"ci_green".to_owned()) && !kinds.contains(&"ci_failed".to_owned()));

        // Past the window it cannot change: it is not asked about again, even by a gh that now fails.
        age_merge(&e.db, &url, MERGED_RECHECK_DAYS + 1);
        let failing = FakeGitHub::default();
        let s = svc.outcomes(&failing).unwrap();
        assert_eq!((s.prs_checked, s.errors.len()), (0, 0));
        gh.outcomes.get_mut(&url).unwrap().ci = CiState::Failed;
        assert_eq!(svc.outcomes(&gh).unwrap().signals_new, 0, "a settled pull request is not read again");
    }

    /// Moves when the pull request was first seen merged, and when it was last asked about, `days` back.
    fn age_merge(db: &Db, url: &str, days: i64) {
        let then = (Utc::now() - Duration::days(days)).to_rfc3339();
        db.conn().unwrap().execute("UPDATE skill_pr_outcomes SET settled_at = ?2, checked_at = ?2 WHERE pr_url = ?1", rusqlite::params![url, then]).unwrap();
    }

    #[test]
    fn a_revert_that_comes_after_the_merge_is_found_while_the_window_lasts() {
        let e = env();
        write_fixture(&e);
        let svc = TelemetryService::new(&e.db, e.home.clone());
        svc.ingest(&e.projects, None).unwrap();
        let mut gh = FakeGitHub::default();
        let url = "https://github.com/o/app/pull/7".to_owned();
        gh.outcomes.insert(url.clone(), PrOutcome { title: "t".into(), state: PrState::Merged, ci: CiState::Green, review_count: 1, reverted: false });
        svc.outcomes(&gh).unwrap();
        assert!(!signals(&e.db).iter().any(|s| s.0 == "reverted"));
        gh.outcomes.get_mut(&url).unwrap().reverted = true;
        svc.outcomes(&gh).unwrap();
        assert!(signals(&e.db).iter().any(|s| s.0 == "reverted"), "the revert is read on the next pass");
    }

    #[test]
    fn a_session_that_links_a_settled_pr_later_still_gets_its_signals() {
        let e = env();
        write_fixture(&e);
        let svc = TelemetryService::new(&e.db, e.home.clone());
        svc.ingest(&e.projects, None).unwrap();
        let mut gh = FakeGitHub::default();
        let url = "https://github.com/o/app/pull/7".to_owned();
        gh.outcomes.insert(url.clone(), PrOutcome { title: "t".into(), state: PrState::Merged, ci: CiState::Green, review_count: 1, reverted: false });
        svc.outcomes(&gh).unwrap();
        age_merge(&e.db, &url, MERGED_RECHECK_DAYS + 1);
        // Another session, with no skill invocation, links the same pull request.
        e.db.conn().unwrap().execute("INSERT INTO session_stats (session_id, pr_url, last_ts, updated_at) VALUES ('sess-2', ?1, '2026-12-02T00:00:00Z', '2026-12-02T00:00:00Z')", [&url]).unwrap();
        let s = svc.outcomes(&FakeGitHub::default()).unwrap();
        assert_eq!((s.prs_checked, s.errors.len(), s.signals_new), (0, 0, 2), "pr_merged and ci_green for the session, from what was kept");
        let owned: i64 = e.db.conn().unwrap().query_row("SELECT COUNT(*) FROM quality_signals WHERE session_id = 'sess-2'", [], |r| r.get(0)).unwrap();
        assert_eq!(owned, 2);
    }

    #[test]
    fn an_open_pr_is_asked_again_and_a_missing_one_is_retried_later() {
        let e = env();
        write_fixture(&e);
        let svc = TelemetryService::new(&e.db, e.home.clone());
        svc.ingest(&e.projects, None).unwrap();
        let url = "https://github.com/o/app/pull/7".to_owned();

        // A failure that is not a 404 (network, rate limit) is tried again on the next pass.
        let failing = FakeGitHub::default();
        assert_eq!(svc.outcomes(&failing).unwrap().errors.len(), 1);
        assert_eq!(svc.outcomes(&failing).unwrap().errors.len(), 1);
        let mut open = FakeGitHub::default();
        open.outcomes.insert(url.clone(), PrOutcome { title: "t".into(), state: PrState::Open, ci: CiState::Pending, review_count: 0, reverted: false });
        assert_eq!(svc.outcomes(&open).unwrap().prs_checked, 1);
        assert_eq!(svc.outcomes(&open).unwrap().prs_checked, 1, "open: still asked");

        // CI went from failed to green: the failed verdict is replaced.
        open.outcomes.get_mut(&url).unwrap().ci = CiState::Failed;
        assert_eq!(svc.outcomes(&open).unwrap().signals_new, 3);
        open.outcomes.get_mut(&url).unwrap().ci = CiState::Green;
        assert_eq!(svc.outcomes(&open).unwrap().signals_new, 3);
        let kinds: Vec<String> = signals(&e.db).into_iter().map(|s| s.0).collect();
        assert!(kinds.contains(&"ci_green".to_owned()) && !kinds.contains(&"ci_failed".to_owned()));

        // GitHub says there is no such pull request (or the login lost access): reported, then left alone while the delay lasts.
        let gone = FakeGitHub { missing: vec![url.clone()], ..Default::default() };
        assert_eq!(svc.outcomes(&gone).unwrap().errors.len(), 1);
        assert_eq!(svc.outcomes(&gone).unwrap().errors.len(), 0);
        assert_eq!(svc.outcomes(&failing).unwrap().errors.len(), 0);
        // Retried after a day, with a longer delay each time it is still 404 ...
        age_merge(&e.db, &url, 3);
        assert_eq!(svc.outcomes(&gone).unwrap().errors.len(), 1, "asked again");
        age_merge(&e.db, &url, 3);
        assert_eq!(svc.outcomes(&gone).unwrap().errors.len(), 0, "the second 404 waits 4 days");
        // ... and when access is back the pull request is read like any other.
        age_merge(&e.db, &url, 5);
        let mut back = FakeGitHub::default();
        back.outcomes.insert(url.clone(), PrOutcome { title: "t".into(), state: PrState::Open, ci: CiState::Pending, review_count: 0, reverted: false });
        assert_eq!(svc.outcomes(&back).unwrap().prs_checked, 1);
        assert_eq!(svc.outcomes(&back).unwrap().prs_checked, 1, "open again: no longer missing");
    }

    #[test]
    fn discovery_misses_lexical_and_model() {
        let e = env();
        let svc = TelemetryService::new(&e.db, e.home.clone());
        let prompt = |session: &str, p: &str| hook(&svc, json!({"hook_event_name": "UserPromptSubmit", "session_id": session, "prompt": p}));
        prompt("missed", "can I get a second opinion on this migration?");
        prompt("used", "give me a second opinion");
        hook(&svc, json!({"hook_event_name": "PreToolUse", "session_id": "used", "tool_name": "Skill", "tool_use_id": "t9", "tool_input": {"skill": "codex"}}));
        prompt("unrelated", "rename this variable");

        let installed = svc.refresh_inventory(&[]).unwrap();
        let misses = svc.misses(&LexicalClassifier::new(&installed), &installed, 30, 10).unwrap();
        assert_eq!(misses.len(), 1);
        assert_eq!((misses[0].skill.as_str(), misses[0].session_id.as_str(), misses[0].matched.clone()), ("codex", "missed", vec!["second opinion".to_owned()]));
        assert_eq!(signals(&e.db), vec![("discovery_miss".into(), Some("codex".into()))]);

        let model = FakeModel::new(vec![Ok(r#"{"should_fire": false, "reason": "a general question"}"#.into())]);
        let confirmed = ModelClassifier { model: &model, prefilter: LexicalClassifier::new(&installed) };
        assert!(svc.misses(&confirmed, &installed, 30, 10).unwrap().is_empty());
        assert_eq!(model.prompts.borrow().len(), 1);
    }

    #[test]
    fn rating_replaces_the_previous_one() {
        let e = env();
        let svc = TelemetryService::new(&e.db, e.home.clone());
        hook(&svc, json!({"hook_event_name": "UserPromptSubmit", "session_id": "s1", "prompt": "/codex"}));
        let id = svc.invocations(None, 1).unwrap()[0].id.clone();
        svc.rate(&id[..8], Rating::Up).unwrap();
        svc.rate(&id, Rating::Down).unwrap();
        assert_eq!(signals(&e.db), vec![("rating_down".into(), Some("codex".into()))]);
        assert!(svc.rate("zzzz", Rating::Up).is_err());
        assert!(svc.rate("ab", Rating::Up).is_err());
    }
}
