//! `prompt_history` and `session_rewinds` rows.
use crate::claude::transcript::RewindPoint;
use anyhow::Result;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

/// A prompt that was sent from the app.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PromptEntry {
    pub text: String,
    pub session_id: Option<String>,
    /// RFC3339 UTC.
    pub created_at: String,
}

/// Remembers a prompt for the folder it was sent in. Empty prompts are not kept.
pub fn add_prompt(db: &Db, cwd: &str, session_id: Option<&str>, text: &str) -> Result<()> {
    if text.trim().is_empty() {
        return Ok(());
    }
    db.conn()?.execute("INSERT INTO prompt_history (id, cwd, session_id, text, created_at) VALUES (?1, ?2, ?3, ?4, ?5)", params![cockpit_core::new_id(), cwd, session_id, text, cockpit_core::now()])?;
    Ok(())
}

/// The folder's prompts, newest first, each text once (its latest use). `query` keeps the ones that contain it.
pub fn prompts(db: &Db, cwd: &str, query: Option<&str>, limit: usize) -> Result<Vec<PromptEntry>> {
    let conn = db.conn()?;
    let pattern = format!("%{}%", query.unwrap_or_default().trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
    let mut stmt = conn.prepare(
        "SELECT text, session_id, created_at FROM prompt_history p WHERE cwd = ?1 AND text LIKE ?2 ESCAPE '\\'
           AND rowid = (SELECT MAX(rowid) FROM prompt_history q WHERE q.cwd = p.cwd AND q.text = p.text)
         ORDER BY rowid DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![cwd, pattern, limit as i64], |r| Ok(PromptEntry { text: r.get(0)?, session_id: r.get(1)?, created_at: r.get(2)? }))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn set_rewind(db: &Db, session_id: &str, point: &RewindPoint) -> Result<()> {
    db.conn()?.execute(
        "INSERT INTO session_rewinds (session_id, resume_at, old_leaf, created_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(session_id) DO UPDATE SET resume_at = excluded.resume_at, old_leaf = excluded.old_leaf, created_at = excluded.created_at",
        params![session_id, point.resume_at, point.old_leaf, cockpit_core::now()],
    )?;
    Ok(())
}

/// Where the session's conversation was last rewound to. Whether that still holds is for the
/// transcript to say (`RewindPoint::old_leaf`).
pub fn rewind(db: &Db, session_id: &str) -> Result<Option<RewindPoint>> {
    Ok(db.conn()?.query_row("SELECT resume_at, old_leaf FROM session_rewinds WHERE session_id = ?1", [session_id], |r| Ok(RewindPoint { resume_at: r.get(0)?, old_leaf: r.get(1)? })).optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_history_is_per_folder_newest_first_and_deduplicated() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        for (cwd, text) in [("/work/app", "fix the login bug"), ("/work/app", "run the tests"), ("/work/other", "elsewhere"), ("/work/app", "fix the login bug"), ("/work/app", "  ")] {
            add_prompt(&db, cwd, Some("s1"), text).unwrap();
        }
        let texts = |query: Option<&str>| prompts(&db, "/work/app", query, 10).unwrap().into_iter().map(|p| p.text).collect::<Vec<_>>();
        assert_eq!(texts(None), ["fix the login bug", "run the tests"]);
        assert_eq!(texts(Some("TESTS")), ["run the tests"]);
        assert!(texts(Some("100%")).is_empty());

        assert_eq!(rewind(&db, "s1").unwrap(), None);
        set_rewind(&db, "s1", &RewindPoint { resume_at: "a1".into(), old_leaf: "z9".into() }).unwrap();
        set_rewind(&db, "s1", &RewindPoint { resume_at: "a2".into(), old_leaf: "z9".into() }).unwrap();
        assert_eq!(rewind(&db, "s1").unwrap().unwrap().resume_at, "a2");
    }
}
