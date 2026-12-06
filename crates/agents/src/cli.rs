//! This crate's top-level `cockpit` subcommands. Thin: parse, call a service, print.
use crate::claude::transcript::FollowFrom;
use crate::service::AgentService;
use crate::types::{AgentEvent, Block, Message, PermissionMode, StartOpts};
use anyhow::{bail, Context, Result};
use clap::Subcommand;
use cockpit_core::inbox::{InboxItem, InboxService};
use cockpit_core::types::{Harness, InboxState};
use cockpit_core::Db;
use futures::StreamExt;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// List, read, follow and drive agent sessions.
    Sessions {
        #[command(subcommand)]
        cmd: SessionsCmd,
    },
    /// Questions, permissions, decisions and notices waiting for you.
    Inbox {
        #[command(subcommand)]
        cmd: InboxCmd,
    },
    /// Run the stdio MCP server agents use to reach you (no subcommand), or print how to install it.
    Mcp {
        #[command(subcommand)]
        cmd: Option<McpCmd>,
    },
    /// Publish a markdown file as an artifact, the way the MCP tool does (under ./.cockpit/artifacts).
    Artifact {
        #[command(subcommand)]
        cmd: ArtifactCmd,
    },
}

#[derive(Subcommand, Debug)]
pub enum ArtifactCmd {
    Publish {
        #[arg(long)]
        title: String,
        /// The markdown file to publish.
        #[arg(long)]
        file: std::path::PathBuf,
        /// Put it in this work item instead of the current session's.
        #[arg(long)]
        item: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum SessionsCmd {
    /// Sessions from every harness, most recently updated first.
    List {
        #[arg(long)]
        harness: Option<Harness>,
        /// Only sessions of this working directory.
        #[arg(long)]
        dir: Option<PathBuf>,
        #[arg(long, default_value_t = 30)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Print a session's messages.
    Show {
        id: String,
        /// Only the last N messages.
        #[arg(long)]
        limit: Option<usize>,
        #[arg(long)]
        json: bool,
    },
    /// Print new messages of a Claude Code session as they are written (Ctrl-C to stop).
    Tail {
        id: String,
        /// Start from the first message instead of the end.
        #[arg(long)]
        from_start: bool,
    },
    /// Start a session and stream its events until the turn ends.
    Start {
        prompt: String,
        #[arg(long, default_value = "claude_code")]
        harness: Harness,
        /// Working directory (default: the current one).
        #[arg(long)]
        dir: Option<PathBuf>,
        #[arg(long)]
        model: Option<String>,
        /// default | accept_edits | plan | bypass_permissions | dont_ask | auto (Claude Code).
        #[arg(long)]
        permission_mode: Option<PermissionMode>,
        /// Disable every built-in tool (Claude Code).
        #[arg(long)]
        no_tools: bool,
        /// MCP servers as JSON in the harness's own shape, e.g. '{"cockpit":{"command":"cockpit","args":["mcp"]}}'.
        #[arg(long)]
        mcp_config: Option<String>,
    },
    /// Send a message to an existing session and stream its events until the turn ends.
    Send { id: String, text: String },
}

#[derive(Subcommand, Debug)]
pub enum InboxCmd {
    /// Open items, longest-waiting first.
    List {
        /// Include answered and dismissed items.
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Answer an item with JSON. Permissions: '{"type":"allow"}' or '{"type":"deny","message":"..."}'.
    /// Questions: '{"type":"answers","answers":{"<question>":"<label>"}}'. Decisions: any JSON, e.g. '{"choice":"yes"}'.
    Answer { id: String, json: String },
    Dismiss { id: String },
}

#[derive(Subcommand, Debug)]
pub enum McpCmd {
    /// Print the `claude mcp add` command and the OpenCode config that register this server.
    Install {
        /// Only print; this is the only mode (the lead applies the commands).
        #[arg(long)]
        dry_run: bool,
    },
}

pub fn run(db: &Db, cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::Inbox { cmd } => inbox(db, cmd),
        Cmd::Mcp { cmd: Some(McpCmd::Install { dry_run }) } => {
            anyhow::ensure!(dry_run, "only --dry-run is supported: it prints the commands for you to run");
            print!("{}", crate::mcp::install::instructions(&std::env::current_exe().context("current exe")?));
            Ok(())
        }
        Cmd::Artifact { cmd: ArtifactCmd::Publish { title, file, item } } => {
            let markdown = std::fs::read_to_string(&file).with_context(|| format!("read {}", file.display()))?;
            let tools = crate::mcp::server::Tools::from_env(db.clone())?;
            let path = match item {
                Some(item) => tools.publish_artifact_to(&item, &title, &markdown)?,
                None => tools.publish_artifact(&title, &markdown)?,
            };
            println!("{}", path.display());
            Ok(())
        }
        Cmd::Mcp { cmd: None } => runtime()?.block_on(crate::mcp::server::serve(db.clone())),
        Cmd::Sessions { cmd } => runtime()?.block_on(sessions(db, cmd)),
    }
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread().enable_all().build().context("start async runtime")
}

async fn sessions(db: &Db, cmd: SessionsCmd) -> Result<()> {
    let service = Arc::new(AgentService::discover(db.clone())?);
    match cmd {
        SessionsCmd::List { harness, dir, limit, json } => {
            let mut list = service.list_sessions(harness, dir.as_deref()).await?;
            list.truncate(limit);
            if json {
                println!("{}", serde_json::to_string_pretty(&list)?);
                return Ok(());
            }
            for s in &list {
                println!("{}  {:<11} {}  {}", s.updated_at, s.harness.to_string(), s.id, s.title.as_deref().unwrap_or("(untitled)"));
                if let Some(cwd) = &s.cwd {
                    println!("{:22}{cwd}{}", "", s.branch.as_deref().map(|b| format!("  [{b}]")).unwrap_or_default());
                }
            }
            if list.is_empty() {
                println!("no sessions");
            }
            Ok(())
        }
        SessionsCmd::Show { id, limit, json } => {
            let mut messages = service.messages(&id).await?;
            if let Some(n) = limit {
                messages = messages.split_off(messages.len().saturating_sub(n));
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&messages)?);
            } else {
                messages.iter().for_each(print_message);
            }
            Ok(())
        }
        SessionsCmd::Tail { id, from_start } => {
            let mut stream = service.follow(&id, if from_start { FollowFrom::Start } else { FollowFrom::End })?;
            loop {
                tokio::select! {
                    message = stream.next() => match message {
                        Some(m) => print_message(&m),
                        None => return Ok(()),
                    },
                    _ = tokio::signal::ctrl_c() => return Ok(()),
                }
            }
        }
        SessionsCmd::Start { prompt, harness, dir, model, permission_mode, no_tools, mcp_config } => {
            let dir = match dir {
                Some(d) => d,
                None => std::env::current_dir()?,
            };
            let mcp_servers = mcp_config.map(|c| serde_json::from_str(&c).context("--mcp-config is not JSON")).transpose()?;
            let opts = StartOpts { model, permission_mode, mcp_servers, tools: no_tools.then(Vec::new), origin: None };
            // Subscribe before starting so no event of the first turn is missed.
            let events = service.subscribe();
            let _bridge = service.spawn_bridge();
            let id = service.start(harness, &dir.canonicalize()?, &prompt, opts).await?;
            println!("session {id}");
            stream_turn(&service, &id, events).await
        }
        SessionsCmd::Send { id, text } => {
            let events = service.subscribe();
            let _bridge = service.spawn_bridge();
            service.send(&id, &text).await?;
            stream_turn(&service, &id, events).await
        }
    }
}

/// Prints one session's events until its turn finishes, then shuts the sidecar down.
/// The bridge runs meanwhile, so `cockpit inbox answer` from another terminal unblocks it.
async fn stream_turn(service: &AgentService, id: &str, mut events: futures::stream::BoxStream<'static, AgentEvent>) -> Result<()> {
    let outcome = loop {
        let event = tokio::select! {
            event = events.next() => event,
            _ = tokio::signal::ctrl_c() => {
                let _ = service.interrupt(id).await;
                break Err(anyhow::anyhow!("interrupted"));
            }
        };
        let Some(event) = event else { break Err(anyhow::anyhow!("event stream ended")) };
        if event.session_id() != id {
            continue;
        }
        match &event {
            AgentEvent::Message { message, .. } => print_message(message),
            AgentEvent::StateChanged { state, .. } => println!("[state] {state}"),
            AgentEvent::PermissionRequested(p) => println!("[permission] {} {} — answer with `cockpit inbox list` / `cockpit inbox answer`", p.tool_name, crate::claude::transcript::summarize_input(&p.tool_name, &p.input)),
            AgentEvent::QuestionAsked(q) => println!("[question] {} — answer with `cockpit inbox list` / `cockpit inbox answer`", q.questions.first().map(|x| x.question.as_str()).unwrap_or("?")),
            AgentEvent::RequestCancelled { request_id, .. } => println!("[request cancelled] {request_id}"),
            AgentEvent::Finished { ok, result, error, .. } => {
                println!("[finished] ok={ok}{}", error.as_deref().map(|e| format!(" error={e}")).unwrap_or_default());
                break if *ok { Ok(result.clone()) } else { Err(anyhow::anyhow!("session failed: {}", error.as_deref().unwrap_or("unknown error"))) };
            }
        }
    };
    service.shutdown().await;
    outcome.map(|_| ())
}

fn print_message(m: &Message) {
    let when = m.timestamp.as_deref().unwrap_or("");
    for block in &m.blocks {
        match block {
            Block::Text { text } => println!("[{}] {when}\n{text}\n", m.role),
            Block::Thinking { text } => println!("[{} thinking] {}\n", m.role, crate::claude::transcript::truncate(&text.replace('\n', " "), 200)),
            Block::ToolCall { name, input_summary, .. } => println!("[tool] {name}: {input_summary}"),
            Block::ToolResult { text, is_error, .. } => {
                println!("[tool {}] {}\n", if *is_error { "error" } else { "result" }, crate::claude::transcript::truncate(&text.replace('\n', " "), 200))
            }
        }
    }
}

/// Accepts a full inbox id or a unique prefix of one.
fn resolve_item(inbox: &InboxService, id: &str) -> Result<InboxItem> {
    if let Some(item) = inbox.get(id)? {
        return Ok(item);
    }
    let mut matches: Vec<InboxItem> = inbox.list(None, None)?.into_iter().filter(|i| i.id.starts_with(id)).collect();
    match matches.len() {
        0 => bail!("no inbox item {id}"),
        1 => Ok(matches.remove(0)),
        n => bail!("{n} inbox items start with {id}; give more of the id"),
    }
}

fn inbox(db: &Db, cmd: InboxCmd) -> Result<()> {
    let inbox = InboxService::new(db);
    match cmd {
        InboxCmd::List { all, json } => {
            let items = inbox.list((!all).then_some(InboxState::Open), None)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&items)?);
                return Ok(());
            }
            for item in &items {
                let session = item.session_id.as_deref().map(|s| format!("  session {s}")).unwrap_or_default();
                println!("{}  {:<10} {:<9} {}{session}", &item.id[..8.min(item.id.len())], item.kind.to_string(), item.state.to_string(), item.title);
                if !item.body.is_empty() {
                    println!("          {}", crate::claude::transcript::truncate(&item.body.replace('\n', " "), 160));
                }
                if let Some(options) = item.payload.get("options").and_then(|o| o.as_array()).filter(|o| !o.is_empty()) {
                    println!("          options: {}", options.iter().map(|o| o.as_str().map(str::to_owned).unwrap_or_else(|| o.to_string())).collect::<Vec<_>>().join(" | "));
                }
                if let Some(answer) = &item.answer {
                    println!("          answer: {answer}");
                }
            }
            if items.is_empty() {
                println!("inbox is empty");
            }
            Ok(())
        }
        InboxCmd::Answer { id, json } => {
            let answer: serde_json::Value = serde_json::from_str(&json).context("the answer must be JSON, e.g. '{\"type\":\"allow\"}'")?;
            let item = resolve_item(&inbox, &id)?;
            // Items that stand for a waiting agent request only accept a reply the agent can use.
            if item.payload.get("request_id").is_some() || item.payload.get("source").and_then(|s| s.as_str()) == Some(crate::claude::hooks::HOOK_SOURCE) {
                crate::types::Reply::from_answer(&answer)?;
            }
            inbox.answer(&item.id, &answer)?;
            println!("answered {}", item.id);
            Ok(())
        }
        InboxCmd::Dismiss { id } => {
            let item = resolve_item(&inbox, &id)?;
            inbox.dismiss(&item.id)?;
            println!("dismissed {}", item.id);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use cockpit_core::inbox::NewInboxItem;
    use cockpit_core::types::InboxKind;
    use serde_json::json;

    #[derive(Parser)]
    struct Cli {
        #[command(subcommand)]
        cmd: Cmd,
    }

    #[test]
    fn parses_the_documented_commands() {
        for args in [
            vec!["cockpit", "sessions", "list", "--harness", "opencode", "--limit", "5"],
            vec!["cockpit", "sessions", "show", "abc", "--limit", "3", "--json"],
            vec!["cockpit", "sessions", "tail", "abc"],
            vec!["cockpit", "sessions", "start", "hi", "--model", "haiku", "--no-tools", "--permission-mode", "accept_edits"],
            vec!["cockpit", "sessions", "send", "abc", "more"],
            vec!["cockpit", "inbox", "list"],
            vec!["cockpit", "inbox", "answer", "abc", "{}"],
            vec!["cockpit", "inbox", "dismiss", "abc"],
            vec!["cockpit", "mcp"],
            vec!["cockpit", "mcp", "install", "--dry-run"],
        ] {
            Cli::try_parse_from(&args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
        }
    }

    #[test]
    fn inbox_answer_takes_id_prefixes_and_checks_agent_replies() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let service = InboxService::new(&db);
        let new = |kind, payload| service.create(NewInboxItem { kind, session_id: None, work_item_id: None, title: "t".into(), body: String::new(), payload }).unwrap();
        let decision = new(InboxKind::Decision, json!({"source": "mcp", "options": ["yes", "no"]}));
        let permission = new(InboxKind::Permission, json!({"source": "adapter", "request_id": "r1"}));

        run(&db, Cmd::Inbox { cmd: InboxCmd::Answer { id: decision[..10].to_string(), json: r#"{"choice":"yes"}"#.into() } }).unwrap();
        assert_eq!(service.get(&decision).unwrap().unwrap().answer.unwrap()["choice"], "yes");
        assert!(run(&db, Cmd::Inbox { cmd: InboxCmd::Answer { id: permission.clone(), json: r#"{"choice":"yes"}"#.into() } }).is_err());
        assert!(run(&db, Cmd::Inbox { cmd: InboxCmd::Answer { id: permission.clone(), json: "not json".into() } }).is_err());
        assert_eq!(service.get(&permission).unwrap().unwrap().state, InboxState::Open);
        run(&db, Cmd::Inbox { cmd: InboxCmd::Answer { id: permission.clone(), json: r#"{"type":"allow"}"#.into() } }).unwrap();
        assert!(run(&db, Cmd::Inbox { cmd: InboxCmd::Dismiss { id: "zzzz".into() } }).is_err());
        run(&db, Cmd::Inbox { cmd: InboxCmd::List { all: true, json: false } }).unwrap();
        assert!(run(&db, Cmd::Mcp { cmd: Some(McpCmd::Install { dry_run: false }) }).is_err());
    }
}
