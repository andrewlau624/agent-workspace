use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use strum::{Display, EnumString};

cockpit_core::text_enum!(
    /// What happened upstream. The names are what a workflow's `trigger.github` accepts.
    GithubEventKind { PrReviewComment, IssueComment, PrReview, BotReview, CiCompleted, CiFailed, ReviewRequested, Merged, Closed, Reopened, PrOpened, IssueAssigned, LabelAdded }
);

/// Hidden text agents append to anything they post, so the poller never reacts to it
/// (loop guard; idea from Paradev's automations docs).
pub const AGENT_MARKER: &str = "<!-- cockpit-agent -->";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GithubEvent {
    pub id: i64,
    pub key: String,
    pub kind: GithubEventKind,
    pub repo: String,
    pub number: Option<i64>,
    pub work_item_id: Option<String>,
    pub url: Option<String>,
    pub author: Option<String>,
    /// Title of the issue or PR.
    pub title: String,
    pub body: String,
    /// Kind-specific extras: `item_url`, `head_ref`, `head_sha`, `check_name`, `conclusion`, `path`, `bot`.
    pub payload: Value,
    pub occurred_at: String,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct NewGithubEvent {
    pub key: String,
    pub kind: GithubEventKind,
    pub repo: String,
    pub number: Option<i64>,
    pub work_item_id: Option<String>,
    pub url: Option<String>,
    pub author: Option<String>,
    pub title: String,
    pub body: String,
    pub payload: Value,
    pub occurred_at: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApiResponse {
    pub status: u16,
    pub etag: Option<String>,
    /// Seconds GitHub asks clients to wait before asking again (`x-poll-interval`).
    pub poll_interval: Option<u32>,
    pub body: String,
}

/// One GET against the GitHub REST API. `path` is what `gh api` takes, e.g. `repos/o/n/pulls?state=open`.
pub trait GithubApi {
    fn get(&self, path: &str, etag: Option<&str>) -> Result<ApiResponse>;

    /// One GraphQL query; the answer's `data`. Review threads' resolved state exists only there.
    /// An API without it answers an error, and sync goes on without that state.
    fn graphql(&self, _query: &str, _vars: &[(&str, String)]) -> Result<Value> {
        anyhow::bail!("this GitHub API has no GraphQL")
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SyncReport {
    pub repos: usize,
    /// Requests that reached GitHub.
    pub requests: usize,
    /// Of those, answered `304 Not Modified` (free against the rate limit).
    pub not_modified: usize,
    /// Lookups served from the cache without a request, inside `x-poll-interval`.
    pub within_poll_interval: usize,
    pub work_items: usize,
    pub new_events: usize,
    /// Events dropped by the loop guard (authored by you or carrying the agent marker).
    pub ignored_own: usize,
    /// Tracked pull requests whose state changed (opened, merged, closed, reopened): what chat tidy's rules read.
    #[serde(default)]
    pub pr_state_changes: usize,
    /// Repos whose sync failed, as `owner/name: why`. The other repos were still synced.
    #[serde(default)]
    pub errors: Vec<String>,
}

/// A pull request's draft flag and mergeability, as stored on its work item.
#[derive(Debug, Clone, PartialEq)]
pub struct PrMerge {
    pub is_draft: bool,
    pub mergeable: Option<crate::work_items::types::Mergeable>,
    pub merge_state: Option<crate::work_items::types::MergeState>,
    /// The head commit `merge_state` was read for.
    pub head_sha: Option<String>,
}
