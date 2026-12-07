//! Child sessions: a session starts others, each in its own worktree (cockpit-agents `children`).
//! This is where the agents crate meets the ops crate: worktrees are ops' `WorkspaceService`.
//! A loop starts the children agents asked for through the `spawn_session` MCP tool (which only
//! queues them, after the user's decision card) and removes the worktrees of archived children.
use crate::agents::Agents;
use crate::commands::{shape, CmdResult};
use cockpit_agents::children::run::{self, Worktrees};
use cockpit_agents::children::types::{ChildSession, ChildSettings, ChildWorktree, NewChild, SessionLink};
use cockpit_agents::children::ChildService;
use cockpit_core::Db;
use cockpit_ops::config::Config;
use cockpit_ops::workspaces::{CreateWorktree, WorkspaceService};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tauri::{Manager, State};

/// How often queued children and archived children's worktrees are looked for (two indexed SELECTs).
const SWEEP_EVERY: Duration = Duration::from_secs(2);

struct OpsWorktrees(Db);

impl Worktrees for OpsWorktrees {
    fn create(&self, repo_path: &Path, branch: &str, base: &str) -> anyhow::Result<ChildWorktree> {
        // No work item on the workspace: a child's worktree must not become its project's own worktree.
        let ws = WorkspaceService::new(&self.0, Config::load()?.worktree_root()).create(&CreateWorktree { repo_path: repo_path.to_owned(), branch: Some(branch.to_owned()), base: Some(base.to_owned()), ..Default::default() })?;
        Ok(ChildWorktree { path: ws.path.ok_or_else(|| anyhow::anyhow!("the worktree has no path"))?, branch: ws.branch.unwrap_or_else(|| branch.to_owned()), workspace_id: ws.id })
    }

    fn remove(&self, workspace_id: &str, force: bool) -> anyhow::Result<()> {
        WorkspaceService::new(&self.0, Config::load()?.worktree_root()).remove(workspace_id, force).map(drop)
    }
}

fn worktrees(db: &Db) -> Arc<dyn Worktrees> {
    Arc::new(OpsWorktrees(db.clone()))
}

/// Starts the sweep. Called once from `lib.rs` setup, after `agents::init`.
pub fn init(app: &mut tauri::App, db: &Db) {
    let (agents, db) = (app.state::<Agents>().inner().clone(), db.clone());
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(SWEEP_EVERY).await;
            if let Err(e) = run::drain(&agents, &db, worktrees(&db)).await {
                db.log_error("app.children.drain", &format!("{e:#}"));
            }
            if let Err(e) = run::cleanup(&db, worktrees(&db)).await {
                db.log_error("app.children.cleanup", &format!("{e:#}"));
            }
        }
    });
}

/// Starts a child of `request.parent_session_id` now (the user asked: no decision card). Fails with
/// the limit in its message when the parent has no free slot.
#[tauri::command]
pub async fn child_spawn(db: State<'_, Db>, agents: State<'_, Agents>, request: NewChild) -> CmdResult<ChildSession> {
    shape(run::spawn_now(&agents, &db, worktrees(&db), &request).await)
}

/// A session's children, oldest first, each with its state and result.
#[tauri::command]
pub async fn children_list(db: State<'_, Db>, parent_session_id: String) -> CmdResult<Vec<ChildSession>> {
    shape(ChildService::new(&db).list(&parent_session_id))
}

/// The nesting (parent, children, fork or child) and the profile of every session that has either.
#[tauri::command]
pub async fn session_links(db: State<'_, Db>) -> CmdResult<Vec<SessionLink>> {
    shape(ChildService::new(&db).links())
}

/// Interrupts the children of a session that are at work; returns their session ids.
#[tauri::command]
pub async fn children_stop(db: State<'_, Db>, agents: State<'_, Agents>, parent_session_id: String) -> CmdResult<Vec<String>> {
    shape(run::stop_children(&agents, &db, &parent_session_id).await)
}

/// Removes a child's worktree now. Without `force` one with uncommitted work is refused and the reason kept on the child.
#[tauri::command]
pub async fn child_remove_worktree(db: State<'_, Db>, child_id: String, force: Option<bool>) -> CmdResult<ChildSession> {
    shape(run::remove_worktree(&db, worktrees(&db), &child_id, force.unwrap_or(false)).await)
}

#[tauri::command]
pub async fn children_settings(db: State<'_, Db>) -> CmdResult<ChildSettings> {
    shape(ChildService::new(&db).settings())
}

#[tauri::command]
pub async fn children_set_settings(db: State<'_, Db>, settings: ChildSettings) -> CmdResult<ChildSettings> {
    shape(ChildService::new(&db).set_settings(settings))
}
