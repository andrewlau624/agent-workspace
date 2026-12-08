//! `cockpit sessions profiles|connectors|children ...`: agent profiles, connectors, child sessions.
use super::stream_turn;
use crate::children::run::{self, CliWorktrees, Worktrees};
use crate::children::types::{ChildSettings, NewChild};
use crate::children::ChildService;
use crate::connectors::types::{AddConnector, ConnectorScope, ConnectorTransport};
use crate::connectors::{ConnectorService, SystemCli};
use crate::profiles::types::ProfileInput;
use crate::profiles::ProfileService;
use crate::service::AgentService;
use anyhow::{Context, Result};
use clap::Subcommand;
use cockpit_core::types::SessionState;
use cockpit_core::Db;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[derive(Subcommand, Debug)]
pub enum ProfilesCmd {
    /// Profiles in the user's order, each with the last line of its newest session.
    List {
        #[arg(long)]
        json: bool,
    },
    /// One profile as JSON (by id or name).
    Show { profile: String },
    /// Create a profile from a JSON object (`name` and `harness` are required).
    Create { json: String },
    /// Replace a profile's fields with a JSON object.
    Update { id: String, json: String },
    Duplicate { id: String },
    Delete { id: String },
    /// Put the named profiles first, in this order.
    Reorder { ids: Vec<String> },
    /// Add back the starter profiles that were deleted.
    RestoreDefaults,
    /// The profile a session was started from, as applied.
    OfSession { session: String },
}

