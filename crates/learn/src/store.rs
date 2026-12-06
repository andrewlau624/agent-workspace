//! Persistence for the three learn tables. `body` JSON is the record; columns are filter copies.
use crate::types::*;
use anyhow::{bail, Context, Result};
use cockpit_core::Db;
use rusqlite::{params, ToSql};
use serde::de::DeserializeOwned;

pub struct Store<'a> {
    db: &'a Db,
}

impl<'a> Store<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    fn load<T: DeserializeOwned>(&self, table: &str, filter: &str, args: &[&dyn ToSql]) -> Result<Vec<T>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT body FROM {table} WHERE {filter} ORDER BY created_at, rowid"))?;
        let bodies = stmt.query_map(args, |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        bodies.iter().map(|b| serde_json::from_str(b).with_context(|| format!("corrupt row in {table}"))).collect()
    }

    /// Finds one row by id or unique id prefix (ids are long; the CLI prints the first 8 chars).
    fn one<T: DeserializeOwned>(&self, table: &str, id: &str) -> Result<T> {
        let mut rows: Vec<T> = self.load(table, "id LIKE ?1 || '%'", &[&id])?;
        match rows.len() {
            1 => Ok(rows.remove(0)),
            0 => bail!("no row in {table} with id {id}"),
            n => bail!("id prefix {id} matches {n} rows in {table}"),
        }
    }

    pub fn save_candidate(&self, c: &Candidate) -> Result<()> {
        self.db.conn()?.execute(
            "INSERT INTO learn_candidates (id, state, source, session_id, skill, rule_id, source_ref, created_at, body)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET state = ?2, skill = ?5, rule_id = ?6, body = ?9",
            params![c.id, c.state, c.source, c.session_id, c.skill, c.rule_id, c.source_ref, c.created_at, serde_json::to_string(c)?],
        )?;
        Ok(())
    }

    pub fn candidates(&self, state: Option<CandidateState>) -> Result<Vec<Candidate>> {
        self.load("learn_candidates", "(?1 IS NULL OR state = ?1)", &[&state])
    }

    pub fn has_source_ref(&self, source_ref: &str) -> Result<bool> {
        Ok(self.db.conn()?.query_row("SELECT COUNT(*) FROM learn_candidates WHERE source_ref = ?1", [source_ref], |r| r.get::<_, u32>(0))? > 0)
    }

    pub fn save_rule(&self, r: &Rule) -> Result<()> {
        self.db.conn()?.execute(
            "INSERT INTO learn_rules (id, state, target_kind, target_path, created_at, body) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET state = ?2, body = ?6",
            params![r.id, r.state, r.target_kind, r.target_path, r.created_at, serde_json::to_string(r)?],
        )?;
        Ok(())
    }

    pub fn rules(&self, state: Option<RuleState>) -> Result<Vec<Rule>> {
        self.load("learn_rules", "(?1 IS NULL OR state = ?1)", &[&state])
    }

    pub fn rule(&self, id: &str) -> Result<Rule> {
        self.one("learn_rules", id)
    }

    pub fn save_proposal(&self, p: &Proposal) -> Result<()> {
        self.db.conn()?.execute(
            "INSERT INTO learn_proposals (id, state, tier, target_kind, target_path, inbox_item_id, created_at, body)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET state = ?2, inbox_item_id = ?6, body = ?8",
            params![p.id, p.state, p.tier, p.target_kind, p.target_path, p.inbox_item_id, p.created_at, serde_json::to_string(p)?],
        )?;
        Ok(())
    }

    pub fn proposals(&self, state: Option<ProposalState>) -> Result<Vec<Proposal>> {
        self.load("learn_proposals", "(?1 IS NULL OR state = ?1)", &[&state])
    }

    pub fn proposal(&self, id: &str) -> Result<Proposal> {
        self.one("learn_proposals", id)
    }
}
