//! Linear, read only, through the Linear connector of the user's Claude Code (`claude mcp list`
//! shows it, e.g. "claude.ai Linear"). The app holds no Linear token: each read is one cheap,
//! budgeted `claude -p` run on the small model that may call only the connector's read tools
//! (`list_issues`, `get_issue`) and answers in a JSON schema. Answers are cached in `kv`.
//!
//! An outage is not an answer: the run is skipped when the last connector check found Linear needing sign-in, failing or
//! missing, and the answer carries `available` so a Linear the run could not reach fails the read instead of reading as
//! "no issues" or "not found". Nothing is cached from an unavailable read.
use super::types::{CyclePhase, LinearConnector, LinearConnectorState, LinearCycle, LinearIssue};
use crate::headless::{self, Ask};
use crate::workflows::AgentRunner;
use anyhow::{Context, Result};
use cockpit_core::remedy::{Actionable, Remedy};
use cockpit_core::refs::{self, is_linear_identifier, Ref};
use cockpit_core::tools::{self, READ_ONLY};
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;

const MODEL: &str = "haiku";
const MAX_COST: f64 = 0.20;
const TIMEOUT: Duration = Duration::from_secs(120);
/// How long the list of open issues is reused before it is read again.
const LIST_TTL_SECS: i64 = 6 * 3600;
const LIST_KEY: &str = "linear.open_issues";
const ISSUE_KEY: &str = "linear.issue:";
/// An identifier Linear did not find when it was asked (with when), so it is not asked again for `LIST_TTL_SECS`.
const UNKNOWN_KEY: &str = "linear.unknown:";

/// The connector's read tools under the names it is registered with: the claude.ai connector, and
/// a locally added `linear` / `linear-server` server. A name that is not registered is ignored.
pub const READ: &[&str] = &[
    "mcp__claude_ai_Linear__list_issues",
    "mcp__claude_ai_Linear__get_issue",
    "mcp__linear__list_issues",
    "mcp__linear__get_issue",
    "mcp__linear-server__list_issues",
    "mcp__linear-server__get_issue",
];
/// Refused by name as well (every tool not in `READ` is refused anyway: the run does not ask).
const WRITE: &[&str] = &["save_issue", "save_comment", "delete_comment", "create_attachment", "delete_attachment", "save_document", "save_project", "save_milestone", "save_status_update", "create_issue_label", "mark_notification"];

const SCHEMA: &str = r#"{"type":"object","properties":{"available":{"type":"boolean"},"error":{"type":["string","null"]},"issues":{"type":"array","items":{"type":"object","properties":{"identifier":{"type":"string"},"title":{"type":"string"},"url":{"type":"string"},"state":{"type":"string"},"updated_at":{"type":"string"},"cycle":{"type":["object","null"],"properties":{"number":{"type":"integer"},"name":{"type":["string","null"]},"starts_at":{"type":"string"},"ends_at":{"type":"string"}},"required":["number","starts_at","ends_at"]}},"required":["identifier","title","url"]}}},"required":["available","issues"]}"#;
/// What every answer says of an issue: the fields of `SCHEMA`, in words for the model.
const FIELDS: &str = "its identifier (like ENG-123), title, url, state name, when it was last updated, and the cycle it is in as the issue gives it (number, name, start and end time), or null when it is in none";
/// How the answer says Linear could not be reached, in words for the model.
const AVAILABILITY: &str = "Set available to true when the Linear tools answered. If there are no Linear tools, or they fail or ask to sign in, set available to false, put what went wrong in error, and leave issues empty.";

#[derive(Deserialize)]
struct Answer {
    /// The Linear tools answered. `false`: nothing in `issues` means anything (no "not found", no "no issues").
    available: bool,
    #[serde(default)]
    error: Option<String>,
    issues: Vec<LinearIssue>,
}

#[derive(Serialize, Deserialize)]
struct Cached {
    at: String,
    issues: Vec<LinearIssue>,
}

pub struct Linear<'a> {
    pub db: &'a Db,
    pub runner: &'a dyn AgentRunner,
    pub connector: &'a dyn LinearConnector,
}

/// Linear could not be read: the error the caller reports, with the one thing to do about it.
fn unavailable(message: String, remedy: Remedy) -> anyhow::Error {
    Actionable { message, remedy }.into()
}

