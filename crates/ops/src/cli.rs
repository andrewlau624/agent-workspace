//! This crate's top-level `cockpit` subcommands. Thin: parse, call a service, print.
use crate::catchup::CatchUpService;
use crate::config::Config;
use crate::repos::RepoService;
use crate::work_items::{NewProject, ProjectPatch, SessionMessenger, WorkIntent, WorkItemService};
use cockpit_core::project::{SessionStarter, StartRequest};
use cockpit_core::types::StartedBy;
use crate::github::{GhCli, GithubEventKind, GithubService};
use crate::notify::{NotifyService, OsascriptNotifier};
use crate::scheduler::types::DueReason;
use crate::scheduler::SchedulerService;
use crate::workflows::{CliAgentRunner, RunStatus, Workflow, WorkflowRun, WorkflowService};
use crate::workspaces::{CreateWorktree, WorkspaceService};
use anyhow::{bail, ensure, Context, Result};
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
    /// Linked repositories: the GitHub repos that are polled, each with its local clone.
    Repo {
        #[command(subcommand)]
        cmd: RepoCmd,
    },
    /// What happened since you last looked (or since --since), grouped by project.
    CatchUp {
        /// RFC3339 moment to start from (default: the last `mark-seen`, else a day ago).
        #[arg(long)]
        since: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Record that you have seen everything up to now.
    MarkSeen,
    /// Reviews of pull requests and local branches as findings. Posts nothing unless `post` is called.
    Review {
        #[command(subcommand)]
        cmd: crate::rrw_cli::ReviewCmd,
    },
    /// The generated wiki of a project (its repos, notes, sessions and pull requests).
    Wiki {
        #[command(subcommand)]
        cmd: crate::rrw_cli::WikiCmd,
    },
}

#[derive(Subcommand, Debug)]
pub enum RepoCmd {
    /// Link the repo cloned at this folder (its owner/name comes from the origin remote).
    Add { folder: PathBuf },
    /// Linked repos with their clone, last sync and last sync error.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Stop polling a repo (`owner/name`). Projects and worktrees made from it stay.
    Remove { repo: String },
}

