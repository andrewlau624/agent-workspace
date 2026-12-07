use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

cockpit_core::text_enum!(
    /// `Passed`: every step passed. `Failed`: at least one step failed. `Stopped`: the user stopped
    /// it. `Error`: the run itself broke (server did not start, budget, agent crashed).
    RecordingStatus { Running, Passed, Failed, Stopped, Error }
);
cockpit_core::text_enum!(StepStatus { Pending, Running, Passed, Failed });
cockpit_core::text_enum!(RecordingTrigger { Manual, PrOpened });
cockpit_core::text_enum!(
    /// Who wrote the test plan: the user, or a model from the diff.
    PlanSource { User, Diff }
);
cockpit_core::text_enum!(
    /// When a verify run starts by itself. Default: after a pull request opens on a project that has a run command.
    AutoRun { AfterPrWithRunCommand, Off }
);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecordingStep {
    /// 1-based position in the plan.
    pub index: i64,
    pub title: String,
    /// What the agent was told to do and check.
    pub instruction: String,
    pub status: StepStatus,
    pub started_at: Option<String>,
    pub duration_ms: Option<i64>,
    /// Absolute path of the step's screenshot; `None` until taken, or after retention removed it.
    pub image: Option<String>,
    /// One line from the agent: what it saw, or why the step failed.
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Recording {
    pub id: String,
    pub work_item_id: Option<String>,
    pub session_id: Option<String>,
    pub folder: String,
    pub title: String,
    pub status: RecordingStatus,
    pub trigger: RecordingTrigger,
    pub plan_source: PlanSource,
    pub run_command: Option<String>,
    pub url: Option<String>,
    pub head_sha: Option<String>,
    pub summary: Option<String>,
    pub error: Option<String>,
    pub cost_usd: f64,
    /// Folder holding the screenshots (under the project's or session's artifact folder).
    pub dir: String,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub steps: Vec<RecordingStep>,
}

/// Sent on `cockpit://recording-progress` whenever a run moves.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecordingProgress {
    pub recording_id: String,
    pub work_item_id: Option<String>,
    pub session_id: Option<String>,
    pub status: RecordingStatus,
    /// `planning`, `starting` (the run command), `testing`, `finished`.
    pub phase: String,
    /// "Planning", "Starting the app", "Testing 3/12", "Tested: 11 of 12 passed".
    pub label: String,
    /// Steps finished (passed or failed) and steps planned.
    pub done: i64,
    pub total: i64,
    /// The step that just changed, when one did.
    pub step: Option<RecordingStep>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct VerifyRequest {
    #[serde(default)]
    pub work_item_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    /// Defaults to the session's folder, else where the project works.
    #[serde(default)]
    pub folder: Option<String>,
    /// Overrides for the project's saved run command and URL.
    #[serde(default)]
    pub run_command: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    /// The test plan, one step per entry. Empty: a model derives one from the diff.
    #[serde(default)]
    pub plan: Vec<String>,
    /// Free words on what to test, given to the planner.
    #[serde(default)]
    pub focus: Option<String>,
    /// Most steps a derived plan may have (default 8, at most 20).
    #[serde(default)]
    pub max_steps: Option<u32>,
    /// USD the whole run may spend (default 1.50).
    #[serde(default)]
    pub max_cost: Option<f64>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub trigger: Option<RecordingTrigger>,
}

/// How a project is started for a verify run.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct VerifySettings {
    pub work_item_id: String,
    /// Shell command that starts the app (`bun run dev`). `None`: nothing is started.
    pub run_command: Option<String>,
    /// Where the app answers (`http://localhost:5173`). `None`: read from the command's output.
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecordingSettings {
    pub auto_run: AutoRun,
    /// Recordings per project (or per session without one) that keep their screenshots; older ones keep only their steps.
    pub keep_recordings: u32,
}

impl Default for RecordingSettings {
    fn default() -> Self {
        Self { auto_run: AutoRun::AfterPrWithRunCommand, keep_recordings: 10 }
    }
}
