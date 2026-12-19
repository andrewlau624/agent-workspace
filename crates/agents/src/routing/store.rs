//! Rows of `model_turns`, `model_prices`, `model_aliases` and `usage_windows`.
use super::types::{ListPrice, ModelTurn, UsageWindow};
use anyhow::Result;
use cockpit_core::types::Harness;
use cockpit_core::Db;
use rusqlite::params;

pub fn insert_turn(db: &Db, session_id: &str, harness: Harness, turn: &ModelTurn) -> Result<()> {
    db.conn()?.execute(
        "INSERT INTO model_turns (session_id, harness, model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, cost_usd, timed_output_tokens, generation_ms, recorded_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![session_id, harness, turn.model, count(turn.input_tokens)?, count(turn.output_tokens)?, count(turn.cache_read_tokens)?, count(turn.cache_write_tokens)?, turn.cost_usd, count(turn.timed_output_tokens)?, turn.generation_ms.map(count).transpose()?, cockpit_core::now()],
    )?;
    Ok(())
}

/// SQLite integers are signed; a token count or duration beyond `i64` is not a real one.
fn count(n: u64) -> Result<i64> {
    Ok(i64::try_from(n)?)
}

/// The sums of one model's turns.
pub struct TurnTotals {
    pub harness: Harness,
    pub model: String,
    pub turns: u64,
    pub output_tokens: u64,
    /// Cost and output tokens over the turns that reported a cost.
    pub cost_usd: Option<f64>,
    pub costed_output_tokens: u64,
    pub timed_output_tokens: u64,
    pub generation_ms: u64,
    pub last_used: String,
}

pub fn turn_totals(db: &Db) -> Result<Vec<TurnTotals>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare(
        "SELECT harness, model, COUNT(*), SUM(output_tokens), SUM(cost_usd), COALESCE(SUM(CASE WHEN cost_usd IS NOT NULL THEN output_tokens END), 0),
                COALESCE(SUM(CASE WHEN generation_ms IS NOT NULL THEN timed_output_tokens END), 0), COALESCE(SUM(generation_ms), 0), MAX(recorded_at)
         FROM model_turns GROUP BY harness, model",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(TurnTotals {
                harness: r.get(0)?,
                model: r.get(1)?,
                turns: r.get::<_, i64>(2)?.unsigned_abs(),
                output_tokens: r.get::<_, i64>(3)?.unsigned_abs(),
                cost_usd: r.get(4)?,
                costed_output_tokens: r.get::<_, i64>(5)?.unsigned_abs(),
                timed_output_tokens: r.get::<_, i64>(6)?.unsigned_abs(),
                generation_ms: r.get::<_, i64>(7)?.unsigned_abs(),
                last_used: r.get(8)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Replaces a harness's list prices with `prices` (a provider that dropped a model drops its price).
/// The same list again writes nothing: this runs on every model list, and a write bumps the table's change topic.
pub fn set_prices(db: &Db, harness: Harness, prices: &[(String, ListPrice)]) -> Result<()> {
    let mut stored: Vec<(String, ListPrice)> = self::prices(db)?.into_iter().filter(|(h, _, _)| *h == harness).map(|(_, model, price)| (model, price)).collect();
    let mut wanted = prices.to_vec();
    stored.sort_by(|a, b| a.0.cmp(&b.0));
    wanted.sort_by(|a, b| a.0.cmp(&b.0));
    if stored == wanted {
        return Ok(());
    }
    let mut conn = db.conn()?;
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM model_prices WHERE harness = ?1", [harness])?;
    let now = cockpit_core::now();
    for (model, price) in prices {
        tx.execute("INSERT INTO model_prices (harness, model, input_per_m, output_per_m, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)", params![harness, model, price.input_per_m, price.output_per_m, now])?;
    }
    tx.commit()?;
    Ok(())
}

pub fn prices(db: &Db) -> Result<Vec<(Harness, String, ListPrice)>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare("SELECT harness, model, input_per_m, output_per_m FROM model_prices")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, ListPrice { input_per_m: r.get(2)?, output_per_m: r.get(3)? })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// A name that still resolves to the same model is not written: a write bumps the table's change topic, and this runs on every model list.
pub fn set_aliases(db: &Db, harness: Harness, aliases: &[(String, String)]) -> Result<()> {
    let conn = db.conn()?;
    let now = cockpit_core::now();
    for (alias, model) in aliases {
        conn.execute(
            "INSERT INTO model_aliases (harness, alias, model, updated_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(harness, alias) DO UPDATE SET model = excluded.model, updated_at = excluded.updated_at WHERE model IS NOT excluded.model",
            params![harness, alias, model, now],
        )?;
    }
    Ok(())
}

pub fn aliases(db: &Db) -> Result<Vec<(Harness, String, String)>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare("SELECT harness, alias, model FROM model_aliases")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn upsert_window(db: &Db, w: &UsageWindow) -> Result<()> {
    db.conn()?.execute(
        "INSERT INTO usage_windows (kind, used_percent, resets_at, status, is_using_overage, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(kind) DO UPDATE SET used_percent = excluded.used_percent, resets_at = excluded.resets_at, status = excluded.status,
           is_using_overage = excluded.is_using_overage, updated_at = excluded.updated_at",
        params![w.kind, w.used_percent, w.resets_at, w.status, w.is_using_overage, w.updated_at],
    )?;
    Ok(())
}

pub fn windows(db: &Db) -> Result<Vec<UsageWindow>> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare("SELECT kind, used_percent, resets_at, status, is_using_overage, updated_at FROM usage_windows")?;
    let rows = stmt
        .query_map([], |r| Ok(UsageWindow { kind: r.get(0)?, used_percent: r.get(1)?, resets_at: r.get(2)?, status: r.get(3)?, is_using_overage: r.get(4)?, updated_at: r.get(5)? }))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}
