use super::types::{GithubStatus, LinkOutcome, LinkedRepo};
use crate::config::{expand_tilde, Config};
use crate::exec;
use anyhow::{bail, ensure, Context, Result};
use cockpit_core::remedy::{Actionable, Remedy};
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;

/// `kv` key holding the state of the last whole sync: `{ at, login, error, failing_since }`.
const SYNC_STATE: &str = "github.sync";
/// kv key of when `gh` last had no login to give, and how long that answer is trusted.
const LOGIN_MISS: &str = "github.login_miss";
const LOGIN_RETRY_SECS: i64 = 300;
/// How stale the recorded time of an unchanged sync may get before it is written again.
const SYNC_HEARTBEAT_SECS: i64 = 60;

/// The recorded time at or before which an unchanged sync records its time again.
fn heartbeat_before(at: &str) -> Result<String> {
    let at: chrono::DateTime<chrono::Utc> = at.parse().with_context(|| format!("bad sync time {at}"))?;
    Ok((at - chrono::Duration::seconds(SYNC_HEARTBEAT_SECS)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

pub struct RepoService<'a> {
    db: &'a Db,
}

impl<'a> RepoService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Links the repo cloned at `folder` (any path inside the clone): its `owner/name` comes from
    /// the `origin` remote, and the clone's root is where worktrees are cut from. Linking a repo
    /// again updates its folder.
    pub fn add(&self, folder: &Path) -> Result<LinkedRepo> {
        match self.link(folder)? {
            LinkOutcome::Linked(repo) => Ok(repo),
            LinkOutcome::NoOrigin { root } => bail!("{} has no `origin` remote, so it cannot be matched to a GitHub repository", root.display()),
            LinkOutcome::NotGithub { root, remote } => bail!("the origin remote of {} (`{remote}`) is not a GitHub repository", root.display()),
        }
    }

    /// `add`, except that a git checkout with no GitHub origin is an outcome the caller can tell apart, not an error.
    pub fn link(&self, folder: &Path) -> Result<LinkOutcome> {
        let folder = expand_tilde(&folder.to_string_lossy());
        ensure!(folder.is_dir(), "{} is not a folder on this Mac", folder.display());
        let (root, remote) = checkout(&folder)?;
        let Some(remote) = remote else { return Ok(LinkOutcome::NoOrigin { root }) };
        let Some(repo) = cockpit_core::refs::github_remote(&remote) else { return Ok(LinkOutcome::NotGithub { root, remote }) };
        let path = root.canonicalize().unwrap_or(root).to_string_lossy().into_owned();
        let now = cockpit_core::now();
        self.db.conn()?.execute(
            "INSERT INTO github_repos (repo, first_synced_at, path, added_at) VALUES (?1, '', ?3, ?2)
             ON CONFLICT(repo) DO UPDATE SET path = excluded.path, removed_at = NULL, added_at = COALESCE(added_at, excluded.added_at)",
            params![repo, now, path],
        )?;
        Ok(LinkOutcome::Linked(self.get(&repo)?.with_context(|| format!("repo {repo} disappeared"))?))
    }

    /// Follows `repo` (`owner/name`) on the user's behalf, because a chat opened or pushed to one of its pull requests: it
    /// is polled like a linked repo, so its events reach the automations. `clone` is its local folder when one was found;
    /// a folder the repo already has is kept. A repo the user unlinked is left alone (`false`).
    pub fn follow(&self, repo: &str, clone: Option<&Path>) -> Result<bool> {
        if self.was_unlinked(repo)? {
            return Ok(false);
        }
        self.db.conn()?.execute(
            "INSERT INTO github_repos (repo, first_synced_at, path, added_at, followed_at) VALUES (?1, '', ?2, ?3, ?3)
             ON CONFLICT(repo) DO UPDATE SET path = COALESCE(github_repos.path, excluded.path) WHERE github_repos.removed_at IS NULL",
            params![repo, clone.map(|c| c.to_string_lossy().into_owned()), cockpit_core::now()],
        )?;
        Ok(true)
    }

    /// The repos followed for a chat (`follow`) that have no clone yet, with when they were followed, by name.
    pub fn followed_without_clone(&self) -> Result<Vec<(String, String)>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare("SELECT repo, followed_at FROM github_repos WHERE followed_at IS NOT NULL AND path IS NULL AND removed_at IS NULL ORDER BY repo")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The clone of `repo` among `folders` (each may be anywhere inside a clone or one of its worktrees): the root of
    /// the first whose `origin` remote is that GitHub repo. Folders that are gone or not in git are passed over.
    pub fn find_clone(&self, repo: &str, folders: &[PathBuf]) -> Result<Option<PathBuf>> {
        for folder in folders.iter().filter(|f| f.is_dir()) {
            let Ok((root, Some(remote))) = checkout(folder) else { continue };
            if cockpit_core::refs::github_remote(&remote).is_some_and(|slug| slug.eq_ignore_ascii_case(repo)) {
                return Ok(Some(root.canonicalize().with_context(|| format!("clone {}", root.display()))?));
            }
        }
        Ok(None)
    }

    /// Unlinks the repo: it is no longer polled, and its issues and pull requests stop updating.
    /// Projects, sessions and worktrees made from it stay.
    pub fn remove(&self, repo: &str) -> Result<()> {
        let n = self.db.conn()?.execute("UPDATE github_repos SET removed_at = ?2, last_error = NULL WHERE repo = ?1 AND removed_at IS NULL", params![repo, cockpit_core::now()])?;
        ensure!(n == 1, "repository {repo} is not linked");
        Ok(())
    }

    /// Reads the repos config.toml names (the older way of linking) into the list. A repo the user
    /// unlinked stays unlinked, and a folder set here wins over the one in the file.
    pub fn import_config(&self, config: &Config) -> Result<()> {
        let conn = self.db.conn()?;
        let now = cockpit_core::now();
        for repo in config.github.repos.iter().chain(config.workspaces.repos.keys()) {
            conn.execute("INSERT OR IGNORE INTO github_repos (repo, first_synced_at, added_at) VALUES (?1, '', ?2)", params![repo, now])?;
        }
        for (repo, path) in &config.workspaces.repos {
            conn.execute("UPDATE github_repos SET path = ?2 WHERE repo = ?1 AND path IS NULL AND removed_at IS NULL", params![repo, expand_tilde(path).to_string_lossy()])?;
        }
        Ok(())
    }

    const COLS: &'static str = "g.repo, g.path, g.added_at, g.last_synced_at, g.last_ok_at, g.last_error,
        (SELECT COUNT(*) FROM work_items w WHERE w.repo = g.repo AND w.source = 'github' AND w.upstream_state = 'open')";

    fn from_row(r: &rusqlite::Row) -> rusqlite::Result<LinkedRepo> {
        Ok(LinkedRepo { repo: r.get(0)?, path: r.get(1)?, added_at: r.get(2)?, last_synced_at: r.get(3)?, last_ok_at: r.get(4)?, last_error: r.get(5)?, open_items: r.get(6)? })
    }

    /// The user unlinked it: nothing links it again on their behalf (they can still add it themselves).
    pub fn was_unlinked(&self, repo: &str) -> Result<bool> {
        Ok(self.db.conn()?.query_row("SELECT 1 FROM github_repos WHERE repo = ?1 AND removed_at IS NOT NULL", [repo], |_| Ok(())).optional()?.is_some())
    }

    pub fn get(&self, repo: &str) -> Result<Option<LinkedRepo>> {
        Ok(self.db.conn()?.query_row(&format!("SELECT {} FROM github_repos g WHERE g.repo = ?1 AND g.removed_at IS NULL", Self::COLS), [repo], Self::from_row).optional()?)
    }

    /// The linked repos, by name.
    pub fn list(&self) -> Result<Vec<LinkedRepo>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!("SELECT {} FROM github_repos g WHERE g.removed_at IS NULL ORDER BY g.repo", Self::COLS))?;
        let rows = stmt.query_map([], Self::from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The local clone of a linked repo.
    pub fn path(&self, repo: &str) -> Result<Option<PathBuf>> {
        Ok(self.get(repo)?.and_then(|r| r.path).map(PathBuf::from))
    }

    /// The clone to cut a worktree from, or an error that says how to get one.
    pub fn require_path(&self, repo: &str) -> Result<PathBuf> {
        let path = self.path(repo)?.ok_or_else(|| Actionable { message: format!("repository {repo} has no local folder yet: link its clone under Settings → Repositories and try again"), remedy: Remedy::LinkRepository { repo: repo.to_owned() } })?;
        ensure!(path.is_dir(), "the folder of repository {repo} ({}) no longer exists: add its clone again under Repositories", path.display());
        Ok(path)
    }

    /// Records how the sync of one repo went. A pass that went like the last one writes only when the stored time is
    /// a `SYNC_HEARTBEAT_SECS` old (screens show it to the minute), so an unchanged 30-second sync writes nothing.
    pub fn record_sync(&self, repo: &str, at: &str, error: Option<&str>) -> Result<()> {
        self.db.conn()?.prepare_cached(
            "UPDATE github_repos SET last_synced_at = ?2, last_error = ?3, last_ok_at = CASE WHEN ?3 IS NULL THEN ?2 ELSE last_ok_at END WHERE repo = ?1
               AND (last_error IS NOT ?3 OR last_synced_at IS NULL OR last_synced_at <= ?4 OR (?3 IS NULL AND last_ok_at IS NULL))",
        )?
        .execute(params![repo, at, error, heartbeat_before(at)?])?;
        Ok(())
    }

    /// Records how the sync as a whole went (`error`: it could not run at all), on the same terms as `record_sync`.
    pub fn record_run(&self, at: &str, login: Option<&str>, error: Option<&str>) -> Result<()> {
        let (previous_login, previous_at, previous_error) = self.status_state()?;
        let login = login.map(str::to_owned).or(previous_login.clone());
        let cutoff = heartbeat_before(at)?;
        let same = login == previous_login && error.map(str::to_owned) == previous_error && previous_at.is_some_and(|p| p > cutoff);
        if same {
            return Ok(());
        }
        // While it keeps failing, it is the same failure: it started at the first failed run.
        let failing_since = error.map(|_| self.sync_failure().map(|f| f.map_or_else(|| at.to_owned(), |(_, since)| since))).transpose()?;
        let state = json!({ "at": at, "login": login, "error": error, "failing_since": failing_since });
        self.db.conn()?.execute("INSERT INTO kv (k, v) VALUES (?1, ?2) ON CONFLICT(k) DO UPDATE SET v = excluded.v", params![SYNC_STATE, state.to_string()])?;
        Ok(())
    }

    /// `(login, last sync, error)` of the last whole sync.
    fn status_state(&self) -> Result<(Option<String>, Option<String>, Option<String>)> {
        let raw: Option<String> = self.db.conn()?.query_row("SELECT v FROM kv WHERE k = ?1", [SYNC_STATE], |r| r.get(0)).optional()?;
        let state: serde_json::Value = raw.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        let text = |k: &str| state[k].as_str().map(str::to_owned);
        Ok((text("login"), text("at"), text("error")))
    }

    /// The failure that stops the whole sync, and since when it has been failing; `None` while it works.
    pub fn sync_failure(&self) -> Result<Option<(String, String)>> {
        let raw: Option<String> = self.db.conn()?.query_row("SELECT v FROM kv WHERE k = ?1", [SYNC_STATE], |r| r.get(0)).optional()?;
        let state: serde_json::Value = raw.map(|v| serde_json::from_str(&v)).transpose().context("the GitHub sync state is not JSON")?.unwrap_or_default();
        let text = |k: &str| state[k].as_str().map(str::to_owned);
        Ok(text("error").map(|error| (error, text("failing_since").or_else(|| text("at")).unwrap_or_default())))
    }

    pub fn status(&self) -> Result<GithubStatus> {
        let (login, last_synced_at, last_error) = self.status_state()?;
        // The login is learned by a sync, and a sync with no linked repos stops before it asks, so with
        // nothing linked yet `gh` itself is asked (and the answer kept) rather than reporting it signed out.
        let login = match login {
            Some(login) => Some(login),
            // `gh` can take seconds to say it is signed out, and the screen asks after every change of the database:
            // a miss is remembered for `LOGIN_RETRY_SECS`, and asked again after that.
            None if self.login_asked_recently(chrono::Utc::now())? => None,
            None => match gh_login() {
                Some(login) => {
                    self.remember_login(&login)?;
                    Some(login)
                }
                None => {
                    self.db.conn()?.execute("INSERT INTO kv (k, v) VALUES (?1, ?2) ON CONFLICT(k) DO UPDATE SET v = excluded.v", params![LOGIN_MISS, cockpit_core::now()])?;
                    None
                }
            },
        };
        Ok(GithubStatus { repos: self.list()?, login, last_synced_at, last_error })
    }

    /// Whether `gh` was asked for the login within `LOGIN_RETRY_SECS` of `now` and had none to give.
    fn login_asked_recently(&self, now: chrono::DateTime<chrono::Utc>) -> Result<bool> {
        let asked: Option<String> = self.db.conn()?.query_row("SELECT v FROM kv WHERE k = ?1", [LOGIN_MISS], |r| r.get(0)).optional()?;
        let Some(asked) = asked else { return Ok(false) };
        let asked = asked.parse::<chrono::DateTime<chrono::Utc>>().with_context(|| format!("kv `{LOGIN_MISS}` is `{asked}`, not a time"))?;
        Ok(now - asked < chrono::Duration::seconds(LOGIN_RETRY_SECS))
    }

    /// Keeps the `gh` login in the sync state without touching when the last sync ran or how it went.
    fn remember_login(&self, login: &str) -> Result<()> {
        let (_, at, error) = self.status_state()?;
        let state = json!({ "at": at, "login": login, "error": error });
        self.db.conn()?.execute("INSERT INTO kv (k, v) VALUES (?1, ?2) ON CONFLICT(k) DO UPDATE SET v = excluded.v", params![SYNC_STATE, state.to_string()])?;
        Ok(())
    }
}

/// The clone `folder` is in (its main checkout's root, also from one of its worktrees) and its `origin` remote, if any.
fn checkout(folder: &Path) -> Result<(PathBuf, Option<String>)> {
    let git = |args: &[&str]| exec::run_ok(Command::new("git").arg("-C").arg(folder).args(args));
    let common = git(&["rev-parse", "--path-format=absolute", "--git-common-dir"]).with_context(|| format!("{} is not a git repository", folder.display()))?;
    let root = match Path::new(&common).file_name().is_some_and(|n| n == ".git") {
        true => PathBuf::from(&common).parent().map(Path::to_path_buf).context("git dir has no parent")?,
        false => PathBuf::from(git(&["rev-parse", "--show-toplevel"])?),
    };
    Ok((root, git(&["remote", "get-url", "origin"]).ok()))
}

/// The active `gh` account's login; `None` when `gh` is missing, signed out or does not answer in time.
fn gh_login() -> Option<String> {
    let out = exec::run(Command::new("gh").args(["api", "user", "--jq", ".login"]), Some(std::time::Duration::from_secs(10))).ok()?;
    let login = out.stdout.trim();
    (out.success() && !login.is_empty() && !login.contains(char::is_whitespace)).then(|| login.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_db;
    use crate::workspaces::service::tests::temp_repo;

    #[test]
    fn a_login_gh_could_not_give_is_not_asked_for_again_at_once() {
        let (_dir, db) = test_db();
        let svc = RepoService::new(&db);
        let now = chrono::Utc::now();
        assert!(!svc.login_asked_recently(now).unwrap(), "never asked");
        db.conn().unwrap().execute("INSERT INTO kv (k, v) VALUES (?1, ?2)", [LOGIN_MISS, &cockpit_core::now()]).unwrap();
        assert!(svc.login_asked_recently(now).unwrap());
        assert!(!svc.login_asked_recently(now + chrono::Duration::seconds(LOGIN_RETRY_SECS + 1)).unwrap(), "asked again after five minutes");
    }

    #[test]
    fn links_a_clone_by_its_remote_and_keeps_reading_the_old_config() {
        let (dir, db) = test_db();
        let svc = RepoService::new(&db);
        let repo = temp_repo(dir.path());
        let git = |args: &[&str]| exec::run_ok(Command::new("git").arg("-C").arg(&repo).args(args)).unwrap();

        assert!(format!("{:#}", svc.add(&dir.path().join("nope")).unwrap_err()).contains("not a folder"));
        assert!(format!("{:#}", svc.add(dir.path()).unwrap_err()).contains("not a git repository"));
        assert!(format!("{:#}", svc.add(&repo).unwrap_err()).contains("no `origin` remote"));
        git(&["remote", "add", "origin", "https://gitlab.com/acme/web.git"]);
        assert!(format!("{:#}", svc.add(&repo).unwrap_err()).contains("not a GitHub repository"));
        git(&["remote", "set-url", "origin", "git@github.com:acme/web.git"]);

        // Any folder inside the clone links the clone's root.
        std::fs::create_dir_all(repo.join("src")).unwrap();
        let linked = svc.add(&repo.join("src")).unwrap();
        assert_eq!((linked.repo.as_str(), linked.path.as_deref().map(PathBuf::from)), ("acme/web", Some(repo.canonicalize().unwrap())));
        assert_eq!(svc.require_path("acme/web").unwrap(), repo.canonicalize().unwrap());
        assert_eq!(svc.list().unwrap().len(), 1);

        // The two TOML sections still work: listed repos are imported, with their clone when one is mapped.
        let mut config = Config::default();
        config.github.repos = vec!["acme/web".into(), "acme/api".into()];
        config.workspaces.repos.insert("acme/api".into(), "/clones/api".into());
        config.workspaces.repos.insert("acme/web".into(), "/somewhere/else".into());
        svc.import_config(&config).unwrap();
        let names: Vec<(String, Option<String>)> = svc.list().unwrap().into_iter().map(|r| (r.repo, r.path)).collect();
        assert_eq!(names, [("acme/api".to_owned(), Some("/clones/api".to_owned())), ("acme/web".to_owned(), linked.path.clone())], "a folder linked here wins over the file");
        assert!(format!("{:#}", svc.require_path("acme/api").unwrap_err()).contains("no longer exists"));
        assert_eq!(cockpit_core::remedy::remedy_of(&svc.require_path("acme/none").unwrap_err()), Some(Remedy::LinkRepository { repo: "acme/none".into() }));

        // Sync results are kept per repo and for the run as a whole.
        svc.record_sync("acme/api", "2026-03-01T00:00:00Z", Some("GitHub answered 404")).unwrap();
        svc.record_sync("acme/web", "2026-03-01T00:00:00Z", None).unwrap();
        svc.record_run("2026-03-01T00:00:00Z", Some("me"), None).unwrap();
        let status = svc.status().unwrap();
        assert_eq!((status.login.as_deref(), status.last_error.as_deref(), status.last_synced_at.as_deref()), (Some("me"), None, Some("2026-03-01T00:00:00Z")));
        assert_eq!((status.repos[0].last_error.as_deref(), status.repos[0].last_ok_at.as_deref(), status.repos[1].last_ok_at.as_deref()), (Some("GitHub answered 404"), None, Some("2026-03-01T00:00:00Z")));
        svc.record_run("2026-03-01T00:01:00Z", None, Some("gh: not logged in")).unwrap();
        assert_eq!(svc.status().unwrap().last_error.as_deref(), Some("gh: not logged in"));
        assert_eq!(svc.status().unwrap().login.as_deref(), Some("me"));

        // Unlinked stays unlinked, even though the file still lists it; adding the folder links it again.
        svc.remove("acme/api").unwrap();
        assert!(svc.remove("acme/api").is_err());
        svc.import_config(&config).unwrap();
        assert_eq!(svc.list().unwrap().len(), 1);
        svc.remove("acme/web").unwrap();
        assert_eq!(svc.add(&repo).unwrap().repo, "acme/web");
    }

    #[test]
    fn following_a_chats_repo_finds_its_clone_and_respects_an_unlink() {
        let (dir, db) = test_db();
        let svc = RepoService::new(&db);
        let repo = temp_repo(dir.path());
        exec::run_ok(Command::new("git").arg("-C").arg(&repo).args(["remote", "add", "origin", "git@github.com:Acme/Web.git"])).unwrap();
        let tree = dir.path().join("tree");
        exec::run_ok(Command::new("git").arg("-C").arg(&repo).args(["worktree", "add", "-q", "-b", "feat/x", tree.to_str().unwrap()])).unwrap();
        let scratch = dir.path().join("scratch");
        std::fs::create_dir_all(&scratch).unwrap();

        // Found from a worktree, past folders that are gone or not in git; the clone's root, not the worktree.
        let folders = [dir.path().join("gone"), scratch.clone(), tree.join(".")];
        assert_eq!(svc.find_clone("acme/web", &folders).unwrap(), Some(repo.canonicalize().unwrap()));
        assert_eq!(svc.find_clone("acme/api", &folders).unwrap(), None);

        // Followed with no clone, it is polled; a clone found later is kept, and is not replaced.
        assert!(svc.follow("acme/api", None).unwrap());
        assert_eq!(svc.get("acme/api").unwrap().unwrap().path, None);
        assert_eq!(svc.followed_without_clone().unwrap().iter().map(|(r, _)| r.as_str()).collect::<Vec<_>>(), ["acme/api"]);
        assert!(svc.follow("acme/api", Some(&repo)).unwrap());
        assert!(svc.followed_without_clone().unwrap().is_empty());
        assert!(svc.follow("acme/api", Some(&scratch)).unwrap());
        assert_eq!(svc.path("acme/api").unwrap(), Some(repo.clone()));

        // Unlinked by the user: following it again does nothing.
        svc.remove("acme/api").unwrap();
        assert!(!svc.follow("acme/api", None).unwrap());
        assert!(svc.get("acme/api").unwrap().is_none());
    }
}
