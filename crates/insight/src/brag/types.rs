use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

cockpit_core::text_enum!(BragSource { GithubPr, GithubReview, GithubIssue, GithubRelease, Session, Manual });
cockpit_core::text_enum!(
    /// The spec's six, plus docs and learning so every brag-document section can be filled.
    BragTag { Feature, Reliability, Perf, Mentoring, Review, Infra, Docs, Learning }
);
cockpit_core::text_enum!(
    /// Whose work it was: the user's own, or an autonomous workflow run they delegated.
    Credited { Own, Delegated }
);
cockpit_core::text_enum!(
    /// There is no review step: an entry is recorded as approved and stays so until the user hides it.
    BragStatus { Approved, Hidden }
);
cockpit_core::text_enum!(JobState { Pending, Done, Skipped, Failed });
cockpit_core::text_enum!(Period { Week, Month, Quarter });
cockpit_core::text_enum!(ExportFormat { Md });

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NewBragEntry {
    /// Unique per source object, so collecting twice does not duplicate.
    pub source_ref: String,
    pub source: BragSource,
    /// `YYYY-MM-DD`.
    pub date: String,
    pub title: String,
    /// Impact statement: problem → action → result. Empty parts are left out, never invented.
    pub problem: String,
    pub action: String,
    pub result: String,
    /// Evidence URLs.
    pub links: Vec<String>,
    pub tags: Vec<BragTag>,
    pub repo: Option<String>,
    /// 0–1: how sure we are the claim is true and complete.
    pub confidence: f64,
    pub credited: Credited,
    pub status: BragStatus,
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BragEntry {
    pub id: String,
    #[serde(flatten)]
    pub entry: NewBragEntry,
    pub created_at: String,
    pub updated_at: String,
}

/// The text of an entry the user may change. `None` leaves a field as it is.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct BragEdit {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub problem: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub result: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upserted {
    Inserted,
    Refreshed,
    /// The user reworded or hid it: left alone.
    Kept,
}

/// One week's entries (Monday to Sunday), hidden ones left out.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WeekDigest {
    /// `YYYY-MM-DD`.
    pub from: String,
    pub to: String,
    pub entries: Vec<BragEntry>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BragJob {
    pub session_id: String,
    pub state: JobState,
    pub transcript_path: Option<String>,
    pub cwd: Option<String>,
    pub attempts: u32,
    pub enqueued_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CollectSummary {
    pub since: String,
    pub prs: u32,
    pub reviews: u32,
    pub issues: u32,
    pub releases: u32,
    pub new_entries: u32,
    pub refreshed_entries: u32,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProcessSummary {
    /// Entry ids written.
    pub entries: Vec<String>,
    /// Sessions with nothing worth recording.
    pub skipped: Vec<String>,
    /// `(session, error)`.
    pub failed: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct ProcessOptions {
    pub limit: u32,
    /// Only this session, even if it stopped a moment ago.
    pub session: Option<String>,
    /// Leave sessions alone until they have been quiet this long (they may still be in use).
    pub idle_minutes: i64,
}

/// What the model is asked to return for one session.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct SessionSummary {
    #[serde(default)]
    pub worth_recording: bool,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub problem: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub result: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub confidence: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DoctorReport {
    pub settings_path: String,
    /// Days Claude Code keeps transcripts before deleting them.
    pub cleanup_period_days: u32,
    /// True when settings.json does not set it and the default applies.
    pub cleanup_is_default: bool,
    pub pending_jobs: u32,
    pub pending_missing_transcript: u32,
    pub oldest_pending_days: Option<i64>,
    pub failed_jobs: u32,
    pub gh_ok: bool,
    pub claude_ok: bool,
    pub warnings: Vec<String>,
}
