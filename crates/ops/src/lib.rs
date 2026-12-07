//! Workspaces/worktrees, work items, terminals, GitHub polling, scheduler, workflows, notifications.
pub mod catchup;
pub mod cli;
pub mod config;
pub mod exec;
pub mod github;
pub mod notify;
pub mod repos;
pub mod scheduler;
pub mod terminals;
pub mod workflows;
pub mod work_items;
pub mod workspaces;

use anyhow::Result;
use cockpit_core::db::Migration;
use cockpit_core::hook::HookEvent;
use cockpit_core::Db;

/// This crate's own tables. Add `migrations/NNN_name.sql` files and list them here.
pub const MIGRATIONS: &[Migration] = &[Migration { version: 1, sql: include_str!("../migrations/001_ops.sql") }, Migration { version: 2, sql: include_str!("../migrations/002_github_flow.sql") }, Migration { version: 3, sql: include_str!("../migrations/003_automations.sql") }, Migration { version: 4, sql: include_str!("../migrations/004_connector_triggers.sql") }];

/// Applies this crate's migrations. Called once per process by every entrypoint.
pub fn init(db: &Db) -> Result<()> {
    db.migrate(NAMESPACE, MIGRATIONS)
}

/// Called by `cockpit hook` for every harness hook event, after the event is stored and the
/// session row is updated. Return text to add to the model's context (only honoured for
/// events that support it), or `None`. Must be fast: it runs inside the user's session.
pub fn on_hook(_db: &Db, _event: &HookEvent) -> Result<Option<String>> {
    Ok(None)
}

const NAMESPACE: &str = "ops";

#[cfg(test)]
pub(crate) fn test_db() -> (tempfile::TempDir, Db) {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("cockpit.db")).unwrap();
    init(&db).unwrap();
    (dir, db)
}

/// Where a session came from when the owner did not type it (`session_source`).
pub mod sources;
