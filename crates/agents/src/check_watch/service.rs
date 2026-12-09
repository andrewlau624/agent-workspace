//! Records which session waits on which pull request's checks, and forgets the watch once the session was told.
use super::store;
use super::types::CheckWatch;
use anyhow::{bail, Result};
use cockpit_core::refs::{self, Ref};
use cockpit_core::Db;

pub struct CheckWatchService<'a> {
    db: &'a Db,
}

impl<'a> CheckWatchService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// `session_id` waits on the checks of the pull request at `link`. Watching it again re-arms the watch, so checks
    /// that finished before (an earlier commit's) do not count.
    pub fn watch(&self, session_id: &str, link: &str) -> Result<CheckWatch> {
        let Some(Ref::GithubPr { repo, number }) = refs::parse(link) else { bail!("`{}` is not a GitHub pull request link (https://github.com/owner/name/pull/123)", link.trim()) };
        let url = Ref::GithubPr { repo: repo.clone(), number }.url();
        let watch = CheckWatch { session_id: session_id.to_owned(), repo, number, url, created_at: cockpit_core::now() };
        store::put(self.db, &watch)?;
        Ok(watch)
    }

    /// Every session's watches, oldest first.
    pub fn list(&self) -> Result<Vec<CheckWatch>> {
        store::list(self.db)
    }

    /// Forgets the watch as it was read. `false`: it was re-armed (or removed) since, and nothing should be told.
    pub fn clear(&self, watch: &CheckWatch) -> Result<bool> {
        store::remove(self.db, watch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        (dir, db)
    }

    #[test]
    fn a_watch_is_stored_once_per_session_and_pull_request() {
        let (_dir, db) = db();
        let watches = CheckWatchService::new(&db);
        let watch = watches.watch("s1", "https://github.com/acme/app/pull/7/files?w=1").unwrap();
        assert_eq!((watch.repo.as_str(), watch.number, watch.url.as_str()), ("acme/app", 7, "https://github.com/acme/app/pull/7"));
        watches.watch("s1", "https://github.com/acme/app/pull/7").unwrap();
        watches.watch("s2", "https://github.com/acme/app/pull/7").unwrap();
        assert_eq!(watches.list().unwrap().iter().map(|w| w.session_id.as_str()).collect::<Vec<_>>(), ["s1", "s2"]);
        for link in ["https://github.com/acme/app/issues/7", "https://linear.app/acme/issue/ENG-1", "not a link"] {
            assert!(watches.watch("s1", link).unwrap_err().to_string().contains("is not a GitHub pull request link"), "{link}");
        }
    }

    #[test]
    fn clearing_leaves_a_watch_that_was_re_armed_since_it_was_read() {
        let (_dir, db) = db();
        let watches = CheckWatchService::new(&db);
        let read = watches.watch("s1", "https://github.com/acme/app/pull/7").unwrap();
        let rearmed = CheckWatch { created_at: "2999-01-01T00:00:00Z".into(), ..read.clone() };
        store::put(&db, &rearmed).unwrap();
        assert!(!watches.clear(&read).unwrap());
        assert!(watches.clear(&rearmed).unwrap());
        assert!(watches.list().unwrap().is_empty());
    }
}
