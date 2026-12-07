use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

cockpit_core::text_enum!(
    /// `Empty`: never generated. `Generating`: a run is writing pages. `Failed`: the last run wrote nothing.
    WikiStatus { Empty, Generating, Ready, Failed }
);

/// Most pages one repository's wiki may have.
pub const MAX_PAGES: u32 = 30;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WikiPage {
    /// The repository: the absolute path of its main checkout (all its worktrees share one wiki).
    pub repo_key: String,
    pub slug: String,
    pub title: String,
    pub parent_slug: Option<String>,
    pub position: i64,
    /// What the page is for, from the plan.
    pub purpose: String,
    /// Markdown; diagrams are ```mermaid blocks. Empty until the page was written.
    pub markdown: String,
    /// Repo-relative files and folders (ending in `/`) the page was written from.
    pub sources: Vec<String>,
    /// The commit the page was written at.
    pub commit_sha: Option<String>,
    pub updated_at: Option<String>,
    /// A source changed since `commit_sha`, or the page was never written.
    pub stale: bool,
}

/// A page in the tree, without its body.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WikiNode {
    pub slug: String,
    pub title: String,
    pub stale: bool,
    pub updated_at: Option<String>,
    pub children: Vec<WikiNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WikiState {
    pub repo_key: String,
    pub folder: String,
    pub status: WikiStatus,
    /// The commit of the last generate or refresh, and when that was.
    pub commit_sha: Option<String>,
    pub synced_at: Option<String>,
    /// The checkout's commit now.
    pub head_sha: Option<String>,
    /// At least one page is stale against `head_sha`.
    pub stale: bool,
    pub stale_pages: Vec<String>,
    pub page_count: i64,
    pub error: Option<String>,
    /// Everything spent on this wiki so far.
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct WikiRequest {
    /// Any folder inside the repository.
    pub folder: String,
    /// Plan the wiki again and rewrite every page. Default: only stale pages are rewritten.
    #[serde(default)]
    pub full: bool,
    /// Most pages to plan (default and ceiling 30).
    #[serde(default)]
    pub max_pages: Option<u32>,
    /// Model for the plan and the page drafts (default `haiku`).
    #[serde(default)]
    pub model: Option<String>,
    /// USD this run may spend (default 3.00).
    #[serde(default)]
    pub max_cost: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WikiReport {
    pub state: WikiState,
    /// Slugs written in this run, and slugs left as they were.
    pub written: Vec<String>,
    pub kept: Vec<String>,
    /// Slugs that should have been written and were not (budget, model error), with the reason.
    pub failed: Vec<String>,
    pub cost_usd: f64,
}

/// Sent on `cockpit://wiki-progress` while a run writes pages.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WikiProgress {
    pub repo_key: String,
    /// `planning`, `writing`, `finished`.
    pub phase: String,
    /// "Planning", "Writing 3/12", "Wiki up to date".
    pub label: String,
    pub done: i64,
    pub total: i64,
    /// The page just written.
    pub slug: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WikiCitation {
    /// A wiki page of this repository, and/or a repo-relative file.
    pub page: Option<String>,
    pub title: Option<String>,
    pub file: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WikiAnswer {
    pub answer: String,
    pub citations: Vec<WikiCitation>,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WikiHit {
    pub repo_key: String,
    pub slug: String,
    pub title: String,
    /// The passage of the page that matched.
    pub excerpt: String,
    pub score: f64,
}
