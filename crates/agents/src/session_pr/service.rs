//! Reads new `pr-link` records out of Claude Code transcripts into core's session links.
use super::store;
use super::types::Scan;
use crate::claude::transcript;
use anyhow::Result;
use cockpit_core::refs::{self, Ref};
use cockpit_core::session_links::{LinkSource, SessionLinkService};
use cockpit_core::sessions::SessionService;
use cockpit_core::types::Harness;
use cockpit_core::Db;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

/// How many of the most recently updated sessions a pass looks at. Older ones were read when they were recent.
const SCAN_SESSIONS: u32 = 300;

/// The sessions whose transcript a pass could not find, each with the `updated_at` it had then. The search is a read of
/// every project folder, so a session is not searched for again until its row changes (a session that has not written
/// its transcript yet does so once it does something). Kept by whoever runs the passes.
#[derive(Default)]
pub struct UnlocatedTranscripts(Mutex<HashMap<String, String>>);

pub struct SessionPrService<'a> {
    db: &'a Db,
}

impl<'a> SessionPrService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Reads what was appended to the transcripts of the recent Claude Code sessions (hosted and terminal alike) since the
    /// last pass, and records their `pr-link`s. Returns how many records were read. A transcript that cannot be read
    /// is logged and the rest go on; a session with no transcript on disk yet is tried again next pass.
    pub fn scan(&self, projects_root: &Path, unlocated: &UnlocatedTranscripts) -> Result<usize> {
        let mut read = 0;
        let sessions = SessionService::new(self.db).list(None, SCAN_SESSIONS)?;
        let mut missed = unlocated.0.lock().unwrap();
        // Only the sessions this pass looks at stay remembered.
        missed.retain(|id, _| sessions.iter().any(|s| &s.id == id));
        for session in sessions {
            if session.harness != Harness::ClaudeCode || missed.get(&session.id) == Some(&session.updated_at) {
                continue;
            }
            match self.scan_found(projects_root, &session.id) {
                Ok(Some(n)) => {
                    missed.remove(&session.id);
                    read += n;
                }
                Ok(None) => drop(missed.insert(session.id, session.updated_at)),
                Err(e) => self.db.log_error("agents.session_pr.scan", &format!("{}: {e:#}", session.id)),
            }
        }
        Ok(read)
    }

    /// `scan` of one session: its transcript from where the last pass stopped.
    pub fn scan_session(&self, projects_root: &Path, session_id: &str) -> Result<usize> {
        Ok(self.scan_found(projects_root, session_id)?.unwrap_or(0))
    }

    /// `scan_session`, `None` when the session has no transcript on disk.
    fn scan_found(&self, projects_root: &Path, session_id: &str) -> Result<Option<usize>> {
        let known = store::scan(self.db, session_id)?;
        // The path found once is kept, so a session whose row has none costs one folder scan, not one per pass.
        let path = match known.as_ref().map(|s| Path::new(&s.transcript_path)).filter(|p| p.is_file()) {
            Some(path) => path.to_path_buf(),
            None => match transcript::locate_transcript(self.db, projects_root, session_id)? {
                Some(path) => path,
                None => return Ok(None),
            },
        };
        let transcript_path = path.to_string_lossy().into_owned();
        let offset = known.filter(|s| s.transcript_path == transcript_path).map_or(0, |s| s.offset);
        if std::fs::metadata(&path)?.len() == offset {
            return Ok(Some(0));
        }
        let (links, offset) = transcript::pr_links_after(&path, offset)?;
        let mut conn = self.db.conn()?;
        let tx = conn.transaction()?;
        for link in &links {
            match refs::parse(&link.pr_url) {
                Some(Ref::GithubPr { .. }) => drop(SessionLinkService::record_on(&tx, session_id, &link.pr_url, LinkSource::Transcript, link.timestamp.as_deref())?),
                // One odd record must not stop the transcript from being read past it.
                _ => self.db.log_error("agents.session_pr.scan", &format!("{session_id}: pr-link `{}` is not a GitHub pull request link; skipped", link.pr_url)),
            }
        }
        store::put_scan(&tx, session_id, &Scan { transcript_path, offset })?;
        tx.commit()?;
        Ok(Some(links.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cockpit_core::sessions::SessionSeen;
    use cockpit_core::types::{SessionOrigin, SessionState};
    use std::io::Write;

    fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        (dir, db)
    }

    fn pr_link(number: i64, at: &str) -> String {
        format!(r#"{{"type":"pr-link","sessionId":"s1","prNumber":{number},"prUrl":"https://github.com/acme/web/pull/{number}","prRepository":"acme/web","timestamp":"{at}"}}"#)
    }

    #[test]
    fn a_session_without_a_transcript_is_searched_for_again_only_after_its_row_changes() {
        let (dir, db) = db();
        let root = dir.path().join("projects");
        std::fs::create_dir_all(&root).unwrap();
        SessionService::new(&db).seen(&SessionSeen { id: "s1", harness: Harness::ClaudeCode, origin: SessionOrigin::Terminal, state: SessionState::Working, cwd: None, transcript_path: None }).unwrap();
        let (prs, misses) = (SessionPrService::new(&db), UnlocatedTranscripts::default());
        assert_eq!(prs.scan(&root, &misses).unwrap(), 0);
        assert_eq!(misses.0.lock().unwrap().len(), 1);
        // The transcript appears, but the row has not changed since the miss: not looked for.
        let transcript = root.join("-p").join("s1.jsonl");
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, format!("{}\n", pr_link(7, "2026-03-01T10:00:00.000Z"))).unwrap();
        assert_eq!(prs.scan(&root, &misses).unwrap(), 0);
        db.conn().unwrap().execute("UPDATE sessions SET updated_at = '2099-01-01T00:00:00Z' WHERE id = 's1'", []).unwrap();
        assert_eq!(prs.scan(&root, &misses).unwrap(), 1);
        assert!(misses.0.lock().unwrap().is_empty());
    }

    #[test]
    fn pr_link_records_become_the_sessions_links_read_incrementally() {
        let (dir, db) = db();
        let root = dir.path().join("projects");
        let transcript = root.join("-Users-me-scratch-s1").join("s1.jsonl");
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        // A terminal session whose row knows no transcript: it is found under the projects root.
        SessionService::new(&db).seen(&SessionSeen { id: "s1", harness: Harness::ClaudeCode, origin: SessionOrigin::Terminal, state: SessionState::Working, cwd: None, transcript_path: None }).unwrap();
        let mut file = std::fs::File::create(&transcript).unwrap();
        writeln!(file, r#"{{"type":"user","message":{{"role":"user","content":"open a PR"}}}}"#).unwrap();
        writeln!(file, "{}", pr_link(7, "2026-03-01T10:00:00.000Z")).unwrap();
        // A line still being written is left for the next pass.
        write!(file, "{}", &pr_link(8, "2026-03-01T11:00:00.000Z")[..40]).unwrap();
        file.flush().unwrap();

        let prs = SessionPrService::new(&db);
        let misses = UnlocatedTranscripts::default();
        let links = SessionLinkService::new(&db);
        assert_eq!(prs.scan(&root, &misses).unwrap(), 1);
        let got = links.of_session("s1").unwrap();
        assert_eq!(got.iter().map(|l| (l.repo.as_str(), l.number, l.url.as_str(), l.first_seen_at.as_str())).collect::<Vec<_>>(), [("acme/web", 7, "https://github.com/acme/web/pull/7", "2026-03-01T10:00:00.000Z")]);
        assert_eq!(prs.scan(&root, &misses).unwrap(), 0, "nothing new");

        // The rest of the line, a second push to #7 and a new PR: only what was appended is read.
        writeln!(file, "{}", &pr_link(8, "2026-03-01T11:00:00.000Z")[40..]).unwrap();
        writeln!(file, "{}", pr_link(7, "2026-03-01T12:00:00.000Z")).unwrap();
        file.flush().unwrap();
        assert_eq!(prs.scan(&root, &misses).unwrap(), 2);
        let got = links.of_session("s1").unwrap();
        assert_eq!(got.iter().map(|l| (l.number, l.first_seen_at.as_str())).collect::<Vec<_>>(), [(7, "2026-03-01T10:00:00.000Z"), (8, "2026-03-01T11:00:00.000Z")], "#7 keeps its first sighting");
        assert_eq!(links.list().unwrap().len(), 2);

        // A transcript that was rewritten shorter is read again from its start.
        std::fs::write(&transcript, format!("{}\n", pr_link(9, "2026-03-02T10:00:00.000Z"))).unwrap();
        assert_eq!(prs.scan(&root, &misses).unwrap(), 1);
        assert_eq!(links.of_session("s1").unwrap().len(), 3);

    }
}