impl Linear<'_> {
    /// The open issues assigned to the user, most recently updated first (cached for six hours;
    /// `refresh` reads them again).
    pub fn open_issues(&self, cwd: &Path, refresh: bool) -> Result<Vec<LinearIssue>> {
        if !refresh {
            if let Some(cached) = self.cached_list()? {
                return Ok(cached);
            }
        }
        let prompt = format!("List my open Linear issues: call list_issues once with assignee \"me\", leaving out issues whose state is completed or canceled, at most 25, most recently updated first. Call no other tool and change nothing.\n\
                      Answer with each issue's fields: {FIELDS}. {AVAILABILITY}");
        // The model does not always leave out finished ones (seen live: "Duplicate"); dropped here by state name.
        let issues: Vec<LinearIssue> = self.ask(&prompt, cwd)?.into_iter().filter(|i| !i.state.as_deref().is_some_and(|s| ["done", "completed", "canceled", "cancelled", "duplicate"].contains(&s.to_ascii_lowercase().as_str()))).collect();
        let entry = Cached { at: cockpit_core::now(), issues: issues.clone() };
        self.put(LIST_KEY, &serde_json::to_string(&entry)?)?;
        for issue in &issues {
            self.put(&format!("{ISSUE_KEY}{}", issue.identifier), &serde_json::to_string(issue)?)?;
        }
        Ok(issues)
    }

    /// The issues with these identifiers (`ENG-123`), from the cache when they were read before,
    /// else in one run. Identifiers Linear does not know are left out, and not asked about again
    /// for a while (`UNKNOWN_KEY`): text names look-alikes ("UTF-8") that only Linear can rule out.
    pub fn issues(&self, cwd: &Path, identifiers: &[String]) -> Result<Vec<LinearIssue>> {
        let mut found = Vec::new();
        let mut missing = Vec::new();
        for id in identifiers.iter().filter(|i| is_linear_identifier(i)) {
            match self.cached_issue(id)? {
                Some(issue) => found.push(issue),
                None if self.recently_unknown(id)? => {}
                None => missing.push(id.clone()),
            }
        }
        if !missing.is_empty() {
            let prompt = format!(
                "Read these Linear issues, calling get_issue once for each: {}. Call no other tool and change nothing.\n\
                 Answer with each issue that exists: {FIELDS}. Leave out the ones that are not found. {AVAILABILITY}",
                missing.join(", ")
            );
            let answered = self.ask(&prompt, cwd)?;
            for id in missing.iter().filter(|id| !answered.iter().any(|i| &i.identifier == *id)) {
                self.put(&format!("{UNKNOWN_KEY}{id}"), &cockpit_core::now())?;
            }
            for issue in answered {
                if missing.contains(&issue.identifier) {
                    self.put(&format!("{ISSUE_KEY}{}", issue.identifier), &serde_json::to_string(&issue)?)?;
                    found.push(issue);
                }
            }
        }
        Ok(found)
    }

    /// Fails, before any run, when the last connector check says Linear cannot answer.
    fn ready(&self) -> Result<()> {
        let readiness = self.connector.readiness();
        let name = readiness.connector.clone().unwrap_or_else(|| "Linear".to_owned());
        match readiness.state {
            LinearConnectorState::Ready | LinearConnectorState::Unchecked => Ok(()),
            LinearConnectorState::NeedsAuth => Err(unavailable(format!("Linear was not read: {name} needs you to sign in (Settings → Connectors)"), Remedy::SignInConnector { name })),
            LinearConnectorState::Failed => Err(unavailable(format!("Linear was not read: {name} cannot connect (Settings → Connectors)"), Remedy::OpenConnectors)),
            LinearConnectorState::Missing => Err(unavailable("Linear was not read: no Linear connector is added (Settings → Connectors)".to_owned(), Remedy::OpenConnectors)),
        }
    }

    fn ask(&self, prompt: &str, cwd: &Path) -> Result<Vec<LinearIssue>> {
        self.ready()?;
        let mut request = headless::request(&Ask { prompt: prompt.to_owned(), cwd, model: MODEL, max_cost: MAX_COST, schema: Some(SCHEMA), timeout: TIMEOUT });
        request.allowed_tools = READ.iter().map(|t| (*t).to_owned()).collect();
        request.disallowed_tools.extend(tools::names(READ_ONLY));
        for prefix in ["mcp__claude_ai_Linear__", "mcp__linear__", "mcp__linear-server__"] {
            request.disallowed_tools.extend(WRITE.iter().map(|t| format!("{prefix}{t}")));
        }
        let (answer, _cost): (Answer, f64) = headless::run_json(self.runner, &request).context("Linear could not be read")?;
        if !answer.available {
            let said = answer.error.as_deref().map(str::trim).filter(|e| !e.is_empty()).unwrap_or("no reason given");
            return Err(unavailable(format!("Linear could not be reached through its connector: {}", headless::clip(said, 200).0), Remedy::OpenConnectors));
        }
        Ok(answer.issues.into_iter().filter_map(clean).collect())
    }

    fn cached_list(&self) -> Result<Option<Vec<LinearIssue>>> {
        let Some(raw) = self.get(LIST_KEY)? else { return Ok(None) };
        let Ok(entry) = serde_json::from_str::<Cached>(&raw) else { return Ok(None) };
        let fresh = chrono::DateTime::parse_from_rfc3339(&entry.at).is_ok_and(|at| (chrono::Utc::now() - at.with_timezone(&chrono::Utc)).num_seconds() < LIST_TTL_SECS);
        Ok(fresh.then_some(entry.issues))
    }

    /// Linear did not find `id` when it was asked less than `LIST_TTL_SECS` ago.
    fn recently_unknown(&self, id: &str) -> Result<bool> {
        let Some(at) = self.get(&format!("{UNKNOWN_KEY}{id}"))? else { return Ok(false) };
        let at = chrono::DateTime::parse_from_rfc3339(&at).with_context(|| format!("kv {UNKNOWN_KEY}{id} holds no time"))?;
        Ok((chrono::Utc::now() - at.with_timezone(&chrono::Utc)).num_seconds() < LIST_TTL_SECS)
    }

    fn cached_issue(&self, id: &str) -> Result<Option<LinearIssue>> {
        Ok(self.get(&format!("{ISSUE_KEY}{id}"))?.and_then(|raw| serde_json::from_str(&raw).ok()))
    }

    fn get(&self, key: &str) -> Result<Option<String>> {
        Ok(self.db.conn()?.query_row("SELECT v FROM kv WHERE k = ?1", [key], |r| r.get(0)).optional()?)
    }

    fn put(&self, key: &str, value: &str) -> Result<()> {
        self.db.conn()?.execute("INSERT INTO kv (k, v) VALUES (?1, ?2) ON CONFLICT(k) DO UPDATE SET v = excluded.v", params![key, value])?;
        Ok(())
    }
}

