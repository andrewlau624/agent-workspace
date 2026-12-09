use serde::{Deserialize, Serialize};

/// One `session_pr_links` row: the session opened or pushed to the pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionPrLink {
    pub session_id: String,
    /// `owner/name`.
    pub repo: String,
    pub number: i64,
    /// The pull request's canonical URL.
    pub url: String,
    pub first_seen_at: String,
}

/// How far a session's transcript was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scan {
    pub transcript_path: String,
    pub offset: u64,
}
