//! Skill telemetry and the brag sheet.
pub mod brag;
pub mod cli;
pub mod gh;
pub mod model;
pub mod telemetry;
pub mod transcript;

use anyhow::Result;
use cockpit_core::db::Migration;
use cockpit_core::hook::HookEvent;
use cockpit_core::Db;
use std::path::PathBuf;

/// This crate's own tables. Add `migrations/NNN_name.sql` files and list them here.
pub const MIGRATIONS: &[Migration] = &[
    Migration { version: 1, sql: include_str!("../migrations/001_insight.sql") },
    Migration { version: 2, sql: include_str!("../migrations/002_brag_no_review.sql") },
    Migration { version: 3, sql: include_str!("../migrations/003_skill_pr_outcomes.sql") },
    Migration { version: 4, sql: include_str!("../migrations/004_pr_outcome_recheck.sql") },
];

/// Set on the `claude -p` child this crate spawns, so the hooks that child fires are ignored
/// here (otherwise every summary would enqueue a summary of itself).
pub const INTERNAL_ENV: &str = "COCKPIT_INSIGHT_INTERNAL";

/// Applies this crate's migrations. Called once per process by every entrypoint.
pub fn init(db: &Db) -> Result<()> {
    db.migrate(NAMESPACE, MIGRATIONS)
}

/// Claude Code's config directory: `$COCKPIT_CLAUDE_HOME` or `~/.claude`. Only ever read.
pub fn claude_home() -> PathBuf {
    match std::env::var_os("COCKPIT_CLAUDE_HOME") {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".claude"),
    }
}

/// Called by `cockpit hook` for every harness hook event, after the event is stored and the
/// session row is updated. Return text to add to the model's context (only honoured for
/// events that support it), or `None`. Must be fast: it runs inside the user's session.
pub fn on_hook(db: &Db, event: &HookEvent) -> Result<Option<String>> {
    if std::env::var_os(INTERNAL_ENV).is_some() {
        return Ok(None);
    }
    // Both run even if the first fails; the CLI logs the returned error.
    let telemetry = telemetry::TelemetryService::new(db, claude_home()).on_hook(event);
    let brag = brag::BragService::new(db).on_hook(event);
    telemetry?;
    brag?;
    Ok(None)
}
const NAMESPACE: &str = "insight";

#[cfg(test)]
#[test]
fn migration_versions_are_contiguous() {
    cockpit_core::db::check_contiguous(NAMESPACE, MIGRATIONS).unwrap();
}
