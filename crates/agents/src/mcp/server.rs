//! `cockpit mcp`: a stdio MCP server (official Rust SDK, https://github.com/modelcontextprotocol/rust-sdk)
//! giving every harness its tools (spec §5). The tool logic lives in `Tools`, which has no
//! MCP in it and is what the tests exercise; `CockpitMcp` is the thin protocol wrapper.
//!
//! Session id: Claude Code does not document any session id for stdio MCP servers (checked
//! code.claude.com/docs/en/mcp and /env-vars on 2026-12-06: only `CLAUDE_PROJECT_DIR` and
//! `CLAUDECODE=1` are set). So the id comes from `COCKPIT_SESSION_ID` (set by the sidecar for app
//! sessions), then `CLAUDE_SESSION_ID` / `CLAUDE_CODE_SESSION_ID` in case a harness provides one,
//! and otherwise the most recently active session the hooks recorded for this project directory.
use anyhow::{Context, Result};
use crate::check_watch::CheckWatchService;
use cockpit_core::artifacts::{ArtifactOrigin, ArtifactService, NewArtifact};
use cockpit_core::inbox::{InboxService, NewInboxItem};
use cockpit_core::types::{InboxKind, InboxState, NotifyLevel, SessionState};
use crate::routing::service::harness_installed;
use crate::routing::types::{ModelFacts, ModelRef, ModelSource, RoutingState};
use crate::routing::{ModelFactsService, RoutingService};
use cockpit_core::types::Harness;
use cockpit_core::Db;
use rusqlite::OptionalExtension;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::{tool, tool_handler, tool_router, ErrorData as McpError, ServerHandler, ServiceExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;

/// `payload.source` of inbox items created by MCP tools.
pub const MCP_SOURCE: &str = "mcp";
/// The variables the server reads its session id from, first non-empty wins.
pub const SESSION_ENV: &[&str] = &["COCKPIT_SESSION_ID", "CLAUDE_SESSION_ID", "CLAUDE_CODE_SESSION_ID"];
const DECISION_POLL: Duration = Duration::from_millis(400);

/// The tools, independent of the MCP transport.
#[derive(Debug, Clone)]
pub struct Tools {
    db: Db,
    /// The folder the calling agent works in: how its session is found when no id is given.
    cwd: PathBuf,
    /// The cockpit home artifacts are written under.
    home: PathBuf,
    session_id: Option<String>,
    /// The `cockpit` binary `learn` shells out to.
    cockpit_exe: PathBuf,
    /// Set for a headless automation run (`COCKPIT_RUN_ID`): nobody is there to answer, so a
    /// decision is parked on the run instead of waited for.
    run_id: Option<String>,
}

impl Tools {
    pub fn new(db: Db, cwd: PathBuf, session_id: Option<String>, cockpit_exe: PathBuf) -> Self {
        Tools { db, cwd, home: cockpit_core::paths::home(), session_id, cockpit_exe, run_id: None }
    }

    /// Marks these tools as serving the headless automation run `run_id`.
    pub fn for_run(mut self, run_id: Option<String>) -> Self {
        self.run_id = run_id.filter(|r| !r.is_empty());
        self
    }

    /// The automation run a decision is parked on, when this is a headless run.
    pub fn parks(&self) -> Option<&str> {
        self.run_id.as_deref()
    }

    /// Writes artifacts under this cockpit home instead of the default one (tests).
    pub fn with_home(mut self, home: PathBuf) -> Self {
        self.home = home;
        self
    }

    pub fn from_env(db: Db) -> Result<Self> {
        let cwd = match std::env::var_os("CLAUDE_PROJECT_DIR") {
            Some(dir) => PathBuf::from(dir),
            None => std::env::current_dir().context("current directory")?,
        };
        let session_id = SESSION_ENV.iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
        Ok(Tools::new(db, cwd, session_id, std::env::current_exe().context("current exe")?).for_run(std::env::var("COCKPIT_RUN_ID").ok()))
    }

    /// The env-provided id, else the session most recently seen working in this directory.
    fn session_id(&self) -> Option<String> {
        if self.session_id.is_some() {
            return self.session_id.clone();
        }
        let conn = self.db.conn().ok()?;
        conn.query_row(
            "SELECT id FROM sessions WHERE cwd = ?1 AND state IN (?2, ?3) ORDER BY updated_at DESC LIMIT 1",
            rusqlite::params![self.cwd.to_string_lossy(), SessionState::Working, SessionState::Waiting],
            |r| r.get(0),
        )
        .ok()
    }

    /// The project the session belongs to, so its notices and decisions show under that project too.
    fn project_of(&self, session_id: Option<&str>) -> Result<Option<String>> {
        let Some(id) = session_id else { return Ok(None) };
        let found: Option<Option<String>> = self.db.conn()?.query_row("SELECT work_item_id FROM sessions WHERE id = ?1", [id], |r| r.get(0)).optional()?;
        Ok(found.flatten())
    }

    /// An `AgentNotice` in the attention feed, as heavy as its level says.
    pub fn notify(&self, message: &str, level: NotifyLevel) -> Result<String> {
        anyhow::ensure!(!message.trim().is_empty(), "message is empty");
        let title = message.lines().next().unwrap_or_default();
        let session_id = self.session_id();
        InboxService::new(&self.db).create(NewInboxItem {
            kind: InboxKind::Notice,
            work_item_id: self.project_of(session_id.as_deref())?,
            session_id,
            title: crate::claude::transcript::truncate(title, 100),
            body: message.to_owned(),
            payload: json!({ "source": MCP_SOURCE, "level": level, "cwd": self.cwd }),
        })
    }

    /// Creates the inbox Decision and returns its id; `wait_for_decision` blocks on it.
    pub fn request_decision(&self, question: &str, options: &[String], context: Option<&str>) -> Result<String> {
        anyhow::ensure!(!question.trim().is_empty(), "question is empty");
        let session_id = self.session_id();
        InboxService::new(&self.db).create(NewInboxItem {
            kind: InboxKind::Decision,
            work_item_id: self.project_of(session_id.as_deref())?,
            session_id,
            title: crate::claude::transcript::truncate(question, 140),
            body: context.unwrap_or_default().to_owned(),
            // `workflow_run` is how the automation's run finds the question it is parked on.
            payload: json!({ "source": MCP_SOURCE, "question": question, "options": options, "context": context, "cwd": self.cwd, "workflow_run": self.run_id }),
        })
    }

    /// Plain-words setup: `cockpit workflow propose` (the ops crate owns automations) turns the
    /// sentence into a definition and files the decision card. Nothing is created here.
    pub async fn automation_propose(&self, description: &str) -> Result<String> {
        anyhow::ensure!(!description.trim().is_empty(), "description is empty");
        let mut command = tokio::process::Command::new(&self.cockpit_exe);
        command.args(["workflow", "propose", description]).current_dir(&self.cwd);
        if let Some(id) = self.session_id() {
            command.args(["--session", &id]);
        }
        let output = command.output().await.with_context(|| format!("run {} workflow propose", self.cockpit_exe.display()))?;
        anyhow::ensure!(output.status.success(), "cockpit workflow propose failed: {}", String::from_utf8_lossy(&output.stderr).trim());
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    /// Polls the database until the item is answered or dismissed. `None` = dismissed without an answer.
    pub async fn wait_for_decision(&self, item_id: &str) -> Result<Option<Value>> {
        loop {
            let item = InboxService::new(&self.db).get(item_id)?.with_context(|| format!("inbox item {item_id} disappeared"))?;
            match item.state {
                InboxState::Open => tokio::time::sleep(DECISION_POLL).await,
                InboxState::Answered => return Ok(Some(item.answer.unwrap_or(Value::Null))),
                InboxState::Dismissed => return Ok(None),
            }
        }
    }

    /// Saves the document under the cockpit home (never in the project folder: an untracked file
    /// there ends up in commits and blocks removing a worktree) and records it for the calling
    /// session and its project. Publishing the same title again replaces it.
    pub fn publish_artifact(&self, title: &str, markdown: &str) -> Result<PathBuf> {
        let session_id = self.session_id();
        let artifact = ArtifactService::new(&self.db, self.home.clone()).publish(&NewArtifact { title, markdown, work_item_id: None, session_id: session_id.as_deref(), origin: ArtifactOrigin::Agent })?;
        Ok(PathBuf::from(artifact.path))
    }

    /// Publishes into a work item directly, for an artifact no session of the item wrote (`cockpit artifact publish --item`).
    pub fn publish_artifact_to(&self, work_item_id: &str, title: &str, markdown: &str) -> Result<PathBuf> {
        let session_id = self.session_id();
        let artifact = ArtifactService::new(&self.db, self.home.clone()).publish(&NewArtifact { title, markdown, work_item_id: Some(work_item_id), session_id: session_id.as_deref(), origin: ArtifactOrigin::Agent })?;
        Ok(PathBuf::from(artifact.path))
    }

    /// Queues a learning candidate through `cockpit learn add` (the learn crate owns that table).
    pub async fn learn(&self, note: &str, evidence: Option<&str>) -> Result<String> {
        anyhow::ensure!(!note.trim().is_empty(), "note is empty");
        let mut command = tokio::process::Command::new(&self.cockpit_exe);
        command.args(["learn", "add", note]).current_dir(&self.cwd);
        if let Some(e) = evidence.filter(|e| !e.trim().is_empty()) {
            command.args(["--evidence", e]);
        }
        if let Some(id) = self.session_id() {
            command.args(["--session", &id]);
        }
        let output = command.output().await.with_context(|| format!("run {} learn add", self.cockpit_exe.display()))?;
        anyhow::ensure!(output.status.success(), "cockpit learn add failed: {}", String::from_utf8_lossy(&output.stderr).trim());
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    /// Adds a resource to the session's project through `cockpit item link` (the ops crate owns projects).
    pub async fn link_to_project(&self, kind: &str, value: &str, label: Option<&str>) -> Result<String> {
        let session = self.session_id().context("no session to link from: this tool works inside an Agent Cockpit session")?;
        let mut command = tokio::process::Command::new(&self.cockpit_exe);
        command.args(["item", "link", "--session", &session, kind, value]).current_dir(&self.cwd);
        if let Some(label) = label.filter(|l| !l.trim().is_empty()) {
            command.args(["--label", label]);
        }
        let output = command.output().await.with_context(|| format!("run {} item link", self.cockpit_exe.display()))?;
        anyhow::ensure!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr).trim());
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    /// The project's generated wiki, through `cockpit wiki` (the ops crate owns it): the pages
    /// matching `query`, or with `page` that page in full. Read-only; no model call.
    pub async fn wiki_search(&self, query: &str, page: Option<&str>) -> Result<String> {
        let mut command = tokio::process::Command::new(&self.cockpit_exe);
        match page.map(str::trim).filter(|p| !p.is_empty()) {
            Some(slug) => command.args(["wiki", "page", slug]),
            None => {
                anyhow::ensure!(!query.trim().is_empty(), "query is empty");
                command.args(["wiki", "search", query])
            }
        };
        // The wiki belongs to the session's project; without a session id the folder decides.
        if let Some(id) = self.session_id() {
            command.args(["--session", &id]);
        }
        let output = command.current_dir(&self.cwd).output().await.with_context(|| format!("run {} wiki", self.cockpit_exe.display()))?;
        anyhow::ensure!(output.status.success(), "cockpit wiki failed: {}", String::from_utf8_lossy(&output.stderr).trim());
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    /// Runs `cockpit item ...` (the ops crate owns projects and the work graph) and returns what it printed.
    async fn cockpit_item(&self, args: &[String]) -> Result<String> {
        let output = tokio::process::Command::new(&self.cockpit_exe).arg("item").args(args).current_dir(&self.cwd).output().await.with_context(|| format!("run {} item {}", self.cockpit_exe.display(), args.first().map(String::as_str).unwrap_or_default()))?;
        anyhow::ensure!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr).trim());
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    /// The work graph around one anchor (none: the calling session), through `cockpit item graph --json`.
    pub async fn work_graph(&self, p: &WorkGraphParams) -> Result<String> {
        let mut args: Vec<String> = vec!["graph".into(), "--json".into(), "--depth".into(), p.depth.unwrap_or(WorkGraphDepth::Two).as_number().to_string()];
        let mut anchors = 0;
        for (flag, value) in [("--session", &p.session_id), ("--project", &p.project_id), ("--url", &p.url), ("--path", &p.path)] {
            if let Some(value) = value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                anchors += 1;
                args.extend([flag.to_owned(), value.to_owned()]);
            }
        }
        match (p.repo.as_deref().map(str::trim).filter(|v| !v.is_empty()), p.branch.as_deref().map(str::trim).filter(|v| !v.is_empty())) {
            (Some(repo), Some(branch)) => {
                anchors += 1;
                args.extend(["--repo".to_owned(), repo.to_owned(), "--branch".to_owned(), branch.to_owned()]);
            }
            (None, None) => {}
            _ => anyhow::bail!("a branch anchor needs both repo and branch"),
        }
        anyhow::ensure!(anchors <= 1, "give one anchor (session_id, project_id, url, repo with branch, or path), or none for this chat");
        if anchors == 0 {
            let session = self.session_id().context("no anchor and no current session: name a session_id, project_id, url, repo with branch, or path")?;
            args.extend(["--session".to_owned(), session]);
        }
        self.cockpit_item(&args).await
    }

    /// Every row of Home with its chats, pull requests and tickets, through `cockpit item rows --json`.
    pub async fn work_rows(&self, include_done: bool) -> Result<String> {
        let mut args: Vec<String> = vec!["rows".into(), "--json".into()];
        if include_done {
            args.push("--include-done".into());
        }
        self.cockpit_item(&args).await
    }

    /// Links (`relate`) or unlinks two things, only after the user approves it on a decision card. Nothing is written
    /// when they decline or dismiss it.
    pub async fn work_change(&self, change: WorkChange, p: &WorkLinkParams) -> Result<WorkChangeResult> {
        anyhow::ensure!(!p.reason.trim().is_empty(), "say why: the reason is what the user decides on");
        anyhow::ensure!(self.parks().is_none(), "links are not changed from a headless automation run: nobody is there to approve it");
        let pair = WorkPair::of(&p.a, &p.b)?;
        let question = format!("{} {}?", change.verb(), pair.describe());
        let options = change.options().map(str::to_owned);
        let item = self.request_decision(&question, &options, Some(p.reason.trim()))?;
        let answer = self.wait_for_decision(&item).await?;
        let approved = answer.as_ref().and_then(|a| a.get("choice")).and_then(Value::as_str) == Some(options[0].as_str());
        if !approved {
            return Ok(WorkChangeResult { applied: false, edge: None, inbox_item: item, declined: Some(if answer.is_some() { "the user chose not to" } else { "the user dismissed the request" }.to_owned()) });
        }
        let mut args: Vec<String> = vec![change.command().to_owned(), "--json".into()];
        args.extend(pair.flags());
        let out = self.cockpit_item(&args).await?;
        let edge: Value = serde_json::from_str(&out).with_context(|| format!("cockpit item {} printed no JSON: {out}", change.command()))?;
        Ok(WorkChangeResult { applied: true, edge: Some(edge), inbox_item: item, declined: None })
    }
}

pub use cockpit_core::artifacts::slugify;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct WikiSearchParams {
    /// Words to look for: a module, a concept, a question.
    #[serde(default)]
    pub query: String,
    /// A page slug from an earlier result, to read that page in full instead of searching.
    #[serde(default)]
    pub page: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RequestDecisionParams {
    /// The decision you need from the user, as one clear question.
    pub question: String,
    /// The choices to offer, most recommended first. Leave empty for a free-text answer.
    #[serde(default)]
    pub options: Vec<String>,
    /// What the user needs to know to decide: trade-offs, what you would pick and why.
    #[serde(default)]
    pub context: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct NotifyParams {
    /// What to tell the user. The first line is the headline.
    pub message: String,
    /// info (default), success, warning or error.
    #[serde(default)]
    pub level: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PublishArtifactParams {
    /// Title shown in the Artifacts tab; also names the file.
    pub title: String,
    /// The artifact body in Markdown. Use ```mermaid fenced blocks for diagrams.
    pub markdown: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct WatchChecksParams {
    /// The pull request's link, e.g. https://github.com/owner/name/pull/123.
    pub pr: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct LinkToProjectParams {
    /// What it is: `github` (an issue or pull request URL), `linear` (a Linear issue URL), `url` (any other web page), `file` or `folder` (an absolute path).
    pub kind: String,
    /// The URL or absolute path.
    pub value: String,
    /// A short name for it; optional.
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct LearnParams {
    /// The correction or preference, in the user's words where possible.
    pub note: String,
    /// What was being corrected: the code or wording the user objected to.
    #[serde(default)]
    pub evidence: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct AutomationProposeParams {
    /// What the automation should do and when, in a sentence: "every weekday at 8 summarize my open pull requests".
    pub description: String,
}

/// How far `work_graph` reads: one relation out from the anchor, or two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkGraphDepth {
    One,
    Two,
}

impl WorkGraphDepth {
    fn as_number(self) -> u8 {
        match self {
            WorkGraphDepth::One => 1,
            WorkGraphDepth::Two => 2,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
pub struct WorkGraphParams {
    /// Start from this chat (session id).
    #[serde(default)]
    pub session_id: Option<String>,
    /// Start from this project (or pull request or issue that is one), by work item id.
    #[serde(default)]
    pub project_id: Option<String>,
    /// Start from a GitHub pull request or issue link, or a Linear ticket link.
    #[serde(default)]
    pub url: Option<String>,
    /// With branch: start from this branch of this repo (`owner/name`).
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    /// Start from a folder: a worktree, a clone, a chat's folder (absolute path).
    #[serde(default)]
    pub path: Option<String>,
    /// one or two relations out; two by default.
    #[serde(default)]
    pub depth: Option<WorkGraphDepth>,
}

#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
pub struct WorkRowsParams {
    /// Also list rows whose projects, pull requests and chats have all ended.
    #[serde(default)]
    pub include_done: bool,
}

/// One end of a link: exactly one of a chat, a project, or a link (pull request, issue, Linear ticket).
#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
pub struct NodeRef {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    /// A GitHub pull request or issue link, or a Linear ticket link, as a tool returned it.
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
pub struct WorkLinkParams {
    pub a: NodeRef,
    pub b: NodeRef,
    /// Why, citing the relation that is wrong or missing: the user decides on this.
    pub reason: String,
}

/// Linking or unlinking: the CLI command, the card's wording and its choices (the first approves).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkChange {
    Link,
    Unlink,
}

pub const WORK_LINK_OPTIONS: [&str; 2] = ["Link them", "Don't link"];
pub const WORK_UNLINK_OPTIONS: [&str; 2] = ["Unlink them", "Keep the link"];

impl WorkChange {
    fn command(self) -> &'static str {
        match self {
            WorkChange::Link => "relate",
            WorkChange::Unlink => "unlink",
        }
    }

    fn verb(self) -> &'static str {
        match self {
            WorkChange::Link => "Link",
            WorkChange::Unlink => "Unlink",
        }
    }

    fn options(self) -> [&'static str; 2] {
        match self {
            WorkChange::Link => WORK_LINK_OPTIONS,
            WorkChange::Unlink => WORK_UNLINK_OPTIONS,
        }
    }
}

/// The two ends of a link as one of the allowed pairs: exactly two of a chat, a project and a link.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WorkPair {
    session: Option<String>,
    project: Option<String>,
    url: Option<String>,
}

impl WorkPair {
    fn of(a: &NodeRef, b: &NodeRef) -> Result<Self> {
        let mut pair = WorkPair { session: None, project: None, url: None };
        for end in [a, b] {
            let given: Vec<(&str, String)> = [("session", &end.session_id), ("project", &end.project_id), ("url", &end.url)].into_iter().filter_map(|(k, v)| v.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(|v| (k, v.to_owned()))).collect();
            let [(kind, value)] = given.as_slice() else { anyhow::bail!("each end names exactly one of session_id, project_id or url") };
            let slot = match *kind {
                "session" => &mut pair.session,
                "project" => &mut pair.project,
                _ => &mut pair.url,
            };
            anyhow::ensure!(slot.is_none(), "the allowed pairs are a chat and a project, a pull request, issue or Linear ticket and a project, and a chat and a pull request");
            *slot = Some(value.clone());
        }
        Ok(pair)
    }

    fn describe(&self) -> String {
        let ends: Vec<String> = [self.session.as_ref().map(|s| format!("chat {s}")), self.url.clone(), self.project.as_ref().map(|p| format!("project {p}"))].into_iter().flatten().collect();
        ends.join(" and ")
    }

    fn flags(&self) -> Vec<String> {
        [("--session", &self.session), ("--project", &self.project), ("--url", &self.url)].into_iter().filter_map(|(f, v)| v.clone().map(|v| [f.to_owned(), v])).flatten().collect()
    }
}

/// What `work_link` / `work_unlink` answer: whether it was written, the relation (`cockpit item relate|unlink --json`),
/// the decision card, and why not when it was not.
#[derive(Debug, Serialize)]
pub struct WorkChangeResult {
    pub applied: bool,
    pub edge: Option<Value>,
    pub inbox_item: String,
    pub declined: Option<String>,
}

#[derive(Debug, Serialize)]
struct DecisionResult<'a> {
    inbox_item: &'a str,
    answered: bool,
    answer: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct CockpitMcp {
    tools: Tools,
}

fn ok(text: impl Into<String>) -> Result<CallToolResult, McpError> {
    Ok(CallToolResult::success(vec![ContentBlock::text(text.into())]))
}

/// A failure the calling agent should read (as opposed to a protocol error it never sees).
fn failed(error: anyhow::Error) -> Result<CallToolResult, McpError> {
    Ok(CallToolResult::error(vec![ContentBlock::text(format!("{error:#}"))]))
}

#[tool_router]
impl CockpitMcp {
    pub fn new(tools: Tools) -> Self {
        CockpitMcp { tools }
    }

    #[tool(description = "Ask the user to make a decision and wait for the answer. Use it when you are about to do something they would want a say in, or when the choice depends on their preference. It shows in the Agent Cockpit inbox with a notification and blocks until they answer, which can take a while. Returns their answer as JSON.")]
    async fn request_decision(&self, Parameters(p): Parameters<RequestDecisionParams>) -> Result<CallToolResult, McpError> {
        let item = match self.tools.request_decision(&p.question, &p.options, p.context.as_deref()) {
            Ok(item) => item,
            Err(e) => return failed(e),
        };
        // A headless automation run does not wait: no process, timer or lock is held while the user is away.
        if self.tools.parks().is_some() {
            return ok(format!("Parked as inbox item {item}. Nobody is watching this run, so the question is not answered now. End your turn immediately: change nothing more, and finish with outcome `needs_decision` and a one-line summary of what you asked. You will be resumed in this same session with the user's answer."));
        }
        match self.tools.wait_for_decision(&item).await {
            Ok(answer) => {
                let result = DecisionResult { inbox_item: &item, answered: answer.is_some(), answer };
                let note = if result.answered { "" } else { "\nThe user dismissed the question without answering. Do not assume a choice: stop and say what you need." };
                ok(format!("{}{note}", serde_json::to_string(&result).unwrap_or_default()))
            }
            Err(e) => failed(e),
        }
    }

    #[tool(description = "Tell the user something without waiting: progress worth knowing, a finished task, a problem they should look at. It shows in the Agent Cockpit inbox and as a notification.")]
    async fn notify(&self, Parameters(p): Parameters<NotifyParams>) -> Result<CallToolResult, McpError> {
        let level = match p.level.as_deref().unwrap_or("info").parse::<NotifyLevel>() {
            Ok(level) => level,
            Err(_) => return failed(anyhow::anyhow!("level must be info, success, warning or error")),
        };
        match self.tools.notify(&p.message, level) {
            Ok(item) => ok(format!("Notified the user (inbox item {item}).")),
            Err(e) => failed(e),
        }
    }

    #[tool(description = "Publish a Markdown document (an explanation, plan or flow, with ```mermaid diagrams where they help) to the Artifacts tab of the current work item. It is saved in Agent Cockpit's own folder, not in the repository, so there is nothing to commit or clean up. Publishing the same title again replaces the earlier version.")]
    async fn publish_artifact(&self, Parameters(p): Parameters<PublishArtifactParams>) -> Result<CallToolResult, McpError> {
        match self.tools.publish_artifact(&p.title, &p.markdown) {
            Ok(path) => ok(format!("Published to {}", path.display())),
            Err(e) => failed(e),
        }
    }

    #[tool(description = "Propose a new Agent Cockpit automation from a plain-words description (what it should do, and when or on what GitHub event). The description is turned into a definition and validated, and the user gets a decision card showing its trigger, scope, autonomy and budget. It is created only if they approve; this tool never creates or enables anything by itself. Use it when the user asks for something to happen on a schedule or whenever something happens on GitHub.")]
    async fn automation_propose(&self, Parameters(p): Parameters<AutomationProposeParams>) -> Result<CallToolResult, McpError> {
        match self.tools.automation_propose(&p.description).await {
            Ok(out) => ok(out),
            Err(e) => failed(e),
        }
    }

    #[tool(description = "Add something to the project this session belongs to, so the user and every later session of the project see it: a pull request or issue you opened or that the work depends on, a ticket you filed, a document or page you wrote or rely on. Use it whenever you create or find such a thing, including ones the user's message points to. Fails when the session belongs to no project, or when the issue or pull request already belongs to another project (it stays there).")]
    async fn link_to_project(&self, Parameters(p): Parameters<LinkToProjectParams>) -> Result<CallToolResult, McpError> {
        match self.tools.link_to_project(&p.kind, &p.value, p.label.as_deref()).await {
            Ok(out) => ok(out),
            Err(e) => failed(e),
        }
    }

    #[tool(description = "Read the work graph: what belongs together with one chat, project, pull request, issue, Linear ticket, branch or folder. Give exactly one anchor (session_id, project_id, url, repo with branch, or path); none means this chat. Returns JSON: the anchor, its home row on Home, the nodes (projects, chats, pull requests, issues, Linear tickets, branches, worktrees, runs) one or two typed relations out, every edge with its relation and source (user, agent, transcript, github, linear, git) and when it was first seen, and the ambiguities with the rule that decided each. Read-only.")]
    async fn work_graph(&self, Parameters(p): Parameters<WorkGraphParams>) -> Result<CallToolResult, McpError> {
        match self.tools.work_graph(&p).await {
            Ok(out) => ok(out),
            Err(e) => failed(e),
        }
    }

    #[tool(description = "List every row of Home (a project, or a chat with no project) with its chats, the pull requests and issues whose home it is, its Linear tickets, and whether anything in it is still live. Only live rows unless include_done. Read-only.")]
    async fn work_rows(&self, Parameters(p): Parameters<WorkRowsParams>) -> Result<CallToolResult, McpError> {
        match self.tools.work_rows(p.include_done).await {
            Ok(out) => ok(out),
            Err(e) => failed(e),
        }
    }

    #[tool(description = "Fix the grouping by linking two things: a chat into a project, a pull request, issue or Linear ticket onto a project, or a pull request onto a chat (as if it acted on it). Each end names exactly one of session_id, project_id or url. The user gets a decision card with your reason and nothing is written unless they approve; it blocks until they answer. Returns JSON {applied, edge, inbox_item, declined}. Use it only for a fix the user asked for or approves, never to tidy up.")]
    async fn work_link(&self, Parameters(p): Parameters<WorkLinkParams>) -> Result<CallToolResult, McpError> {
        match self.tools.work_change(WorkChange::Link, &p).await {
            Ok(result) => ok(serde_json::to_string(&result).unwrap_or_default()),
            Err(e) => failed(e),
        }
    }

    #[tool(description = "Fix the grouping by taking a link off: a chat out of its project, a pull request, issue or Linear ticket off a project, or a pull request off a chat (detaching its pr-link). Same pairs as work_link. The user gets a decision card with your reason and nothing is written unless they approve; it blocks until they answer. Returns JSON {applied, edge, inbox_item, declined}.")]
    async fn work_unlink(&self, Parameters(p): Parameters<WorkLinkParams>) -> Result<CallToolResult, McpError> {
        match self.tools.work_change(WorkChange::Unlink, &p).await {
            Ok(result) => ok(serde_json::to_string(&result).unwrap_or_default()),
            Err(e) => failed(e),
        }
    }

    #[tool(description = "Record something the user corrected or said they prefer, so future sessions get it right: how they like code written, or how they like things explained. Queues it for review; it does not change any rule by itself.")]
    async fn learn(&self, Parameters(p): Parameters<LearnParams>) -> Result<CallToolResult, McpError> {
        match self.tools.learn(&p.note, p.evidence.as_deref()).await {
            Ok(out) => ok(if out.is_empty() { "Queued.".to_owned() } else { out }),
            Err(e) => failed(e),
        }
    }

    #[tool(description = "Search the generated wiki of the project this session belongs to (overview, architecture across its repositories, key modules, how to run and test, data model, glossary, current work; written from the project's repos, notes and sessions) before exploring unfamiliar code. Returns the matching pages with the passage that matched; pass `page` with a slug from a result to read that page in full. Pages can be out of date: trust the code where they disagree.")]
    async fn wiki_search(&self, Parameters(p): Parameters<WikiSearchParams>) -> Result<CallToolResult, McpError> {
        match self.tools.wiki_search(&p.query, p.page.as_deref()).await {
            Ok(out) => ok(if out.is_empty() { "No result.".to_owned() } else { out }),
            Err(e) => failed(e),
        }
    }
    #[tool(description = "Start a child session: another agent that works on one task in parallel with you, in its own git worktree of this repository on a new branch cut from your current branch (your uncommitted changes are not there); it needs your folder to be in a git repository, and is refused before the user is asked when it is not. Give it a complete, self-contained task prompt; it knows nothing of this conversation. Pick the agent profile whose description fits the task and is the cheapest that does it well (list_agents gives each profile's when-to-use description and its model's measured speed and cost): a cheap profile for search or mechanical work, a strong one for planning, review or hard debugging. For a short subtask whose result you need before you go on, prefer your Agent tool, which offers the same Claude Code profiles as subagents in your own session. Use a child for longer work that should run on its own branch, or for a profile on another harness. A harness ('claude_code', 'opencode' or 'codex') and a model override the profile's: harness 'opencode' with model 'opencode-go/<model>' runs it on OpenCode. Pass harness and model (list_agents lists each harness's models) to run a task on a cheaper or faster model than yours when it does not need a strong one. Work that already has its context (a known bug with a repro, a plan to carry out, a follow-up in the same files) goes to a cheaper model (sonnet, or a listed OpenCode or Codex model); keep opus for open-ended diagnosis, planning and review. When the user names an agent or a model (\"use deepseek\", \"run it on OpenCode\"), call list_agents first to get the exact profile name or model id. With nothing named, the user's default child agent is used, else a session like yours. images takes absolute paths of png, jpg, gif, webp or pdf files; parent_images: true passes on the images the user pasted into your chat in their latest message that had any (Claude Code children take both; Codex children take images but not PDFs; OpenCode children take neither). When you name no model and usage is near the plan's limit, the child runs on the user's first fallback model (list_agents' routing says when and compares speed and cost); a model you name always wins. By default the user is asked to approve first, which can take a while. Only a few children may run at once; when the limit is reached this fails and says so. Returns the child's session id; use list_child_sessions to see its state and read its result.")]
    async fn spawn_session(&self, Parameters(p): Parameters<SpawnSessionParams>) -> Result<CallToolResult, McpError> {
        match self.tools.spawn_session(&p).await {
            Ok(out) => ok(out),
            Err(e) => failed(e),
        }
    }

    #[tool(description = "List the agents you can hand work to. Each agent profile comes with its when-to-use description, harness, model, effort, whether it is read-only, its model's measured speed (tokens/s) and all-in cost per million output tokens, or \"not measured yet\", and its subagent name: the subagent_type your Agent tool knows it by, or null when it runs only as a child session (spawn_session). Also the user's default child agent, the plan's usage windows (% used, reset time), routing (the threshold, whether it is active, the fallback models with their facts, and one sentence of guidance to follow), and the models of the other installed harnesses. Call it before delegating when you are unsure which profile fits, or when the user names an agent or a model, to pass the exact profile name or model id.")]
    async fn list_agents(&self) -> Result<CallToolResult, McpError> {
        match self.tools.list_agents().await {
            Ok(out) => ok(out),
            Err(e) => failed(e),
        }
    }

    #[tool(description = "List the child sessions you started with spawn_session: each one's state (awaiting_approval, queued, starting, started, denied, failed), its session's state (working, waiting, background, idle, done, failed), its branch and worktree, its result (its last message) once it is idle or done, and its stop (cause, detail, retry time) when it stopped on its own. When a child finishes its turn or stops you get a message about it: Agent Cockpit wakes you with it when your turn has ended, or queues it behind your current turn (a session in a terminal or on another harness gets it with its next message). So do not call this in a loop or sleep waiting for a child: go on with other work or end your turn.")]
    async fn list_child_sessions(&self) -> Result<CallToolResult, McpError> {
        match self.tools.list_child_sessions() {
            Ok(out) => ok(out),
            Err(e) => failed(e),
        }
    }

    #[tool(description = "Wait for a pull request's CI checks without holding your turn. Call it with the pull request's link after you push to it or open it, then go on with work that does not depend on CI, or end your turn. Agent Cockpit reads the checks through its own GitHub poll (about every 30 seconds) and, once every check has completed, sends you one message naming the pull request and whether they passed or which failed; you are also told if the pull request is closed or merged first, or if Agent Cockpit does not follow its repository. Never poll CI yourself: no sleep loops, no repeated gh run view or gh pr checks, no --watch. Call it again after a new push to wait for the new checks.")]
    async fn watch_checks(&self, Parameters(p): Parameters<WatchChecksParams>) -> Result<CallToolResult, McpError> {
        match self.tools.watch_checks(&p.pr) {
            Ok(out) => ok(out),
            Err(e) => failed(e),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
pub struct SpawnSessionParams {
    /// The child's whole task, self-contained: what to do, where, and what to report back.
    pub prompt: String,
    /// An agent profile by name (e.g. "Scout", "Builder", "Reviewer"): the one whose when-to-use description fits the task, cheapest first (see list_agents). Leave out for the user's default child agent, else a session like yours.
    #[serde(default)]
    pub profile: Option<String>,
    /// The agent runtime: "claude_code", "opencode" or "codex". Leave out for the profile's, else yours.
    #[serde(default)]
    pub harness: Option<String>,
    /// The model: a Claude model id, for OpenCode providerID/modelID (e.g. "opencode-go/deepseek-v4.1"), for Codex a Codex model id (e.g. "gpt-5.5"; list_agents has them). Leave out for the profile's, else the default.
    #[serde(default)]
    pub model: Option<String>,
    /// Absolute paths of images or PDFs (png, jpg, gif, webp, pdf) to send with the prompt. Claude Code children take all of them, Codex children images only, OpenCode children none.
    #[serde(default)]
    pub images: Vec<String>,
    /// Also send the images the user pasted into your chat (their latest message that had any). Claude Code and Codex children only.
    #[serde(default)]
    pub parent_images: bool,
}

/// Whether a harness is installed and the models it offers (`None`: not asked, as it is not installed).
#[derive(Debug, Clone, Default)]
pub struct HarnessModels {
    pub installed: bool,
    pub models: Option<std::result::Result<Vec<String>, String>>,
}

impl HarnessModels {
    fn to_json(&self) -> Value {
        let (models, models_error) = match &self.models {
            Some(Ok(models)) => (Some(models.clone()), None),
            Some(Err(e)) => (None, Some(e.clone())),
            None => (None, None),
        };
        json!({ "installed": self.installed, "models": models, "models_error": models_error })
    }
}

/// How to choose a model when delegating; in `list_agents`' answer and the `spawn_session` description.
const DELEGATION_GUIDANCE: &str = "Work that already has its context (a known bug with a repro, a plan to carry out, a follow-up in the same files) goes to a cheaper model (sonnet, or a listed OpenCode or Codex model); keep opus for open-ended diagnosis, planning and review.";

/// What the user picked on a `spawn_session` approval card (the answer's `run_as`): another agent
/// (`profile_id`, or `like_parent`) and/or another model (`harness` + `model`).
#[derive(Debug, Deserialize)]
struct RunAs {
    #[serde(default)]
    profile_id: Option<String>,
    #[serde(default)]
    like_parent: bool,
    #[serde(default)]
    harness: Option<Harness>,
    #[serde(default)]
    model: Option<String>,
}

/// The decision card's choices for `spawn_session`; the first one approves.
pub const SPAWN_OPTIONS: [&str; 2] = ["Start it", "Don't start it"];
/// How long `spawn_session` waits for the app to start an approved child before answering "queued".
const SPAWN_START_WAIT: Duration = Duration::from_secs(90);

impl Tools {
    /// Asks the user (unless approval is switched off), queues the child for the app to start, and
    /// waits for it to have a session. The cap is checked before the user is asked.
    pub async fn spawn_session(&self, p: &SpawnSessionParams) -> Result<String> {
        use crate::children::types::{ChildState, NewChild};
        let children = crate::children::ChildService::new(&self.db);
        let parent = self.session_id().context("spawn_session only works inside a session Agent Cockpit knows about")?;
        anyhow::ensure!(self.parks().is_none(), "child sessions are not available in a headless automation run");
        let harness = match p.harness.as_deref().map(str::trim).filter(|h| !h.is_empty()) {
            Some(h) => Some(h.parse::<Harness>().map_err(|_| anyhow::anyhow!("harness must be claude_code, opencode or codex, got {h:?}"))?),
            None => None,
        };
        let parent_session = cockpit_core::sessions::SessionService::new(&self.db).get(&parent)?.with_context(|| format!("no session {parent}"))?;
        // Saved pastes belong to the child they were saved for and are deleted when it starts; use parent_images instead.
        let saved = self.home.join("child-images");
        anyhow::ensure!(!p.images.iter().any(|i| std::path::Path::new(i).starts_with(&saved)), "images under {} are another child's saved pastes; pass parent_images: true to send what the user pasted", saved.display());
        let mut new = NewChild { parent_session_id: parent.clone(), task: p.prompt.clone(), profile: p.profile.clone(), harness, model: p.model.clone(), images: p.images.clone() };
        let pasted = match p.parent_images {
            true => Some(self.save_parent_images(&parent_session)?),
            false => None,
        };
        if let Some((_, paths)) = &pasted {
            new.images.extend(paths.iter().cloned());
        }
        let result = self.request_child(&children, &new, &parent_session).await;
        // Files saved for a child that was never recorded, or that the user denied, are of no use to anyone.
        if let (Err(_) | Ok(Err(_)), Some((dir, _))) = (&result, &pasted) {
            cockpit_core::paths::remove_scratch(&self.db, dir);
        }
        let (child, mut changed) = match result? {
            Ok(approved) => approved,
            Err(refused) => return Ok(refused),
        };
        // Routed: the agent learns which model runs it and why.
        if let Some(choice) = child.model_choice.as_ref().filter(|c| c.source == ModelSource::Routed) {
            let window = choice.window.map(|w| format!(" of the {} window", w.label())).unwrap_or_default();
            changed += &format!(" Usage is at {:.0}%{window}, so it runs on the fallback model {}.", choice.used_percent.unwrap_or(0.0), child.model.as_deref().unwrap_or("?"));
        }
        let deadline = tokio::time::Instant::now() + SPAWN_START_WAIT;
        loop {
            let now = children.get(&child.id)?;
            match now.state {
                ChildState::Started => return Ok(format!("Started child session {} on branch {} in {}.{changed} It works on its own; call list_child_sessions to see its state and read its result.", now.session_id.unwrap_or_default(), now.branch.unwrap_or_default(), now.worktree_path.unwrap_or_default())),
                ChildState::Failed => anyhow::bail!("the child session could not be started: {}", now.error.unwrap_or_default()),
                _ if tokio::time::Instant::now() >= deadline => return Ok(format!("Queued as child {}.{changed} Agent Cockpit starts it when the app is running; call list_child_sessions to see when it has.", now.id)),
                _ => tokio::time::sleep(DECISION_POLL).await,
            }
        }
    }

    /// Asks (unless approval is off) and records the child. `Ok(Err(text))` = the user said no.
    /// With the child comes a sentence for the agent when the user picked another agent to run it as (else "").
    async fn request_child(&self, children: &crate::children::ChildService<'_>, new: &crate::children::types::NewChild, parent: &cockpit_core::sessions::Session) -> Result<std::result::Result<(crate::children::types::ChildSession, String), String>> {
        // Checked first so the user is not asked about something that would then be refused.
        let cwd = parent.cwd.as_deref().context("your session has no folder, so a child has nothing to make its worktree from")?;
        crate::children::run::ensure_repo(std::path::Path::new(cwd)).context("spawn_session cannot start a child here: do the task yourself, or ask the user to run this chat in a git repository")?;
        let runtime = children.runtime(new, parent.harness, ModelSource::Agent)?;
        if !children.settings()?.require_approval {
            return Ok(Ok((children.request(new, None, ModelSource::Agent)?, String::new())));
        }
        children.ensure_slot(&parent.id)?;
        let question = format!("Start a child session{}?", runtime.describe());
        let prompt = new.task.trim();
        let body = match new.images.as_slice() {
            [] => prompt.to_owned(),
            images => format!("{prompt}\n\nImages: {}", images.join(", ")),
        };
        let profile_name = runtime.profile.as_ref().map(|p| p.input.name.clone());
        let item = InboxService::new(&self.db).create(NewInboxItem {
            kind: InboxKind::Decision,
            session_id: Some(parent.id.clone()),
            work_item_id: None,
            title: question.clone(),
            body,
            payload: json!({ "source": MCP_SOURCE, "tool": "spawn_session", "question": question, "options": SPAWN_OPTIONS, "context": prompt, "profile": profile_name, "harness": runtime.harness, "model": runtime.shown_model(), "model_choice": runtime.choice, "images": new.images, "parent_harness": parent.harness, "cwd": self.cwd }),
        })?;
        let child = match children.request(new, Some(&item), ModelSource::Agent) {
            Ok(child) => child,
            Err(e) => {
                InboxService::new(&self.db).dismiss(&item)?;
                return Err(e);
            }
        };
        let answer = self.wait_for_decision(&item).await?;
        let approved = answer.as_ref().and_then(|a| a.get("choice")).and_then(Value::as_str) == Some(SPAWN_OPTIONS[0]);
        let run_as = answer.as_ref().and_then(|a| a.get("run_as")).filter(|_| approved);
        let Some(run_as) = run_as else {
            let child = children.decide(&child.id, approved)?;
            if !approved {
                return Ok(Err(format!("The user did not approve starting this child session ({}). Do the task yourself or ask them what they prefer.", if answer.is_some() { "they chose not to" } else { "they dismissed the request" })));
            }
            return Ok(Ok((child, String::new())));
        };
        // What the user picked on the card replaces what the agent asked for: another agent, and/or another model.
        let picked = serde_json::from_value::<RunAs>(run_as.clone()).map_err(|e| anyhow::anyhow!("unknown run_as {run_as}: {e}")).and_then(|pick| match (pick.profile_id, pick.like_parent) {
            (Some(profile), _) => Ok(crate::children::types::NewChild { profile: Some(profile), harness: pick.harness, model: pick.model, ..new.clone() }),
            (None, true) => Ok(crate::children::types::NewChild { profile: None, harness: Some(pick.harness.unwrap_or(parent.harness)), model: pick.model, ..new.clone() }),
            (None, false) if pick.model.is_some() => Ok(crate::children::types::NewChild { harness: pick.harness.or(new.harness), model: pick.model, ..new.clone() }),
            (None, false) => Err(anyhow::anyhow!("run_as {run_as} picks nothing")),
        });
        match picked.and_then(|picked| children.approve_as(&child.id, &picked, parent.harness)) {
            Ok((child, runtime)) => Ok(Ok((child, format!(" The user changed what it runs as: it runs{}, not as you asked.", runtime.describe())))),
            Err(e) => {
                let error = format!("the user approved it but picked an agent that cannot run it: {e:#}");
                children.failed(&child.id, &error)?;
                anyhow::bail!(error)
            }
        }
    }

    /// Saves the images and documents of the parent's latest user message that has any (pasted
    /// into its chat, so not files anywhere) under the cockpit home, where the child reads them
    /// when it starts. Returns the folder and the files.
    fn save_parent_images(&self, parent: &cockpit_core::sessions::Session) -> Result<(PathBuf, Vec<String>)> {
        use crate::claude::transcript;
        anyhow::ensure!(parent.harness == cockpit_core::types::Harness::ClaudeCode, "parent_images only works from a Claude Code session");
        let path = match parent.transcript_path.as_deref().map(PathBuf::from).filter(|p| p.is_file()) {
            Some(path) => path,
            None => transcript::find_transcript(&cockpit_core::paths::claude_projects_root(), &parent.id)?.context("your session's transcript was not found, so its pasted images cannot be read")?,
        };
        let pasted = transcript::last_user_attachments(&path)?;
        anyhow::ensure!(!pasted.is_empty(), "no images were pasted into your chat; leave parent_images out");
        let dir = self.home.join("child-images").join(cockpit_core::new_id());
        std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
        let saved = pasted
            .iter()
            .enumerate()
            .map(|(n, a)| {
                let ext = crate::types::attachment_extension(&a.media_type).with_context(|| format!("a pasted {} cannot be passed on", a.media_type))?;
                let file = dir.join(format!("pasted-{}.{ext}", n + 1));
                std::fs::write(&file, crate::types::decode_base64(&a.data)?).with_context(|| format!("write {}", file.display()))?;
                Ok(file.to_string_lossy().into_owned())
            })
            .collect::<Result<Vec<_>>>();
        match saved {
            Ok(saved) => Ok((dir, saved)),
            Err(e) => {
                cockpit_core::paths::remove_scratch(&self.db, &dir);
                Err(e)
            }
        }
    }

    /// What `list_agents` returns. A harness's models are listed only when it is installed, and a
    /// failure to list them is reported rather than failing the tool.
    pub async fn list_agents(&self) -> Result<String> {
        async fn listed<F: std::future::Future<Output = Result<Vec<String>>>>(installed: bool, what: &str, list: F) -> HarnessModels {
            let models = match installed {
                true => Some(match tokio::time::timeout(Duration::from_secs(20), list).await {
                    Ok(listed) => listed.map_err(|e| format!("{e:#}")),
                    Err(_) => Err(format!("{what} took too long")),
                }),
                false => None,
            };
            HarnessModels { installed, models }
        }
        let facts = ModelFactsService::new(&self.db);
        let opencode = listed(harness_installed(Harness::Opencode), "opencode models", facts.opencode_models());
        let codex_adapter = crate::codex::CodexAdapter::discover();
        let codex_models = async { Ok(codex_adapter.models().await?.into_iter().map(|m| m.value).collect()) };
        let codex = listed(codex_adapter.installed(), "codex model/list", codex_models);
        let (opencode, codex) = tokio::join!(opencode, codex);
        let routing = RoutingService::new(&self.db).state(chrono::Utc::now(), &harness_installed, self.current_model()?.as_ref())?;
        Ok(serde_json::to_string_pretty(&self.agents_json(opencode, codex, &routing)?)?)
    }

    /// The model the calling session runs, to compare fallbacks with.
    fn current_model(&self) -> Result<Option<ModelRef>> {
        let Some(id) = self.session_id() else { return Ok(None) };
        let session = cockpit_core::sessions::SessionService::new(&self.db).get(&id)?;
        Ok(session.and_then(|s| Some(ModelRef { harness: s.harness, model: s.model? })))
    }

    pub fn agents_json(&self, opencode: HarnessModels, codex: HarnessModels, routing: &RoutingState) -> Result<Value> {
        let profiles = crate::profiles::ProfileService::new(&self.db);
        let facts = ModelFactsService::new(&self.db).lookup()?;
        let agent = |p: &crate::profiles::types::Profile| {
            let model_facts = match &p.input.model {
                Some(model) => facts_json(&facts.get(&ModelRef { harness: p.input.harness, model: model.clone() })),
                None => json!({ "summary": "no model pinned: runs the harness's default model (as a child session)" }),
            };
            json!({
                "id": p.id, "name": p.input.name, "description": p.input.description, "harness": p.input.harness, "model": p.input.model, "effort": p.input.effort,
                "read_only": p.input.read_only, "model_facts": model_facts, "subagent": crate::profiles::service::offered_as(&p.input),
            })
        };
        let listed: Vec<Value> = profiles.list()?.iter().map(|e| agent(&e.profile)).collect();
        let default = crate::children::ChildService::new(&self.db).settings()?.default_profile.and_then(|id| profiles.get(&id).ok()).map(|p| agent(&p));
        let usage: Vec<Value> = routing.usage.iter().map(|w| json!({ "window": w.kind, "used_percent": w.used_percent.map(f64::round), "resets_at": w.resets_at })).collect();
        let fallbacks: Vec<Value> = routing.fallbacks.iter().map(|f| json!({ "harness": f.model.harness, "model": f.model.model, "installed": f.installed, "model_facts": facts_json(&f.facts) })).collect();
        Ok(json!({
            "profiles": listed,
            "default_child_agent": default,
            "usage": usage,
            "routing": { "prefer_fallback_at_percent": routing.prefer_fallback_at, "active": routing.active, "fallback_models": fallbacks, "guidance": routing.guidance },
            "delegation_guidance": DELEGATION_GUIDANCE,
            "claude_code": { "installed": true, "models": ModelFactsService::new(&self.db).claude_models()? },
            "opencode": opencode.to_json(),
            "codex": codex.to_json(),
        }))
    }

    /// Records that the calling session waits on a pull request's checks; the app tells it when they finish.
    pub fn watch_checks(&self, pr: &str) -> Result<String> {
        let session = self.session_id().context("watch_checks only works inside a session Agent Cockpit knows about")?;
        let watch = CheckWatchService::new(&self.db).watch(&session, pr)?;
        Ok(format!("Watching the checks of {}. You will get one message when they have all finished (passed, or which failed), or when the pull request closes or merges. Do not poll CI: go on with work that does not depend on it, or end your turn.", watch.url))
    }

    pub fn list_child_sessions(&self) -> Result<String> {
        let parent = self.session_id().context("list_child_sessions only works inside a session Agent Cockpit knows about")?;
        let children = crate::children::ChildService::new(&self.db).list(&parent)?;
        if children.is_empty() {
            return Ok("You have started no child sessions.".to_owned());
        }
        let rows: Vec<Value> = children
            .into_iter()
            .map(|c| json!({ "session_id": c.session_id, "task": c.task, "profile": c.profile_name, "harness": c.harness, "model": c.model, "model_choice": c.model_choice, "state": c.state, "session_state": c.session_state, "branch": c.branch, "worktree": c.worktree_path, "result": c.result, "error": c.error }))
            .collect();
        Ok(serde_json::to_string_pretty(&rows)?)
    }
}

/// A model's facts as `list_agents` gives them: measured speed and all-in cost, the list price, and one line.
fn facts_json(f: &ModelFacts) -> Value {
    json!({
        "tokens_per_second": f.speed().map(f64::round),
        "usd_per_m_output_tokens": f.measured.as_ref().and_then(|m| m.usd_per_m_output).map(|c| (c * 100.0).round() / 100.0),
        "list_price_per_m": f.list_price.map(|p| json!({ "input": p.input_per_m, "output": p.output_per_m })),
        "turns_measured": f.measured.as_ref().map(|m| m.turns).unwrap_or(0),
        "summary": f.summary(),
    })
}

#[tool_handler(
    name = "cockpit",
    instructions = "Agent Cockpit: reach the user who is supervising this session. request_decision asks and waits; notify tells without waiting; publish_artifact saves an explanation they will read; learn records a correction or preference; automation_propose proposes a scheduled or triggered automation for them to approve; spawn_session starts a child session on a task in its own worktree (list_agents shows which agents and models it can run as) and list_child_sessions reads how your children are doing; watch_checks tells you when a pull request's CI checks finish, so you never poll CI. The user's agent profiles are also your Agent tool's subagents: delegate a self-contained subtask to the one whose description fits, the cheapest that does it well (a cheap one for searching or mechanical work, a strong one for planning, review and hard debugging), and keep the conversation's own model for the work only it can do; wiki_search looks things up in the project's generated wiki; work_graph and work_rows read how chats, pull requests, tickets and projects group, and work_link / work_unlink change it after the user approves."
)]
impl ServerHandler for CockpitMcp {}

/// Serves MCP on stdin/stdout until the client disconnects.
pub async fn serve(db: Db) -> Result<()> {
    let service = CockpitMcp::new(Tools::from_env(db)?).serve(rmcp::transport::stdio()).await.context("start MCP server")?;
    service.waiting().await.context("MCP server")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cockpit_core::sessions::{SessionSeen, SessionService};
    use cockpit_core::types::{Harness, SessionOrigin};

    fn tools(session: Option<&str>) -> (tempfile::TempDir, Db, Tools) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let project = dir.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let tools = Tools::new(db.clone(), project, session.map(str::to_owned), PathBuf::from("/nonexistent/cockpit")).with_home(dir.path().join("home"));
        (dir, db, tools)
    }

    #[test]
    fn notify_creates_a_notice_for_the_session() {
        let (_dir, db, tools) = tools(Some("s1"));
        let id = tools.notify("Build finished\n3 warnings", NotifyLevel::Warning).unwrap();
        let item = InboxService::new(&db).get(&id).unwrap().unwrap();
        assert_eq!((item.kind, item.title.as_str(), item.session_id.as_deref()), (InboxKind::Notice, "Build finished", Some("s1")));
        assert_eq!((item.payload["level"].as_str(), item.payload["source"].as_str()), (Some("warning"), Some("mcp")));
        assert!(tools.notify("  ", NotifyLevel::Info).is_err());
        assert_eq!(item.work_item_id, None, "a session in no project");
    }

    #[test]
    fn watch_checks_records_the_callers_watch() {
        let (_dir, db, tools) = tools(Some("s1"));
        crate::init(&db).unwrap();
        let out = tools.watch_checks("https://github.com/acme/app/pull/7").unwrap();
        assert!(out.starts_with("Watching the checks of https://github.com/acme/app/pull/7.") && out.contains("Do not poll CI"), "{out}");
        let watches = CheckWatchService::new(&db).list().unwrap();
        assert_eq!(watches.iter().map(|w| (w.session_id.as_str(), w.repo.as_str(), w.number)).collect::<Vec<_>>(), [("s1", "acme/app", 7)]);
        assert!(tools.watch_checks("https://github.com/acme/app/issues/7").is_err());
        let (_other, _, nobody) = self::tools(None);
        assert!(nobody.watch_checks("https://github.com/acme/app/pull/7").unwrap_err().to_string().contains("only works inside a session"));
    }

    #[test]
    fn a_notice_and_a_decision_belong_to_the_sessions_project() {
        let (_dir, db, tools) = tools(Some("s1"));
        let now = cockpit_core::now();
        let conn = db.conn().unwrap();
        conn.execute("INSERT INTO work_items (id, source, title, status, created_at, updated_at) VALUES ('w1', 'manual', 'P', 'open', ?1, ?1)", [&now]).unwrap();
        conn.execute("INSERT INTO sessions (id, harness, origin, state, work_item_id, started_at, updated_at) VALUES ('s1', 'claude_code', 'app', 'working', 'w1', ?1, ?1)", [&now]).unwrap();
        let notice = tools.notify("Deployed", NotifyLevel::Success).unwrap();
        let decision = tools.request_decision("Ship?", &["yes".into(), "no".into()], None).unwrap();
        for id in [notice, decision] {
            assert_eq!(InboxService::new(&db).get(&id).unwrap().unwrap().work_item_id.as_deref(), Some("w1"));
        }
    }

    #[test]
    fn the_session_falls_back_to_the_one_working_in_this_directory() {
        let (_dir, db, tools) = tools(None);
        assert_eq!(tools.session_id(), None);
        let cwd = tools.cwd.to_string_lossy().into_owned();
        let sessions = SessionService::new(&db);
        let seen = |id: &str, state, cwd: &str| sessions.seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin: SessionOrigin::Terminal, state, cwd: Some(cwd), transcript_path: None }).unwrap();
        seen("done-here", SessionState::Done, &cwd);
        seen("working-elsewhere", SessionState::Working, "/elsewhere");
        seen("working-here", SessionState::Working, &cwd);
        assert_eq!(tools.session_id().as_deref(), Some("working-here"));
    }

    #[tokio::test]
    async fn request_decision_blocks_until_answered_or_dismissed() {
        let (_dir, db, tools) = tools(Some("s1"));
        let id = tools.request_decision("Ship it?", &["yes".into(), "no".into()], Some("CI is green")).unwrap();
        let item = InboxService::new(&db).get(&id).unwrap().unwrap();
        assert_eq!((item.kind, item.title.as_str(), item.body.as_str()), (InboxKind::Decision, "Ship it?", "CI is green"));
        assert_eq!(item.payload["options"], json!(["yes", "no"]));

        let waiter = { let (tools, id) = (tools.clone(), id.clone()); tokio::spawn(async move { tools.wait_for_decision(&id).await }) };
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(!waiter.is_finished(), "must block while the item is open");
        InboxService::new(&db).answer(&id, &json!({"choice": "yes"})).unwrap();
        assert_eq!(waiter.await.unwrap().unwrap(), Some(json!({"choice": "yes"})));

        let second = tools.request_decision("Again?", &[], None).unwrap();
        InboxService::new(&db).dismiss(&second).unwrap();
        assert_eq!(tools.wait_for_decision(&second).await.unwrap(), None);
    }

    #[test]
    fn a_headless_run_parks_its_decision_on_the_run() {
        let (_dir, _db, tools) = tools(Some("ses1"));
        assert!(tools.parks().is_none(), "a session someone is watching waits for the answer");
        let tools = tools.for_run(Some("run9".into()));
        assert_eq!(tools.parks(), Some("run9"));
        let id = tools.request_decision("Rename it?", &["yes".into(), "no".into()], None).unwrap();
        let item = InboxService::new(&tools.db).get(&id).unwrap().unwrap();
        assert_eq!((item.payload["workflow_run"].as_str(), item.session_id.as_deref(), item.state), (Some("run9"), Some("ses1"), InboxState::Open));
    }

    #[test]
    fn publish_artifact_to_puts_it_in_the_work_item() {
        let (_dir, db, tools) = tools(None);
        assert!(tools.publish_artifact_to("w1", "Flow", "# Flow\n").is_err());
        let now = cockpit_core::now();
        db.conn().unwrap().execute("INSERT INTO work_items (id, source, title, status, created_at, updated_at) VALUES ('w1', 'manual', 'Project', 'open', ?1, ?1)", [&now]).unwrap();
        tools.publish_artifact_to("w1", "Flow", "# Flow\n").unwrap();
        tools.publish_artifact_to("w1", "Flow", "# Flow 2\n").unwrap();
        let rows: Vec<Option<String>> = { let conn = db.conn().unwrap(); let mut s = conn.prepare("SELECT work_item_id FROM artifacts").unwrap(); let v = s.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect(); v };
        assert_eq!(rows, [Some("w1".to_owned())]);
        assert!(tools.home.join("projects/w1/artifacts/flow.md").is_file());
    }

    #[test]
    fn publish_artifact_writes_the_file_and_one_row_per_title() {
        let (_dir, db, tools) = tools(Some("s1"));
        let path = tools.publish_artifact("Fix: login bug (#42)", "# Problem\n").unwrap();
        assert!(path.ends_with("home/sessions/s1/artifacts/fix-login-bug-42.md"), "{}", path.display());
        assert!(!tools.cwd.join(".cockpit").exists(), "nothing is written into the project folder");
        tools.publish_artifact("Fix: login bug (#42)", "# Problem v2\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# Problem v2\n");
        let rows: Vec<(String, String, Option<String>)> = {
            let conn = db.conn().unwrap();
            let mut stmt = conn.prepare("SELECT title, kind, session_id FROM artifacts").unwrap();
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().collect::<rusqlite::Result<_>>().unwrap();
            rows
        };
        assert_eq!(rows, vec![("Fix: login bug (#42)".to_string(), "markdown".to_string(), Some("s1".to_string()))]);
        assert!(tools.publish_artifact("???", "x").is_err());
        assert!(tools.publish_artifact("ok", " ").is_err());
        assert_eq!(slugify("  Héllo --- World!  "), "h-llo-world");
    }

    #[tokio::test]
    async fn link_to_project_runs_cockpit_item_link_for_the_session() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, _db, base) = tools(Some("s1"));
        let exe = dir.path().join("cockpit");
        std::fs::write(&exe, "#!/bin/sh\nprintf '%s|' \"$@\"\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let linked = Tools { cockpit_exe: exe, ..base };
        assert_eq!(linked.link_to_project("github", "https://github.com/acme/web/pull/7", Some("The fix")).await.unwrap(), "item|link|--session|s1|github|https://github.com/acme/web/pull/7|--label|The fix|");
        let (_other, _db, outside) = tools(None);
        assert!(outside.link_to_project("url", "https://x.dev", None).await.unwrap_err().to_string().contains("no session"));
    }

    /// A `cockpit` that records its arguments in `calls` and prints an edge.
    fn fake_cockpit(dir: &std::path::Path) -> (PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let (exe, calls) = (dir.join("cockpit"), dir.join("calls"));
        std::fs::write(&exe, format!("#!/bin/sh\necho \"$*\" >> {}\necho '{{\"relation\":\"acted_on\",\"source\":\"user\"}}'\n", calls.display())).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        (exe, calls)
    }

    #[tokio::test]
    async fn work_link_writes_only_after_the_user_approves() {
        let (dir, db, base) = tools(Some("s1"));
        let (exe, calls) = fake_cockpit(dir.path());
        let tools = Tools { cockpit_exe: exe, ..base };
        let params = WorkLinkParams { a: NodeRef { session_id: Some("s1".into()), ..Default::default() }, b: NodeRef { url: Some("https://github.com/acme/server/pull/7169".into()), ..Default::default() }, reason: "this chat pushed the fix".into() };
        let answer = |choice: Option<&'static str>| {
            let db = db.clone();
            tokio::spawn(async move {
                loop {
                    let open = InboxService::new(&db).list(Some(InboxState::Open), None).unwrap();
                    if let Some(item) = open.into_iter().find(|i| i.kind == InboxKind::Decision) {
                        match choice {
                            Some(c) => InboxService::new(&db).answer(&item.id, &json!({ "choice": c })).unwrap(),
                            None => InboxService::new(&db).dismiss(&item.id).unwrap(),
                        }
                        return item;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
        };

        // Declined, then dismissed: nothing written.
        let card = answer(Some(WORK_LINK_OPTIONS[1]));
        let declined = tools.work_change(WorkChange::Link, &params).await.unwrap();
        let card = card.await.unwrap();
        assert_eq!((declined.applied, declined.declined.as_deref()), (false, Some("the user chose not to")));
        assert_eq!((card.title.as_str(), card.body.as_str()), ("Link chat s1 and https://github.com/acme/server/pull/7169?", "this chat pushed the fix"));
        assert_eq!(card.payload["options"], json!(WORK_LINK_OPTIONS));
        let dismissed = answer(None);
        assert!(!tools.work_change(WorkChange::Unlink, &params).await.unwrap().applied);
        dismissed.await.unwrap();
        assert!(!calls.exists(), "no cockpit call without approval");

        // Approved: the CLI writes it, and its edge comes back.
        let approve = answer(Some(WORK_LINK_OPTIONS[0]));
        let applied = tools.work_change(WorkChange::Link, &params).await.unwrap();
        approve.await.unwrap();
        assert!(applied.applied);
        assert_eq!(applied.edge.unwrap()["relation"], "acted_on");
        assert_eq!(std::fs::read_to_string(&calls).unwrap(), "item relate --json --session s1 --url https://github.com/acme/server/pull/7169\n");
        let approve = answer(Some(WORK_UNLINK_OPTIONS[0]));
        assert!(tools.work_change(WorkChange::Unlink, &params).await.unwrap().applied);
        approve.await.unwrap();
        assert!(std::fs::read_to_string(&calls).unwrap().ends_with("item unlink --json --session s1 --url https://github.com/acme/server/pull/7169\n"));

        // Refused before asking: no reason, a pair outside the allowed ones, an end naming two things, a headless run.
        let session = |id: &str| NodeRef { session_id: Some(id.into()), ..Default::default() };
        assert!(tools.work_change(WorkChange::Link, &WorkLinkParams { reason: " ".into(), ..params.clone() }).await.is_err());
        assert!(tools.work_change(WorkChange::Link, &WorkLinkParams { a: session("s1"), b: session("s2"), reason: "x".into() }).await.is_err());
        assert!(tools.work_change(WorkChange::Link, &WorkLinkParams { a: NodeRef { session_id: Some("s1".into()), project_id: Some("p".into()), url: None }, b: session("s2"), reason: "x".into() }).await.is_err());
        assert!(tools.clone().for_run(Some("run1".into())).work_change(WorkChange::Link, &params).await.is_err());
        assert_eq!(InboxService::new(&db).list(Some(InboxState::Open), None).unwrap().len(), 0, "no card for a refused call");
    }

    #[tokio::test]
    async fn work_graph_takes_one_anchor_and_defaults_to_this_chat() {
        let (dir, _db, base) = tools(Some("s1"));
        let (exe, calls) = fake_cockpit(dir.path());
        let tools = Tools { cockpit_exe: exe, ..base };
        tools.work_graph(&WorkGraphParams::default()).await.unwrap();
        tools.work_graph(&WorkGraphParams { repo: Some("acme/server".into()), branch: Some("andrew/speed".into()), depth: Some(WorkGraphDepth::One), ..Default::default() }).await.unwrap();
        tools.work_rows(true).await.unwrap();
        assert_eq!(std::fs::read_to_string(&calls).unwrap(), "item graph --json --depth 2 --session s1\nitem graph --json --depth 1 --repo acme/server --branch andrew/speed\nitem rows --json --include-done\n");
        assert!(tools.work_graph(&WorkGraphParams { url: Some("https://github.com/a/b/pull/1".into()), session_id: Some("s1".into()), ..Default::default() }).await.is_err());
        assert!(tools.work_graph(&WorkGraphParams { repo: Some("a/b".into()), ..Default::default() }).await.is_err());
    }

    #[tokio::test]
    async fn wiki_search_runs_cockpit_wiki_in_the_session_folder() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, _db, tools) = tools(None);
        let exe = dir.path().join("cockpit");
        std::fs::write(&exe, "#!/bin/sh\necho \"$PWD|$*\"\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let tools = Tools { cockpit_exe: exe, ..tools };
        let cwd = tools.cwd.canonicalize().unwrap();
        let cwd = cwd.to_string_lossy();
        assert!(tools.wiki_search("retry queue", None).await.unwrap().ends_with("|wiki search retry queue"));
        assert!(tools.wiki_search("retry", Some(" ")).await.unwrap().contains("wiki search retry"));
        let page = tools.wiki_search("", Some("overview")).await.unwrap();
        assert!(page.ends_with("|wiki page overview") && std::path::Path::new(page.split('|').next().unwrap()).canonicalize().unwrap().to_string_lossy() == cwd);
        assert!(tools.wiki_search(" ", None).await.is_err());
        // With a session, the lookup is scoped to that session's project.
        let scoped = Tools { session_id: Some("s-42".to_owned()), ..tools };
        assert!(scoped.wiki_search("retry", None).await.unwrap().ends_with("|wiki search retry --session s-42"));
        assert!(scoped.wiki_search("", Some("overview")).await.unwrap().ends_with("|wiki page overview --session s-42"));
    }

    #[tokio::test]
    async fn learn_reports_a_failing_cockpit_binary() {
        let (_dir, _db, tools) = tools(None);
        let error = tools.learn("prefer rg over grep", Some("used grep")).await.unwrap_err();
        assert!(format!("{error:#}").contains("learn add"), "{error:#}");
    }
}
