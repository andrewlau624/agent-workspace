use serde::{Deserialize, Serialize};

/// One `check_watches` row: `session_id` waits on the checks of pull request `repo`#`number`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CheckWatch {
    pub session_id: String,
    /// `owner/name`.
    pub repo: String,
    pub number: i64,
    /// The pull request's canonical URL.
    pub url: String,
    /// When it was (re)armed. Checks GitHub reported before this may belong to an earlier commit.
    pub created_at: String,
}
