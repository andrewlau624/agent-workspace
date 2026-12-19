//! The one inbox: questions, permissions, decisions, learnings, notices, digests.
//! Any crate creates items; the app shows them and sends notifications; answers are JSON.
use crate::types::{InboxKind, InboxState};
use crate::Db;
use anyhow::Result;
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InboxItem {
    pub id: String,
    pub kind: InboxKind,
    pub state: InboxState,
    pub session_id: Option<String>,
    pub work_item_id: Option<String>,
    pub title: String,
    pub body: String,
    pub payload: Value,
    pub answer: Option<Value>,
    pub notified_at: Option<String>,
    pub created_at: String,
    pub answered_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewInboxItem {
    pub kind: InboxKind,
    pub session_id: Option<String>,
    pub work_item_id: Option<String>,
    pub title: String,
    pub body: String,
    pub payload: Value,
}

const COLS: &str = "id, kind, state, session_id, work_item_id, title, body, payload, answer, notified_at, created_at, answered_at";

fn json_col(r: &Row, i: usize) -> rusqlite::Result<Value> {
    let s: String = r.get(i)?;
    serde_json::from_str(&s).map_err(|e| rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, Box::new(e)))
}

fn from_row(r: &Row) -> rusqlite::Result<InboxItem> {
    let answer: Option<String> = r.get(8)?;
    Ok(InboxItem {
        id: r.get(0)?, kind: r.get(1)?, state: r.get(2)?, session_id: r.get(3)?, work_item_id: r.get(4)?, title: r.get(5)?,
        body: r.get(6)?, payload: json_col(r, 7)?,
        answer: answer.map(|s| serde_json::from_str(&s)).transpose().map_err(|e| rusqlite::Error::FromSqlConversionFailure(8, rusqlite::types::Type::Text, Box::new(e)))?,
        notified_at: r.get(9)?, created_at: r.get(10)?, answered_at: r.get(11)?,
    })
}

pub struct InboxService<'a> {
    db: &'a Db,
}

impl<'a> InboxService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    pub fn create(&self, item: NewInboxItem) -> Result<String> {
        let id = crate::new_id();
        self.db.conn()?.execute(
            "INSERT INTO inbox_items (id, kind, state, session_id, work_item_id, title, body, payload, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![id, item.kind, InboxState::Open, item.session_id, item.work_item_id, item.title, item.body, item.payload.to_string(), crate::now()],
        )?;
        Ok(id)
    }

    pub fn get(&self, id: &str) -> Result<Option<InboxItem>> {
        Ok(self.db.conn()?.query_row(&format!("SELECT {COLS} FROM inbox_items WHERE id = ?1"), [id], from_row).optional()?)
    }

    /// Oldest first, so the longest-waiting item is on top.
    pub fn list(&self, state: Option<InboxState>, kind: Option<InboxKind>) -> Result<Vec<InboxItem>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {COLS} FROM inbox_items WHERE (?1 IS NULL OR state = ?1) AND (?2 IS NULL OR kind = ?2) ORDER BY created_at, id"
        ))?;
        let rows = stmt.query_map(params![state, kind], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Answers an open item. Fails if it is missing or already closed.
    pub fn answer(&self, id: &str, answer: &Value) -> Result<()> {
        self.close(id, InboxState::Answered, Some(answer))
    }

    pub fn dismiss(&self, id: &str) -> Result<()> {
        self.close(id, InboxState::Dismissed, None)
    }

    fn close(&self, id: &str, state: InboxState, answer: Option<&Value>) -> Result<()> {
        let n = self.db.conn()?.execute(
            "UPDATE inbox_items SET state = ?2, answer = ?3, answered_at = ?4 WHERE id = ?1 AND state = ?5",
            params![id, state, answer.map(Value::to_string), crate::now(), InboxState::Open],
        )?;
        anyhow::ensure!(n == 1, "inbox item {id} is not open");
        Ok(())
    }

    /// Removes notices and digests (news, not questions) that were closed before `before`. Questions, decisions and
    /// learnings stay: a run, a rule or a chat may still point at them. Returns how many went.
    pub fn prune_closed_news(&self, before: &str) -> Result<usize> {
        Ok(self.db.conn()?.execute(
            "DELETE FROM inbox_items WHERE state <> ?1 AND kind IN (?2, ?3) AND COALESCE(answered_at, created_at) < ?4",
            params![InboxState::Open, InboxKind::Notice, InboxKind::Digest, before],
        )?)
    }

    /// Open items no notification was sent for yet; the caller notifies, then calls `mark_notified`.
    pub fn unnotified(&self) -> Result<Vec<InboxItem>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM inbox_items WHERE state = ?1 AND notified_at IS NULL ORDER BY created_at, id"))?;
        let rows = stmt.query_map(params![InboxState::Open], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn mark_notified(&self, id: &str) -> Result<()> {
        self.db.conn()?.execute("UPDATE inbox_items SET notified_at = ?2 WHERE id = ?1", params![id, crate::now()])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_answer_once() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let inbox = InboxService::new(&db);
        let id = inbox.create(NewInboxItem { kind: InboxKind::Decision, session_id: None, work_item_id: None, title: "Ship?".into(), body: String::new(), payload: serde_json::json!({"options": ["yes", "no"]}) }).unwrap();
        assert_eq!(inbox.unnotified().unwrap().len(), 1);
        inbox.mark_notified(&id).unwrap();
        assert!(inbox.unnotified().unwrap().is_empty());
        inbox.answer(&id, &serde_json::json!({"choice": "yes"})).unwrap();
        assert!(inbox.answer(&id, &serde_json::json!({})).is_err());
        let item = inbox.get(&id).unwrap().unwrap();
        assert_eq!(item.state, InboxState::Answered);
        assert_eq!(item.answer.unwrap()["choice"], "yes");
        assert!(inbox.list(Some(InboxState::Open), None).unwrap().is_empty());
    }
}
