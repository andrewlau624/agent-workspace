//! Agent adapters (Claude Code, OpenCode), transcripts, the app's MCP server.
//!
//! The Tauri app calls `service::AgentService`; everything else is behind it.
pub mod adapter;
pub mod claude;
pub mod cli;
pub mod mcp;
pub mod opencode;
pub mod service;
pub mod types;

pub use adapter::AgentAdapter;
pub use service::AgentService;

use anyhow::Result;
use cockpit_core::db::Migration;
use cockpit_core::hook::HookEvent;
use cockpit_core::Db;

/// This crate's own tables. Add `migrations/NNN_name.sql` files and list them here.
/// (None so far: sessions, inbox items and artifacts live in core's tables.)
pub const MIGRATIONS: &[Migration] = &[];

/// Applies this crate's migrations. Called once per process by every entrypoint.
pub fn init(db: &Db) -> Result<()> {
    db.migrate(NAMESPACE, MIGRATIONS)
}

/// Called by `cockpit hook` for every harness hook event, after the event is stored and the
/// session row is updated. Turns "needs you" notifications and permission requests of terminal
/// sessions into inbox items and clears them when the session works again (see `claude::hooks`).
/// The returned text, when any, is a `PermissionRequest` decision for Claude Code to read on stdout.
pub fn on_hook(db: &Db, event: &HookEvent) -> Result<Option<String>> {
    claude::hooks::on_hook(db, event)
}
const NAMESPACE: &str = "agents";
