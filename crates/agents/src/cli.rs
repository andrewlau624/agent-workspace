//! This crate's top-level `cockpit` subcommands. Thin: parse, call a service, print.
use crate::claude::transcript::FollowFrom;
use crate::service::AgentService;
use crate::types::{AgentEvent, Block, Message, PermissionMode, StartOpts};
use anyhow::{bail, Context, Result};
use clap::Subcommand;
use cockpit_core::artifacts::{ArtifactOrigin, ArtifactService, NewArtifact};
use cockpit_core::inbox::{InboxItem, InboxService};
use cockpit_core::sessions::SessionService;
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
    /// Notes and artifacts: publish the way the MCP tool does, or write, edit, list and delete your own.
    Artifact {
        #[command(subcommand)]
        cmd: ArtifactCmd,
    },
    /// Search projects, sessions, notes (titles and bodies), canvas notes and folders, archived ones included.
    Search {
        query: Vec<String>,
        #[arg(long, default_value_t = cockpit_core::search::DEFAULT_LIMIT)]
        limit: usize,
        #[arg(long)]
        json: bool,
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
    /// Write a note of your own into a project, a session, or neither. Prints its id.
    Create {
        #[arg(long)]
        title: String,
        #[arg(long)]
        file: std::path::PathBuf,
        #[arg(long)]
        item: Option<String>,
        /// The session it was kept from.
        #[arg(long)]
        session: Option<String>,
    },
    /// Change an artifact's title and/or replace its body.
    Edit {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        file: Option<std::path::PathBuf>,
    },
    /// Every artifact, or the ones of a project or a session.
    List {
        #[arg(long)]
        item: Option<String>,
        #[arg(long)]
        session: Option<String>,
    },
    /// Print an artifact's body.
    Show { id: String },
    Delete { id: String },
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
        /// More folders the agent may work in (Claude Code's --add-dir). Repeatable.
        #[arg(long = "add-dir", value_name = "DIR")]
        add_dir: Vec<PathBuf>,
        /// Extra environment for the agent, e.g. --env COCKPIT_WORK_ITEM_URL=https://... Repeatable.
        #[arg(long = "env", value_name = "NAME=VALUE")]
        env: Vec<String>,
    },
    /// Who has a session open: this app, a terminal (with the process id), or nobody.
    Owner { id: String },
    /// Name a session yourself; without a title it goes back to the derived name.
    Rename { id: String, title: Option<String> },
    /// Put a session in a project, move it to another, or (without --item) make it a loose chat.
    Move {
        id: String,
        #[arg(long)]
        item: Option<String>,
    },
    /// Read each session's own title and first prompt from its transcript and print the names.
    Names,
    /// Send a message to an existing session and stream its events until the turn ends.
    Send { id: String, text: String },
    /// What a session loaded, what fills its context, what it spent and which tools it ran.
    Inspect {
        id: String,
        #[arg(long)]
        json: bool,
        /// Open the session in this process first (no message is sent), so the sections only the
        /// running Claude Code process knows are filled.
        #[arg(long)]
        resume: bool,
    },
    /// The models Claude Code offers this account.
    Models {
        #[arg(long)]
        json: bool,
    },
    /// Change a session's model. Stored for its next reopen; with --send the session is opened
    /// here, the model is applied to the running session, and the message is sent with it.
    SetModel {
        id: String,
        model: String,
        #[arg(long)]
        send: Option<String>,
    },
    /// Change a session's permission mode: default | accept_edits | plan | bypass_permissions | dont_ask | auto.
    SetPermissionMode {
        id: String,
        mode: PermissionMode,
        #[arg(long)]
        send: Option<String>,
    },
    /// Change a session's effort: low | medium | high | xhigh | max.
    SetEffort {
        id: String,
        effort: crate::inspect::Effort,
        #[arg(long)]
        send: Option<String>,
    },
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
    Answer {
        id: String,
        json: String,
        /// Text for the agent: a denial's reason, or extra instructions stored with the answer.
        #[arg(long)]
        note: Option<String>,
    },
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
        Cmd::Search { query, limit, json } => {
            let hits = cockpit_core::search::SearchService::new(db).search(&query.join(" "), limit)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&hits)?);
                return Ok(());
            }
            for hit in &hits {
                println!("{:<9} {}{}  [{}]  {}", hit.kind.to_string(), hit.title, if hit.archived { " (archived)" } else { "" }, hit.field, hit.id);
                if let Some(snippet) = &hit.snippet {
                    println!("          {snippet}");
                }
            }
            if hits.is_empty() {
                println!("no results");
            }
            Ok(())
        }
        Cmd::Artifact { cmd: ArtifactCmd::Create { title, file, item, session } } => {
            let markdown = std::fs::read_to_string(&file).with_context(|| format!("read {}", file.display()))?;
            let new = NewArtifact { title: &title, markdown: &markdown, work_item_id: item.as_deref(), session_id: session.as_deref(), origin: ArtifactOrigin::User };
            let artifact = ArtifactService::open(db).publish(&new)?;
            println!("{}\t{}", artifact.id, artifact.path);
            Ok(())
        }
        Cmd::Artifact { cmd: ArtifactCmd::Edit { id, title, file } } => {
            let markdown = file.map(|f| std::fs::read_to_string(&f).with_context(|| format!("read {}", f.display()))).transpose()?;
            let artifact = ArtifactService::open(db).update(&id, title.as_deref(), markdown.as_deref())?;
            println!("{}\t{}\t{}", artifact.id, artifact.title, artifact.updated_at);
            Ok(())
        }
        Cmd::Artifact { cmd: ArtifactCmd::List { item, session } } => {
            for a in ArtifactService::open(db).list(session.as_deref(), item.as_deref())? {
                println!("{}\t{}\t{}\t{}\t{}", a.id, a.origin, a.updated_at, a.title, a.path);
            }
            Ok(())
        }
        Cmd::Artifact { cmd: ArtifactCmd::Show { id } } => {
            print!("{}", ArtifactService::open(db).read(&id)?.content);
            Ok(())
        }
        Cmd::Artifact { cmd: ArtifactCmd::Delete { id } } => ArtifactService::open(db).delete(&id),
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
        SessionsCmd::Owner { id } => {
            println!("{}", serde_json::to_string(&service.owner(&id)?)?);
            Ok(())
        }
        SessionsCmd::Rename { id, title } => SessionService::new(db).rename(&id, title.as_deref()),
        SessionsCmd::Move { id, item } => SessionService::new(db).set_work_item(&id, item.as_deref()),
        SessionsCmd::Names => {
            let mut names: Vec<(String, String)> = service.refresh_names()?.into_iter().collect();
            names.sort();
            for (id, name) in names {
                println!("{id}\t{name}");
            }
            Ok(())
        }
        SessionsCmd::Start { prompt, harness, dir, model, permission_mode, no_tools, mcp_config, add_dir, env } => {
            let env = env.iter().map(|v| v.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())).with_context(|| format!("--env {v} must be NAME=VALUE"))).collect::<Result<std::collections::BTreeMap<_, _>>>()?;
            let dir = match dir {
                Some(d) => d,
                None => std::env::current_dir()?,
            };
            let mcp_servers = mcp_config.map(|c| serde_json::from_str(&c).context("--mcp-config is not JSON")).transpose()?;
            let opts = StartOpts { model, permission_mode, mcp_servers, tools: no_tools.then(Vec::new), origin: None, additional_dirs: add_dir.iter().map(|d| d.to_string_lossy().into_owned()).collect(), env };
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
        SessionsCmd::Inspect { id, json, resume } => {
            if resume {
                service.resume(&id).await?;
            }
            let inspection = service.inspect(&id).await;
            service.shutdown().await;
            let inspection = inspection?;
            if json {
                println!("{}", serde_json::to_string_pretty(&inspection)?);
            } else {
                print_inspection(&inspection);
            }
            Ok(())
        }
        SessionsCmd::Models { json } => {
            let models = service.models().await;
            service.shutdown().await;
            let models = models?;
            if json {
                println!("{}", serde_json::to_string_pretty(&models)?);
                return Ok(());
            }
            for m in &models {
                println!("{:<28} {:<24} {}", m.value, m.display_name, m.description);
            }
            println!("({} models, source: {})", models.len(), models.first().map(|m| m.source.to_string()).unwrap_or_default());
            Ok(())
        }
        SessionsCmd::SetModel { id, model, send } => change_setting(&service, &id, send, |s, id| Box::pin(async move { s.set_model(&id, &model).await })).await,
        SessionsCmd::SetPermissionMode { id, mode, send } => change_setting(&service, &id, send, |s, id| Box::pin(async move { s.set_permission_mode(&id, mode).await })).await,
        SessionsCmd::SetEffort { id, effort, send } => change_setting(&service, &id, send, |s, id| Box::pin(async move { s.set_effort(&id, effort).await })).await,
    }
}

