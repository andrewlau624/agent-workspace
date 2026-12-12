//! Ops' side of starting a session: the project facts (`ProjectContext`) and child worktrees
//! (`Worktrees`) the agents crate's launcher reaches through core's traits. The app and the CLI
//! hand a `ProjectHost` to it.
use super::service::WorkItemService;
use crate::config::Config;
use crate::exec;
use crate::repo_setup::RepoSetupService;
use crate::workspaces::{CreateWorktree, WorkspaceService};
use anyhow::{Context, Result};
use cockpit_core::project::{ProjectContext, SessionBrief, SessionPlace, Worktree, Worktrees};
use cockpit_core::Db;
use std::path::Path;
use std::process::Command;

pub struct ProjectHost {
    db: Db,
    /// `None`: the user's config file, read at each call (it may change while the app runs).
    config: Option<Config>,
}

impl ProjectHost {
    pub fn new(db: Db) -> Self {
        ProjectHost { db, config: None }
    }

    /// With a fixed config (tests).
    pub fn with_config(db: Db, config: Config) -> Self {
        ProjectHost { db, config: Some(config) }
    }

    fn config(&self) -> Result<Config> {
        match &self.config {
            Some(config) => Ok(config.clone()),
            None => Config::load(),
        }
    }
}

impl ProjectContext for ProjectHost {
    fn place(&self, project_id: &str, create: bool) -> Result<SessionPlace> {
        WorkItemService::new(&self.db).place(&self.config()?, project_id, create)
    }

    fn workspace(&self, workspace_id: &str) -> Result<SessionPlace> {
        let workspace = WorkspaceService::new(&self.db, self.config()?.worktree_root()).get(workspace_id)?.with_context(|| format!("no workspace {workspace_id}"))?;
        Ok(SessionPlace { cwd: workspace.path, workspace_id: Some(workspace.id), repo: workspace.repo, branch: workspace.branch, ..Default::default() })
    }

    fn brief(&self, project_id: &str, place: &SessionPlace) -> Result<SessionBrief> {
        WorkItemService::new(&self.db).session_brief(project_id, place)
    }

    fn repo_notes(&self, cwd: &Path, place: &SessionPlace) -> Result<Option<String>> {
        let repo = match &place.repo {
            Some(repo) => repo.clone(),
            None => {
                // A folder outside git has no repo, so no recipe: not a failure.
                let top = exec::run(Command::new("git").arg("-C").arg(cwd).args(["rev-parse", "--show-toplevel"]), None)?;
                if !top.success() {
                    return Ok(None);
                }
                WorkspaceService::repo_label(Path::new(top.stdout.trim()))
            }
        };
        let lines = RepoSetupService::new(&self.db).brief_lines(&[(repo, place.workspace_id.clone())])?;
        Ok((!lines.is_empty()).then(|| lines.join("\n")))
    }
}

impl Worktrees for ProjectHost {
    fn create(&self, repo_path: &Path, branch: &str, base: &str) -> Result<Worktree> {
        // No work item on the workspace: a child's worktree must not become its project's own worktree.
        let ws = WorkspaceService::new(&self.db, self.config()?.worktree_root()).create(&CreateWorktree { repo_path: repo_path.to_owned(), branch: Some(branch.to_owned()), base: Some(base.to_owned()), ..Default::default() })?;
        Ok(Worktree { path: ws.path.context("the worktree has no path")?, branch: ws.branch.unwrap_or_else(|| branch.to_owned()), workspace_id: ws.id })
    }

    fn remove(&self, workspace_id: &str, force: bool) -> Result<()> {
        WorkspaceService::new(&self.db, self.config()?.worktree_root()).remove(workspace_id, force).map(drop)
    }
}
