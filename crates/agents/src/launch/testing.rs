//! A `ProjectContext` from fixed data, for tests of this crate and of its callers that have no ops
//! crate at hand. The brief names the project and where the session runs, so a test can see both.
use anyhow::{Context, Result};
use cockpit_core::project::{ProjectContext, SessionBrief, SessionPlace, Worktree, Worktrees};
use std::path::Path;
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, Default)]
pub struct FixedProjects {
    /// By project id.
    pub places: HashMap<String, SessionPlace>,
    /// By workspace id.
    pub workspaces: HashMap<String, SessionPlace>,
}

impl ProjectContext for FixedProjects {
    fn place(&self, project_id: &str, _create: bool) -> Result<SessionPlace> {
        self.places.get(project_id).cloned().with_context(|| format!("no project {project_id}"))
    }

    fn workspace(&self, workspace_id: &str) -> Result<SessionPlace> {
        self.workspaces.get(workspace_id).cloned().with_context(|| format!("no workspace {workspace_id}"))
    }

    fn brief(&self, project_id: &str, place: &SessionPlace) -> Result<SessionBrief> {
        let text = format!("Project {project_id}. You are in {}. Also: {}.", place.cwd.as_deref().unwrap_or("a scratch folder"), place.additional_dirs.join(", "));
        Ok(SessionBrief { text, env: BTreeMap::from([("COCKPIT_WORK_ITEM_ID".to_owned(), project_id.to_owned())]) })
    }

    fn repo_notes(&self, _cwd: &Path, place: &SessionPlace) -> Result<Option<String>> {
        Ok(place.repo.as_ref().map(|repo| format!("Notes for {repo}.")))
    }
}

/// No worktrees: a test that reaches them fails saying so.
impl Worktrees for FixedProjects {
    fn create(&self, repo_path: &Path, _branch: &str, _base: &str) -> Result<Worktree> {
        anyhow::bail!("no worktrees in this test (asked for one of {})", repo_path.display())
    }

    fn remove(&self, workspace_id: &str, _force: bool) -> Result<()> {
        anyhow::bail!("no worktrees in this test (asked to remove {workspace_id})")
    }
}
