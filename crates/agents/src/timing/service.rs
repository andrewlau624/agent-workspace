//! Records where each finished turn's time went and sums it up for `cockpit sessions timings`.
use super::store::{self, ToolRow, TurnRow};
use super::types::{ForegroundCall, HeldCalls, TimingReport, ToolTiming, TurnTiming};
use crate::claude::transcript::summarize_input;
use anyhow::{Context, Result};
use cockpit_core::lifecycle::{RunningCall, SessionLifecycle};
use cockpit_core::sessions::SessionService;
use cockpit_core::tools::{Capability, Tool};
use cockpit_core::types::Harness;
use cockpit_core::Db;

/// A foreground command this long held its turn: it could have run in the background (`launch::WAITING_GUIDANCE`).
pub const HELD_CALL_MS: u64 = 60_000;

/// A foreground command still running this long is news while it runs (`HeldCallSource`). Not `HELD_CALL_MS`: a
/// minute is the bar for "could have gone to the background" when the turn is looked back on, but live it would
/// flag every ordinary build and test run. Claude Code's Bash call times out after 2 minutes unless it asks for
/// more (10 at most), so one past 5 minutes asked for a long wait: a sleep or poll loop, a watch, a hung command.
pub const HELD_NEWS_MS: u64 = 5 * 60_000;

pub struct TurnTimingService<'a> {
    db: &'a Db,
}

impl<'a> TurnTimingService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Records one finished turn and each of its tool calls.
    pub fn record(&self, session_id: &str, harness: Harness, turn: &TurnTiming) -> Result<()> {
        let ended_at = cockpit_core::now();
        let tools = turn.tools.iter().map(tool_row).collect::<Result<Vec<_>>>()?;
        store::insert_turn(
            self.db,
            &TurnRow { session_id, harness, ended_at: &ended_at, duration_ms: turn.duration_ms, api_ms: turn.api_ms, model_calls: turn.model_calls, tool_ms: main_thread_tool_ms(&turn.tools), interrupted: turn.interrupted, tools },
        )
    }

    /// The turns ended at or after `since` (RFC3339): totals, each tool's share, and the slowest `limit` calls and turns.
    pub fn report(&self, since: &str, limit: usize) -> Result<TimingReport> {
        let sums = store::turn_sums(self.db, since)?;
        Ok(TimingReport {
            since: since.to_owned(),
            turns: sums.turns,
            interrupted_turns: sums.interrupted,
            duration_ms: sums.duration_ms,
            api_ms: sums.api_ms,
            tool_ms: sums.tool_ms,
            model_calls: sums.model_calls,
            by_tool: store::by_tool(self.db, since)?,
            slowest_calls: store::slowest_calls(self.db, since, limit)?,
            slowest_turns: store::slowest_turns(self.db, since, limit)?,
        })
    }
}

impl TurnTimingService<'_> {
    /// Per session, the foreground commands of at least `HELD_CALL_MS` in the turns ended at or after `since`:
    /// calls of a tool that runs commands (`Capability::Runs`), on the main thread, not sent to the background.
    /// A subagent's or a skill's long call is work, not waiting, and is left out.
    pub fn held_calls(&self, since: &str) -> Result<Vec<HeldCalls>> {
        let mut held: Vec<HeldCalls> = Vec::new();
        for call in store::foreground_calls(self.db, since, HELD_CALL_MS)? {
            if Tool::parse(&call.tool).capability() != Some(Capability::Runs) {
                continue;
            }
            match held.last_mut() {
                Some(h) if h.session_id == call.session_id => h.calls.push(call),
                _ => {
                    let cwd = SessionService::new(self.db).get(&call.session_id)?.and_then(|s| s.cwd);
                    held.push(HeldCalls { session_id: call.session_id.clone(), cwd, calls: vec![call] });
                }
            }
        }
        Ok(held)
    }

    /// The call the session's turn waits on now, as the harness reported it; `None`: it returned or the turn ended.
    pub fn set_running(&self, session_id: &str, call: Option<&ForegroundCall>) -> Result<()> {
        let call = call.map(running_call).transpose()?;
        SessionLifecycle::new(self.db).set_running_call(session_id, call.as_ref())
    }

    /// Retention: drops the turns (and their calls) ended before `before` (RFC3339). Returns how many turns went.
    pub fn prune(&self, before: &str) -> Result<usize> {
        store::prune(self.db, before)
    }
}

fn tool_row(t: &ToolTiming) -> Result<ToolRow> {
    Ok(ToolRow {
        tool_use_id: t.tool_use_id.clone(),
        // Under its current name (`Task` is `Agent`), so one tool is counted once.
        tool: Tool::parse(&t.tool).to_string(),
        summary: summarize_input(&t.tool, &t.input),
        started_at: rfc3339_ms(t.started_at_ms, &t.tool_use_id)?,
        ms: t.ms,
        subagent: t.subagent,
        background: t.background,
        is_error: t.is_error,
        finished: t.finished,
    })
}

fn running_call(c: &ForegroundCall) -> Result<RunningCall> {
    Ok(RunningCall { tool_use_id: c.tool_use_id.clone(), tool: c.tool.clone(), summary: summarize_input(&c.tool, &c.input), started_at: rfc3339_ms(c.started_at_ms, &c.tool_use_id)? })
}

