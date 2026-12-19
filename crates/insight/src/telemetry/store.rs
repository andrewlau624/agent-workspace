//! SQL for the telemetry tables. Functions take a connection so a caller can batch in one transaction.
use super::types::*;
use crate::transcript::Tokens;
use crate::gh::PrOutcome;
use anyhow::{Context, Result};
use std::collections::HashMap;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};

/// Two records of the same thing from different sources (hook now, transcript later) land
/// within this many seconds of each other.
const TWIN_SECS: i64 = 10;

pub fn replace_inventory(conn: &Connection, skills: &[SkillInfo]) -> Result<()> {
    let now = cockpit_core::now();
    conn.execute("DELETE FROM skills", [])?;
    for s in skills {
        conn.execute(
            "INSERT OR IGNORE INTO skills (name, source, path, description, version, version_changed_at, seen_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![s.name, s.source, s.path, s.description, s.version, s.version_changed_at, now],
        )?;
    }
    // Backfilled invocations get the installed version when they ran after it last changed.
    conn.execute(
        "UPDATE skill_invocations SET skill_version = (SELECT version FROM skills s WHERE s.name = skill_invocations.skill AND s.version_changed_at <= skill_invocations.started_at)
         WHERE skill_version IS NULL",
        [],
    )?;
    Ok(())
}

