use crate::work_items::ProjectResource;
use cockpit_core::artifacts::Artifact;
use serde::{Deserialize, Serialize};

/// An open item of the user's accounts that a project could link: a GitHub pull request or issue
/// they are involved in, or a Linear issue assigned to them.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SourceCandidate {
    /// `github` or `linear`.
    pub service: String,
    /// `pr` or `issue`.
    pub kind: String,
    pub title: String,
    pub url: String,
    /// What it is called for short: `#431` (with `repo`) or `ENG-12`.
    pub identifier: String,
    /// GitHub: `owner/name`.
    pub repo: Option<String>,
    /// As the service says it: `open`, `In Progress`, ...
    pub state: Option<String>,
    #[serde(default)]
    pub is_draft: bool,
}

/// A name and a description for a project, written from what it holds. Nothing is applied.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectIdentity {
    pub title: String,
    pub description: String,
    pub cost_usd: f64,
}

/// What "Links and artifacts" found and did.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LinksReport {
    /// Sources attached to the project by this run.
    pub added: Vec<ProjectResource>,
    /// Artifacts written by this run (a summary of a pull request that had none).
    pub artifacts: Vec<Artifact>,
    /// What could not be looked at, one plain sentence each ("Linear could not be read: ...").
    pub skipped: Vec<String>,
}

/// One Linear issue as read through the Linear connector.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LinearIssue {
    pub identifier: String,
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub state: Option<String>,
}

/// A Linear ticket of a chat outside projects (`ProjectSources::chat_tickets`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionTicket {
    pub session_id: String,
    /// `ENG-123`.
    pub identifier: String,
    pub url: String,
    pub title: String,
    pub state: Option<String>,
}