#[derive(Subcommand, Debug)]
pub enum ItemCmd {
    /// Create a project; prints its id. With --github it is that issue or pull request.
    Create {
        #[arg(default_value = "")]
        title: String,
        /// The folder its sessions start in.
        #[arg(long)]
        folder: Option<String>,
        /// An issue or pull request URL.
        #[arg(long)]
        github: Option<String>,
    },
    /// One item as JSON.
    Show { id: String },
    /// Rename, describe, pin, mark done or reopen.
    Update {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[arg(long)]
        pinned: Option<bool>,
        #[arg(long)]
        done: Option<bool>,
    },
    /// What the project points at: folders, files, links, issues and pull requests, repositories.
    Resources { id: String },
    /// Add a folder, file, url, or github (issue / pull request URL) resource.
    AddResource {
        id: String,
        kind: crate::work_items::ResourceKind,
        value: String,
        #[arg(long)]
        label: Option<String>,
        #[arg(long)]
        primary: bool,
    },
    /// Add to the project of a session what its agent made or found (the MCP `link_to_project` tool).
    Link {
        #[arg(long)]
        session: String,
        kind: crate::work_items::ResourceKind,
        value: String,
        #[arg(long)]
        label: Option<String>,
    },
    RemoveResource { resource_id: String },
    /// Add a repository (its clone folder) the project also works in.
    AddRepo { id: String, folder: PathBuf },
    /// Pick the item up: worktrees, then a session that explains the ticket. With `--intent`, hand
    /// that to the project's session (or a new one): explain, review, fix_checks, address_review.
    Start {
        id: String,
        #[arg(long)]
        intent: Option<WorkIntent>,
    },
    /// Where a new session of the project would run.
    Place {
        id: String,
        /// Create missing worktrees.
        #[arg(long)]
        create: bool,
    },
    /// Comments, reviews, checks and state changes, newest first.
    Activity {
        id: String,
        #[arg(long, default_value_t = 30)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    /// The current check runs of the project's pull requests.
    Checks { id: String },
    /// Mark the project's activity as seen.
    Seen { id: String },
    /// Remove every worktree of the project. Ones with uncommitted work are kept unless --force.
    Cleanup {
        id: String,
        #[arg(long)]
        force: bool,
    },
    /// Put a session into this project.
    Adopt { id: String, session: String },
    /// Live items, or with --archived the archived ones.
    List {
        #[arg(long)]
        archived: bool,
    },
    /// Hide the item and its sessions from the board and Recent, and remove its worktrees (ones with
    /// uncommitted work stay, listed in the output and in an inbox notice).
    Archive { id: String },
    Unarchive { id: String },
    /// Delete the item with its artifact rows. Its sessions stay, unlinked.
    Remove { id: String },
    /// The work around one chat, project, link (pull request, issue, Linear ticket), branch or folder: the nodes one or
    /// two typed relations out, each relation with its source, its home row and the hard cases (MCP `work_graph`).
    #[command(group(clap::ArgGroup::new("anchor").required(true).args(["session", "project", "url", "repo", "path"])))]
    Graph {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        url: Option<String>,
        /// With --branch: a branch of this repo (`owner/name`).
        #[arg(long, requires = "branch")]
        repo: Option<String>,
        #[arg(long, requires = "repo")]
        branch: Option<String>,
        #[arg(long)]
        path: Option<String>,
        #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u8).range(1..=2))]
        depth: u8,
        #[arg(long)]
        json: bool,
    },
    /// Every row of Home with its chats, pull requests and tickets; the live ones unless --include-done (MCP `work_rows`).
    Rows {
        #[arg(long)]
        include_done: bool,
        #[arg(long)]
        json: bool,
    },
    /// Link two of a chat, a project and a URL: a chat into a project, a pull request, issue or Linear ticket onto a
    /// project, or a pull request onto a chat (MCP `work_link`). Prints the relation made.
    Relate {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Take off what `relate` makes (MCP `work_unlink`). Prints the relation taken off.
    Unlink {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum WorkflowCmd {
    /// Run one connector check of a workflow's trigger now (one model run on the cheapest model).
    /// Lists what it found and starts nothing unless --real.
    TriggerCheck {
        name: String,
        /// Which of the workflow's triggers (0 = the first).
        #[arg(long, default_value_t = 0)]
        index: usize,
        /// Record what was found and start runs for new items, as the scheduler would.
        #[arg(long)]
        real: bool,
    },
    /// What started each session (an automation, a GitHub event, a connector item, a parent session).
    Sources,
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
        /// Run against this project / issue / pull request (work item id) instead of an event.
        #[arg(long, conflicts_with = "event")]
        item: Option<String>,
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
    /// The automations that ship with the app and your own, with their switch and health.
    Library,
    /// Switch an automation on (writing its library file if needed) or off.
    Enable {
        name: String,
        #[arg(long)]
        off: bool,
        /// Limit a GitHub-triggered automation to these repositories (owner/name or owner/*). `--repo all` clears the limit.
        #[arg(long = "repo")]
        repos: Vec<String>,
        /// Limit it to these projects (work item ids).
        #[arg(long = "project")]
        projects: Vec<String>,
        /// Time of day (HH:MM) for a scheduled automation.
        #[arg(long)]
        at: Option<String>,
        /// The repository folder of an automation that runs in one.
        #[arg(long)]
        folder: Option<String>,
    },
    /// Un-pause an automation that paused itself after failing.
    Resume { name: String },
    /// Continue a parked run whose question was answered (the scheduler does this by itself).
    Continue { run_id: String },
    /// Turn a sentence into an automation and file a decision asking whether to add it.
    Propose {
        description: String,
        /// The session that asked (the decision card is shown on it).
        #[arg(long)]
        session: Option<String>,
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
    /// Poll the linked repos once: work items and events.
    Sync,
    /// Linked repos, the last sync and its errors, as JSON.
    Status,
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

/// Starts the session in another `cockpit` process (`cockpit sessions start --handshake`), which
/// launches it (where the project works, told about the project) and hosts the agent until its
/// first turn ends. That process prints one JSON line (`Handshake`) once the session exists and
/// writes nothing else to stdout; this one returns as soon as it reads it.
/// Sends to one the same way (`cockpit sessions send`).
struct CliSessionStarter;

impl SessionMessenger for CliSessionStarter {
    /// Returns once the `cockpit sessions send` process is under way; one that fails at once is an error.
    fn send(&self, session_id: &str, text: &str) -> Result<()> {
        let cockpit = cockpit_core::env::cockpit_bin()?;
        let logs = cockpit_core::paths::home().join("logs");
        std::fs::create_dir_all(&logs)?;
        let log_path = logs.join(format!("send-{session_id}.log"));
        let log = std::fs::File::create(&log_path)?;
        let mut child = std::process::Command::new(cockpit).args(["sessions", "send", session_id, text]).stdin(std::process::Stdio::null()).stdout(log.try_clone()?).stderr(log).spawn().context("start `cockpit sessions send`")?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if let Some(status) = child.try_wait()? {
                ensure!(status.success(), "sending to session {session_id} failed ({status}): {}", crate::exec::tail(std::fs::read_to_string(&log_path).unwrap_or_default().trim(), 600));
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        Ok(())
    }
}

/// The line `cockpit sessions start --handshake` prints (agents crate, `launch::Handshake`).
#[derive(serde::Deserialize)]
struct Handshake {
    session_id: String,
}

impl SessionStarter for CliSessionStarter {
    fn start(&self, request: &StartRequest) -> Result<String> {
        let cockpit = cockpit_core::env::cockpit_bin()?;
        let logs = cockpit_core::paths::home().join("logs");
        std::fs::create_dir_all(&logs)?;
        let log_path = logs.join(format!("start-{}.log", request.work_item_id));
        let log = std::fs::File::create(&log_path)?;
        let mut child = std::process::Command::new(cockpit)
            .args(["sessions", "start", "--handshake", "--started-by", &StartedBy::Project.to_string(), "--project", &request.work_item_id, "--title", &request.title, "--", &request.prompt])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(log)
            .spawn()
            .context("start `cockpit sessions start`")?;
        let stdout = child.stdout.take().context("no stdout from `cockpit sessions start`")?;
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(stdout), &mut line)?;
        if line.trim().is_empty() {
            let status = child.wait()?;
            let text = std::fs::read_to_string(&log_path).with_context(|| format!("read {}", log_path.display()))?;
            bail!("the session did not start ({status}): {}", crate::exec::tail(text.trim(), 600));
        }
        let handshake: Handshake = serde_json::from_str(line.trim()).with_context(|| format!("`cockpit sessions start` printed {line:?}, not its handshake"))?;
        Ok(handshake.session_id)
    }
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
    // `COCKPIT_PR_DRY_RUN=1`: push for real, but only print the pull request that would be opened.
    let dry = crate::workflows::FakePrHost::default();
    let mut svc = WorkflowService::new(db, cockpit_core::paths::workflows_dir(), config.clone(), &runner).with_messenger(&CliSessionStarter);
    if std::env::var_os("COCKPIT_PR_DRY_RUN").is_some() {
        svc = svc.with_pr_host(&dry);
    }
    let result = workflow_cmd_with(db, &svc, &config, cmd);
    for call in dry.calls.lock().expect("dry host lock").iter() {
        println!("pull request step (dry run): {call}");
    }
    result
}

fn workflow_cmd_with(db: &Db, svc: &WorkflowService, config: &Config, cmd: WorkflowCmd) -> Result<()> {
    match cmd {
        WorkflowCmd::TriggerCheck { name, index, real } => println!("{}", serde_json::to_string_pretty(&svc.trigger_check(&name, index, !real)?)?),
        WorkflowCmd::Sources => println!("{}", serde_json::to_string_pretty(&crate::sources::session_sources(db)?)?),
        WorkflowCmd::List => {
            let states: BTreeMap<String, _> = SchedulerService::new(db).states()?.into_iter().map(|s| (s.name.clone(), s)).collect();
            for (path, loaded) in svc.load_all()? {
                match loaded {
                    Ok(wf) => {
                        let state = states.get(&wf.name);
                        let next = state.and_then(|s| s.next_run.clone()).unwrap_or_else(|| "-".into());
                        let status = if !wf.enabled { "disabled" } else if state.is_some_and(|s| s.paused_reason.is_some()) { "paused" } else if state.is_some_and(|s| s.running_run_id.is_some()) { "running" } else { "idle" };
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
        WorkflowCmd::Run { name, event, item, vars } => {
            let vars = vars.iter().map(|v| v.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())).with_context(|| format!("--var {v} must be NAME=VALUE"))).collect::<Result<Vec<_>>>()?;
            let reason = event.map_or(DueReason::Manual, |event_id| DueReason::Github { event_id });
            svc.recover_stale()?;
            let run = match &item {
                Some(item) => svc.run_on_item(&svc.load(&name)?, item, &vars)?,
                None => svc.run(&svc.load(&name)?, reason, &vars)?,
            };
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
        WorkflowCmd::Library => {
            for a in svc.automations()? {
                let state = match (&a.error, a.enabled, a.state.as_ref().and_then(|s| s.paused_reason.clone())) {
                    (Some(_), _, _) => "INVALID".to_owned(),
                    (_, _, Some(why)) => format!("paused ({why})"),
                    (_, true, _) => "on".to_owned(),
                    _ => "off".to_owned(),
                };
                let (trigger, autonomy) = a.workflow.as_ref().map(|w| (crate::workflows::library::trigger_words(&w.trigger), w.autonomy().to_string())).unwrap_or_default();
                println!("{}\t{state}\t{autonomy}\t{trigger}\t{} runs, {} ok, ${:.2} this week\t{}", a.name, a.week.runs, a.week.ok, a.week.cost_usd, a.error.unwrap_or(a.description));
            }
        }
        WorkflowCmd::Enable { name, off, repos, projects, at, folder } => {
            let all = |list: Vec<String>| (!list.is_empty()).then(|| if list.iter().any(|r| r == "all") { vec![] } else { list });
            let workflow = svc.enable(&name, !off, &crate::workflows::EnableOptions { repos: all(repos), projects: all(projects), at, folder })?;
            println!("{} is {}\n{}", workflow.name, if workflow.enabled { "on" } else { "off" }, crate::workflows::library::describe(&workflow));
        }
        WorkflowCmd::Resume { name } => {
            svc.resume_automation(&name)?;
            println!("{name} resumed");
        }
        WorkflowCmd::Continue { run_id } => print_run(&svc.resume(&run_id)?),
        WorkflowCmd::Propose { description, session } => {
            let proposal = svc.propose(&description, session.as_deref())?;
            println!("Proposed \"{}\" (decision {}). It is created only when the user answers Add.\n\n{}\n\n{}", proposal.name, proposal.inbox_item_id, proposal.summary, proposal.yaml);
        }
        WorkflowCmd::Daemon { interval } => daemon(db, svc, config, interval)?,
        WorkflowCmd::Notify { title, body } => {
            let notifier = OsascriptNotifier;
            let notify = NotifyService::new(db, &notifier, &[]);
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
        match GithubService::new(db, &gh, config).sync(Utc::now()) {
            Ok(report) => report.errors.into_iter().for_each(|e| log("github", anyhow::anyhow!(e))),
            Err(e) => log("github", e),
        }
        match svc.due(&Local::now()) {
            Ok((due, errors)) => {
                for error in errors {
                    log("workflow", anyhow::anyhow!(error));
                }
                // One thread per (workflow, issue or pull request), so a long agent run holds up neither
                // other workflows nor other pull requests; several due runs on the same one go in order.
                let mut by_key: BTreeMap<(String, String), Vec<crate::workflows::Job>> = BTreeMap::new();
                for job in due {
                    by_key.entry(job.key()).or_default().push(job);
                }
                for ((name, _), batch) in by_key {
                    let (db, config) = (db.clone(), config.clone());
                    std::thread::Builder::new().name(format!("workflow-{name}")).spawn(move || {
                        let runner = CliAgentRunner;
                        let svc = WorkflowService::new(&db, cockpit_core::paths::workflows_dir(), config, &runner).with_messenger(&CliSessionStarter);
                        for job in batch {
                            match svc.run_job(&job) {
                                Ok(run) => eprintln!("cockpit daemon: {} {} ({})", run.workflow, run.status, run.id),
                                Err(e) => {
                                    eprintln!("cockpit daemon: {name}: {e:#}");
                                    db.log_error("daemon.run", &format!("{name}: {e:#}"));
                                }
                            }
                        }
                    })?;
                }
            }
            Err(e) => log("tick", e),
        }
        if let Err(e) = NotifyService::new(db, &notifier, &[]).drain() {
            log("notify", e);
        }
        std::thread::sleep(std::time::Duration::from_secs(interval));
    }
}

fn github_cmd(db: &Db, cmd: GithubCmd) -> Result<()> {
    let config = Config::load()?;
    let gh = GhCli;
    let svc = GithubService::new(db, &gh, &config);
    let repos = RepoService::new(db);
    match cmd {
        GithubCmd::Sync => {
            repos.import_config(&config)?;
            if repos.list()?.is_empty() {
                bail!("no repository is linked; link one with `cockpit repo add <folder of its clone>`");
            }
            println!("{}", serde_json::to_string_pretty(&svc.sync(Utc::now())?)?);
        }
        GithubCmd::Status => println!("{}", serde_json::to_string_pretty(&repos.status()?)?),
        GithubCmd::Events { kind, limit } => {
            for e in svc.events(kind, limit)? {
                println!("{}\t{}\t{}#{}\t{}\t{}\t{}", e.id, e.kind, e.repo, e.number.unwrap_or_default(), e.author.unwrap_or_default(), e.occurred_at, e.body.lines().next().unwrap_or_default().chars().take(80).collect::<String>());
            }
        }
    }
    Ok(())
}

fn workspace_cmd(db: &Db, cmd: WorkspaceCmd) -> Result<()> {
    let config = Config::load()?;
    let svc = WorkspaceService::new(db, config.worktree_root());
    match cmd {
        WorkspaceCmd::Create { repo, item, branch, base, fetch } => {
            // An item's worktree is made one way everywhere: a pull request's on its head branch.
            let ws = match (&item, &branch, &base) {
                (Some(item), None, None) => WorkItemService::new(db).create_worktree(&config, item, repo.join(".git").exists().then(|| repo.clone()), None)?,
                _ => svc.create(&CreateWorktree { repo_path: repo, work_item_id: item, branch, base, fetch, fetch_pull: None })?,
            };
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

/// A relation `relate` or `unlink` changed, as JSON or one line.
fn print_edge(edge: &crate::work_graph::Edge, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(edge)?);
    } else {
        println!("{}:{} -{}({})-> {}:{}", edge.from.kind, edge.from.id, edge.relation, edge.source, edge.to.kind, edge.to.id);
    }
    Ok(())
}

fn item_cmd(db: &Db, cmd: ItemCmd) -> Result<()> {
    use cockpit_core::archive::{Archivable, ArchiveService};
    let svc = crate::work_items::WorkItemService::new(db);
    match cmd {
        ItemCmd::Create { title, folder, github } => println!("{}", svc.create_project(&NewProject { title, folder, github_url: github, description: None })?.id),
        ItemCmd::Show { id } => println!("{}", serde_json::to_string_pretty(&svc.get(&id)?.with_context(|| format!("no work item {id}"))?)?),
        ItemCmd::Update { id, title, description, pinned, done } => println!("{}", serde_json::to_string_pretty(&svc.update(&id, &ProjectPatch { title, description, pinned, done })?)?),
        ItemCmd::Resources { id } => println!("{}", serde_json::to_string_pretty(&svc.resources(&id)?)?),
        ItemCmd::AddResource { id, kind, value, label, primary } => println!("{}", serde_json::to_string_pretty(&svc.add_resource(&id, kind, &value, label.as_deref(), primary)?)?),
        ItemCmd::Link { session, kind, value, label } => println!("{}", serde_json::to_string_pretty(&svc.link_for_session(&session, kind, &value, label.as_deref())?)?),
        ItemCmd::RemoveResource { resource_id } => svc.remove_resource(&resource_id)?,
        ItemCmd::AddRepo { id, folder } => println!("{}", serde_json::to_string_pretty(&svc.add_repo(&Config::load()?, &id, &folder)?)?),
        ItemCmd::Start { id, intent } => {
            let started = match intent {
                Some(intent) => svc.start_with(&Config::load()?, &id, intent, &CliSessionStarter, &CliSessionStarter)?,
                None => svc.start(&Config::load()?, &id, &CliSessionStarter)?,
            };
            println!("{}", serde_json::to_string_pretty(&started)?);
        }
        ItemCmd::Place { id, create } => println!("{}", serde_json::to_string_pretty(&svc.place(&Config::load()?, &id, create)?)?),
        ItemCmd::Activity { id, limit, json } => {
            let activity = svc.activity(&id, limit)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&activity)?);
            } else {
                for a in activity {
                    println!("{}\t{}\t#{}\t{}\t{}\t{}{}", a.occurred_at, a.kind, a.number.unwrap_or_default(), a.author.or(a.name).unwrap_or_default(), a.state.unwrap_or_default(), a.body.lines().next().unwrap_or_default().chars().take(80).collect::<String>(), if a.needs_attention { "\t(needs attention)" } else { "" });
                }
            }
        }
        ItemCmd::Checks { id } => println!("{}", serde_json::to_string_pretty(&svc.checks(&id)?)?),
        ItemCmd::Seen { id } => svc.mark_seen(&id)?,
        ItemCmd::Cleanup { id, force } => println!("{}", serde_json::to_string_pretty(&svc.cleanup(&Config::load()?, &id, force)?)?),
        ItemCmd::Adopt { id, session } => println!("{}", svc.promote(&session, "", Some(&id))?.id),
        ItemCmd::List { archived } => {
            for item in if archived { svc.list_archived()? } else { svc.list()? } {
                let place = match (&item.repo, item.number) {
                    (Some(repo), Some(n)) => format!("{repo}#{n}"),
                    _ => "-".to_owned(),
                };
                println!("{}\t{}\t{}\t{}\t{}\t{}{}{}", item.id, item.status, item.kind.map(|k| k.to_string()).unwrap_or_else(|| "project".into()), place, item.head_ref.as_deref().unwrap_or("-"), item.title, if item.needs_attention { "\t(needs you)" } else { "" }, item.parent_id.as_ref().map(|p| format!("\t(in {p})")).unwrap_or_default());
            }
        }
        ItemCmd::Archive { id } => println!("{}", serde_json::to_string_pretty(&svc.finish(&Config::load()?, &id)?)?),
        ItemCmd::Unarchive { id } => ArchiveService::new(db).unarchive(Archivable::WorkItem, &id)?,
        ItemCmd::Remove { id } => svc.remove(&id)?,
        ItemCmd::Graph { session, project, url, repo, branch, path, depth, json } => {
            use crate::work_graph::Anchor;
            let anchor = match (session, project, url, repo.zip(branch), path) {
                (Some(id), ..) => Anchor::Session(id),
                (_, Some(id), ..) => Anchor::Project(id),
                (_, _, Some(url), ..) => Anchor::Url(url),
                (_, _, _, Some((repo, branch)), _) => Anchor::Branch { repo, branch },
                (.., Some(path)) => Anchor::Path(path),
                _ => bail!("name one of --session, --project, --url, --repo with --branch, --path"),
            };
            let graph = crate::work_graph::WorkGraphService::new(db, cockpit_core::paths::scratch()).graph(&anchor, depth)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&graph)?);
            } else {
                let home = graph.home.as_ref().map(|h| format!("{}:{}", h.kind, h.id)).unwrap_or_else(|| "none".into());
                println!("{}:{}  home {home}", graph.anchor.kind, graph.anchor.id);
                for n in &graph.nodes {
                    println!("  {}:{}  {}  {}", n.key.kind, n.key.id, n.state.as_deref().unwrap_or("-"), n.title);
                }
                for e in &graph.edges {
                    println!("  {}:{} -{}({})-> {}:{}  {}", e.from.kind, e.from.id, e.relation, e.source, e.to.kind, e.to.id, e.at.as_deref().unwrap_or(""));
                }
                for a in &graph.ambiguities {
                    println!("  ! {}: {}", a.kind, a.rule);
                }
            }
        }
        ItemCmd::Rows { include_done, json } => {
            let rows = crate::work_graph::WorkGraphService::new(db, cockpit_core::paths::scratch()).row_list(include_done)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rows)?);
            } else {
                for r in rows {
                    let prs = r.prs.iter().map(|p| p.id.as_str()).collect::<Vec<_>>().join(", ");
                    let tickets = r.tickets.iter().map(|t| t.identifier.as_deref().unwrap_or(&t.title)).collect::<Vec<_>>().join(", ");
                    println!("{}:{}  {}  {}  chats {}  prs [{prs}]  tickets [{tickets}]", r.key.kind, r.key.id, if r.live { "live" } else { "done" }, r.title, r.sessions.len());
                }
            }
        }
        ItemCmd::Relate { session, project, url, json } => print_edge(&crate::work_graph::WorkGraphService::new(db, cockpit_core::paths::scratch()).link(&crate::work_graph::LinkPair::from_ends(session, project, url)?)?, json)?,
        ItemCmd::Unlink { session, project, url, json } => print_edge(&crate::work_graph::WorkGraphService::new(db, cockpit_core::paths::scratch()).unlink(&crate::work_graph::LinkPair::from_ends(session, project, url)?)?, json)?,
    }
    Ok(())
}

pub fn run(db: &Db, cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::Item { cmd } => item_cmd(db, cmd),
        Cmd::Repo { cmd } => {
            let repos = RepoService::new(db);
            match cmd {
                RepoCmd::Add { folder } => println!("{}", serde_json::to_string_pretty(&repos.add(&std::path::absolute(&folder)?)?)?),
                RepoCmd::List { json } => {
                    repos.import_config(&Config::load()?)?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&repos.list()?)?);
                    } else {
                        for r in repos.list()? {
                            println!("{}\t{}\topen={}\tsynced={}\t{}", r.repo, r.path.as_deref().unwrap_or("(no folder)"), r.open_items, r.last_ok_at.as_deref().unwrap_or("never"), r.last_error.as_deref().unwrap_or("ok"));
                        }
                    }
                }
                RepoCmd::Remove { repo } => repos.remove(&repo)?,
            }
            Ok(())
        }
        Cmd::CatchUp { since, json } => {
            let report = CatchUpService::new(db).catch_up(since.as_deref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
                return Ok(());
            }
            println!("since {}: {} thing(s), {} waiting for you", report.since, report.total, report.needs_you);
            let print = |entries: &[crate::catchup::CatchUpEntry]| {
                for e in entries {
                    println!("  {}{}\t{}\t{}", if e.needs_you { "! " } else { "  " }, e.kind, e.title, e.summary.as_deref().unwrap_or_default());
                }
            };
            for group in report.projects.iter().chain(std::iter::once(&report.loose)).filter(|g| !g.entries.is_empty()) {
                println!("{}", group.title);
                print(&group.entries);
            }
            if !report.other.is_empty() {
                println!("Other");
                print(&report.other);
            }
            Ok(())
        }
        Cmd::MarkSeen => {
            println!("{}", CatchUpService::new(db).mark_seen()?);
            Ok(())
        }
        Cmd::Workflow { cmd } => workflow_cmd(db, cmd),
        Cmd::Github { cmd } => github_cmd(db, cmd),
        Cmd::Workspace { cmd } => workspace_cmd(db, cmd),
        Cmd::Review { cmd } => crate::rrw_cli::review(db, cmd),
        Cmd::Wiki { cmd } => crate::rrw_cli::wiki(db, cmd),
    }
}
