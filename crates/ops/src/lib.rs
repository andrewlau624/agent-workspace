//! Workspaces/worktrees, work items, terminals, GitHub polling, scheduler, workflows, notifications.
pub mod attention;
pub mod catchup;
pub mod chat_tidy;
pub mod cli;
pub mod config;
pub mod exec;
pub mod github;
pub mod headless;
pub mod notify;
pub mod places;
pub mod project_sources;
pub mod repo_setup;
pub mod repos;
pub mod retention;
pub mod scheduler;
pub mod terminals;
pub mod workflows;
pub mod work_items;
pub mod work_graph;
pub mod workspaces;
pub mod reviews;
pub mod rrw_cli;
pub mod wiki;

use anyhow::Result;
use cockpit_core::db::Migration;
use cockpit_core::hook::HookEvent;
use cockpit_core::Db;

/// This crate's own tables. Add `migrations/NNN_name.sql` files and list them here.
pub const MIGRATIONS: &[Migration] = &[Migration { version: 1, sql: include_str!("../migrations/001_ops.sql") }, Migration { version: 2, sql: include_str!("../migrations/002_github_flow.sql") }, Migration { version: 3, sql: include_str!("../migrations/003_automations.sql") }, Migration { version: 4, sql: include_str!("../migrations/004_connector_triggers.sql") }, Migration { version: 5, sql: include_str!("../migrations/005_followed_repos.sql") }, Migration { version: 6, sql: include_str!("../migrations/006_session_tickets.sql") }, Migration { version: 7, sql: include_str!("../migrations/007_pr_mergeability.sql") }, Migration { version: 8, sql: include_str!("../migrations/008_terminal_commands.sql") }, Migration { version: 9, sql: include_str!("../migrations/009_repo_setup.sql") }, Migration { version: 10, sql: include_str!("../migrations/010_automation_events.sql") }, Migration { version: 11, sql: include_str!("../migrations/011_check_outcomes.sql") }, Migration { version: 12, sql: include_str!("../migrations/012_github_events_by_item.sql") }, Migration { version: 13, sql: include_str!("../migrations/013_pause_kind.sql") }];

/// Applies this crate's migrations. Called once per process by every entrypoint.
pub fn init(db: &Db) -> Result<()> {
    db.migrate(NAMESPACE, MIGRATIONS)?;
    db.migrate(RRW_NAMESPACE, RRW_MIGRATIONS)
}

/// Called by `cockpit hook` for every harness hook event, after the event is stored and the
/// session row is updated. Return text to add to the model's context (only honoured for
/// events that support it), or `None`. Must be fast: it runs inside the user's session.
pub fn on_hook(_db: &Db, _event: &HookEvent) -> Result<Option<String>> {
    Ok(None)
}

const NAMESPACE: &str = "ops";

/// Reviews and wiki keep their own migration namespace, so their versions never collide with `ops`.
const RRW_NAMESPACE: &str = "ops_rrw";
const RRW_MIGRATIONS: &[Migration] = &[Migration { version: 1, sql: include_str!("../migrations/rrw/001_init.sql") }, Migration { version: 2, sql: include_str!("../migrations/rrw/002_project_wiki.sql") }, Migration { version: 3, sql: include_str!("../migrations/rrw/003_drop_recordings.sql") }];

#[cfg(test)]
#[test]
fn migration_versions_are_contiguous() {
    cockpit_core::db::check_contiguous(NAMESPACE, MIGRATIONS).unwrap();
    cockpit_core::db::check_contiguous(RRW_NAMESPACE, RRW_MIGRATIONS).unwrap();
}

#[cfg(test)]
#[test]
fn migration_11_keeps_the_check_rows_already_stored_and_judges_them_by_their_conclusion() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("cockpit.db")).unwrap();
    db.migrate(NAMESPACE, &MIGRATIONS[..10]).unwrap();
    let conn = db.conn().unwrap();
    // Rows of a pull request that has since closed stay too; a pull request has no work item row needed to keep them.
    conn.execute(
        "INSERT INTO pr_checks (work_item_id, name, status, conclusion, failed, url) VALUES
           ('open', 'test', 'completed', 'failure', 1, 'u1'), ('open', 'lint', 'completed', 'success', 0, NULL), ('open', 'e2e', 'completed', 'cancelled', 0, NULL),
           ('open', 'deploy', 'in_progress', '', 0, NULL), ('closed', 'build', 'completed', 'skipped', 0, NULL), ('closed', 'odd', 'completed', 'surprise', 0, NULL)",
        [],
    )
    .unwrap();
    drop(conn);
    db.migrate(NAMESPACE, MIGRATIONS).unwrap();
    let rows: Vec<(String, String, String, String, bool)> = db
        .conn()
        .unwrap()
        .prepare("SELECT work_item_id, source, name, outcome, failed FROM pr_checks ORDER BY work_item_id, name")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let row = |item: &str, name: &str, outcome: &str, failed: bool| (item.to_owned(), "check_run".to_owned(), name.to_owned(), outcome.to_owned(), failed);
    assert_eq!(
        rows,
        [row("closed", "build", "skipped", false), row("closed", "odd", "unrecognized", false), row("open", "deploy", "running", false), row("open", "e2e", "cancelled", false), row("open", "lint", "passed", false), row("open", "test", "failed", true)]
    );
}

#[cfg(test)]
pub(crate) fn test_db() -> (tempfile::TempDir, Db) {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("cockpit.db")).unwrap();
    init(&db).unwrap();
    (dir, db)
}

/// Where a session came from when the owner did not type it (`session_source`).
pub mod sources;