#[derive(Subcommand, Debug)]
pub enum ConnectorsCmd {
    /// MCP servers as `claude mcp list` reports them, and GitHub through `gh auth status`.
    List {
        /// The project folder (project and local servers depend on it).
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Also look up each server's scope (`claude mcp get`).
        #[arg(long)]
        scopes: bool,
        #[arg(long)]
        json: bool,
    },
    Get {
        name: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Well-known connectors and the command each needs.
    Catalog,
    /// Add a server through `claude mcp add` (project scope unless --scope says otherwise).
    Add {
        name: String,
        /// The URL, or the command to run.
        target: String,
        /// The command's arguments (stdio).
        #[arg(last = true)]
        args: Vec<String>,
        #[arg(long, default_value = "stdio")]
        transport: ConnectorTransport,
        /// local | project | user
        #[arg(long)]
        scope: Option<ConnectorScope>,
        #[arg(long)]
        dir: Option<PathBuf>,
        #[arg(long = "env", value_name = "NAME=VALUE")]
        env: Vec<String>,
        #[arg(long = "header", value_name = "NAME=VALUE")]
        header: Vec<String>,
    },
    /// Add a catalogue connector by its id.
    AddKnown {
        id: String,
        #[arg(long)]
        scope: Option<ConnectorScope>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Remove a server through `claude mcp remove`.
    Remove {
        name: String,
        #[arg(long)]
        scope: Option<ConnectorScope>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// `gh auth status` as the GitHub connector.
    Github,
    /// A connector's tools as a hosted session last reported them.
    Tools { name: String },
    /// Show, or with --set replace, what is switched off at a level.
    Policy {
        /// global | project | profile
        level: String,
        /// The work item id or profile id (not for global).
        id: Option<String>,
        /// JSON: {"off":["name"],"tools_off":{"name":["tool"]}}
        #[arg(long)]
        set: Option<String>,
    },
    /// What a session started this way would get, and which level switched off what.
    Resolve {
        #[arg(long)]
        dir: Option<PathBuf>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        profile: Option<String>,
        #[arg(long = "without")]
        without: Vec<String>,
    },
    /// Calls counted from hosted sessions.
    Usage {
        name: String,
        #[arg(long)]
        days: Option<u32>,
    },
    /// The projects and profiles, each with whether the connector is on there.
    Users { name: String },
    /// What each local connector costs, measured from the process table now.
    Memory,
    /// The state of each needed connector (catalogue id or name) and the step that fixes it.
    Preflight {
        needs: Vec<String>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// What an automation can be triggered by.
    TriggerSources {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// A session's connectors as stored (a session open in the app is asked live there).
    Session { id: String },
}

#[derive(Subcommand, Debug)]
pub enum ChildrenCmd {
    /// Start a child of a session in its own worktree (no decision card: you are asking).
    Spawn {
        parent: String,
        prompt: String,
        /// A profile id or name.
        #[arg(long)]
        profile: Option<String>,
        /// Stream the child's first turn and stay until it ends.
        #[arg(long)]
        wait: bool,
    },
    /// A session's children with their state and result.
    List {
        parent: String,
        #[arg(long)]
        json: bool,
    },
    /// The nesting and profiles of every session that has either, as JSON.
    Links,
    /// Start the children agents asked for (`spawn_session`) and remove the worktrees of archived ones.
    Drain {
        /// Keep going: host the children it starts until none is waiting or working.
        #[arg(long)]
        watch: bool,
    },
    /// Show or change the limits.
    Settings {
        #[arg(long)]
        max: Option<u32>,
        #[arg(long)]
        require_approval: Option<bool>,
    },
    /// Remove one child's worktree now.
    RemoveWorktree {
        id: String,
        #[arg(long)]
        force: bool,
    },
}

fn pairs(values: &[String], flag: &str) -> Result<std::collections::BTreeMap<String, String>> {
    values.iter().map(|v| v.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())).with_context(|| format!("--{flag} {v} must be NAME=VALUE"))).collect()
}

fn json<T: serde::Serialize>(value: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

pub fn profiles(db: &Db, cmd: ProfilesCmd) -> Result<()> {
    let svc = ProfileService::new(db);
    match cmd {
        ProfilesCmd::List { json: true } => json(&svc.list()?),
        ProfilesCmd::List { json: false } => {
            for e in svc.list()? {
                let p = &e.profile.input;
                println!("{}  {} {}  [{} {}]  {}", e.profile.id, p.avatar.emoji, p.name, p.harness, p.model.as_deref().unwrap_or("default"), e.last_session.and_then(|s| s.line.or(s.title)).unwrap_or_default().lines().next().unwrap_or_default());
            }
            Ok(())
        }
        ProfilesCmd::Show { profile } => json(&svc.find(&profile)?),
        ProfilesCmd::Create { json: text } => json(&svc.create(&serde_json::from_str::<ProfileInput>(&text).context("the profile is not valid JSON")?)?),
        ProfilesCmd::Update { id, json: text } => json(&svc.update(&id, &serde_json::from_str::<ProfileInput>(&text).context("the profile is not valid JSON")?)?),
        ProfilesCmd::Duplicate { id } => json(&svc.duplicate(&id)?),
        ProfilesCmd::Delete { id } => svc.delete(&id),
        ProfilesCmd::Reorder { ids } => json(&svc.reorder(&ids)?),
        ProfilesCmd::RestoreDefaults => json(&svc.restore_defaults()?),
        ProfilesCmd::OfSession { session } => json(&svc.of_session(&session)?),
    }
}

pub fn connectors(db: &Db, cmd: ConnectorsCmd) -> Result<()> {
    use crate::connectors::policy::PolicyTarget;
    use crate::connectors::{memory, policy, preflight, usage};
    use anyhow::Context as _;
    let cli = SystemCli::default();
    let svc = ConnectorService::new(db, &cli);
    match cmd {
        ConnectorsCmd::List { dir, scopes, json: as_json } => {
            let list = svc.list(dir.as_deref(), scopes)?;
            if as_json {
                return json(&list);
            }
            for c in &list.connectors {
                println!("{:<24} {:<12} {:<8} {}  {}", c.name, c.health.to_string(), c.scope.map(|s| s.to_string()).unwrap_or_else(|| "-".into()), c.target, c.status_text);
            }
            println!("{:<24} {}", "github (gh)", list.github.message);
            Ok(())
        }
        ConnectorsCmd::Get { name, dir } => json(&svc.get(&name, dir.as_deref())?),
        ConnectorsCmd::Catalog => json(&crate::connectors::catalog::catalog()),
        ConnectorsCmd::Add { name, target, args, transport, scope, dir, env, header } => json(&svc.add(&AddConnector { name, transport, target, args, env: pairs(&env, "env")?, headers: pairs(&header, "header")?, scope }, dir.as_deref())?),
        ConnectorsCmd::AddKnown { id, scope, dir } => json(&svc.add_from_catalog(&id, scope, dir.as_deref())?),
        ConnectorsCmd::Remove { name, scope, dir } => json(&svc.remove(&name, scope, dir.as_deref())?),
        ConnectorsCmd::Github => json(&svc.github()),
        ConnectorsCmd::Tools { name } => json(&usage::get_tools(db, &name)?),
        ConnectorsCmd::Policy { level, id, set } => {
            let target = match (level.as_str(), id) {
                ("global", _) => PolicyTarget::Global,
                ("project", Some(work_item_id)) => PolicyTarget::Project { work_item_id },
                ("profile", Some(profile)) => PolicyTarget::Profile { profile_id: ProfileService::new(db).find(&profile)?.id },
                _ => anyhow::bail!("the level is global, project <work item id> or profile <id or name>"),
            };
            match set {
                Some(text) => json(&policy::set(db, &target, &serde_json::from_str(&text).context("--set is not a connector policy")?)?),
                None => json(&policy::get(db, &target)?),
            }
        }
        ConnectorsCmd::Resolve { dir, project, profile, without } => {
            let profile = profile.map(|p| ProfileService::new(db).find(&p)).transpose()?;
            json(&policy::resolve(db, &cli, dir.as_deref(), project.as_deref(), profile.as_ref(), &without)?)
        }
        ConnectorsCmd::Usage { name, days } => json(&usage::usage(db, &name, days)?),
        ConnectorsCmd::Users { name } => json(&policy::users(db, &name)?),
        ConnectorsCmd::Memory => json(&memory::memory(db, &memory::SystemProcs)?),
        ConnectorsCmd::Preflight { needs, dir } => json(&preflight::preflight(db, &cli, &needs, dir.as_deref())?),
        ConnectorsCmd::TriggerSources { dir } => json(&preflight::trigger_sources(db, &cli, dir.as_deref())?),
        ConnectorsCmd::Session { id } => json(&crate::connectors::live::shape(db, &id, None, &memory::SystemProcs)?),
    }
}

pub async fn children(db: &Db, service: &Arc<AgentService>, cmd: ChildrenCmd) -> Result<()> {
    let svc = ChildService::new(db);
    match cmd {
        ChildrenCmd::Spawn { parent, prompt, profile, wait } => {
            let worktrees: Arc<dyn Worktrees> = Arc::new(CliWorktrees::discover()?);
            let events = service.subscribe();
            let _bridge = service.spawn_bridge();
            let child = run::spawn_now(service, db, worktrees, &NewChild { parent_session_id: parent, task: prompt, profile, ..Default::default() }).await?;
            let id = child.session_id.clone().context("the child has no session")?;
            println!("child {} session {id} worktree {}", child.id, child.worktree_path.as_deref().unwrap_or_default());
            if wait {
                stream_turn(service, &id, events).await?;
                service.refresh_names()?;
                json(&svc.get(&child.id)?)?;
            }
            Ok(())
        }
        ChildrenCmd::List { parent, json: as_json } => {
            service.refresh_names()?;
            let list = svc.list(&parent)?;
            if as_json {
                return json(&list);
            }
            for c in list {
                println!("{}  {:<17} {:<8} {}  {}", c.session_id.as_deref().unwrap_or(&c.id), c.state.to_string(), c.session_state.map(|s| s.to_string()).unwrap_or_else(|| "-".into()), c.branch.as_deref().unwrap_or("-"), c.result.or(c.error).unwrap_or_default().lines().next().unwrap_or_default());
            }
            Ok(())
        }
        ChildrenCmd::Links => json(&svc.links()?),
        ChildrenCmd::Drain { watch } => {
            let worktrees: Arc<dyn Worktrees> = Arc::new(CliWorktrees::discover()?);
            let _bridge = service.spawn_bridge();
            let mut hosted: Vec<String> = Vec::new();
            loop {
                for child in run::drain(service, db, worktrees.clone()).await? {
                    println!("{} {} {}", child.id, child.state, child.session_id.clone().or(child.error.clone()).unwrap_or_default());
                    hosted.extend(child.session_id);
                }
                for child in run::cleanup(db, worktrees.clone()).await? {
                    println!("{} worktree {}", child.id, if child.worktree_removed { "removed".to_owned() } else { format!("kept: {}", child.error.unwrap_or_default()) });
                }
                // Done when nothing waits for approval or a start and every child started here has ended its turn.
                let waiting: i64 = db.conn()?.query_row("SELECT COUNT(*) FROM child_sessions WHERE state IN ('awaiting_approval', 'queued', 'starting')", [], |r| r.get(0))?;
                let sessions = cockpit_core::sessions::SessionService::new(db);
                let working = hosted.iter().filter(|id| matches!(sessions.get(id).ok().flatten().map(|s| s.state), Some(SessionState::Working | SessionState::Waiting))).count();
                if !watch || (waiting == 0 && working == 0 && !hosted.is_empty()) {
                    break;
                }
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(700)) => {}
                    _ = tokio::signal::ctrl_c() => break,
                }
            }
            service.refresh_names()?;
            service.shutdown().await;
            Ok(())
        }
        ChildrenCmd::Settings { max, require_approval } => {
            let current = svc.settings()?;
            if max.is_none() && require_approval.is_none() {
                return json(&current);
            }
            json(&svc.set_settings(ChildSettings { max_children: max.unwrap_or(current.max_children), require_approval: require_approval.unwrap_or(current.require_approval), default_profile: current.default_profile.clone() })?)
        }
        ChildrenCmd::RemoveWorktree { id, force } => {
            let worktrees: Arc<dyn Worktrees> = Arc::new(CliWorktrees::discover()?);
            json(&run::remove_worktree(db, worktrees, &id, force).await?)
        }
    }
}
