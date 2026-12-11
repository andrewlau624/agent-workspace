//! Agent adapters (Claude Code, OpenCode, Codex), transcripts, the app's MCP server.
//!
//! The Tauri app calls `service::AgentService`; everything else is behind it.
pub mod adapter;
pub mod changes;
pub mod check_watch;
pub mod claude;
pub mod codex;
pub mod cli;
pub mod compose;
pub mod inspect;
pub mod lifecycle;
pub mod live;
pub mod mcp;
pub mod opencode;
pub mod routing;
pub mod service;
pub mod session_pr;
pub mod timing;
pub mod types;

pub use adapter::AgentAdapter;
pub use service::AgentService;

use anyhow::Result;
use cockpit_core::db::Migration;
use cockpit_core::hook::HookEvent;
use cockpit_core::Db;

/// This crate's own tables. Add `migrations/NNN_name.sql` files and list them here.
/// (Sessions, inbox items and artifacts live in core's tables.)
pub const MIGRATIONS: &[Migration] = &[
    Migration { version: 1, sql: include_str!("../migrations/001_session_settings.sql") },
    Migration { version: 2, sql: include_str!("../migrations/002_parity.sql") },
    Migration { version: 3, sql: include_str!("../migrations/003_profiles_connectors_children.sql") },
    Migration { version: 4, sql: include_str!("../migrations/004_connector_controls.sql") },
    Migration { version: 5, sql: include_str!("../migrations/005_child_runtime.sql") },
    Migration { version: 6, sql: include_str!("../migrations/006_session_launches.sql") },
    Migration { version: 7, sql: include_str!("../migrations/007_profile_subagents.sql") },
    Migration { version: 8, sql: include_str!("../migrations/008_routing.sql") },
    Migration { version: 9, sql: include_str!("../migrations/009_timing.sql") },
    Migration { version: 10, sql: include_str!("../migrations/010_check_watches.sql") },
    Migration { version: 11, sql: include_str!("../migrations/011_session_pr_scans.sql") },
];

/// Applies this crate's migrations. Called once per process by every entrypoint.
pub fn init(db: &Db) -> Result<()> {
    db.migrate(NAMESPACE, MIGRATIONS)?;
    // Artifacts older versions wrote into `<cwd>/.cockpit/artifacts/` move under the cockpit home.
    // One indexed-free SELECT when there is nothing to move; a failure must not stop the entrypoint.
    if let Err(e) = cockpit_core::artifacts::ArtifactService::open(db).relocate_legacy() {
        db.log_error("agents.artifacts.relocate", &format!("{e:#}"));
    }
    profiles::ProfileService::new(db).seed()?;
    launch::store::backfill(db)?;
    Ok(())
}

/// Called by `cockpit hook` for every harness hook event, after the event is stored and the
/// session row is updated. Turns "needs you" notifications and permission requests of terminal
/// sessions into inbox items and clears them when the session works again (see `claude::hooks`).
/// The returned text, when any, is a `PermissionRequest` decision for Claude Code to read on stdout.
pub fn on_hook(db: &Db, event: &HookEvent) -> Result<Option<String>> {
    claude::hooks::on_hook(db, event)
}
const NAMESPACE: &str = "agents";

#[cfg(test)]
#[test]
fn migration_versions_are_contiguous() {
    cockpit_core::db::check_contiguous(NAMESPACE, MIGRATIONS).unwrap();
}

pub mod children;
pub mod connectors;
pub mod launch;
pub mod profiles;
