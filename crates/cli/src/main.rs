//! `cockpit` — the command-line entrypoint. Thin: every subcommand lives in its feature crate.
use anyhow::Result;
use clap::{Parser, Subcommand};
use cockpit_core::hook::HookEvent;
use cockpit_core::sessions::{SessionSeen, SessionService};
use cockpit_core::types::{Harness, SessionOrigin, SessionState};
use cockpit_core::Db;
use std::io::Read;

#[derive(Parser)]
#[command(name = "cockpit", version, about = "Agent Cockpit CLI")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Receive a harness hook event on stdin (registered in ~/.claude/settings.json).
    Hook {
        #[arg(long, default_value = "claude_code")]
        harness: Harness,
    },
    #[command(flatten)]
    Learn(cockpit_learn::cli::Cmd),
    #[command(flatten)]
    Insight(cockpit_insight::cli::Cmd),
    #[command(flatten)]
    Agents(cockpit_agents::cli::Cmd),
    #[command(flatten)]
    Ops(cockpit_ops::cli::Cmd),
}

fn open_db() -> Result<Db> {
    let db = Db::open_default()?;
    cockpit_learn::init(&db)?;
    cockpit_insight::init(&db)?;
    cockpit_agents::init(&db)?;
    cockpit_ops::init(&db)?;
    Ok(db)
}

/// Set by a crate on the `claude -p` children it spawns for its own model calls.
const INTERNAL_ENV: &[&str] = &[cockpit_ops::headless::INTERNAL_ENV, cockpit_learn::distill::CHILD_ENV, cockpit_insight::INTERNAL_ENV, cockpit_agents::connectors::service::INTERNAL_ENV];

/// The session state a hook event implies, if any.
fn state_for(event: &str) -> Option<SessionState> {
    match event {
        "SessionStart" | "Stop" => Some(SessionState::Idle),
        "UserPromptSubmit" | "PreToolUse" | "PostToolUse" => Some(SessionState::Working),
        "Notification" | "PermissionRequest" => Some(SessionState::Waiting),
        "SessionEnd" => Some(SessionState::Done),
        _ => None,
    }
}

/// A hook must never break the session it runs in: every failure is logged to the
/// `errors` table and the process still exits 0.
fn hook(harness: Harness) -> Result<()> {
    // Model calls cockpit itself makes (distill, summarize) run `claude -p`, which fires these
    // same hooks. Those child sessions are not the user's work: record nothing.
    if INTERNAL_ENV.iter().any(|k| std::env::var_os(k).is_some()) {
        return Ok(());
    }
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    let db = open_db()?;
    let event = match HookEvent::parse(harness, &input) {
        Ok(e) => e,
        Err(e) => {
            db.log_error("hook.parse", &format!("{e:#}"));
            return Ok(());
        }
    };
    if let Err(e) = event.store(&db) {
        db.log_error("hook.store", &format!("{e:#}"));
    }
    if let Some(state) = state_for(&event.name) {
        let origin = std::env::var("COCKPIT_ORIGIN").ok().and_then(|o| o.parse().ok()).unwrap_or(SessionOrigin::Terminal);
        let sessions = SessionService::new(&db);
        // The app reports the state of the sessions it hosts itself, from the SDK (a turn that ends with
        // background work running, a failed turn): a hook only records one it has no row for yet.
        let hosted = origin == SessionOrigin::App && matches!(sessions.get(&event.session_id), Ok(Some(_)));
        let seen = SessionSeen { id: &event.session_id, harness, origin, state, cwd: event.cwd.as_deref(), transcript_path: event.transcript_path.as_deref() };
        if let Err(e) = if hosted { Ok(()) } else { sessions.seen(&seen) } {
            db.log_error("hook.session", &format!("{e:#}"));
        }
    }
    type Handler = fn(&Db, &HookEvent) -> Result<Option<String>>;
    let handlers: [(&str, Handler); 4] = [
        ("learn", cockpit_learn::on_hook),
        ("insight", cockpit_insight::on_hook),
        ("agents", cockpit_agents::on_hook),
        ("ops", cockpit_ops::on_hook),
    ];
    for (name, handler) in handlers {
        match handler(&db, &event) {
            Ok(Some(context)) => println!("{context}"),
            Ok(None) => {}
            Err(e) => db.log_error(&format!("hook.{name}.{}", event.name), &format!("{e:#}")),
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Hook { harness } => {
            if let Err(e) = hook(harness) {
                eprintln!("cockpit hook: {e:#}");
            }
            Ok(())
        }
        Command::Learn(cmd) => {
            let db = open_db()?;
            // The learn crate reaches automations through core's trait; ops implements it.
            let automations = cockpit_ops::workflows::WorkflowHost::new(db.clone(), cockpit_core::paths::workflows_dir());
            let projects = cockpit_ops::work_items::ProjectHost::new(db.clone());
            cockpit_learn::cli::run(&db, cmd, &automations, &projects)
        }
        Command::Insight(cmd) => cockpit_insight::cli::run(&open_db()?, cmd),
        Command::Agents(cmd) => {
            let db = open_db()?;
            // The agents crate reaches projects and worktrees through core's traits; ops implements them.
            let ops = std::sync::Arc::new(cockpit_ops::work_items::ProjectHost::new(db.clone()));
            cockpit_agents::cli::run(&db, &cockpit_agents::cli::Host { project: ops.clone(), worktrees: ops }, cmd)
        }
        Command::Ops(cmd) => cockpit_ops::cli::run(&open_db()?, cmd),
    }
}