type Change = futures::future::BoxFuture<'static, Result<crate::inspect::SettingChange>>;

/// Applies a setting and says whether it reached a running session. With `send`, the session is
/// opened in this process first, so the change is applied live, and the message is sent after it.
async fn change_setting(service: &Arc<AgentService>, id: &str, send: Option<String>, change: impl FnOnce(Arc<AgentService>, String) -> Change) -> Result<()> {
    let Some(text) = send else {
        let outcome = change(service.clone(), id.to_owned()).await?;
        println!("{} ({})", outcome.value, outcome.applied);
        return Ok(());
    };
    let events = service.subscribe();
    let _bridge = service.spawn_bridge();
    service.resume(id).await?;
    let outcome = change(service.clone(), id.to_owned()).await?;
    println!("{} ({})", outcome.value, outcome.applied);
    service.send(id, &text).await?;
    stream_turn(service, id, events).await
}

fn print_inspection(i: &crate::inspect::SessionInspection) {
    let show = |v: Option<String>| v.unwrap_or_else(|| "?".into());
    println!("session {}  live={}  model={}  mode={}  effort={}", i.session_id, i.live, show(i.model.clone()), show(i.permission_mode.map(|m| m.to_string())), show(i.effort.clone()));
    println!("context  {} / {} tokens ({}), {} compactions", show(i.context.used_tokens.map(|t| t.to_string())), show(i.context.window_tokens.map(|t| t.to_string())), show(i.context.source.map(|s| s.to_string())), i.context.compactions.len());
    for c in &i.context.categories {
        println!("  {:<26} {:>9}{}", c.name, c.tokens, if c.estimated { " (estimate)" } else { "" });
    }
    let u = &i.usage;
    println!("usage    {} turns, {} responses: in {} out {} cache read {} cache write {}  hit {}  cost {}", u.turns.len(), u.responses, u.totals.input_tokens, u.totals.output_tokens, u.totals.cache_read_tokens, u.totals.cache_write_tokens, show(u.cache_hit_ratio.map(|r| format!("{:.0}%", r * 100.0))), show(u.cost_usd.map(|c| format!("${c:.4}"))));
    for t in &u.turns {
        println!("  #{} {:<20} in {} out {} read {} write {}  {}", t.index, show(t.model.clone()), t.tokens.input_tokens, t.tokens.output_tokens, t.tokens.cache_read_tokens, t.tokens.cache_write_tokens, t.prompt);
    }
    let l = &i.loaded;
    println!("loaded   {} memory files, {} skills ({} invoked), {} MCP servers, {} subagents, {} hook runs", l.memory_files.len(), l.skills_available.len(), l.skills_invoked.len(), l.mcp_servers.len(), l.subagents.len(), l.hooks_total);
    for f in &l.memory_files {
        println!("  {} ({} bytes)", f.path, f.bytes);
    }
    for s in &l.mcp_servers {
        println!("  mcp {:<24} {} {}", s.name, s.status.as_deref().unwrap_or("status unknown"), s.tool_count.map(|n| format!("{n} tools")).unwrap_or_default());
    }
    println!("tools    {} calls, {} failed, {} permission decisions", i.tools.total_calls, i.tools.total_failures, i.tools.permission_decisions.len());
    for t in &i.tools.by_tool {
        println!("  {:<26} {:>5}{}", t.name, t.calls, if t.failures > 0 { format!("  ({} failed)", t.failures) } else { String::new() });
    }
    let missing = i.unavailable.iter().chain(&i.context.unavailable).chain(&i.usage.unavailable).chain(&i.loaded.unavailable).chain(&i.tools.unavailable);
    for m in missing {
        println!("unavailable {}: {}", m.field, m.reason);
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
            AgentEvent::Usage(u) => println!("[usage {}] {} in {} out {} cache read {} cache write {}{}", u.kind.map(|k| k.to_string()).unwrap_or_default(), u.model.as_deref().unwrap_or("-"), u.input_tokens, u.output_tokens, u.cache_read_tokens, u.cache_write_tokens, u.cost_usd.map(|c| format!(" cost ${c:.4}")).unwrap_or_default()),
            AgentEvent::Init(i) => println!("[init] model={} mode={} tools={} mcp={} skills={}", i.model.as_deref().unwrap_or("?"), i.permission_mode.map(|m| m.to_string()).unwrap_or_else(|| "?".into()), i.tools.len(), i.mcp_servers.len(), i.skills.len()),
            AgentEvent::Compacted { pre_tokens, post_tokens, .. } => println!("[compacted] {pre_tokens:?} -> {post_tokens:?} tokens"),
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
        InboxCmd::Answer { id, json, note } => {
            let mut answer: serde_json::Value = serde_json::from_str(&json).context("the answer must be JSON, e.g. '{\"type\":\"allow\"}'")?;
            let item = resolve_item(&inbox, &id)?;
            // The process hosting the agent delivers the answer; a note can only ride inside it from here.
            if let (Some(note), Some(fields)) = (note.as_deref().map(str::trim).filter(|n| !n.is_empty()), answer.as_object_mut()) {
                let key = if fields.get("type").and_then(|t| t.as_str()) == Some("deny") { "message" } else { "note" };
                fields.entry(key).or_insert_with(|| serde_json::json!(note));
            }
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
            vec!["cockpit", "sessions", "start", "hi", "--add-dir", "/a", "--add-dir", "/b", "--env", "K=V"],
            vec!["cockpit", "sessions", "owner", "abc"],
            vec!["cockpit", "sessions", "rename", "abc", "A better name"],
            vec!["cockpit", "sessions", "move", "abc", "--item", "w1"],
            vec!["cockpit", "inbox", "answer", "abc", "{}", "--note", "use rg"],
            vec!["cockpit", "artifact", "create", "--title", "Notes", "--file", "n.md", "--item", "w1"],
            vec!["cockpit", "artifact", "edit", "abc", "--title", "Notes 2"],
            vec!["cockpit", "search", "amortized", "analysis"],
            vec!["cockpit", "sessions", "inspect", "abc", "--json"],
            vec!["cockpit", "sessions", "models"],
            vec!["cockpit", "sessions", "set-model", "abc", "sonnet"],
            vec!["cockpit", "sessions", "set-permission-mode", "abc", "accept_edits", "--send", "go on"],
            vec!["cockpit", "sessions", "set-effort", "abc", "xhigh"],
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

        run(&db, Cmd::Inbox { cmd: InboxCmd::Answer { id: decision[..10].to_string(), json: r#"{"choice":"yes"}"#.into(), note: None } }).unwrap();
        assert_eq!(service.get(&decision).unwrap().unwrap().answer.unwrap()["choice"], "yes");
        assert!(run(&db, Cmd::Inbox { cmd: InboxCmd::Answer { id: permission.clone(), json: r#"{"choice":"yes"}"#.into(), note: None } }).is_err());
        assert!(run(&db, Cmd::Inbox { cmd: InboxCmd::Answer { id: permission.clone(), json: "not json".into(), note: None } }).is_err());
        assert_eq!(service.get(&permission).unwrap().unwrap().state, InboxState::Open);
        run(&db, Cmd::Inbox { cmd: InboxCmd::Answer { id: permission.clone(), json: r#"{"type":"allow"}"#.into(), note: None } }).unwrap();
        assert!(run(&db, Cmd::Inbox { cmd: InboxCmd::Dismiss { id: "zzzz".into() } }).is_err());
        run(&db, Cmd::Inbox { cmd: InboxCmd::List { all: true, json: false } }).unwrap();
        assert!(run(&db, Cmd::Mcp { cmd: Some(McpCmd::Install { dry_run: false }) }).is_err());
    }
}
