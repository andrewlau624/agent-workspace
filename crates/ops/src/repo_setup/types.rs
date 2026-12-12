use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

cockpit_core::text_enum!(
    /// What the app does with a step of a recipe. `Run`: runs it in each new worktree of the repo, before anyone
    /// needs it (install dependencies). `Tell`: does not run it; a session working in the repo is told it at start
    /// (how to test or lint, a note).
    SetupStepKind { Run, Tell }
);

cockpit_core::text_enum!(
    /// Where the `Run` steps of a recipe stand in one worktree. `Partial`: some steps worked and some failed.
    SetupState { Pending, Running, Ok, Failed, Partial }
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupStep {
    pub kind: SetupStepKind,
    /// `Run`: a shell command, run in the worktree's folder. `Tell`: a line for the agent.
    pub text: String,
}

/// A repo's recipe, its steps in order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoSetup {
    /// As `Workspace::repo` names it: `owner/name`, else the clone's folder name.
    pub repo: String,
    pub steps: Vec<SetupStep>,
}

impl RepoSetup {
    pub fn of_kind(&self, kind: SetupStepKind) -> impl Iterator<Item = &str> {
        self.steps.iter().filter(move |s| s.kind == kind).map(|s| s.text.as_str())
    }
}

/// The run of a recipe's `Run` steps in one worktree the app made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeSetup {
    pub workspace_id: String,
    pub repo: String,
    pub path: String,
    /// The project the worktree belongs to, if any: a failed setup is news there.
    pub work_item_id: Option<String>,
    pub state: SetupState,
    /// The last part of what the steps printed, each step headed by `$ <command>` and ended by its exit.
    pub output: String,
    pub queued_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}
