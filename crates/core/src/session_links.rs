//! The pull requests each session acted on (opened, pushed to, commented on). Claude Code writes a typed `pr-link` record
//! into the transcript each time (the agents crate reads them, `cockpit_agents::session_pr`); the user can link or
//! detach one by hand. Most chats start in a scratch folder and `cd` into a clone, so their folder never finds their PRs;
//! these links do. Core owns them because both the agents crate (writer) and the ops crate (grouping, a session's PRs) need them.
use crate::refs::{self, Ref};
use crate::{text_enum, Db};
use anyhow::{bail, ensure, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

text_enum!(LinkSource { Transcript, User });

/// One `session_pr_links` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionPrLink {
    pub session_id: String,
    /// `owner/name`.
    pub repo: String,
    pub number: i64,
    /// The pull request's canonical URL.
    pub url: String,
    pub source: LinkSource,
    pub first_seen_at: String,
}

impl SessionPrLink {
    pub fn pr(&self) -> Ref {
        Ref::GithubPr { repo: self.repo.clone(), number: self.number }
    }
}

const COLS: &str = "session_id, repo, number, url, source, first_seen_at";

fn from_row(r: &rusqlite::Row) -> rusqlite::Result<SessionPrLink> {
    Ok(SessionPrLink { session_id: r.get(0)?, repo: r.get(1)?, number: r.get(2)?, url: r.get(3)?, source: r.get(4)?, first_seen_at: r.get(5)? })
}

pub struct SessionLinkService<'a> {
    db: &'a Db,
}

impl<'a> SessionLinkService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Records that the session acted on the pull request at `url` (`first_seen_at`: when, else now). The first sighting
    /// is kept. A transcript record does not bring back a link the user detached; the user linking it again does.
    pub fn record(&self, session_id: &str, url: &str, source: LinkSource, first_seen_at: Option<&str>) -> Result<SessionPrLink> {
        let conn = self.db.conn()?;
        Self::record_on(&conn, session_id, url, source, first_seen_at)
    }

    /// `record` on `conn` (a caller's transaction).
    pub fn record_on(conn: &Connection, session_id: &str, url: &str, source: LinkSource, first_seen_at: Option<&str>) -> Result<SessionPrLink> {
        let Some(Ref::GithubPr { repo, number }) = refs::parse(url) else { bail!("`{}` is not a GitHub pull request link", url.trim()) };
        let url = Ref::GithubPr { repo: repo.clone(), number }.url();
        let link = SessionPrLink { session_id: session_id.to_owned(), repo, number, url, source, first_seen_at: first_seen_at.map_or_else(crate::now, str::to_owned) };
        conn.execute(
            "INSERT INTO session_pr_links (session_id, repo, number, url, source, first_seen_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(session_id, repo, number) DO UPDATE SET detached_at = NULL, source = excluded.source WHERE detached_at IS NOT NULL AND excluded.source = 'user'",
            params![link.session_id, link.repo, link.number, link.url, link.source, link.first_seen_at],
        )?;
        Ok(link)
    }

    /// The user took the pull request off the session: it no longer counts.
    pub fn detach(&self, session_id: &str, repo: &str, number: i64) -> Result<()> {
        let n = self.db.conn()?.execute("UPDATE session_pr_links SET detached_at = ?4 WHERE session_id = ?1 AND repo = ?2 AND number = ?3 AND detached_at IS NULL", params![session_id, repo, number, crate::now()])?;
        ensure!(n == 1, "session {session_id} has no link to {repo}#{number}");
        Ok(())
    }

    /// Every session's links that count, by session then first seen.
    pub fn list(&self) -> Result<Vec<SessionPrLink>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare_cached(&format!("SELECT {COLS} FROM session_pr_links WHERE detached_at IS NULL ORDER BY session_id, first_seen_at, repo, number"))?;
        let rows = stmt.query_map([], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The session's links that count, and its child sessions' (and theirs), first seen first.
    pub fn of_session(&self, session_id: &str) -> Result<Vec<SessionPrLink>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare_cached(&format!(
            "WITH RECURSIVE tree(id) AS (SELECT ?1 UNION SELECT s.id FROM sessions s JOIN tree t ON s.parent_session_id = t.id)
             SELECT {COLS} FROM session_pr_links WHERE detached_at IS NULL AND session_id IN (SELECT id FROM tree) ORDER BY first_seen_at, repo, number, session_id"
        ))?;
        let rows = stmt.query_map([session_id], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The sessions that acted on the pull request (links that count), the first to see it first.
    pub fn of_pull_request(&self, repo: &str, number: i64) -> Result<Vec<SessionPrLink>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare_cached(&format!("SELECT {COLS} FROM session_pr_links WHERE detached_at IS NULL AND repo = ?1 COLLATE NOCASE AND number = ?2 ORDER BY first_seen_at, session_id"))?;
        let rows = stmt.query_map(params![repo, number], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::{SessionSeen, SessionService};
    use crate::types::{Harness, SessionOrigin, SessionState};

    #[test]
    fn links_keep_their_first_sighting_roll_up_children_and_stay_detached() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let sessions = SessionService::new(&db);
        for id in ["s1", "child", "other"] {
            sessions.seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin: SessionOrigin::Terminal, state: SessionState::Done, cwd: None, transcript_path: None }).unwrap();
        }
        sessions.set_field("child", "parent_session_id", Some("s1")).unwrap();
        let links = SessionLinkService::new(&db);
        links.record("s1", "https://github.com/acme/web/pull/7/files", LinkSource::Transcript, Some("2026-03-01T10:00:00Z")).unwrap();
        links.record("s1", "https://github.com/acme/web/pull/7", LinkSource::Transcript, Some("2026-03-02T10:00:00Z")).unwrap();
        links.record("child", "https://github.com/acme/api/pull/3", LinkSource::Transcript, Some("2026-03-01T11:00:00Z")).unwrap();
        links.record("other", "https://github.com/acme/web/pull/7", LinkSource::Transcript, Some("2026-02-01T10:00:00Z")).unwrap();
        assert!(links.record("s1", "https://github.com/acme/web/issues/7", LinkSource::User, None).is_err());

        let of = |id: &str| links.of_session(id).unwrap().into_iter().map(|l| (l.session_id, l.url, l.first_seen_at)).collect::<Vec<_>>();
        assert_eq!(
            of("s1"),
            [
                ("s1".to_owned(), "https://github.com/acme/web/pull/7".to_owned(), "2026-03-01T10:00:00Z".to_owned()),
                ("child".to_owned(), "https://github.com/acme/api/pull/3".to_owned(), "2026-03-01T11:00:00Z".to_owned()),
            ],
            "the first sighting, and the child's link"
        );
        assert_eq!(of("child").len(), 1, "a child does not get its parent's");
        assert_eq!(links.of_pull_request("Acme/Web", 7).unwrap().iter().map(|l| l.session_id.as_str()).collect::<Vec<_>>(), ["other", "s1"], "first to see it first");

        // Detached, it no longer counts, and the transcript does not bring it back; the user linking it again does.
        links.detach("s1", "acme/web", 7).unwrap();
        assert!(links.detach("s1", "acme/web", 7).is_err());
        links.record("s1", "https://github.com/acme/web/pull/7", LinkSource::Transcript, None).unwrap();
        assert_eq!(of("s1").len(), 1);
        links.record("s1", "https://github.com/acme/web/pull/7", LinkSource::User, None).unwrap();
        assert_eq!(links.of_session("s1").unwrap().iter().find(|l| l.number == 7).map(|l| l.source), Some(LinkSource::User));
        assert_eq!(links.list().unwrap().len(), 3);
    }
}