fn rfc3339_ms(ms: i64, call: &str) -> Result<String> {
    let at = chrono::DateTime::from_timestamp_millis(ms).with_context(|| format!("tool call {call} started at {ms} ms, not a time"))?;
    Ok(at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

/// Wall time covered by the main thread's tool calls: calls that ran side by side count once.
/// Subagents' calls run inside their `Agent` call, which is already covered.
fn main_thread_tool_ms(tools: &[ToolTiming]) -> u64 {
    let mut spans: Vec<(i64, i64)> = tools.iter().filter(|t| !t.subagent).map(|t| (t.started_at_ms, t.started_at_ms.saturating_add_unsigned(t.ms))).collect();
    spans.sort_unstable();
    let mut covered = 0u64;
    let mut current: Option<(i64, i64)> = None;
    for (start, end) in spans {
        current = match current {
            Some((s, e)) if start <= e => Some((s, e.max(end))),
            Some((s, e)) => {
                covered += (e - s).unsigned_abs();
                Some((start, end))
            }
            None => Some((start, end)),
        };
    }
    covered + current.map_or(0, |(s, e)| (e - s).unsigned_abs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        db.migrate(crate::NAMESPACE, crate::MIGRATIONS).unwrap();
        (dir, db)
    }

    fn call(id: &str, tool: &str, input: serde_json::Value, start: i64, ms: u64) -> ToolTiming {
        ToolTiming { tool_use_id: id.into(), tool: tool.into(), input, started_at_ms: start, ms, finished: true, is_error: Some(false), ..Default::default() }
    }

    #[test]
    fn a_turn_splits_into_model_and_tool_time_with_its_slowest_calls_named() {
        let (_dir, db) = db();
        let svc = TurnTimingService::new(&db);
        let t0 = 1_800_000_000_000;
        // Two Bash calls side by side (10s and 4s, overlapping), a subagent's Read inside an Agent call, and a
        // test run the user interrupted after 30s.
        let tools = vec![
            call("a", "Bash", json!({ "command": "gh run watch 123" }), t0, 10_000),
            call("b", "Bash", json!({ "command": "git status" }), t0 + 2_000, 4_000),
            call("c", "Agent", json!({ "description": "find the seam" }), t0 + 20_000, 5_000),
            ToolTiming { subagent: true, ..call("d", "Read", json!({ "file_path": "/x.rs" }), t0 + 21_000, 1_000) },
            ToolTiming { finished: false, is_error: None, ..call("e", "Bash", json!({ "command": "cargo test" }), t0 + 30_000, 30_000) },
        ];
        svc.record("s1", Harness::ClaudeCode, &TurnTiming { duration_ms: 80_000, api_ms: Some(20_000), model_calls: Some(6), interrupted: true, tools }).unwrap();
        svc.record("s2", Harness::Codex, &TurnTiming { duration_ms: 5_000, ..Default::default() }).unwrap();

        let r = svc.report("2000-01-01T00:00:00Z", 2).unwrap();
        // Tool time: 10s (a and b overlap) + 5s (c; d is inside it) + 30s (e).
        assert_eq!((r.turns, r.interrupted_turns, r.duration_ms, r.api_ms, r.tool_ms, r.model_calls), (2, 1, 85_000, 20_000, 45_000, 6));
        let bash = r.by_tool.iter().find(|t| t.tool == "Bash").unwrap();
        assert_eq!((bash.calls, bash.total_ms, bash.max_ms, bash.unfinished), (3, 44_000, 30_000, 1));
        assert_eq!(r.by_tool[0].tool, "Bash");
        assert_eq!(r.slowest_calls.iter().map(|c| (c.summary.as_str(), c.finished)).collect::<Vec<_>>(), [("cargo test", false), ("gh run watch 123", true)]);
        assert_eq!(r.slowest_turns.iter().map(|t| (t.session_id.as_str(), t.interrupted)).collect::<Vec<_>>(), [("s1", true), ("s2", false)]);
        assert_eq!(r.slowest_turns[1].api_ms, None);
        // Nothing ended after now.
        assert_eq!(svc.report("2999-01-01T00:00:00Z", 2).unwrap().turns, 0);

        // Held: s1's foreground commands of a minute or more. Not the Agent call, a subagent's call, a
        // background command or a short one.
        svc.record("s1", Harness::ClaudeCode, &TurnTiming { duration_ms: 200_000, tools: vec![
            call("f", "Bash", json!({ "command": "sleep 600; gh run view" }), t0, 120_000),
            ToolTiming { background: true, ..call("g", "Bash", json!({ "command": "npm run dev" }), t0, 90_000) },
            ToolTiming { subagent: true, ..call("h", "Bash", json!({ "command": "cargo build" }), t0, 90_000) },
            call("i", "Task", json!({ "description": "audit" }), t0, 300_000),
        ], ..Default::default() }).unwrap();
        let held = svc.held_calls("2000-01-01T00:00:00Z").unwrap();
        assert_eq!(held.len(), 1);
        assert_eq!((held[0].session_id.as_str(), held[0].cwd.as_deref()), ("s1", None));
        assert_eq!(held[0].calls.iter().map(|c| c.summary.as_str()).collect::<Vec<_>>(), ["sleep 600; gh run view"]);
        // e (30s, unfinished) is under a minute.

        // An older name is counted under the current one.
        assert_eq!(svc.report("2000-01-01T00:00:00Z", 2).unwrap().by_tool.iter().filter(|t| t.tool == "Agent").map(|t| t.calls).sum::<u64>(), 2);

        // Retention drops whole turns with their calls.
        assert_eq!(svc.prune("2999-01-01T00:00:00Z").unwrap(), 3);
        assert_eq!(svc.report("2000-01-01T00:00:00Z", 2).unwrap().by_tool, []);
    }
}
