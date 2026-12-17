//! /learn: capture corrections, distill, route, apply (small changes at once, big ones on request), undo, prune.
pub mod apply;
pub mod automation;
pub mod capture;
pub mod cli;
pub mod config;
pub mod distill;
pub mod evaluate;
pub mod route;
pub mod service;
pub mod store;
pub mod structure;
pub mod text;
pub mod types;

#[cfg(test)]
mod tests;

use anyhow::Result;
use cockpit_core::db::Migration;
use cockpit_core::hook::HookEvent;
use cockpit_core::Db;

/// This crate's own tables. Add `migrations/NNN_name.sql` files and list them here.
pub const MIGRATIONS: &[Migration] = &[Migration { version: 1, sql: include_str!("../migrations/001_learn.sql") }, Migration { version: 2, sql: include_str!("../migrations/002_no_inbox.sql") }, Migration { version: 3, sql: include_str!("../migrations/003_legacy_hookify.sql") }];

/// Applies this crate's migrations. Called once per process by every entrypoint.
pub fn init(db: &Db) -> Result<()> {
    db.migrate(NAMESPACE, MIGRATIONS)
}

/// Called by `cockpit hook` for every harness hook event, after the event is stored and the
/// session row is updated. On `UserPromptSubmit` a prompt that reads like a correction of the
/// previous turn is queued for `cockpit learn process`; nothing is added to the model's context
/// and no model is called.
pub fn on_hook(db: &Db, event: &HookEvent) -> Result<Option<String>> {
    if event.name != "UserPromptSubmit" {
        return Ok(None);
    }
    service::LearnService::new(db, config::Paths::from_env()?).capture_hook(event)?;
    Ok(None)
}
const NAMESPACE: &str = "learn";

#[cfg(test)]
#[test]
fn migration_versions_are_contiguous() {
    cockpit_core::db::check_contiguous(NAMESPACE, MIGRATIONS).unwrap();
}
