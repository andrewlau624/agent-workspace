use crate::work_items::ProjectResource;
use cockpit_core::artifacts::Artifact;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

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
    /// When it last changed on the service (RFC 3339), if the service said.
    #[serde(default)]
    pub updated_at: Option<String>,
    /// Linear: the cycle it is planned in, and where that cycle stands now.
    #[serde(default)]
    pub cycle: Option<LinearCycle>,
    #[serde(default)]
    pub cycle_phase: Option<CyclePhase>,
    /// Nothing changed on it for `STALE_AFTER_DAYS`, and it is not in the current cycle: Home folds it under "Older".
    #[serde(default)]
    pub stale: bool,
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
    /// RFC 3339, normalized by `clean`.
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub cycle: Option<LinearCycle>,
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

/// The Linear cycle an issue is planned in. Times are RFC 3339 in UTC (normalized by `clean`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LinearCycle {
    pub number: i64,
    #[serde(default)]
    pub name: Option<String>,
    pub starts_at: String,
    pub ends_at: String,
}

cockpit_core::text_enum!(
    /// Where a cycle stands at a moment: `Current` while `starts_at <= now < ends_at`.
    CyclePhase { Current, Upcoming, Past }
);

cockpit_core::text_enum!(
    /// The user's Linear connector as the last connector check found it (`cockpit_agents::connectors`, read by the app).
    /// `Ready`: one is connected. `NeedsAuth` / `Failed`: every Linear connector is in that state (`connector` names one).
    /// `Missing`: the check found no Linear connector. `Unchecked`: no check yet, or one that could not tell (not
    /// checked, pending): the read runs and its own answer says whether Linear was there.
    LinearConnectorState { Ready, NeedsAuth, Failed, Missing, Unchecked }
);

/// What a Linear read checks before it spends a run.
#[derive(Debug, Clone, PartialEq)]
pub struct LinearReadiness {
    pub state: LinearConnectorState,
    /// The connector's name as the Claude CLI knows it, when there is one.
    pub connector: Option<String>,
}

/// Where the connector check comes from: the app's cached `claude mcp list` (the ops crate does not read the agents
/// crate's cache itself). Tests give a fixed one.
pub trait LinearConnector: Send + Sync {
    fn readiness(&self) -> LinearReadiness;
}

/// A fixed answer (tests, and callers that never read Linear).
pub struct KnownLinear(pub LinearReadiness);

impl LinearConnector for KnownLinear {
    fn readiness(&self) -> LinearReadiness {
        self.0.clone()
    }
}