pub fn inventory(conn: &Connection) -> Result<Vec<SkillInfo>> {
    let mut stmt = conn.prepare("SELECT name, source, path, description, version, version_changed_at FROM skills ORDER BY source, name")?;
    let rows = stmt
        .query_map([], |r| Ok(SkillInfo { name: r.get(0)?, source: r.get(1)?, path: r.get(2)?, description: r.get(3)?, version: r.get(4)?, version_changed_at: r.get(5)? }))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Inserts an invocation, or fills the gaps of the one already recorded under the same key
/// (or, for slash commands, the same session and skill at the same moment). Returns
/// `(id, inserted)`.
pub fn upsert_invocation(conn: &Connection, n: &NewInvocation) -> Result<(String, bool)> {
    let existing: Option<String> = conn
        .query_row("SELECT id FROM skill_invocations WHERE invocation_key = ?1", [&n.key], |r| r.get(0))
        .optional()?
        .or(if n.trigger == SkillTrigger::Slash {
            conn.query_row(
                "SELECT id FROM skill_invocations WHERE session_id = ?1 AND skill = ?2 AND trigger = ?3 AND source != ?4
                   AND abs(strftime('%s', started_at) - strftime('%s', ?5)) <= ?6",
                params![n.session_id, n.skill, n.trigger, n.source, n.started_at, TWIN_SECS],
                |r| r.get(0),
            )
            .optional()?
        } else {
            None
        });
    if let Some(id) = existing {
        // The transcript is the record of when the call happened and where in the session it sat;
        // a hook stamps its own clock and may have joined the session late.
        conn.execute(
            "UPDATE skill_invocations SET
               started_at = CASE WHEN ?10 = 'transcript' THEN ?12 ELSE started_at END,
               skill_version = COALESCE(skill_version, ?2), cwd = COALESCE(cwd, ?3), repo = COALESCE(repo, ?4), model = COALESCE(model, ?5),
               args = COALESCE(args, ?6), ended_at = COALESCE(ended_at, ?7), duration_ms = COALESCE(duration_ms, ?8), success = COALESCE(?9, success),
               prompt_index = CASE WHEN ?10 = 'transcript' THEN ?11 ELSE prompt_index END
             WHERE id = ?1",
            params![id, n.skill_version, n.cwd, n.repo, n.model, n.args, n.ended_at, n.duration_ms, n.success, n.source.to_string(), n.prompt_index, n.started_at],
        )?;
        return Ok((id, false));
    }
    let id = cockpit_core::new_id();
    conn.execute(
        "INSERT INTO skill_invocations (id, invocation_key, skill, skill_version, trigger, source, session_id, harness, cwd, repo, model, args, subagent, prompt_index, started_at, ended_at, duration_ms, success)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
        params![id, n.key, n.skill, n.skill_version, n.trigger, n.source, n.session_id, n.harness, n.cwd, n.repo, n.model, n.args, n.subagent, n.prompt_index, n.started_at, n.ended_at, n.duration_ms, n.success],
    )?;
    Ok((id, true))
}

/// Marks an invocation finished. Returns false when no invocation has that key.
pub fn finish_invocation(conn: &Connection, key: &str, ended_at: &str, duration_ms: Option<i64>, success: bool) -> Result<bool> {
    let n = conn.execute(
        "UPDATE skill_invocations SET ended_at = COALESCE(ended_at, ?2), success = ?4,
           duration_ms = COALESCE(duration_ms, ?3, CAST(round((julianday(?2) - julianday(started_at)) * 86400000) AS INTEGER))
         WHERE invocation_key = ?1",
        params![key, ended_at, duration_ms, success],
    )?;
    Ok(n > 0)
}

/// `(id, skill)` of the invocation a signal belongs to: the skill call itself when the
/// signal is about that tool call, else the latest skill run in the session at most
/// `max_turns` prompts earlier and at least `min_turns`.
pub fn attribute(conn: &Connection, session_id: &str, tool_use_id: Option<&str>, prompt_index: i64, min_turns: i64, max_turns: i64, ts: &str) -> Result<Option<(String, String)>> {
    if let Some(id) = tool_use_id {
        let own = conn.query_row("SELECT id, skill FROM skill_invocations WHERE invocation_key = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        if own.is_some() {
            return Ok(own);
        }
    }
    Ok(conn
        .query_row(
            "SELECT id, skill FROM skill_invocations WHERE session_id = ?1 AND subagent = 0 AND prompt_index BETWEEN ?2 AND ?3 AND started_at <= ?4
             ORDER BY started_at DESC, rowid DESC LIMIT 1",
            params![session_id, prompt_index - max_turns, prompt_index - min_turns, ts],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

/// Inserts a signal once. Interrupts and corrections seen by both a hook and the transcript
/// have different keys, so those are also matched by session, kind and time.
pub fn insert_signal(conn: &Connection, s: &NewSignal) -> Result<bool> {
    if matches!(s.kind, SignalKind::Interrupt | SignalKind::Correction) {
        let twin: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM quality_signals WHERE session_id = ?1 AND kind = ?2 AND signal_key != ?3
               AND abs(strftime('%s', ts) - strftime('%s', ?4)) <= ?5)",
            params![s.session_id, s.kind, s.key, s.ts, TWIN_SECS],
            |r| r.get(0),
        )?;
        if twin {
            return Ok(false);
        }
    }
    let n = conn.execute(
        "INSERT OR IGNORE INTO quality_signals (id, signal_key, kind, source, session_id, invocation_id, skill, detail, ts) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![cockpit_core::new_id(), s.key, s.kind, s.source, s.session_id, s.invocation_id, s.skill, s.detail, s.ts],
    )?;
    Ok(n > 0)
}

pub fn delete_signal(conn: &Connection, key: &str) -> Result<()> {
    conn.execute("DELETE FROM quality_signals WHERE signal_key = ?1", [key])?;
    Ok(())
}

/// Counts a prompt for the session and keeps a bounded sample of its text. Returns the new count.
pub fn bump_prompt(conn: &Connection, session_id: &str, cwd: Option<&str>, repo: Option<&str>, transcript_path: Option<&str>, prompt: &str, sample_max: usize) -> Result<i64> {
    let now = cockpit_core::now();
    Ok(conn.query_row(
        "INSERT INTO session_stats (session_id, cwd, repo, transcript_path, prompt_count, prompt_text, first_ts, last_ts, updated_at)
         VALUES (?1, ?2, ?3, ?4, 1, substr(?5, 1, ?6), ?7, ?7, ?7)
         ON CONFLICT(session_id) DO UPDATE SET prompt_count = prompt_count + 1, last_ts = excluded.last_ts, updated_at = excluded.updated_at,
           cwd = COALESCE(excluded.cwd, cwd), repo = COALESCE(excluded.repo, repo), transcript_path = COALESCE(excluded.transcript_path, transcript_path),
           prompt_text = substr(prompt_text || char(10) || excluded.prompt_text, 1, ?6)
         RETURNING prompt_count",
        params![session_id, cwd, repo, transcript_path, prompt, sample_max as i64, now],
        |r| r.get(0),
    )?)
}

pub fn prompt_count(conn: &Connection, session_id: &str) -> Result<i64> {
    Ok(conn.query_row("SELECT prompt_count FROM session_stats WHERE session_id = ?1", [session_id], |r| r.get(0)).optional()?.unwrap_or(0))
}

/// `(mtime, size)` recorded when the file was last ingested.
pub fn file_state(conn: &Connection, path: &str) -> Result<Option<(i64, i64)>> {
    Ok(conn.query_row("SELECT mtime, size FROM transcript_files WHERE path = ?1", [path], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
}

/// A transaction that reads, then writes, takes the write lock when it begins. A deferred one reads from a snapshot
/// and fails with `BUSY_SNAPSHOT` when another writer commits first, which `busy_timeout` cannot wait out.
pub fn begin_write(conn: &mut Connection) -> rusqlite::Result<Transaction<'_>> {
    conn.transaction_with_behavior(TransactionBehavior::Immediate)
}

pub fn record_file(conn: &Connection, path: &str, session_id: &str, is_subagent: bool, mtime: i64, size: i64, t: &Tokens) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO transcript_files (path, session_id, is_subagent, mtime, size, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, ingested_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![path, session_id, is_subagent, mtime, size, t.input as i64, t.output as i64, t.cache_read as i64, t.cache_write as i64, cockpit_core::now()],
    )?;
    Ok(())
}

/// What the main transcript of a session says about it.
pub struct SessionFacts<'a> {
    pub session_id: &'a str,
    pub cwd: Option<&'a str>,
    pub repo: Option<&'a str>,
    pub branch: Option<&'a str>,
    pub title: Option<&'a str>,
    pub model: Option<&'a str>,
    pub prompt_count: i64,
    pub prompt_text: &'a str,
    pub pr_url: Option<&'a str>,
    pub transcript_path: &'a str,
    pub first_ts: Option<&'a str>,
    pub last_ts: Option<&'a str>,
}

pub fn upsert_session_facts(conn: &Connection, f: &SessionFacts) -> Result<()> {
    conn.execute(
        "INSERT INTO session_stats (session_id, cwd, repo, branch, title, model, prompt_count, prompt_text, pr_url, transcript_path, first_ts, last_ts, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT(session_id) DO UPDATE SET cwd = COALESCE(excluded.cwd, cwd), repo = COALESCE(excluded.repo, repo), branch = COALESCE(excluded.branch, branch),
           title = COALESCE(excluded.title, title), model = COALESCE(excluded.model, model), prompt_count = max(prompt_count, excluded.prompt_count),
           prompt_text = excluded.prompt_text, pr_url = COALESCE(excluded.pr_url, pr_url), transcript_path = excluded.transcript_path,
           first_ts = COALESCE(excluded.first_ts, first_ts), last_ts = COALESCE(excluded.last_ts, last_ts), updated_at = excluded.updated_at",
        params![f.session_id, f.cwd, f.repo, f.branch, f.title, f.model, f.prompt_count, f.prompt_text, f.pr_url, f.transcript_path, f.first_ts, f.last_ts, cockpit_core::now()],
    )?;
    Ok(())
}

/// Recomputes a session's token totals from its ingested files (main transcript and subagents).
pub fn refresh_session_tokens(conn: &Connection, session_id: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO session_stats (session_id, updated_at) VALUES (?1, ?2) ON CONFLICT(session_id) DO NOTHING",
        params![session_id, cockpit_core::now()],
    )?;
    conn.execute(
        "UPDATE session_stats SET (input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, subagent_count, subagent_tokens) =
           (SELECT COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0), COALESCE(SUM(cache_read_tokens), 0), COALESCE(SUM(cache_write_tokens), 0),
                   COALESCE(SUM(is_subagent), 0),
                   COALESCE(SUM(CASE WHEN is_subagent THEN input_tokens + output_tokens + cache_read_tokens + cache_write_tokens ELSE 0 END), 0)
            FROM transcript_files WHERE session_id = ?1)
         WHERE session_id = ?1",
        [session_id],
    )?;
    Ok(())
}

