use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use strum::{Display, EnumString};

cockpit_core::text_enum!(
    /// `Empty`: never generated. `Generating`: a run is writing pages. `Failed`: the last run wrote nothing.
    WikiStatus { Empty, Generating, Ready, Failed }
);
cockpit_core::text_enum!(
    /// What a wiki is written from: a repo or folder of the project, one of its notes or artifacts,
    /// its sessions (their titles and summaries), its pull requests.
    WikiSourceKind { Repo, Note, Sessions, Prs }
);

/// Most pages one project's wiki may have.
pub const MAX_PAGES: u32 = 30;

/// One thing the project's wiki can be written from, with the version it has now.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WikiSource {
    /// `repo:<label>`, `note:<slug>`, `sessions`, `prs`. Pages name repo files as `<label>/<path>`.
    pub key: String,
    pub kind: WikiSourceKind,
    /// The repo's folder name, the note's title, "Sessions", "Pull requests".
    pub label: String,
    /// Repo: its folder. Note: its file.
    pub path: Option<String>,
    /// Repo: the commit checked out (`untracked` for a folder that is not a git repository).
    /// Note: when it last changed. Sessions and pull requests: a fingerprint of their titles and states.
    pub version: String,
    /// No page is written from it yet: the next refresh plans again to give it one.
    pub covered: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WikiPage {
    pub work_item_id: String,
    pub slug: String,
    pub title: String,
    pub parent_slug: Option<String>,
    pub position: i64,
    /// What the page is for, from the plan.
    pub purpose: String,
    /// Markdown; diagrams are ```mermaid blocks. Empty until the page was written.
    pub markdown: String,
    /// `<repo label>/<path>` (folders end in `/`), `note:<slug>`, `sessions`, `prs`.
    pub sources: Vec<String>,
    /// Source key → the version the page was written at.
    pub source_state: BTreeMap<String, String>,
    /// The artifact (kind `wiki`) that holds the page: it is in the project's artifact list,
    /// opens like any artifact, and can be placed on the canvas. `None` until written.
    pub artifact_id: Option<String>,
    pub updated_at: Option<String>,
    /// A source changed since the page was written, or the page was never written.
    pub stale: bool,
}

/// A page in the tree, without its body.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WikiNode {
    pub slug: String,
    pub title: String,
    pub artifact_id: Option<String>,
    pub stale: bool,
    pub updated_at: Option<String>,
    pub children: Vec<WikiNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WikiState {
    pub work_item_id: String,
    pub status: WikiStatus,
    pub synced_at: Option<String>,
    /// A page is stale, or a source has no page yet.
    pub stale: bool,
    pub stale_pages: Vec<String>,
    /// The project's sources as they are now (repos with their commit, notes, sessions, pull requests).
    pub sources: Vec<WikiSource>,
    pub page_count: i64,
    pub error: Option<String>,
    /// Everything spent on this wiki so far.
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct WikiRequest {
    /// The project.
    pub work_item_id: String,
    /// Plan the wiki again and rewrite every page. Default: only stale pages are rewritten, and
    /// the plan is redone only when a source was added or removed.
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
    /// Slugs written in this run, slugs left as they were, slugs removed with their source.
    pub written: Vec<String>,
    pub kept: Vec<String>,
    pub removed: Vec<String>,
    /// `slug: reason` for each page that should have been written and was not (budget, model error).
    pub failed: Vec<String>,
    pub cost_usd: f64,
}

/// Sent on `cockpit://wiki-progress` while a run writes pages.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WikiProgress {
    pub work_item_id: String,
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
    /// A wiki page of this project, or a source: `<repo label>/<path>` or `note:<slug>`.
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
    pub work_item_id: String,
    pub slug: String,
    pub title: String,
    pub artifact_id: Option<String>,
    /// The passage of the page that matched.
    pub excerpt: String,
    pub score: f64,
}
