//! This crate's top-level `cockpit` subcommands. Thin: parse, call a service, print.
use crate::config::Config;
use crate::github::{GhCli, GithubEventKind, GithubService};
use crate::notify::{NotifyService, OsascriptNotifier};
use crate::scheduler::types::DueReason;
use crate::scheduler::SchedulerService;
use crate::workflows::{CliAgentRunner, RunStatus, Workflow, WorkflowRun, WorkflowService};
use crate::workspaces::{CreateWorktree, WorkspaceService};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, FixedOffset, Local, Utc};
use clap::Subcommand;
use cockpit_core::Db;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Scheduled and triggered workflows (~/.cockpit/workflows/*.yaml).
    Workflow {
        #[command(subcommand)]
        cmd: WorkflowCmd,
    },
    /// GitHub polling for the repos in ~/.cockpit/config.toml.
    Github {
        #[command(subcommand)]
        cmd: GithubCmd,
    },
    /// Git worktrees for work items.
    Workspace {
        #[command(subcommand)]
        cmd: WorkspaceCmd,
    },
    /// Work items (the app calls them projects).
    Item {
        #[command(subcommand)]
        cmd: ItemCmd,
    },
}

#[derive(Subcommand, Debug)]
pub enum ItemCmd {
    /// Create a manual item; prints its id.
    Create { title: String },
    /// Live items, or with --archived the archived ones.
    List {
        #[arg(long)]
        archived: bool,
    },
    /// Hide the item and its sessions from the board and Recent.
    Archive { id: String },
    Unarchive { id: String },
    /// Delete the item with its canvas and artifact rows. Its sessions stay, unlinked.
    Remove { id: String },
}

#[derive(Subcommand, Debug)]
pub enum WorkflowCmd {
    /// List workflows with their trigger and next run.
    List,
    /// Validate workflow files (all installed ones when no path is given).
    Validate { paths: Vec<PathBuf> },
    /// Run one workflow now and wait for it.
    Run {
        name: String,
        /// GitHub event id (from `cockpit github events`) to run against.
        #[arg(long)]
        event: Option<i64>,
        /// Prompt variable, e.g. --var pr.url=https://github.com/o/n/pull/1
        #[arg(long = "var", value_name = "NAME=VALUE")]
        vars: Vec<String>,
    },
    /// One scheduler pass: run whatever is due and wait for it.
    Tick {
        /// Pretend the wall clock reads this RFC3339 time (for testing catch-up).
        #[arg(long)]
        now: Option<String>,
    },
    /// Recent runs, newest first.
    Runs {
        name: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: u32,
    },
    /// Loop forever: GitHub sync, scheduler tick, inbox notifications. For running without the app.
    Daemon {
        /// Seconds between passes.
        #[arg(long, default_value_t = 30)]
        interval: u64,
    },
    /// Send notifications for unannounced inbox items, or one test notification with --title.
    Notify {
        #[arg(long)]
        title: Option<String>,
        #[arg(long, default_value = "")]
        body: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum GithubCmd {
    /// Poll the configured repos once: work items and events.
    Sync,
    /// Recent events, newest first.
    Events {
        #[arg(long)]
        kind: Option<GithubEventKind>,
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
}

#[derive(Subcommand, Debug)]
pub enum WorkspaceCmd {
    /// Create a worktree for a work item or a branch.
    Create {
        /// Path inside the local clone.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Work item id; the branch name is derived from it.
        #[arg(long)]
        item: Option<String>,
        #[arg(long)]
        branch: Option<String>,
        /// Branch to start from (default: origin's default branch).
        #[arg(long)]
        base: Option<String>,
        /// `git fetch origin` first.
        #[arg(long)]
        fetch: bool,
    },
    List,
    /// Remove a worktree by id or path. Refuses when it has uncommitted work.
    Remove {
        id_or_path: String,
        #[arg(long)]
        force: bool,
    },
}

fn print_run(run: &WorkflowRun) {
    println!("{}", serde_json::to_string_pretty(run).expect("runs serialize"));
}

fn describe(workflow: &Workflow) -> String {
    serde_json::to_string(&workflow.trigger).expect("triggers serialize")
}

fn workflow_cmd(db: &Db, cmd: WorkflowCmd) -> Result<()> {
    let config = Config::load()?;
    let runner = CliAgentRunner;
    let svc = WorkflowService::new(db, cockpit_core::paths::workflows_dir(), config.clone(), &runner);
    match cmd {
        WorkflowCmd::List => {
            let states: BTreeMap<String, _> = SchedulerService::new(db).states()?.into_iter().map(|s| (s.name.clone(), s)).collect();
            for (path, loaded) in svc.load_all()? {
                match loaded {
                    Ok(wf) => {
                        let state = states.get(&wf.name);
                        let next = state.and_then(|s| s.next_run.clone()).unwrap_or_else(|| "-".into());
                        let status = if !wf.enabled { "disabled" } else if state.is_some_and(|s| s.running_run_id.is_some()) { "running" } else { "idle" };
                        println!("{}\t{status}\tnext={next}\tmissed={}\t{}", wf.name, wf.missed, describe(&wf));
                    }
                    Err(e) => println!("{}\tINVALID\t{e:#}", path.display()),
                }
            }
        }
        WorkflowCmd::Validate { paths } => {
            let results: Vec<(PathBuf, Result<Workflow>)> = if paths.is_empty() { svc.load_all()? } else { paths.into_iter().map(|p| { let wf = Workflow::load(&p); (p, wf) }).collect() };
            let mut bad = 0;
            for (path, loaded) in &results {
                match loaded {
                    Ok(wf) => println!("ok       {} ({})", path.display(), describe(wf)),
                    Err(e) => {
                        bad += 1;
                        println!("INVALID  {e:#}");
                    }
                }
            }
            if bad > 0 {
                bail!("{bad} of {} workflow files are invalid", results.len());
            }
        }
        WorkflowCmd::Run { name, event, vars } => {
            let vars = vars.iter().map(|v| v.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())).with_context(|| format!("--var {v} must be NAME=VALUE"))).collect::<Result<Vec<_>>>()?;
            let reason = event.map_or(DueReason::Manual, |event_id| DueReason::Github { event_id });
            svc.recover_stale()?;
            let run = svc.run(&svc.load(&name)?, reason, &vars)?;
            print_run(&run);
            if run.status == RunStatus::Failed {
                bail!("workflow {name} failed: {}", run.error.unwrap_or_default());
            }
        }
        WorkflowCmd::Tick { now } => {
            let now: DateTime<FixedOffset> = match now {
                Some(text) => DateTime::parse_from_rfc3339(&text).with_context(|| format!("--now {text} is not RFC3339"))?,
                None => Local::now().fixed_offset(),
            };
            let report = svc.tick(&now)?;
            println!("tick at {}: {} run(s), {} error(s)", now.to_rfc3339(), report.runs.len(), report.errors.len());
            for run in &report.runs {
                println!("  {}\t{}\t{}\t{}", run.workflow, run.status, serde_json::to_string(&run.reason)?, run.output_tail.lines().last().unwrap_or_default());
            }
            for error in &report.errors {
                println!("  error: {error}");
            }
            for state in SchedulerService::new(db).states()? {
                println!("  next_run {} = {}", state.name, state.next_run.as_deref().unwrap_or("-"));
            }
        }
        WorkflowCmd::Runs { name, limit } => {
            for run in svc.runs(name.as_deref(), limit)? {
                print_run(&run);
            }
        }
        WorkflowCmd::Daemon { interval } => daemon(db, &svc, &config, interval)?,
        WorkflowCmd::Notify { title, body } => {
            let notifier = OsascriptNotifier;
            let notify = NotifyService::new(db, &notifier);
            match title {
                Some(title) => {
                    notify.send(&title, &body, None)?;
                    println!("sent");
                }
                None => println!("sent {} notification(s)", notify.drain()?),
            }
        }
    }
    Ok(())
}

/// One pass after another until killed. A failing part is logged and the loop goes on.
fn daemon(db: &Db, svc: &WorkflowService, config: &Config, interval: u64) -> Result<()> {
    let notifier = OsascriptNotifier;
    let gh = GhCli;
    svc.recover_stale()?;
    eprintln!("cockpit daemon: every {interval}s; workflows in {}", cockpit_core::paths::workflows_dir().display());
    loop {
        let log = |part: &str, e: anyhow::Error| {
            eprintln!("cockpit daemon: {part}: {e:#}");
            db.log_error(&format!("daemon.{part}"), &format!("{e:#}"));
        };
        if let Err(e) = GithubService::new(db, &gh, config.github.clone()).sync(Utc::now()) {
            log("github", e);
        }
        match svc.due(&Local::now()) {
            Ok((due, errors)) => {
                for error in errors {
                    log("workflow", anyhow::anyhow!(error));
                }
                // One thread per workflow, so a long agent run does not hold up the others;
                // several due runs of the same workflow go one after another.
                let mut by_workflow: BTreeMap<String, Vec<(Workflow, DueReason)>> = BTreeMap::new();
                for (workflow, reason) in due {
                    by_workflow.entry(workflow.name.clone()).or_default().push((workflow, reason));
                }
                for (name, batch) in by_workflow {
                    let (db, config) = (db.clone(), config.clone());
                    std::thread::Builder::new().name(format!("workflow-{name}")).spawn(move || {
                        let runner = CliAgentRunner;
                        let svc = WorkflowService::new(&db, cockpit_core::paths::workflows_dir(), config, &runner);
                        for (workflow, reason) in batch {
                            match svc.run(&workflow, reason, &[]) {
                                Ok(run) => eprintln!("cockpit daemon: {} {} ({})", run.workflow, run.status, run.id),
                                Err(e) => {
                                    eprintln!("cockpit daemon: {}: {e:#}", workflow.name);
                                    db.log_error("daemon.run", &format!("{}: {e:#}", workflow.name));
                                }
                            }
                        }
                    })?;
                }
            }
            Err(e) => log("tick", e),
        }
        if let Err(e) = NotifyService::new(db, &notifier).drain() {
            log("notify", e);
        }
        std::thread::sleep(std::time::Duration::from_secs(interval));
    }
}

fn github_cmd(db: &Db, cmd: GithubCmd) -> Result<()> {
    let config = Config::load()?;
    let gh = GhCli;
    let svc = GithubService::new(db, &gh, config.github.clone());
    match cmd {
        GithubCmd::Sync => {
            if config.github.repos.is_empty() {
                bail!("no repos configured; add `[github]\\nrepos = [\"owner/name\"]` to {}", Config::path().display());
            }
            println!("{}", serde_json::to_string_pretty(&svc.sync(Utc::now())?)?);
        }
        GithubCmd::Events { kind, limit } => {
            for e in svc.events(kind, limit)? {
                println!("{}\t{}\t{}#{}\t{}\t{}\t{}", e.id, e.kind, e.repo, e.number.unwrap_or_default(), e.author.unwrap_or_default(), e.occurred_at, e.body.lines().next().unwrap_or_default().chars().take(80).collect::<String>());
            }
        }
    }
    Ok(())
}

fn workspace_cmd(db: &Db, cmd: WorkspaceCmd) -> Result<()> {
    let svc = WorkspaceService::new(db, Config::load()?.worktree_root());
    match cmd {
        WorkspaceCmd::Create { repo, item, branch, base, fetch } => {
            let ws = svc.create(&CreateWorktree { repo_path: repo, work_item_id: item, branch, base, fetch })?;
            println!("{}", serde_json::to_string_pretty(&ws)?);
        }
        WorkspaceCmd::List => {
            for ws in svc.list(None)? {
                println!("{}\t{}\t{}\t{}\t{}", ws.id, ws.kind, ws.repo.unwrap_or_default(), ws.branch.unwrap_or_default(), ws.path.unwrap_or_default());
            }
        }
        WorkspaceCmd::Remove { id_or_path, force } => {
            let ws = svc.remove(&id_or_path, force)?;
            println!("removed {} ({})", ws.path.unwrap_or_default(), ws.id);
        }
    }
    Ok(())
}

fn item_cmd(db: &Db, cmd: ItemCmd) -> Result<()> {
    use cockpit_core::archive::{Archivable, ArchiveService};
    let svc = crate::work_items::WorkItemService::new(db);
    match cmd {
        ItemCmd::Create { title } => println!("{}", svc.create(&title)?.id),
        ItemCmd::List { archived } => {
            for item in if archived { svc.list_archived()? } else { svc.list()? } {
                println!("{}\t{}", item.id, item.title);
            }
        }
        ItemCmd::Archive { id } => ArchiveService::new(db).archive(Archivable::WorkItem, &id)?,
        ItemCmd::Unarchive { id } => ArchiveService::new(db).unarchive(Archivable::WorkItem, &id)?,
        ItemCmd::Remove { id } => svc.remove(&id)?,
    }
    Ok(())
}

pub fn run(db: &Db, cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::Item { cmd } => item_cmd(db, cmd),
        Cmd::Workflow { cmd } => workflow_cmd(db, cmd),
        Cmd::Github { cmd } => github_cmd(db, cmd),
        Cmd::Workspace { cmd } => workspace_cmd(db, cmd),
    }
}
