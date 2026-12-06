//! `cockpit mcp`: a stdio MCP server (official Rust SDK, https://github.com/modelcontextprotocol/rust-sdk)
//! giving every harness the same four tools (spec §5). The tool logic lives in `Tools`, which has no
//! MCP in it and is what the tests exercise; `CockpitMcp` is the thin protocol wrapper.
//!
//! Session id: Claude Code does not document any session id for stdio MCP servers (checked
//! code.claude.com/docs/en/mcp and /env-vars on 2026-12-06: only `CLAUDE_PROJECT_DIR` and
//! `CLAUDECODE=1` are set). So the id comes from `COCKPIT_SESSION_ID` (set by the sidecar for app
//! sessions), then `CLAUDE_SESSION_ID` / `CLAUDE_CODE_SESSION_ID` in case a harness provides one,
//! and otherwise the most recently active session the hooks recorded for this project directory.
use anyhow::{Context, Result};
use cockpit_core::inbox::{InboxService, NewInboxItem};
use cockpit_core::types::{InboxKind, InboxState, SessionState};
use cockpit_core::{text_enum, Db};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::{tool, tool_handler, tool_router, ErrorData as McpError, ServerHandler, ServiceExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;
use strum::{Display, EnumString};

/// `payload.source` of inbox items created by MCP tools.
pub const MCP_SOURCE: &str = "mcp";
const SESSION_ENV: &[&str] = &["COCKPIT_SESSION_ID", "CLAUDE_SESSION_ID", "CLAUDE_CODE_SESSION_ID"];
const DECISION_POLL: Duration = Duration::from_millis(400);

text_enum!(NotifyLevel { Info, Success, Warning, Error });

/// The tools, independent of the MCP transport.
#[derive(Debug, Clone)]
pub struct Tools {
    db: Db,
    /// The project the calling agent works in: artifacts are written under it.
    cwd: PathBuf,
    session_id: Option<String>,
    /// The `cockpit` binary `learn` shells out to.
    cockpit_exe: PathBuf,
}

impl Tools {
    pub fn new(db: Db, cwd: PathBuf, session_id: Option<String>, cockpit_exe: PathBuf) -> Self {
        Tools { db, cwd, session_id, cockpit_exe }
    }

    pub fn from_env(db: Db) -> Result<Self> {
        let cwd = match std::env::var_os("CLAUDE_PROJECT_DIR") {
            Some(dir) => PathBuf::from(dir),
            None => std::env::current_dir().context("current directory")?,
        };
        let session_id = SESSION_ENV.iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
        Ok(Tools::new(db, cwd, session_id, std::env::current_exe().context("current exe")?))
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

    pub fn notify(&self, message: &str, level: NotifyLevel) -> Result<String> {
        anyhow::ensure!(!message.trim().is_empty(), "message is empty");
        let title = message.lines().next().unwrap_or_default();
        InboxService::new(&self.db).create(NewInboxItem {
            kind: InboxKind::Notice,
            session_id: self.session_id(),
            work_item_id: None,
            title: crate::claude::transcript::truncate(title, 100),
            body: message.to_owned(),
            payload: json!({ "source": MCP_SOURCE, "level": level, "cwd": self.cwd }),
        })
    }

    /// Creates the inbox Decision and returns its id; `wait_for_decision` blocks on it.
    pub fn request_decision(&self, question: &str, options: &[String], context: Option<&str>) -> Result<String> {
        anyhow::ensure!(!question.trim().is_empty(), "question is empty");
        InboxService::new(&self.db).create(NewInboxItem {
            kind: InboxKind::Decision,
            session_id: self.session_id(),
            work_item_id: None,
            title: crate::claude::transcript::truncate(question, 140),
            body: context.unwrap_or_default().to_owned(),
            payload: json!({ "source": MCP_SOURCE, "question": question, "options": options, "context": context, "cwd": self.cwd }),
        })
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

    /// Writes `<cwd>/.cockpit/artifacts/<slug>.md` and records it. Publishing the same title again replaces it.
    pub fn publish_artifact(&self, title: &str, markdown: &str) -> Result<PathBuf> {
        let slug = slugify(title);
        anyhow::ensure!(!slug.is_empty(), "title has no letters or digits to name the file with");
        anyhow::ensure!(!markdown.trim().is_empty(), "markdown is empty");
        let dir = self.cwd.join(".cockpit").join("artifacts");
        std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
        let path = dir.join(format!("{slug}.md"));
        std::fs::write(&path, markdown).with_context(|| format!("write {}", path.display()))?;
        let path_text = path.to_string_lossy();
        let session_id = self.session_id();
        let conn = self.db.conn()?;
        let work_item_id: Option<String> = match &session_id {
            Some(id) => conn.query_row("SELECT work_item_id FROM sessions WHERE id = ?1", [id], |r| r.get(0)).unwrap_or(None),
            None => None,
        };
        let updated = conn.execute(
            "UPDATE artifacts SET title = ?2, session_id = COALESCE(?3, session_id), work_item_id = COALESCE(?4, work_item_id), created_at = ?5 WHERE path = ?1",
            rusqlite::params![path_text, title, session_id, work_item_id, cockpit_core::now()],
        )?;
        if updated == 0 {
            conn.execute(
                "INSERT INTO artifacts (id, work_item_id, session_id, title, kind, path, created_at) VALUES (?1, ?2, ?3, ?4, 'markdown', ?5, ?6)",
                rusqlite::params![cockpit_core::new_id(), work_item_id, session_id, title, path_text, cockpit_core::now()],
            )?;
        }
        Ok(path)
    }

    /// Publishes into a work item directly, for an artifact no session of the item wrote (`cockpit agents artifact publish --item`).
    pub fn publish_artifact_to(&self, work_item_id: &str, title: &str, markdown: &str) -> Result<PathBuf> {
        let known: i64 = self.db.conn()?.query_row("SELECT COUNT(*) FROM work_items WHERE id = ?1", [work_item_id], |r| r.get(0))?;
        anyhow::ensure!(known == 1, "no work item {work_item_id}");
        let path = self.publish_artifact(title, markdown)?;
        self.db.conn()?.execute("UPDATE artifacts SET work_item_id = ?2 WHERE path = ?1", rusqlite::params![path.to_string_lossy(), work_item_id])?;
        Ok(path)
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
}

/// File-name-safe form of a title: lowercase ASCII letters and digits, dash-separated, at most 80 chars.
pub fn slugify(title: &str) -> String {
    let mut slug = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.truncate(80);
    slug.trim_end_matches('-').to_owned()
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
pub struct LearnParams {
    /// The correction or preference, in the user's words where possible.
    pub note: String,
    /// What was being corrected: the code or wording the user objected to.
    #[serde(default)]
    pub evidence: Option<String>,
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

    #[tool(description = "Publish a Markdown document (an explanation, plan or flow, with ```mermaid diagrams where they help) to the Artifacts tab of the current work item. It is saved under .cockpit/artifacts/ in the project. Publishing the same title again replaces the earlier version.")]
    async fn publish_artifact(&self, Parameters(p): Parameters<PublishArtifactParams>) -> Result<CallToolResult, McpError> {
        match self.tools.publish_artifact(&p.title, &p.markdown) {
            Ok(path) => ok(format!("Published to {}", path.display())),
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
}

#[tool_handler(
    name = "cockpit",
    instructions = "Agent Cockpit: reach the user who is supervising this session. request_decision asks and waits; notify tells without waiting; publish_artifact saves an explanation they will read; learn records a correction or preference."
)]
impl ServerHandler for CockpitMcp {}

/// Serves MCP on stdin/stdout until the client disconnects.
pub async fn serve(db: Db) -> Result<()> {
    let service = CockpitMcp::new(Tools::from_env(db)?).serve(rmcp::transport::stdio()).await.context("start MCP server")?;
    service.waiting().await.context("MCP server")?;
    Ok(())
}

/// The artifacts directory of a project, for callers that list what was published.
pub fn artifacts_dir(project: &Path) -> PathBuf {
    project.join(".cockpit").join("artifacts")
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
        let tools = Tools::new(db.clone(), project, session.map(str::to_owned), PathBuf::from("/nonexistent/cockpit"));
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
    fn publish_artifact_to_puts_it_in_the_work_item() {
        let (_dir, db, tools) = tools(None);
        assert!(tools.publish_artifact_to("w1", "Flow", "# Flow\n").is_err());
        let now = cockpit_core::now();
        db.conn().unwrap().execute("INSERT INTO work_items (id, source, title, status, created_at, updated_at) VALUES ('w1', 'manual', 'Project', 'open', ?1, ?1)", [&now]).unwrap();
        tools.publish_artifact_to("w1", "Flow", "# Flow\n").unwrap();
        tools.publish_artifact_to("w1", "Flow", "# Flow 2\n").unwrap();
        let rows: Vec<Option<String>> = { let conn = db.conn().unwrap(); let mut s = conn.prepare("SELECT work_item_id FROM artifacts").unwrap(); let v = s.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect(); v };
        assert_eq!(rows, [Some("w1".to_owned())]);
    }

    #[test]
    fn publish_artifact_writes_the_file_and_one_row_per_title() {
        let (_dir, db, tools) = tools(Some("s1"));
        let path = tools.publish_artifact("Fix: login bug (#42)", "# Problem\n").unwrap();
        assert!(path.ends_with(".cockpit/artifacts/fix-login-bug-42.md"), "{}", path.display());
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
    async fn learn_reports_a_failing_cockpit_binary() {
        let (_dir, _db, tools) = tools(None);
        let error = tools.learn("prefer rg over grep", Some("used grep")).await.unwrap_err();
        assert!(format!("{error:#}").contains("learn add"), "{error:#}");
    }
}
