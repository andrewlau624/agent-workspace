//! Workspaces/worktrees, terminals, GitHub polling, scheduler, workflows, notifications.
pub mod cli;

use anyhow::Result;
use cockpit_core::db::Migration;
use cockpit_core::hook::HookEvent;
use cockpit_core::Db;

/// This crate's own tables. Add `migrations/NNN_name.sql` files and list them here.
pub const MIGRATIONS: &[Migration] = &[];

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