pub fn token_totals(conn: &Connection) -> Result<TokenTotals> {
    Ok(conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0), COALESCE(SUM(cache_read_tokens), 0), COALESCE(SUM(cache_write_tokens), 0), COALESCE(SUM(subagent_tokens), 0)
         FROM session_stats WHERE input_tokens + output_tokens > 0",
        [],
        |r| {
            let n = |i: usize| r.get::<_, i64>(i).map(|v| v.max(0) as u64);
            Ok(TokenTotals { sessions: n(0)?, input: n(1)?, output: n(2)?, cache_read: n(3)?, cache_write: n(4)?, subagent: n(5)? })
        },
    )?)
}

/// One invocation with the kinds of signal attached to it, newest first.
pub fn invocations(conn: &Connection, skill: Option<&str>, limit: u32) -> Result<Vec<Invocation>> {
    let mut stmt = conn.prepare(
        "SELECT i.id, i.skill, i.skill_version, i.trigger, i.source, i.session_id, i.repo, i.model, i.subagent, i.started_at, i.duration_ms, i.success,
                (SELECT group_concat(kind) FROM quality_signals q WHERE q.invocation_id = i.id)
         FROM skill_invocations i WHERE (?1 IS NULL OR i.skill = ?1) ORDER BY i.started_at DESC, i.rowid DESC LIMIT ?2",
    )?;
    let rows = stmt
        .query_map(params![skill, limit], |r| {
            let kinds: Option<String> = r.get(12)?;
            Ok(Invocation {
                id: r.get(0)?,
                skill: r.get(1)?,
                skill_version: r.get(2)?,
                trigger: r.get(3)?,
                source: r.get(4)?,
                session_id: r.get(5)?,
                repo: r.get(6)?,
                model: r.get(7)?,
                subagent: r.get(8)?,
                started_at: r.get(9)?,
                duration_ms: r.get(10)?,
                success: r.get(11)?,
                signals: kinds.unwrap_or_default().split(',').filter_map(|k| k.parse().ok()).collect(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Ids starting with `prefix`, so the CLI accepts a short id.
pub fn invocation_ids(conn: &Connection, prefix: &str) -> Result<Vec<(String, String, String)>> {
    let mut stmt = conn.prepare("SELECT id, skill, session_id FROM skill_invocations WHERE id LIKE ?1 || '%' LIMIT 3")?;
    let rows = stmt.query_map([prefix], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// A session that opened a PR, with the `(invocation id, skill)` pairs that ran in it.
pub struct SessionPr {
    pub session_id: String,
    pub pr_url: String,
    pub invocations: Vec<(String, String)>,
}

/// What was last found out about a pull request (`skill_pr_outcomes`).
pub struct PrRow {
    pub verdict: PrVerdict,
    /// When the verdict first became this one (a merged pull request's recheck window starts here).
    pub settled_at: String,
    /// The last time GitHub was asked.
    pub checked_at: String,
    /// Consecutive 404s.
    pub attempts: u32,
    /// What GitHub said; `None` for a missing pull request and for rows from before it was kept.
    pub outcome: Option<PrOutcome>,
}

pub fn pr_rows(conn: &Connection) -> Result<HashMap<String, PrRow>> {
    let mut stmt = conn.prepare("SELECT pr_url, verdict, COALESCE(settled_at, checked_at), checked_at, attempts, outcome FROM skill_pr_outcomes")?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, PrVerdict>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, u32>(4)?, r.get::<_, Option<String>>(5)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(url, verdict, settled_at, checked_at, attempts, outcome)| {
            let outcome = outcome.map(|json| serde_json::from_str(&json)).transpose().with_context(|| format!("outcome of {url}"))?;
            Ok((url, PrRow { verdict, settled_at, checked_at, attempts, outcome }))
        })
        .collect()
}

/// Records what GitHub said about a pull request (`outcome`: none for a missing one). The verdict's start time and the
/// run of 404s carry over while the verdict stays the same.
pub fn settle_pr(conn: &Connection, url: &str, verdict: PrVerdict, outcome: Option<&PrOutcome>) -> Result<()> {
    let now = cockpit_core::now();
    let previous = pr_rows(conn)?.remove(url).filter(|p| p.verdict == verdict);
    let settled_at = previous.as_ref().map_or_else(|| now.clone(), |p| p.settled_at.clone());
    let attempts = if verdict == PrVerdict::Missing { previous.as_ref().map_or(0, |p| p.attempts) + 1 } else { 0 };
    let outcome = outcome.map(serde_json::to_string).transpose()?;
    conn.execute(
        "INSERT INTO skill_pr_outcomes (pr_url, verdict, checked_at, settled_at, attempts, outcome) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(pr_url) DO UPDATE SET verdict = ?2, checked_at = ?3, settled_at = ?4, attempts = ?5, outcome = ?6",
        params![url, verdict, now, settled_at, attempts, outcome],
    )?;
    Ok(())
}

/// A pull request that is open (again) has nothing to remember.
pub fn unsettle_pr(conn: &Connection, url: &str) -> Result<()> {
    conn.execute("DELETE FROM skill_pr_outcomes WHERE pr_url = ?1", [url])?;
    Ok(())
}

pub fn sessions_with_pr(conn: &Connection) -> Result<Vec<SessionPr>> {
    let mut stmt = conn.prepare("SELECT session_id, pr_url FROM session_stats WHERE pr_url IS NOT NULL ORDER BY last_ts DESC")?;
    let sessions = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut inv = conn.prepare("SELECT id, skill FROM skill_invocations WHERE session_id = ?1")?;
    sessions
        .into_iter()
        .map(|(session_id, pr_url)| {
            let invocations = inv.query_map([&session_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(SessionPr { session_id, pr_url, invocations })
        })
        .collect()
}

pub fn session_prompts(conn: &Connection, since: &str) -> Result<Vec<SessionPrompts>> {
    let mut stmt = conn.prepare(
        "SELECT s.session_id, s.prompt_text, s.last_ts, (SELECT group_concat(DISTINCT skill) FROM skill_invocations i WHERE i.session_id = s.session_id)
         FROM session_stats s WHERE s.prompt_text != '' AND COALESCE(s.last_ts, s.updated_at) >= ?1 ORDER BY s.last_ts DESC",
    )?;
    let rows = stmt
        .query_map([since], |r| {
            let used: Option<String> = r.get(3)?;
            Ok(SessionPrompts { session_id: r.get(0)?, prompt_text: r.get(1)?, last_ts: r.get(2)?, skills_used: used.unwrap_or_default().split(',').filter(|s| !s.is_empty()).map(str::to_owned).collect() })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Per-skill counts in a time range: `(uses, uses followed by a correction)`.
pub fn use_counts(conn: &Connection, skill: &str, from: &str, to: &str) -> Result<(u32, u32)> {
    Ok(conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(EXISTS(SELECT 1 FROM quality_signals q WHERE q.invocation_id = i.id AND q.kind = 'correction')), 0)
         FROM skill_invocations i WHERE i.skill = ?1 AND i.started_at >= ?2 AND i.started_at < ?3",
        params![skill, from, to],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}

pub struct SkillCounts {
    pub skill: String,
    pub uses: u32,
    pub recent: u32,
    pub last_used: Option<String>,
    pub corrected: u32,
    pub failed: u32,
    pub up: u32,
    pub down: u32,
    pub merged: u32,
}

/// One row per skill that was ever invoked. `recent_from` bounds the uses-per-week window.
pub fn skill_counts(conn: &Connection, recent_from: &str) -> Result<Vec<SkillCounts>> {
    let has = |kinds: &str| format!("COALESCE(SUM(EXISTS(SELECT 1 FROM quality_signals q WHERE q.invocation_id = i.id AND q.kind IN ({kinds}))), 0)");
    let sql = format!(
        "SELECT i.skill, COUNT(*), COALESCE(SUM(i.started_at >= ?1), 0), MAX(i.started_at), {}, {}, {}, {}, {}
         FROM skill_invocations i GROUP BY i.skill ORDER BY COUNT(*) DESC, i.skill",
        has("'correction'"),
        has("'tool_failure','permission_denied','interrupt'"),
        has("'rating_up'"),
        has("'rating_down'"),
        has("'pr_merged'"),
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map([recent_from], |r| {
            Ok(SkillCounts { skill: r.get(0)?, uses: r.get(1)?, recent: r.get(2)?, last_used: r.get(3)?, corrected: r.get(4)?, failed: r.get(5)?, up: r.get(6)?, down: r.get(7)?, merged: r.get(8)? })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}
