use super::types::{Finding, FindingState, PrAnalysis, Review, ReviewFilter, ReviewStatus};
use anyhow::Result;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension, Row};

pub struct ReviewStore<'a> {
    db: &'a Db,
}

const REVIEW_COLS: &str = "r.id, r.target_key, r.work_item_id, r.session_id, r.repo, r.pr_number, r.folder, r.branch, r.base_sha, r.head_sha, r.incremental, r.status, r.summary, r.error, r.cost_usd, r.created_at, r.finished_at, \
    (SELECT COUNT(*) FROM review_findings f WHERE f.review_id = r.id), (SELECT COUNT(*) FROM review_findings f WHERE f.review_id = r.id AND f.validated = 1)";
const FINDING_COLS: &str = "id, review_id, target_key, file, line_start, line_end, severity, title, explanation, suggested_fix, validated, validation_note, state, state_changed_at, sent_session_id, posted_url, created_at";

fn review(r: &Row) -> rusqlite::Result<Review> {
    Ok(Review {
        id: r.get(0)?,
        target_key: r.get(1)?,
        work_item_id: r.get(2)?,
        session_id: r.get(3)?,
        repo: r.get(4)?,
        pr_number: r.get(5)?,
        folder: r.get(6)?,
        branch: r.get(7)?,
        base_sha: r.get(8)?,
        head_sha: r.get(9)?,
        incremental: r.get(10)?,
        status: r.get(11)?,
        summary: r.get(12)?,
        error: r.get(13)?,
        cost_usd: r.get(14)?,
        created_at: r.get(15)?,
        finished_at: r.get(16)?,
        finding_count: r.get(17)?,
        validated_count: r.get(18)?,
    })
}

fn finding(r: &Row) -> rusqlite::Result<Finding> {
    Ok(Finding {
        id: r.get(0)?,
        review_id: r.get(1)?,
        target_key: r.get(2)?,
        file: r.get(3)?,
        line_start: r.get(4)?,
        line_end: r.get(5)?,
        severity: r.get(6)?,
        title: r.get(7)?,
        explanation: r.get(8)?,
        suggested_fix: r.get(9)?,
        validated: r.get(10)?,
        validation_note: r.get(11)?,
        state: r.get(12)?,
        state_changed_at: r.get(13)?,
        sent_session_id: r.get(14)?,
        posted_url: r.get(15)?,
        created_at: r.get(16)?,
    })
}

