use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

cockpit_core::text_enum!(ReviewStatus { Running, Done, Failed });
cockpit_core::text_enum!(
    /// P0 breaks production or loses data, P1 a real bug most users hit, P2 an edge case, P3 minor.
    Severity { P0, P1, P2, P3 }
);
cockpit_core::text_enum!(
    /// `Posted` only ever follows an explicit `post` call.
    FindingState { Open, Dismissed, SentToAgent, Posted }
);
cockpit_core::text_enum!(Risk { Low, Medium, High });
cockpit_core::text_enum!(
    /// How a pull request merges (`gh pr merge --squash | --merge | --rebase`).
    MergeMethod { Squash, Merge, Rebase }
);
cockpit_core::text_enum!(
    /// A change to a pull request's state the user makes from the merge box: merge its base in (`gh pr update-branch`),
    /// mark a draft ready (`gh pr ready`), close or reopen it.
    PrChange { UpdateBranch, ReadyForReview, Close, Reopen }
);
cockpit_core::text_enum!(
    /// What a review submitted from the app says (`gh pr review --comment | --approve | --request-changes`).
    ReviewEvent { Comment, Approve, RequestChanges }
);
cockpit_core::text_enum!(
    /// Why a `gh` call failed, as far as gh or GitHub say it in a typed way (see `reviews::gh::GhError`).
    GhFailure { NotAuthenticated, NotFound, NotAPullRequest, RateLimited, Failed });

/// One review run of a pull request or of a local branch's diff.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Review {
    pub id: String,
    /// `pr:owner/name#12` or `dir:/abs/folder@branch`. Findings of one target carry over between its reviews.
    pub target_key: String,
    pub work_item_id: Option<String>,
    /// The session that owns the reviewed work; "have the agent address these" goes there.
    pub session_id: Option<String>,
    pub repo: Option<String>,
    pub pr_number: Option<i64>,
    pub folder: Option<String>,
    pub branch: Option<String>,
    /// The diff reviewed is `base_sha..head_sha`.
    pub base_sha: Option<String>,
    pub head_sha: Option<String>,
    /// Only what changed since the last reviewed commit was examined.
    pub incremental: bool,
    pub status: ReviewStatus,
    pub summary: Option<String>,
    pub error: Option<String>,
    pub cost_usd: f64,
    pub created_at: String,
    pub finished_at: Option<String>,
    /// Findings this run raised, and how many of them the second pass confirmed.
    pub finding_count: i64,
    pub validated_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Finding {
    pub id: String,
    pub review_id: String,
    pub target_key: String,
    /// Path relative to the repo root.
    pub file: String,
    pub line_start: i64,
    pub line_end: i64,
    pub severity: Severity,
    pub title: String,
    pub explanation: String,
    pub suggested_fix: Option<String>,
    /// The second pass checked it against the code and confirmed it.
    pub validated: bool,
    /// What the second pass said (why confirmed, or why it could not confirm).
    pub validation_note: Option<String>,
    pub state: FindingState,
    pub state_changed_at: Option<String>,
    pub sent_session_id: Option<String>,
    /// The GitHub review it was posted in.
    pub posted_url: Option<String>,
    pub created_at: String,
}

/// What to review. Give a pull request (`repo` + `pr_number`), a `folder`, a `session_id` (its
/// folder) or a `work_item_id` (its pull request, else where the project works).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ReviewRequest {
    #[serde(default)]
    pub work_item_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub pr_number: Option<i64>,
    #[serde(default)]
    pub folder: Option<String>,
    /// Review everything again instead of only what changed since the last review.
    #[serde(default)]
    pub full: bool,
    /// Model of pass 1 (default `sonnet`) and of pass 2 (default `sonnet`, in a fresh session).
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub validator: Option<String>,
    /// USD both passes may spend together (default 2.00).
    #[serde(default)]
    pub max_cost: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ReviewFilter {
    #[serde(default)]
    pub work_item_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub pr_number: Option<i64>,
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PrFile {
    pub path: String,
    pub additions: i64,
    pub deletions: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PrCheck {
    pub name: String,
    /// `queued`, `in_progress`, `completed` (a commit status reports `completed`).
    pub status: String,
    /// `success`, `failure`, `neutral`, `skipped`, `cancelled`, `pending`… `None` while it runs.
    pub conclusion: Option<String>,
    pub url: Option<String>,
}

/// A short generated read of a pull request, cached per head commit.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PrAnalysis {
    pub head_sha: String,
    /// What the change does, two or three sentences.
    pub summary: String,
    pub risk: Risk,
    pub risk_reason: String,
    /// What a reviewer should look at, most important first.
    pub what_to_check: Vec<String>,
    pub cost_usd: f64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PrDetails {
    pub repo: String,
    pub number: i64,
    pub title: String,
    /// `OPEN`, `CLOSED` or `MERGED`, as `gh` reports it.
    pub state: String,
    pub is_draft: bool,
    pub author: Option<String>,
    /// The pull request merges `head_ref` into `base_ref`.
    pub base_ref: String,
    pub head_ref: String,
    pub head_sha: String,
    pub url: String,
    pub changed_files: i64,
    pub additions: i64,
    pub deletions: i64,
    pub files: Vec<PrFile>,
    pub checks: Vec<PrCheck>,
    /// `None` until it was generated for this head commit.
    pub analysis: Option<PrAnalysis>,
}

/// The message "have the agent address these" sends, and where.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AddressRequest {
    pub session_id: String,
    pub text: String,
    pub finding_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PostOutcome {
    /// The findings now in state `posted`.
    pub posted: Vec<String>,
    /// The GitHub review.
    pub url: Option<String>,
    /// `false`: GitHub refused the line comments (a line outside the diff), so the findings went
    /// into the review's body instead.
    pub inline: bool,
}
