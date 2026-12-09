//! Rows of `turn_timings` and `tool_timings`.
use super::types::{SlowCall, SlowTurn, ToolTotals};
use anyhow::Result;
use cockpit_core::types::Harness;
use cockpit_core::Db;
use rusqlite::params;

/// A turn as stored: the service has summed its tool time and summarized its calls.
pub struct TurnRow<'a> {
    pub session_id: &'a str,
    pub harness: Harness,
    pub ended_at: &'a str,
    pub duration_ms: u64,
    pub api_ms: Option<u64>,
    pub model_calls: Option<u64>,
    pub tool_ms: u64,
    pub interrupted: bool,
    pub tools: Vec<ToolRow>,
}

pub struct ToolRow {
    pub tool_use_id: String,
    pub tool: String,
    pub summary: String,
    pub started_at: String,
    pub ms: u64,
    pub subagent: bool,
    pub background: bool,
    pub is_error: Option<bool>,
    pub finished: bool,
}

pub fn insert_turn(db: &Db, turn: &TurnRow) -> Result<()> {
    let mut conn = db.conn()?;
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO turn_timings (session_id, harness, ended_at, duration_ms, api_ms, model_calls, tool_ms, interrupted) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![turn.session_id, turn.harness, turn.ended_at, int(turn.duration_ms)?, turn.api_ms.map(int).transpose()?, turn.model_calls.map(int).transpose()?, int(turn.tool_ms)?, turn.interrupted],
    )?;
    let turn_id = tx.last_insert_rowid();
    for t in &turn.tools {
        tx.execute(
            "INSERT INTO tool_timings (turn_id, session_id, tool_use_id, tool, summary, started_at, ms, subagent, background, is_error, finished) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![turn_id, turn.session_id, t.tool_use_id, t.tool, t.summary, t.started_at, int(t.ms)?, t.subagent, t.background, t.is_error, t.finished],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// SQLite integers are signed; a duration beyond `i64` is not a real one.
fn int(n: u64) -> Result<i64> {
    Ok(i64::try_from(n)?)
}

fn uint(n: i64) -> u64 {
    n.unsigned_abs()
}

/// Sums over the turns ended at or after a time.
pub struct TurnSums {
    pub turns: u64,
    pub interrupted: u64,
    pub duration_ms: u64,
    pub api_ms: u64,
    pub tool_ms: u64,
    pub model_calls: u64,
}

pub fn turn_sums(db: &Db, since: &str) -> Result<TurnSums> {
    let conn = db.conn()?;
    Ok(conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(interrupted), 0), COALESCE(SUM(duration_ms), 0), COALESCE(SUM(api_ms), 0), COALESCE(SUM(tool_ms), 0), COALESCE(SUM(model_calls), 0)
         FROM turn_timings WHERE ended_at >= ?1",
        [since],
        |r| Ok(TurnSums { turns: uint(r.get(0)?), interrupted: uint(r.get(1)?), duration_ms: uint(r.get(2)?), api_ms: uint(r.get(3)?), tool_ms: uint(r.get(4)?), model_calls: uint(r.get(5)?) }),
    )?)
}

/// Each tool's calls in the turns ended at or after `since`, most total time first.
pub fn by_tool(db: &Db, since: &str) -> Result<Vec<ToolTotals>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare(
        "SELECT c.tool, COUNT(*), SUM(c.ms), MAX(c.ms), SUM(1 - c.finished), COALESCE(SUM(c.is_error), 0)
         FROM tool_timings c JOIN turn_timings t ON t.id = c.turn_id WHERE t.ended_at >= ?1
         GROUP BY c.tool ORDER BY SUM(c.ms) DESC",
    )?;
    let rows = stmt
        .query_map([since], |r| Ok(ToolTotals { tool: r.get(0)?, calls: uint(r.get(1)?), total_ms: uint(r.get(2)?), max_ms: uint(r.get(3)?), unfinished: uint(r.get(4)?), errors: uint(r.get(5)?) }))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn slowest_calls(db: &Db, since: &str, limit: usize) -> Result<Vec<SlowCall>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare(
        "SELECT c.session_id, c.tool, c.summary, c.started_at, c.ms, c.subagent, c.finished
         FROM tool_timings c JOIN turn_timings t ON t.id = c.turn_id WHERE t.ended_at >= ?1
         ORDER BY c.ms DESC LIMIT ?2",
    )?;
    let rows = stmt
        .query_map(params![since, int(limit as u64)?], |r| {
            Ok(SlowCall { session_id: r.get(0)?, tool: r.get(1)?, summary: r.get(2)?, started_at: r.get(3)?, ms: uint(r.get(4)?), subagent: r.get(5)?, finished: r.get(6)? })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The main thread's foreground calls of at least `min_ms` in the turns ended at or after `since`, by session then longest first.
pub fn foreground_calls(db: &Db, since: &str, min_ms: u64) -> Result<Vec<SlowCall>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare(
        "SELECT c.session_id, c.tool, c.summary, c.started_at, c.ms, c.subagent, c.finished
         FROM tool_timings c JOIN turn_timings t ON t.id = c.turn_id
         WHERE t.ended_at >= ?1 AND c.ms >= ?2 AND c.background = 0 AND c.subagent = 0
         ORDER BY c.session_id, c.ms DESC",
    )?;
    let rows = stmt
        .query_map(params![since, int(min_ms)?], |r| {
            Ok(SlowCall { session_id: r.get(0)?, tool: r.get(1)?, summary: r.get(2)?, started_at: r.get(3)?, ms: uint(r.get(4)?), subagent: r.get(5)?, finished: r.get(6)? })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Deletes the turns ended before `before`, and their calls with them. Returns how many turns went.
pub fn prune(db: &Db, before: &str) -> Result<usize> {
    Ok(db.conn()?.execute("DELETE FROM turn_timings WHERE ended_at < ?1", [before])?)
}

pub fn slowest_turns(db: &Db, since: &str, limit: usize) -> Result<Vec<SlowTurn>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare(
        "SELECT session_id, harness, ended_at, duration_ms, api_ms, tool_ms, model_calls, interrupted
         FROM turn_timings WHERE ended_at >= ?1 ORDER BY duration_ms DESC LIMIT ?2",
    )?;
    let rows = stmt
        .query_map(params![since, int(limit as u64)?], |r| {
            Ok(SlowTurn {
                session_id: r.get(0)?,
                harness: r.get(1)?,
                ended_at: r.get(2)?,
                duration_ms: uint(r.get(3)?),
                api_ms: r.get::<_, Option<i64>>(4)?.map(uint),
                tool_ms: uint(r.get(5)?),
                model_calls: r.get::<_, Option<i64>>(6)?.map(uint),
                interrupted: r.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}
