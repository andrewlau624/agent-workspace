use cockpit_core::types::Harness;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

cockpit_core::text_enum!(
    /// Who started the skill: the model through the `Skill` tool, or the user typing `/name`.
    SkillTrigger { Model, Slash }
);
cockpit_core::text_enum!(RecordSource { Hook, Transcript, Github, User, Classifier });
cockpit_core::text_enum!(SignalKind {
    ToolFailure,
    PermissionDenied,
    Interrupt,
    Correction,
    PrMerged,
    PrClosed,
    CiGreen,
    CiFailed,
    Reverted,
    RatingUp,
    RatingDown,
    DiscoveryMiss,
});
cockpit_core::text_enum!(SkillSource { Project, User, Synced, Plugin });
cockpit_core::text_enum!(Rating { Up, Down });
cockpit_core::text_enum!(
    /// What `skills outcomes` last found out about a pull request that it keeps (`skill_pr_outcomes`).
    PrVerdict { Merged, Closed, Missing }
);

/// An installed skill.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SkillInfo {
    pub name: String,
    pub source: SkillSource,
    pub path: String,
    pub description: String,
    /// `git:<sha>` of the last commit touching the skill dir, else `mtime:<hash>` of SKILL.md.
    pub version: Option<String>,
    pub version_changed_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewInvocation {
    pub key: String,
    pub skill: String,
    pub skill_version: Option<String>,
    pub trigger: SkillTrigger,
    pub source: RecordSource,
    pub session_id: String,
    pub harness: Harness,
    pub cwd: Option<String>,
    pub repo: Option<String>,
    pub model: Option<String>,
    pub args: Option<String>,
    pub subagent: bool,
    pub prompt_index: i64,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub duration_ms: Option<i64>,
    pub success: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Invocation {
    pub id: String,
    pub skill: String,
    pub skill_version: Option<String>,
    pub trigger: SkillTrigger,
    pub source: RecordSource,
    pub session_id: String,
    pub repo: Option<String>,
    pub model: Option<String>,
    pub subagent: bool,
    pub started_at: String,
    pub duration_ms: Option<i64>,
    pub success: Option<bool>,
    pub signals: Vec<SignalKind>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewSignal {
    pub key: String,
    pub kind: SignalKind,
    pub source: RecordSource,
    pub session_id: String,
    pub invocation_id: Option<String>,
    pub skill: Option<String>,
    pub detail: Option<String>,
    pub ts: String,
}

/// Before/after the skill's last version change, so a change is judged on data.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Trend {
    pub version: String,
    pub changed_at: String,
    pub uses_per_week_before: f64,
    pub uses_per_week_after: f64,
    pub correction_rate_before: Option<f64>,
    pub correction_rate_after: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SkillReportRow {
    pub skill: String,
    pub source: Option<SkillSource>,
    pub uses: u32,
    /// Uses in the last 28 days / 4.
    pub uses_per_week: f64,
    pub last_used: Option<String>,
    /// Share of uses followed by a user correction within the window.
    pub correction_rate: Option<f64>,
    /// Share of uses followed by a tool failure, denial or interrupt.
    pub failure_rate: Option<f64>,
    pub thumbs_up: u32,
    pub thumbs_down: u32,
    pub pr_merged: u32,
    pub trend: Option<Trend>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TokenTotals {
    pub sessions: u64,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub subagent: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SkillReport {
    pub generated_at: String,
    pub skills: Vec<SkillReportRow>,
    /// Installed (project, user) skills with no use in 30 days.
    pub unused_30_days: Vec<String>,
    pub installed: u32,
    pub tokens: TokenTotals,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct IngestSummary {
    pub files_found: u32,
    pub files_parsed: u32,
    pub files_unchanged: u32,
    pub files_failed: u32,
    pub sessions: u32,
    pub invocations_new: u32,
    pub signals_new: u32,
    pub bad_lines: u32,
    pub skills_installed: u32,
}

/// A session whose prompts read like a skill's description, where the skill never ran.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Miss {
    pub skill: String,
    pub session_id: String,
    pub matched: Vec<String>,
    pub score: f64,
    pub last_ts: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct OutcomeSummary {
    pub sessions_with_pr: u32,
    pub prs_checked: u32,
    pub signals_new: u32,
    pub errors: Vec<String>,
}

/// What `misses` reads for one session.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionPrompts {
    pub session_id: String,
    pub prompt_text: String,
    pub last_ts: Option<String>,
    pub skills_used: Vec<String>,
}