/// A model's row made trustworthy: a real identifier, a linear.app issue URL in its canonical form, trimmed text.
fn clean(issue: LinearIssue) -> Option<LinearIssue> {
    let identifier = issue.identifier.trim().to_ascii_uppercase();
    let Some(Ref::Linear { workspace, identifier: from_url }) = refs::parse(&issue.url) else { return None };
    let url = Ref::Linear { workspace, identifier: from_url.clone() }.url();
    (is_linear_identifier(&identifier) && from_url == identifier).then(|| LinearIssue {
        title: if issue.title.trim().is_empty() { identifier.clone() } else { issue.title.trim().to_owned() },
        state: issue.state.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()),
        updated_at: issue.updated_at.as_deref().and_then(utc),
        cycle: issue.cycle.and_then(|c| {
            let (starts_at, ends_at) = (utc(&c.starts_at)?, utc(&c.ends_at)?);
            (starts_at < ends_at).then(|| LinearCycle { number: c.number, name: c.name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()), starts_at, ends_at })
        }),
        identifier,
        url,
    })
}

/// An RFC 3339 time as `cockpit_core::now` writes them (UTC, whole seconds, `Z`), so they compare as text; `None` when it is not one.
fn utc(at: &str) -> Option<String> {
    let at = chrono::DateTime::parse_from_rfc3339(at.trim()).ok()?;
    Some(at.with_timezone(&chrono::Utc).to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

impl LinearCycle {
    /// Where the cycle stands at `now`.
    pub fn phase(&self, now: chrono::DateTime<chrono::Utc>) -> Result<CyclePhase> {
        let at = |t: &str| chrono::DateTime::parse_from_rfc3339(t).with_context(|| format!("cycle {} holds no time `{t}`", self.number));
        Ok(if now < at(&self.starts_at)? {
            CyclePhase::Upcoming
        } else if now < at(&self.ends_at)? {
            CyclePhase::Current
        } else {
            CyclePhase::Past
        })
    }
}

impl CyclePhase {
    /// The order Home lists tickets in: the current cycle, then the next ones, then tickets in no cycle, then past cycles.
    pub fn rank(phase: Option<CyclePhase>) -> u8 {
        match phase {
            Some(CyclePhase::Current) => 0,
            Some(CyclePhase::Upcoming) => 1,
            None => 2,
            Some(CyclePhase::Past) => 3,
        }
    }
}
