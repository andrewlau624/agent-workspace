use cockpit_core::types::Harness;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One tool call of a turn, from its `tool_use` to its `tool_result`, as the sidecar timed it (`measure.ts` `ToolTiming`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ToolTiming {
    pub tool_use_id: String,
    pub tool: String,
    /// The call's input; only its one-line summary is kept.
    #[serde(default)]
    pub input: Value,
    /// When it was asked for (epoch ms).
    pub started_at_ms: i64,
    pub ms: u64,
    pub subagent: bool,
    pub background: bool,
    /// `None`: it never finished.
    pub is_error: Option<bool>,
    /// `false`: still running when the turn ended; `ms` runs to that end.
    pub finished: bool,
}

/// The main thread's oldest foreground call still running, as the sidecar reports it while a turn runs
/// (`measure.ts` `ForegroundCall`, live event `tool_running`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ForegroundCall {
    pub tool_use_id: String,
    pub tool: String,
    /// The call's input; only its one-line summary is kept.
    #[serde(default)]
    pub input: Value,
    /// When it was asked for (epoch ms).
    pub started_at_ms: i64,
}

/// One finished turn's timing, from `UsageEvent` (kind `Turn`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TurnTiming {
    pub duration_ms: u64,
    /// Waiting on model responses, as the harness reports it (can exceed `duration_ms`); `None`: not reported.
    pub api_ms: Option<u64>,
    pub model_calls: Option<u64>,
    pub interrupted: bool,
    pub tools: Vec<ToolTiming>,
}

/// What the turns since a time add up to.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TimingReport {
    pub since: String,
    pub turns: u64,
    pub interrupted_turns: u64,
    pub duration_ms: u64,
    /// Over the turns that reported it.
    pub api_ms: u64,
    pub tool_ms: u64,
    pub model_calls: u64,
    pub by_tool: Vec<ToolTotals>,
    pub slowest_calls: Vec<SlowCall>,
    pub slowest_turns: Vec<SlowTurn>,
}

/// One tool's calls since a time.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ToolTotals {
    pub tool: String,
    pub calls: u64,
    pub total_ms: u64,
    pub max_ms: u64,
    /// Calls still running when their turn ended.
    pub unfinished: u64,
    pub errors: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SlowCall {
    pub session_id: String,
    pub tool: String,
    pub summary: String,
    pub started_at: String,
    pub ms: u64,
    pub subagent: bool,
    pub finished: bool,
}

/// One session's foreground commands that held its turn (`TurnTimingService::held_calls`), longest first.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct HeldCalls {
    pub session_id: String,
    pub cwd: Option<String>,
    pub calls: Vec<SlowCall>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SlowTurn {
    pub session_id: String,
    pub harness: Harness,
    pub ended_at: String,
    pub duration_ms: u64,
    pub api_ms: Option<u64>,
    pub tool_ms: u64,
    pub model_calls: Option<u64>,
    pub interrupted: bool,
}
