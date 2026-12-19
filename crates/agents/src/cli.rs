//! This crate's top-level `cockpit` subcommands. Thin: parse, call a service, print.
use crate::claude::transcript::FollowFrom;
use crate::service::AgentService;
use crate::launch::{Handshake, LaunchFolder, LaunchSpec, SessionLauncher};
use crate::types::{AgentEvent, Block, Message, MessageSender, PermissionMode, Reply};
use anyhow::{bail, Context, Result};
use clap::Subcommand;
use cockpit_core::artifacts::{ArtifactOrigin, ArtifactService, NewArtifact};
use cockpit_core::inbox::{InboxItem, InboxService};
use cockpit_core::project::{ProjectContext, Worktrees};
use cockpit_core::sessions::SessionService;
use cockpit_core::types::{Harness, InboxState, StartedBy};
use cockpit_core::Db;
use futures::StreamExt;
use std::path::PathBuf;
use std::sync::Arc;

mod extra;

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
    /// Search projects, sessions, notes (titles and bodies) and folders, archived ones included.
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
        /// Start from an agent profile (id or name); its harness is used.
        #[arg(long)]
        profile: Option<String>,
        /// Start without this connector (its process is not started). Repeatable.
        #[arg(long = "without", value_name = "CONNECTOR")]
        without: Vec<String>,
        /// The project (work item id) the session belongs to. Without --dir it starts where the
        /// project works; either way it is told about the project and its connector switches apply.
        #[arg(long)]
        project: Option<String>,
        /// The session's title.
        #[arg(long)]
        title: Option<String>,
        /// After the turn, print the session's connectors with each one's measured memory.
        #[arg(long)]
        show_connectors: bool,
        /// Print one JSON line (`launch::Handshake`) once the session exists and nothing else on
        /// stdout, then host it until its first turn ends (`cockpit work start` reads the line).
        #[arg(long, conflicts_with = "show_connectors")]
        handshake: bool,
        /// What asked for the session (`project` when a project's Start runs it through this command).
        #[arg(long, default_value = "cli", hide = true)]
        started_by: StartedBy,
    },
    /// Agent profiles: named presets a session is started from.
    Profiles {
        #[command(subcommand)]
        cmd: extra::ProfilesCmd,
    },
    /// MCP servers through the Claude CLI, GitHub through gh.
    Connectors {
        #[command(subcommand)]
        cmd: extra::ConnectorsCmd,
    },
    /// Sessions started by a session, each in its own worktree.
    Children {
        #[command(subcommand)]
        cmd: extra::ChildrenCmd,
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
    Send {
        id: String,
        text: String,
        /// Who is writing: `agent` (the default: an agent, or the app on a project's or workflow's behalf) does not count as the user writing to the chat; `user` does.
        #[arg(long, default_value = "agent", value_parser = |s: &str| s.parse::<MessageSender>())]
        from: MessageSender,
    },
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
    /// Drive a session through several turns and print every event: the live path end to end.
    /// Permission requests are allowed as they come; a plan is answered as --plan says.
    Drive {
        /// The first prompt; with --resume, the next message of that session.
        prompt: String,
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Continue this session instead of starting one.
        #[arg(long)]
        resume: Option<String>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        permission_mode: Option<PermissionMode>,
        /// Sent as soon as the first turn is running, so it is queued behind it. Repeatable.
        #[arg(long)]
        queue: Vec<String>,
        /// Sent after everything before it has finished (e.g. `/context`). Repeatable.
        #[arg(long)]
        then: Vec<String>,
        /// An image or PDF to send with the first prompt. Repeatable.
        #[arg(long)]
        attach: Vec<PathBuf>,
        /// How to answer a plan: a permission mode to approve it in (accept_edits, auto, default),
        /// or `keep:<feedback>` to keep planning.
        #[arg(long, default_value = "accept_edits")]
        plan: String,
        /// Print streamed text as it arrives instead of one line per event.
        #[arg(long)]
        text: bool,
    },
    /// The commands, skills and agents Claude Code accepts in a folder (or in a session).
    Commands {
        #[arg(long)]
        dir: Option<PathBuf>,
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// The account Claude Code is signed in with.
    Account,
    /// Files and folders matching a query, as the composer's `@` menu lists them.
    Files {
        query: String,
        #[arg(long)]
        dir: Option<PathBuf>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// The prompts sent from the app in a folder, newest first.
    History {
        #[arg(long)]
        dir: Option<PathBuf>,
        query: Option<String>,
    },
    /// Where hosted sessions' turns spent their time: the model, each tool, the slowest calls and turns.
    Timings {
        /// Only turns that ended in the last this many hours.
        #[arg(long, default_value_t = 24)]
        hours: u32,
        /// How many of the slowest calls and turns to list.
        #[arg(long, default_value_t = 10)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// The prompts a session can be rewound to.
    Checkpoints { id: String },
    /// The session's checklist (TodoWrite / task list) as it stands.
    Checklist { id: String },
    /// Rewind a session to a prompt (a message id from `checkpoints`): its files, its conversation, or both.
    Rewind {
        id: String,
        message_id: String,
        #[arg(long)]
        files: bool,
        #[arg(long)]
        conversation: bool,
        /// Only say what restoring the files would change.
        #[arg(long)]
        dry_run: bool,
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

/// What the CLI's sessions need from the ops crate, handed in by the `cockpit` binary (ops' `ProjectHost`).
pub struct Host {
    pub project: Arc<dyn ProjectContext>,
    pub worktrees: Arc<dyn Worktrees>,
}

pub fn run(db: &Db, host: &Host, cmd: Cmd) -> Result<()> {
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
        Cmd::Sessions { cmd } => runtime()?.block_on(sessions(db, cmd, host)),
    }
}

/// The totals of a timing report. The model's API time is the harness's own figure for the turn, which counts every
/// subagent's calls too, and those run at the same time as the main thread: it can exceed the turn's length, so it is
/// given in seconds and never as a share of the turn. Tool time is the main thread's only (`main_thread_tool_ms`).
fn timing_totals(r: &crate::timing::types::TimingReport, hours: u32) -> String {
    let secs = |ms: u64| ms as f64 / 1000.0;
    let share = if r.duration_ms == 0 { 0.0 } else { 100.0 * r.tool_ms as f64 / r.duration_ms as f64 };
    format!(
        "{} turns in the last {hours}h ({} interrupted), {:.0}s in all\n  tools  {:>8.0}s {:>4.0}%\n  model  {:>8.0}s       API time over the turn's agents, subagents included and running at once ({} responses, {:.1}s each)",
        r.turns, r.interrupted_turns, secs(r.duration_ms), secs(r.tool_ms), share, secs(r.api_ms), r.model_calls, if r.model_calls == 0 { 0.0 } else { secs(r.api_ms) / r.model_calls as f64 }
    )
}

fn print_timings(r: &crate::timing::types::TimingReport, hours: u32) {
    if r.turns == 0 {
        println!("no turns timed in the last {hours}h (only sessions the app hosts are timed)");
        return;
    }
    let secs = |ms: u64| ms as f64 / 1000.0;
    println!("{}", timing_totals(r, hours));
    println!("\nby tool                          calls    total      avg      max  unfinished  errors");
    for t in &r.by_tool {
        println!("  {:<30} {:>5} {:>7.0}s {:>7.1}s {:>7.0}s {:>11} {:>7}", t.tool, t.calls, secs(t.total_ms), secs(t.total_ms) / t.calls.max(1) as f64, secs(t.max_ms), t.unfinished, t.errors);
    }
    println!("\nslowest calls");
    for c in &r.slowest_calls {
        let marks = format!("{}{}", if c.subagent { " [subagent]" } else { "" }, if c.finished { "" } else { " [unfinished]" });
        println!("  {:>7.0}s  {:<10} {}  {}{marks}  ({})", secs(c.ms), c.tool, c.session_id.get(..8).unwrap_or(&c.session_id), c.summary, c.started_at);
    }
    println!("\nslowest turns");
    for t in &r.slowest_turns {
        let api = t.api_ms.map_or("-".to_owned(), |ms| format!("{:.0}s", secs(ms)));
        println!("  {:>7.0}s  model {:>6}  tools {:>6.0}s  {}  {}{}", secs(t.duration_ms), api, secs(t.tool_ms), t.session_id.get(..8).unwrap_or(&t.session_id), t.ended_at, if t.interrupted { "  [interrupted]" } else { "" });
    }
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread().enable_all().build().context("start async runtime")
}

async fn sessions(db: &Db, cmd: SessionsCmd, host: &Host) -> Result<()> {
    let service = Arc::new(AgentService::discover(db.clone(), host.project.clone())?);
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
        SessionsCmd::Timings { hours, limit, json } => {
            let since = (chrono::Utc::now() - chrono::Duration::hours(i64::from(hours))).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            let report = crate::timing::TurnTimingService::new(db).report(&since, limit)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print_timings(&report, hours);
            }
            Ok(())
        }
        SessionsCmd::Profiles { cmd } => extra::profiles(db, cmd),
        SessionsCmd::Connectors { cmd } => extra::connectors(db, cmd),
        SessionsCmd::Children { cmd } => extra::children(db, &service, host.worktrees.clone(), cmd).await,
        SessionsCmd::Start { prompt, harness, dir, model, permission_mode, no_tools, mcp_config, add_dir, env, profile, without, project, title, show_connectors, handshake, started_by } => {
            let env = env.iter().map(|v| v.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())).with_context(|| format!("--env {v} must be NAME=VALUE"))).collect::<Result<std::collections::BTreeMap<_, _>>>()?;
            // A project's session starts where the project works; any other in the current folder.
            let folder = match (dir, &project) {
                (Some(dir), _) => LaunchFolder::Path(dir),
                (None, Some(_)) => LaunchFolder::Auto,
                (None, None) => LaunchFolder::Path(std::env::current_dir()?),
            };
            let mcp_servers = mcp_config.map(|c| serde_json::from_str(&c).context("--mcp-config is not JSON")).transpose()?;
            let profile = profile.map(|p| crate::profiles::ProfileService::new(db).find(&p)).transpose()?;
            let harness = profile.as_ref().map(|p| p.input.harness).unwrap_or(harness);
            let spec = LaunchSpec {
                project_id: project,
                folder,
                profile_id: profile.map(|p| p.id),
                title,
                model,
                permission_mode,
                connectors_off: without,
                env,
                extra_dirs: add_dir.iter().map(|d| d.to_string_lossy().into_owned()).collect(),
                mcp_servers,
                tools: no_tools.then(Vec::new),
                ..LaunchSpec::new(harness, started_by, prompt)
            };
            // Subscribe before starting so no event of the first turn is missed.
            let events = service.subscribe();
            let _bridge = service.spawn_bridge();
            let launched = SessionLauncher::new(&service).launch(spec).await?;
            let id = launched.session.id;
            if handshake {
                println!("{}", serde_json::to_string(&Handshake { session_id: id.clone(), warnings: launched.warnings })?);
                return wait_turn(&service, &id, events).await;
            }
            println!("session {id}");
            for warning in &launched.warnings {
                eprintln!("cockpit: project worktrees not all set up: {}", warning.message);
            }
            if show_connectors {
                // The session must still be open when it is asked, so the turn is waited out here (`stream_turn` closes it).
                let mut events = events;
                while let Some(event) = events.next().await {
                    if let AgentEvent::Finished { ok, error, .. } = &event {
                        println!("[finished] ok={ok}{}", error.as_deref().map(|e| format!(" error={e}")).unwrap_or_default());
                        break;
                    }
                }
                let connectors = crate::connectors::live::session_connectors(&service, db, &crate::connectors::memory::SystemProcs, &id).await;
                service.shutdown().await;
                println!("{}", serde_json::to_string_pretty(&connectors?)?);
                return Ok(());
            }
            stream_turn(&service, &id, events).await
        }
        SessionsCmd::Send { id, text, from } => {
            let events = service.subscribe();
            let _bridge = service.spawn_bridge();
            service.send(&id, &text, from).await?;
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
        SessionsCmd::Drive { prompt, dir, resume, model, permission_mode, queue, then, attach, plan, text } => {
            let attachments = attach.iter().map(|path| crate::types::read_attachment(path)).collect::<Result<Vec<_>>>()?;
            let outcome = drive(&service, Drive { prompt, dir, resume, model, permission_mode, queue, then, attachments, plan, text }).await;
            service.shutdown().await;
            outcome
        }
        SessionsCmd::Commands { dir, session, json } => {
            let dir = match (&session, dir) {
                (None, None) => Some(std::env::current_dir()?),
                (_, dir) => dir,
            };
            let list = service.commands(session.as_deref(), dir.as_deref()).await;
            service.shutdown().await;
            let list = list?;
            if json {
                println!("{}", serde_json::to_string_pretty(&list)?);
                return Ok(());
            }
            for c in &list.commands {
                println!("/{:<32} {:<10} {}", format!("{} {}", c.name, c.argument_hint).trim(), if c.builtin { "built-in" } else { "" }, crate::claude::transcript::truncate(&c.description.replace('\n', " "), 90));
            }
            println!("({} commands, {} agents: {}; source: {})", list.commands.len(), list.agents.len(), list.agents.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "), list.source);
            Ok(())
        }
        SessionsCmd::Account => {
            let account = service.account(None).await;
            service.shutdown().await;
            println!("{}", serde_json::to_string_pretty(&account?)?);
            Ok(())
        }
        SessionsCmd::Files { query, dir, limit } => {
            let dir = match dir {
                Some(d) => d,
                None => std::env::current_dir()?,
            };
            for file in service.file_suggest(&dir, &query, limit).await? {
                println!("{}", file.path);
            }
            Ok(())
        }
        SessionsCmd::History { dir, query } => {
            let dir = match dir {
                Some(d) => d,
                None => std::env::current_dir()?,
            };
            for entry in service.prompt_history(&dir.canonicalize()?.to_string_lossy(), query.as_deref(), 50)? {
                println!("{}  {}", entry.created_at, crate::claude::transcript::truncate(&entry.text.replace('\n', " "), 120));
            }
            Ok(())
        }
        SessionsCmd::Checkpoints { id } => {
            for c in service.checkpoints(&id)? {
                println!("{}  files={:<5} {}", c.message_id, c.files, c.prompt);
            }
            Ok(())
        }
        SessionsCmd::Checklist { id } => {
            for item in service.checklist(&id).await? {
                println!("[{}] {}", match item.status { crate::types::TodoStatus::Completed => "x", crate::types::TodoStatus::InProgress => "~", crate::types::TodoStatus::Pending => " " }, item.content);
            }
            Ok(())
        }
        SessionsCmd::Rewind { id, message_id, files, conversation, dry_run } => {
            let outcome = match dry_run {
                true => service.rewind_preview(&id, &message_id).await.and_then(|p| Ok(serde_json::to_string_pretty(&p)?)),
                false => service.rewind(&id, &message_id, crate::live::RewindOptions { files, conversation }).await.and_then(|o| Ok(serde_json::to_string_pretty(&o)?)),
            };
            service.shutdown().await;
            println!("{}", outcome?);
            Ok(())
        }
    }
}

struct Drive {
    prompt: String,
    dir: Option<PathBuf>,
    resume: Option<String>,
    model: Option<String>,
    permission_mode: Option<PermissionMode>,
    queue: Vec<String>,
    then: Vec<String>,
    attachments: Vec<crate::types::Attachment>,
    plan: String,
    text: bool,
}

/// Runs the turns of `drive` and prints what arrives. No inbox is involved: requests are answered here.
async fn drive(service: &Arc<AgentService>, d: Drive) -> Result<()> {
    use crate::live::LiveEvent;
    let mut events = service.subscribe();
    let id = match &d.resume {
        Some(id) => {
            service.send_message(id, &d.prompt, &d.attachments).await?;
            id.clone()
        }
        None => {
            let dir = match &d.dir {
                Some(dir) => dir.clone(),
                None => std::env::current_dir()?,
            };
            let spec = LaunchSpec { folder: LaunchFolder::Path(dir), model: d.model.clone(), permission_mode: d.permission_mode, attachments: d.attachments.clone(), ..LaunchSpec::new(Harness::ClaudeCode, StartedBy::Cli, d.prompt.clone()) };
            SessionLauncher::new(service).launch(spec).await?.session.id
        }
    };
    println!("session {id}");
    for text in &d.queue {
        let outcome = service.send_message(&id, text, &[]).await?;
        println!("[sent] queued={} {text}", outcome.queued);
    }
    // One `finished` per message that became a turn.
    let mut turns_left = 1 + d.queue.len();
    let mut then = d.then.into_iter();
    let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
    let mut streamed = String::new();
    loop {
        let event = tokio::select! {
            event = events.next() => event.context("event stream ended")?,
            _ = tokio::signal::ctrl_c() => {
                let _ = service.interrupt(&id).await;
                anyhow::bail!("interrupted");
            }
        };
        if event.session_id() != id {
            continue;
        }
        match &event {
            AgentEvent::Live { event, .. } => {
                let json = serde_json::to_value(event)?;
                let kind = json["kind"].as_str().unwrap_or("?").to_owned();
                *counts.entry(kind.clone()).or_default() += 1;
                match event {
                    LiveEvent::Delta { text, block, .. } if d.text => {
                        streamed.push_str(text);
                        println!("[delta {block}] {text:?}");
                    }
                    LiveEvent::Delta { .. } => {}
                    _ => println!("[{kind}] {}", crate::claude::transcript::truncate(&json.to_string(), 600)),
                }
            }
            AgentEvent::Message { message, .. } => {
                print_message(message);
                for block in &message.blocks {
                    if let Block::ToolResult { detail: Some(detail), .. } = block {
                        println!("[tool detail] {}", crate::claude::transcript::truncate(&serde_json::to_string(detail)?, 600));
                    }
                }
            }
            AgentEvent::PermissionRequested(p) => {
                println!("[permission {}] {} suggestions={:?} agent={:?}", p.kind, p.tool_name, p.suggestions.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), p.agent_id);
                let reply = match (p.kind, d.plan.strip_prefix("keep:")) {
                    (crate::types::PermissionKind::Plan, Some(feedback)) => {
                        println!("[plan]\n{}\n[plan answer] keep planning: {feedback}", p.plan.as_deref().unwrap_or("(no plan text)"));
                        Reply::Deny { message: Some(feedback.to_owned()), interrupt: false }
                    }
                    (crate::types::PermissionKind::Plan, None) => {
                        println!("[plan]\n{}\n[plan answer] approve, continue in {}", p.plan.as_deref().unwrap_or("(no plan text)"), d.plan);
                        Reply::Allow { always: false, updated_input: None, session: false, mode: Some(d.plan.parse().context("--plan is a permission mode or keep:<feedback>")?), suggestions: None }
                    }
                    _ => Reply::Allow { always: false, updated_input: None, session: false, mode: None, suggestions: None },
                };
                service.reply(p.harness, &p.request_id, reply).await?;
            }
            AgentEvent::QuestionAsked(q) => {
                println!("[question] {} (cancelled: drive answers no questions)", q.questions.first().map(|x| x.question.as_str()).unwrap_or("?"));
                service.reply(q.harness, &q.request_id, Reply::Cancel).await?;
            }
            AgentEvent::StateChanged { state, .. } => println!("[state] {state}"),
            AgentEvent::Compacted { pre_tokens, post_tokens, .. } => println!("[compacted] {pre_tokens:?} -> {post_tokens:?} tokens"),
            AgentEvent::Closed { reason, error, .. } => {
                println!("[closed] {reason}{}", error.as_deref().map(|e| format!(" error={e}")).unwrap_or_default());
                anyhow::ensure!(!matches!(reason, crate::lifecycle::CloseReason::ProcessExit | crate::lifecycle::CloseReason::SidecarExit | crate::lifecycle::CloseReason::Shutdown), "the session's process ended ({reason})");
            }
            AgentEvent::Finished { ok, error, .. } => {
                println!("[finished] ok={ok}{}", error.as_deref().map(|e| format!(" error={e}")).unwrap_or_default());
                turns_left -= 1;
                if turns_left == 0 {
                    match then.next() {
                        Some(text) => {
                            let outcome = service.send_message(&id, &text, &[]).await?;
                            println!("[sent] queued={} {text}", outcome.queued);
                            turns_left = 1;
                        }
                        None => break,
                    }
                }
            }
            AgentEvent::Usage(_) | AgentEvent::Init(_) | AgentEvent::RequestCancelled { .. } => {}
        }
    }
    if d.text {
        println!("[streamed text] {streamed:?}");
    }
    println!("[live events] {}", counts.iter().map(|(kind, n)| format!("{kind}={n}")).collect::<Vec<_>>().join(" "));
    Ok(())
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
    service.send(id, &text, MessageSender::Agent).await?;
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
            // Streamed text would be one line per flush: `sessions drive` prints the live events.
            AgentEvent::Live { event: crate::live::LiveEvent::Delta { .. } | crate::live::LiveEvent::BlockStart { .. } | crate::live::LiveEvent::BlockFinal { .. }, .. } => {}
            AgentEvent::Live { event, .. } => println!("[live] {}", crate::claude::transcript::truncate(&serde_json::to_string(event)?, 300)),
            AgentEvent::Finished { ok, result, error, .. } => {
                println!("[finished] ok={ok}{}", error.as_deref().map(|e| format!(" error={e}")).unwrap_or_default());
                break if *ok { Ok(result.clone()) } else { Err(anyhow::anyhow!("session failed: {}", error.as_deref().unwrap_or("unknown error"))) };
            }
            AgentEvent::Closed { reason, error, .. } => {
                println!("[closed] {reason}{}", error.as_deref().map(|e| format!(" error={e}")).unwrap_or_default());
                if matches!(reason, crate::lifecycle::CloseReason::ProcessExit | crate::lifecycle::CloseReason::SidecarExit | crate::lifecycle::CloseReason::Shutdown) {
                    break Err(anyhow::anyhow!("the session's process ended ({reason}){}", error.as_deref().map(|e| format!(": {e}")).unwrap_or_default()));
                }
            }
        }
    };
    service.shutdown().await;
    outcome.map(|_| ())
}

