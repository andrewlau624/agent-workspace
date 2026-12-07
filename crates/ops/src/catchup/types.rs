use cockpit_core::nav::NavTarget;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

cockpit_core::text_enum!(CatchUpKind {
    SessionFinished, SessionBlocked, SessionFailed, Artifact,
    ReviewComment, Review, BotReview, Comment, ReviewRequested, CiFailed, CiPassed, PrMerged, PrClosed,
    WorkflowSucceeded, WorkflowFailed, LearningApplied
});

/// The pull request or issue a GitHub entry is about.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ItemRef {
    pub work_item_id: String,
    pub repo: Option<String>,
    pub number: Option<i64>,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CatchUpEntry {
    pub kind: CatchUpKind,
    pub at: String,
    /// What it is about: the session's name, the artifact's title, the check's name, ...
    pub title: String,
    /// One or two lines: a session's result, a comment's first lines, a run's error.
    pub summary: Option<String>,
    /// Where to go for it.
    pub target: NavTarget,
    /// Blocked sessions: the open inbox item to answer (`inbox_answer`) without going there.
    pub inbox_item_id: Option<String>,
    pub session_id: Option<String>,
    /// GitHub entries: which pull request or issue.
    pub item: Option<ItemRef>,
    /// It waits for the user.
    pub needs_you: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CatchUpGroup {
    /// The project; `None` for the group of sessions that belong to no project.
    pub work_item_id: Option<String>,
    pub title: String,
    pub needs_you: bool,
    /// Entries that wait for the user first, then newest first.
    pub entries: Vec<CatchUpEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CatchUp {
    pub since: String,
    pub until: String,
    /// Projects with something to show; the ones that wait for the user first.
    pub projects: Vec<CatchUpGroup>,
    /// Sessions without a project (quick chats).
    pub loose: CatchUpGroup,
    /// Not about a project or a session: scheduled workflow runs, applied learnings.
    pub other: Vec<CatchUpEntry>,
    pub total: usize,
    pub needs_you: usize,
}