impl<'a> ReviewStore<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    pub fn insert(&self, r: &Review) -> Result<()> {
        self.db.conn()?.execute(
            "INSERT INTO reviews (id, target_key, work_item_id, session_id, repo, pr_number, folder, branch, base_sha, head_sha, incremental, status, summary, error, cost_usd, created_at, finished_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
            params![r.id, r.target_key, r.work_item_id, r.session_id, r.repo, r.pr_number, r.folder, r.branch, r.base_sha, r.head_sha, r.incremental, r.status, r.summary, r.error, r.cost_usd, r.created_at, r.finished_at],
        )?;
        Ok(())
    }

    pub fn finish(&self, r: &Review) -> Result<()> {
        self.db.conn()?.execute(
            "UPDATE reviews SET base_sha = ?2, head_sha = ?3, incremental = ?4, status = ?5, summary = ?6, error = ?7, cost_usd = ?8, finished_at = ?9, branch = ?10 WHERE id = ?1",
            params![r.id, r.base_sha, r.head_sha, r.incremental, r.status, r.summary, r.error, r.cost_usd, r.finished_at, r.branch],
        )?;
        Ok(())
    }

    pub fn get(&self, id: &str) -> Result<Option<Review>> {
        Ok(self.db.conn()?.query_row(&format!("SELECT {REVIEW_COLS} FROM reviews r WHERE r.id = ?1"), [id], review).optional()?)
    }

    pub fn list(&self, f: &ReviewFilter) -> Result<Vec<Review>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {REVIEW_COLS} FROM reviews r WHERE (?1 IS NULL OR r.work_item_id = ?1) AND (?2 IS NULL OR r.session_id = ?2) AND (?3 IS NULL OR r.repo = ?3) AND (?4 IS NULL OR r.pr_number = ?4) ORDER BY r.created_at DESC, r.rowid DESC LIMIT ?5"
        ))?;
        let rows = stmt.query_map(params![f.work_item_id, f.session_id, f.repo, f.pr_number, f.limit.unwrap_or(50)], review)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The newest finished review of the target that reached a commit.
    pub fn last_done(&self, target_key: &str) -> Result<Option<Review>> {
        Ok(self
            .db
            .conn()?
            .query_row(&format!("SELECT {REVIEW_COLS} FROM reviews r WHERE r.target_key = ?1 AND r.status = ?2 AND r.head_sha IS NOT NULL ORDER BY r.created_at DESC, r.rowid DESC LIMIT 1"), params![target_key, ReviewStatus::Done], review)
            .optional()?)
    }

    pub fn add_finding(&self, f: &Finding) -> Result<()> {
        self.db.conn()?.execute(
            &format!("INSERT INTO review_findings ({FINDING_COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)"),
            params![f.id, f.review_id, f.target_key, f.file, f.line_start, f.line_end, f.severity, f.title, f.explanation, f.suggested_fix, f.validated, f.validation_note, f.state, f.state_changed_at, f.sent_session_id, f.posted_url, f.created_at],
        )?;
        Ok(())
    }

    pub fn set_validation(&self, id: &str, validated: bool, note: &str) -> Result<()> {
        self.db.conn()?.execute("UPDATE review_findings SET validated = ?2, validation_note = ?3 WHERE id = ?1", params![id, validated, note])?;
        Ok(())
    }

    pub fn findings_of_review(&self, review_id: &str) -> Result<Vec<Finding>> {
        self.findings_where("review_id = ?1", review_id)
    }

    /// Every finding ever raised on the target, oldest first.
    pub fn findings_of_target(&self, target_key: &str) -> Result<Vec<Finding>> {
        self.findings_where("target_key = ?1", target_key)
    }

    fn findings_where(&self, clause: &str, value: &str) -> Result<Vec<Finding>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {FINDING_COLS} FROM review_findings WHERE {clause} ORDER BY created_at, severity, rowid"))?;
        let rows = stmt.query_map([value], finding)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn finding(&self, id: &str) -> Result<Option<Finding>> {
        Ok(self.db.conn()?.query_row(&format!("SELECT {FINDING_COLS} FROM review_findings WHERE id = ?1"), [id], finding).optional()?)
    }

    pub fn set_state(&self, id: &str, state: FindingState, session: Option<&str>, url: Option<&str>) -> Result<()> {
        self.db.conn()?.execute(
            "UPDATE review_findings SET state = ?2, state_changed_at = ?3, sent_session_id = COALESCE(?4, sent_session_id), posted_url = COALESCE(?5, posted_url) WHERE id = ?1",
            params![id, state, cockpit_core::now(), session, url],
        )?;
        Ok(())
    }

    pub fn analysis(&self, repo: &str, number: i64, head_sha: &str) -> Result<Option<PrAnalysis>> {
        let row = self
            .db
            .conn()?
            .query_row("SELECT head_sha, summary, risk, risk_reason, checks, cost_usd, created_at FROM pr_analyses WHERE repo = ?1 AND number = ?2 AND head_sha = ?3", params![repo, number, head_sha], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, f64>(5)?, r.get::<_, String>(6)?))
            })
            .optional()?;
        Ok(row.map(|(head_sha, summary, risk, risk_reason, checks, cost_usd, created_at)| PrAnalysis { head_sha, summary, risk, risk_reason, what_to_check: serde_json::from_str(&checks).unwrap_or_default(), cost_usd, created_at }))
    }

    pub fn save_analysis(&self, repo: &str, number: i64, a: &PrAnalysis) -> Result<()> {
        self.db.conn()?.execute(
            "INSERT OR REPLACE INTO pr_analyses (repo, number, head_sha, summary, risk, risk_reason, checks, cost_usd, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![repo, number, a.head_sha, a.summary, a.risk, a.risk_reason, serde_json::to_string(&a.what_to_check)?, a.cost_usd, a.created_at],
        )?;
        Ok(())
    }
}