/// Hosts the session until its turn ends, writing nothing to stdout (`--handshake`: whoever read
/// the handshake line may be gone). Its requests reach the user through the inbox.
async fn wait_turn(service: &AgentService, id: &str, mut events: futures::stream::BoxStream<'static, AgentEvent>) -> Result<()> {
    let outcome = loop {
        let Some(event) = events.next().await else { break Err(anyhow::anyhow!("event stream ended")) };
        if let AgentEvent::Finished { session_id, ok, error, .. } = event {
            if session_id == id {
                eprintln!("[finished] ok={ok}{}", error.as_deref().map(|e| format!(" error={e}")).unwrap_or_default());
                break if ok { Ok(()) } else { Err(anyhow::anyhow!("session failed: {}", error.as_deref().unwrap_or("unknown error"))) };
            }
        }
    };
    service.shutdown().await;
    outcome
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
            Block::StopHookBlock { reason, .. } => println!("[stop hook blocked] {}\n", crate::claude::transcript::truncate(&reason.replace('\n', " "), 200)),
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

    #[test]
    fn model_time_is_never_given_as_a_share_of_turn_time() {
        // The report the live database gave: 682044s of API time (subagents included) over 30570s of turns.
        let report = crate::timing::types::TimingReport { since: String::new(), turns: 40, interrupted_turns: 1, duration_ms: 30_570_000, api_ms: 682_044_000, tool_ms: 9_000_000, model_calls: 1000, by_tool: vec![], slowest_calls: vec![], slowest_turns: vec![] };
        let text = timing_totals(&report, 48);
        let model = text.lines().find(|l| l.trim_start().starts_with("model")).unwrap();
        assert!(!model.contains('%') && model.contains("682044s") && model.contains("subagents"), "{model}");
        assert!(text.lines().any(|l| l.trim_start().starts_with("tools") && l.contains("29%")), "{text}");
    }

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
        let fixed = Arc::new(crate::launch::testing::FixedProjects::default());
        let host = Host { project: fixed.clone(), worktrees: fixed };
        let new = |kind, payload| service.create(NewInboxItem { kind, session_id: None, work_item_id: None, title: "t".into(), body: String::new(), payload }).unwrap();
        let decision = new(InboxKind::Decision, json!({"source": "mcp", "options": ["yes", "no"]}));
        let permission = new(InboxKind::Permission, json!({"source": "adapter", "request_id": "r1"}));

        run(&db, &host, Cmd::Inbox { cmd: InboxCmd::Answer { id: decision[..10].to_string(), json: r#"{"choice":"yes"}"#.into(), note: None } }).unwrap();
        assert_eq!(service.get(&decision).unwrap().unwrap().answer.unwrap()["choice"], "yes");
        assert!(run(&db, &host, Cmd::Inbox { cmd: InboxCmd::Answer { id: permission.clone(), json: r#"{"choice":"yes"}"#.into(), note: None } }).is_err());
        assert!(run(&db, &host, Cmd::Inbox { cmd: InboxCmd::Answer { id: permission.clone(), json: "not json".into(), note: None } }).is_err());
        assert_eq!(service.get(&permission).unwrap().unwrap().state, InboxState::Open);
        run(&db, &host, Cmd::Inbox { cmd: InboxCmd::Answer { id: permission.clone(), json: r#"{"type":"allow"}"#.into(), note: None } }).unwrap();
        assert!(run(&db, &host, Cmd::Inbox { cmd: InboxCmd::Dismiss { id: "zzzz".into() } }).is_err());
        run(&db, &host, Cmd::Inbox { cmd: InboxCmd::List { all: true, json: false } }).unwrap();
        assert!(run(&db, &host, Cmd::Mcp { cmd: Some(McpCmd::Install { dry_run: false }) }).is_err());
    }
}
