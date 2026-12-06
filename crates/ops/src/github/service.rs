use super::store::{CacheRow, GithubStore, ItemUpsert};
use super::types::{GithubApi, GithubEvent, GithubEventKind, NewGithubEvent, SyncReport, AGENT_MARKER};
use crate::config::GithubConfig;
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, Utc};
use cockpit_core::Db;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;

const FAILED_CONCLUSIONS: &[&str] = &["failure", "timed_out", "action_required", "startup_failure"];

pub struct GithubService<'a> {
    store: GithubStore<'a>,
    api: &'a dyn GithubApi,
    config: GithubConfig,
    report: RefCell<SyncReport>,
}

/// One of the user's issues or PRs in a repo.
struct Item {
    work_item_id: String,
    title: String,
    url: String,
    is_pr: bool,
    open: bool,
}

fn text(v: &Value, path: &[&str]) -> String {
    path.iter().fold(v, |v, k| &v[*k]).as_str().unwrap_or_default().to_owned()
}

/// The issue/PR number at the end of an API URL such as `.../pulls/12`.
fn trailing_number(url: &str) -> Option<i64> {
    url.rsplit('/').next()?.parse().ok()
}

fn rfc3339(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

impl<'a> GithubService<'a> {
    pub fn new(db: &'a Db, api: &'a dyn GithubApi, config: GithubConfig) -> Self {
        Self { store: GithubStore { db }, api, config, report: RefCell::default() }
    }

    /// GETs `path` through the cache. Sends `If-None-Match` when a body is cached (a 304 does not
    /// count against the rate limit) and skips the request entirely inside `x-poll-interval`.
    pub fn fetch(&self, path: &str, now: DateTime<Utc>) -> Result<Value> {
        let cached = self.store.cache_get(path)?;
        if let Some(row) = &cached {
            let fetched: DateTime<Utc> = row.fetched_at.parse().with_context(|| format!("bad fetched_at for {path}"))?;
            if row.poll_interval.is_some_and(|secs| now < fetched + Duration::seconds(i64::from(secs))) {
                self.report.borrow_mut().within_poll_interval += 1;
                return Ok(serde_json::from_str(&row.body)?);
            }
        }
        let response = self.api.get(path, cached.as_ref().and_then(|c| c.etag.as_deref()))?;
        self.report.borrow_mut().requests += 1;
        let body = match (response.status, cached) {
            (304, Some(row)) => {
                self.report.borrow_mut().not_modified += 1;
                row.body
            }
            (200, _) => response.body,
            (304, None) => bail!("GitHub answered 304 for {path} but nothing is cached"),
            (status, _) => bail!("GitHub answered {status} for {path}: {}", response.body.chars().take(300).collect::<String>()),
        };
        self.store.cache_put(path, &CacheRow { etag: response.etag, body: body.clone(), poll_interval: response.poll_interval, fetched_at: rfc3339(now) })?;
        serde_json::from_str(&body).with_context(|| format!("GitHub body for {path} is not JSON"))
    }

    fn list(&self, path: &str, now: DateTime<Utc>) -> Result<Vec<Value>> {
        match self.fetch(path, now)? {
            Value::Array(items) => Ok(items),
            other => bail!("expected a JSON array from {path}, got {}", other.to_string().chars().take(120).collect::<String>()),
        }
    }

    pub fn login(&self, now: DateTime<Utc>) -> Result<String> {
        if let Some(login) = &self.config.login {
            return Ok(login.clone());
        }
        let login = text(&self.fetch("user", now)?, &["login"]);
        anyhow::ensure!(!login.is_empty(), "`gh api user` returned no login; run `gh auth login` or set github.login in config.toml");
        Ok(login)
    }

    fn is_bot(&self, login: &str) -> bool {
        let login = login.to_lowercase();
        self.config.bots.iter().any(|b| login.contains(&b.to_lowercase()))
    }

    /// Syncs every configured repo. Only the first page (newest 50–100) of each list is read:
    /// enough for a personal poller that runs every 30 s.
    pub fn sync(&self, now: DateTime<Utc>) -> Result<SyncReport> {
        *self.report.borrow_mut() = SyncReport::default();
        if self.config.repos.is_empty() {
            return Ok(SyncReport::default());
        }
        let login = self.login(now)?;
        for repo in &self.config.repos {
            self.sync_repo(repo, &login, now).with_context(|| format!("sync {repo}"))?;
            self.report.borrow_mut().repos += 1;
        }
        Ok(self.report.borrow().clone())
    }

    fn sync_repo(&self, repo: &str, login: &str, now: DateTime<Utc>) -> Result<()> {
        let since = self.store.first_synced_at(repo, &rfc3339(now))?;
        let mut items: HashMap<i64, Item> = HashMap::new();
        for role in ["creator", "assignee"] {
            for issue in self.list(&format!("repos/{repo}/issues?state=all&{role}={login}&sort=updated&direction=desc&per_page=50"), now)? {
                let Some(number) = issue["number"].as_i64() else { bail!("issue without a number in {repo}") };
                let is_pr = issue.get("pull_request").is_some();
                let status = match (text(&issue, &["state"]).as_str(), issue["pull_request"]["merged_at"].is_string()) {
                    (_, true) => "merged",
                    ("open", _) => "open",
                    _ => "closed",
                };
                let (title, url) = (text(&issue, &["title"]), text(&issue, &["html_url"]));
                let work_item_id = self.store.upsert_work_item(&ItemUpsert {
                    kind: if is_pr { "pr" } else { "issue" },
                    title: &title,
                    url: &url,
                    repo,
                    number,
                    status,
                    created_at: &text(&issue, &["created_at"]),
                    updated_at: &text(&issue, &["updated_at"]),
                })?;
                if items.insert(number, Item { work_item_id, title, url, is_pr, open: status == "open" }).is_none() {
                    self.report.borrow_mut().work_items += 1;
                }
            }
        }
        let ctx = RepoCtx { login, since: &since };

        let mut heads: HashMap<i64, (String, String)> = HashMap::new();
        for pr in self.list(&format!("repos/{repo}/pulls?state=open&sort=updated&direction=desc&per_page=100"), now)? {
            let Some(number) = pr["number"].as_i64() else { continue };
            heads.insert(number, (text(&pr, &["head", "ref"]), text(&pr, &["head", "sha"])));
            let requested = pr["requested_reviewers"].as_array().is_some_and(|r| r.iter().any(|u| text(u, &["login"]).eq_ignore_ascii_case(login)));
            if requested {
                self.emit(&ctx, NewGithubEvent {
                    key: format!("review_requested:{repo}:{number}:{login}"),
                    kind: GithubEventKind::ReviewRequested,
                    repo: repo.to_owned(),
                    number: Some(number),
                    work_item_id: items.get(&number).map(|i| i.work_item_id.clone()),
                    url: Some(text(&pr, &["html_url"])),
                    author: Some(text(&pr, &["user", "login"])),
                    title: text(&pr, &["title"]),
                    body: String::new(),
                    payload: json!({ "item_url": text(&pr, &["html_url"]), "head_ref": text(&pr, &["head", "ref"]), "head_sha": text(&pr, &["head", "sha"]) }),
                    occurred_at: text(&pr, &["updated_at"]),
                })?;
            }
        }

        for (number, item) in items.iter().filter(|(_, i)| i.is_pr && i.open) {
            let Some((head_ref, head_sha)) = heads.get(number) else { continue };
            let extras = |more: Value| {
                let mut payload = json!({ "item_url": item.url, "head_ref": head_ref, "head_sha": head_sha });
                payload.as_object_mut().expect("object").extend(more.as_object().cloned().unwrap_or_default());
                payload
            };
            for review in self.list(&format!("repos/{repo}/pulls/{number}/reviews?per_page=100"), now)? {
                let (state, body, author) = (text(&review, &["state"]), text(&review, &["body"]), text(&review, &["user", "login"]));
                // Inline comments arrive as their own events; a bare COMMENTED wrapper adds nothing.
                if state == "PENDING" || (state == "COMMENTED" && body.trim().is_empty()) {
                    continue;
                }
                let bot = self.is_bot(&author);
                self.emit(&ctx, NewGithubEvent {
                    key: format!("review:{repo}:{}", review["id"]),
                    kind: if bot { GithubEventKind::BotReview } else { GithubEventKind::PrReview },
                    repo: repo.to_owned(),
                    number: Some(*number),
                    work_item_id: Some(item.work_item_id.clone()),
                    url: Some(text(&review, &["html_url"])),
                    author: Some(author),
                    title: item.title.clone(),
                    body,
                    payload: extras(json!({ "state": state.to_lowercase(), "bot": bot })),
                    occurred_at: text(&review, &["submitted_at"]),
                })?;
            }
            let checks = self.fetch(&format!("repos/{repo}/commits/{head_sha}/check-runs?per_page=100"), now)?;
            for check in checks["check_runs"].as_array().map(Vec::as_slice).unwrap_or_default() {
                if text(check, &["status"]) != "completed" {
                    continue;
                }
                let (name, conclusion) = (text(check, &["name"]), text(check, &["conclusion"]));
                let failed = FAILED_CONCLUSIONS.contains(&conclusion.as_str());
                self.emit(&ctx, NewGithubEvent {
                    key: format!("check:{repo}:{}", check["id"]),
                    kind: if failed { GithubEventKind::CiFailed } else { GithubEventKind::CiCompleted },
                    repo: repo.to_owned(),
                    number: Some(*number),
                    work_item_id: Some(item.work_item_id.clone()),
                    url: Some(text(check, &["html_url"])),
                    author: Some(text(check, &["app", "slug"])),
                    title: item.title.clone(),
                    body: format!("{name}: {conclusion}"),
                    payload: extras(json!({ "check_name": name, "conclusion": conclusion })),
                    occurred_at: text(check, &["completed_at"]),
                })?;
            }
        }

        let comment_lists = [("pulls", "pull_request_url", "review_comment"), ("issues", "issue_url", "issue_comment")];
        for (collection, parent_field, key_prefix) in comment_lists {
            for comment in self.list(&format!("repos/{repo}/{collection}/comments?sort=created&direction=desc&per_page=100"), now)? {
                let Some(number) = trailing_number(&text(&comment, &[parent_field])) else { continue };
                let Some(item) = items.get(&number) else { continue };
                let author = text(&comment, &["user", "login"]);
                let bot = self.is_bot(&author);
                let kind = match (collection, bot && item.is_pr) {
                    ("pulls", _) => GithubEventKind::PrReviewComment,
                    (_, true) => GithubEventKind::BotReview,
                    _ => GithubEventKind::IssueComment,
                };
                let mut payload = json!({ "item_url": item.url, "bot": bot, "path": comment["path"], "line": comment["line"] });
                if let Some((head_ref, head_sha)) = heads.get(&number) {
                    payload["head_ref"] = json!(head_ref);
                    payload["head_sha"] = json!(head_sha);
                }
                self.emit(&ctx, NewGithubEvent {
                    key: format!("{key_prefix}:{repo}:{}", comment["id"]),
                    kind,
                    repo: repo.to_owned(),
                    number: Some(number),
                    work_item_id: Some(item.work_item_id.clone()),
                    url: Some(text(&comment, &["html_url"])),
                    author: Some(author),
                    title: item.title.clone(),
                    body: text(&comment, &["body"]),
                    payload,
                    occurred_at: text(&comment, &["created_at"]),
                })?;
            }
        }
        Ok(())
    }

    /// Stores the event unless it is history, a repeat, or the user's (agent's) own doing.
    fn emit(&self, ctx: &RepoCtx, event: NewGithubEvent) -> Result<()> {
        // Both sides are `YYYY-MM-DDTHH:MM:SSZ`, so text order is time order.
        if event.occurred_at.as_str() < ctx.since {
            return Ok(());
        }
        let own = self.config.ignore_self && event.author.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(ctx.login));
        if own || event.body.contains(AGENT_MARKER) {
            self.report.borrow_mut().ignored_own += 1;
            return Ok(());
        }
        if self.store.insert_event(&event)? {
            self.report.borrow_mut().new_events += 1;
        }
        Ok(())
    }

    pub fn events(&self, kind: Option<GithubEventKind>, limit: u32) -> Result<Vec<GithubEvent>> {
        self.store.recent_events(kind, limit)
    }
}

struct RepoCtx<'a> {
    login: &'a str,
    /// Events before this moment are history.
    since: &'a str,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::api::FakeGithub;
    use crate::test_db;

    const ISSUES: &str = "repos/o/n/issues?state=all&creator=me&sort=updated&direction=desc&per_page=50";
    const PULLS: &str = "repos/o/n/pulls?state=open&sort=updated&direction=desc&per_page=100";
    const REVIEW_COMMENTS: &str = "repos/o/n/pulls/comments?sort=created&direction=desc&per_page=100";
    const ISSUE_COMMENTS: &str = "repos/o/n/issues/comments?sort=created&direction=desc&per_page=100";

    fn at(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn config() -> GithubConfig {
        GithubConfig { repos: vec!["o/n".into()], login: Some("me".into()), ..Default::default() }
    }

    fn seed(api: &FakeGithub) {
        api.set(ISSUES, json!([
            { "number": 5, "title": "Add CI", "state": "open", "html_url": "https://github.com/o/n/pull/5", "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-02T00:00:00Z", "pull_request": { "merged_at": null } },
            { "number": 3, "title": "Old bug", "state": "closed", "html_url": "https://github.com/o/n/issues/3", "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z" },
            { "number": 2, "title": "Shipped", "state": "closed", "html_url": "https://github.com/o/n/pull/2", "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z", "pull_request": { "merged_at": "2026-01-01T00:00:00Z" } }
        ]));
        api.set(PULLS, json!([
            { "number": 5, "title": "Add CI", "html_url": "https://github.com/o/n/pull/5", "updated_at": "2026-01-02T00:00:00Z", "user": { "login": "me" }, "head": { "ref": "ci", "sha": "abc" }, "requested_reviewers": [] },
            { "number": 9, "title": "Theirs", "html_url": "https://github.com/o/n/pull/9", "updated_at": "2026-02-02T00:00:00Z", "user": { "login": "ann" }, "head": { "ref": "x", "sha": "def" }, "requested_reviewers": [{ "login": "Me" }] }
        ]));
    }

    #[test]
    fn syncs_items_and_uses_etags() {
        let (_dir, db) = test_db();
        let api = FakeGithub::default();
        seed(&api);
        let svc = GithubService::new(&db, &api, config());
        let first = svc.sync(at("2026-02-01T00:00:00Z")).unwrap();
        assert_eq!((first.repos, first.work_items, first.not_modified), (1, 3, 0));
        assert_eq!(first.new_events, 1, "review requested on #9 happened after the first sync started");
        let statuses: Vec<(i64, String, String)> = db.conn().unwrap().prepare("SELECT number, kind, status FROM work_items ORDER BY number").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(statuses, [(2, "pr".into(), "merged".into()), (3, "issue".into(), "closed".into()), (5, "pr".into(), "open".into())]);

        let second = svc.sync(at("2026-02-01T00:01:00Z")).unwrap();
        assert_eq!(second.requests, first.requests);
        assert_eq!(second.not_modified, second.requests, "every repeat request must be a 304");
        assert_eq!((second.new_events, second.work_items), (0, 3));
        assert!(api.calls.borrow().iter().skip(first.requests).all(|(_, etag)| etag.is_some()));
        assert_eq!(db.conn().unwrap().query_row("SELECT COUNT(*) FROM work_items", [], |r| r.get::<_, i64>(0)).unwrap(), 3);
    }

    #[test]
    fn emits_each_event_once_and_guards_loops() {
        let (_dir, db) = test_db();
        let api = FakeGithub::default();
        seed(&api);
        let svc = GithubService::new(&db, &api, config());
        svc.sync(at("2026-03-01T00:00:00Z")).unwrap();
        assert!(svc.events(None, 50).unwrap().is_empty(), "everything before the first sync is history");

        api.set(REVIEW_COMMENTS, json!([
            { "id": 1, "pull_request_url": "https://api.github.com/repos/o/n/pulls/5", "user": { "login": "ann" }, "body": "rename this", "html_url": "u1", "created_at": "2026-03-01T01:00:00Z", "path": "a.rs", "line": 3 },
            { "id": 2, "pull_request_url": "https://api.github.com/repos/o/n/pulls/5", "user": { "login": "me" }, "body": "done", "html_url": "u2", "created_at": "2026-03-01T01:01:00Z" },
            { "id": 3, "pull_request_url": "https://api.github.com/repos/o/n/pulls/5", "user": { "login": "greptile-apps[bot]" }, "body": "possible bug", "html_url": "u3", "created_at": "2026-03-01T01:02:00Z" },
            { "id": 4, "pull_request_url": "https://api.github.com/repos/o/n/pulls/77", "user": { "login": "ann" }, "body": "not my PR", "html_url": "u4", "created_at": "2026-03-01T01:03:00Z" },
            { "id": 5, "pull_request_url": "https://api.github.com/repos/o/n/pulls/5", "user": { "login": "ann" }, "body": "ancient", "html_url": "u5", "created_at": "2026-01-01T01:03:00Z" }
        ]));
        api.set(ISSUE_COMMENTS, json!([
            { "id": 10, "issue_url": "https://api.github.com/repos/o/n/issues/3", "user": { "login": "ann" }, "body": "still broken", "html_url": "u10", "created_at": "2026-03-01T02:00:00Z" },
            { "id": 11, "issue_url": "https://api.github.com/repos/o/n/issues/5", "user": { "login": "coderabbitai[bot]" }, "body": "Walkthrough", "html_url": "u11", "created_at": "2026-03-01T02:00:00Z" },
            { "id": 12, "issue_url": "https://api.github.com/repos/o/n/issues/5", "user": { "login": "teammate-bot" }, "body": format!("fixed {AGENT_MARKER}"), "html_url": "u12", "created_at": "2026-03-01T02:00:00Z" }
        ]));
        api.set("repos/o/n/pulls/5/reviews?per_page=100", json!([
            { "id": 20, "state": "CHANGES_REQUESTED", "body": "see comments", "user": { "login": "ann" }, "html_url": "u20", "submitted_at": "2026-03-01T03:00:00Z" },
            { "id": 21, "state": "COMMENTED", "body": "", "user": { "login": "ann" }, "html_url": "u21", "submitted_at": "2026-03-01T03:00:00Z" },
            { "id": 22, "state": "COMMENTED", "body": "Confidence: 3/5", "user": { "login": "greptile-apps[bot]" }, "html_url": "u22", "submitted_at": "2026-03-01T03:00:00Z" }
        ]));
        api.set("repos/o/n/commits/abc/check-runs?per_page=100", json!({ "check_runs": [
            { "id": 30, "name": "test", "status": "completed", "conclusion": "failure", "html_url": "u30", "completed_at": "2026-03-01T04:00:00Z", "app": { "slug": "github-actions" } },
            { "id": 31, "name": "lint", "status": "completed", "conclusion": "success", "html_url": "u31", "completed_at": "2026-03-01T04:00:00Z", "app": { "slug": "github-actions" } },
            { "id": 32, "name": "deploy", "status": "in_progress", "conclusion": null, "html_url": "u32", "completed_at": null, "app": { "slug": "github-actions" } }
        ] }));

        let report = svc.sync(at("2026-03-01T05:00:00Z")).unwrap();
        assert_eq!((report.new_events, report.ignored_own), (8, 2));
        let mut kinds: Vec<(String, GithubEventKind)> = svc.events(None, 50).unwrap().into_iter().map(|e| (e.key, e.kind)).collect();
        kinds.sort_by(|a, b| a.0.cmp(&b.0));
        use GithubEventKind::*;
        let expected: Vec<(String, GithubEventKind)> = [
            ("check:o/n:30", CiFailed), ("check:o/n:31", CiCompleted), ("issue_comment:o/n:10", IssueComment), ("issue_comment:o/n:11", BotReview),
            ("review:o/n:20", PrReview), ("review:o/n:22", BotReview), ("review_comment:o/n:1", PrReviewComment), ("review_comment:o/n:3", PrReviewComment),
        ].into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
        assert_eq!(kinds, expected);
        let failed = &svc.events(Some(CiFailed), 5).unwrap()[0];
        assert_eq!((failed.number, failed.payload["check_name"].as_str(), failed.payload["head_ref"].as_str()), (Some(5), Some("test"), Some("ci")));
        assert!(failed.work_item_id.is_some());

        // Same facts again, plus a body change that defeats the ETag: nothing fires twice.
        api.set(ISSUE_COMMENTS, json!([{ "id": 10, "issue_url": "https://api.github.com/repos/o/n/issues/3", "user": { "login": "ann" }, "body": "still broken (edited)", "html_url": "u10", "created_at": "2026-03-01T02:00:00Z" }]));
        assert_eq!(svc.sync(at("2026-03-01T05:01:00Z")).unwrap().new_events, 0);
    }

    #[test]
    fn honors_poll_interval_and_reports_http_errors() {
        let (_dir, db) = test_db();
        let api = FakeGithub::default();
        api.set("x", json!({ "a": 1 }));
        api.set_poll_interval("x", 60);
        let svc = GithubService::new(&db, &api, config());
        svc.fetch("x", at("2026-03-01T00:00:00Z")).unwrap();
        assert_eq!(svc.fetch("x", at("2026-03-01T00:00:30Z")).unwrap()["a"], 1);
        assert_eq!(api.calls.borrow().len(), 1, "inside x-poll-interval no request is made");
        svc.fetch("x", at("2026-03-01T00:01:00Z")).unwrap();
        assert_eq!(api.calls.borrow().len(), 2);

        struct Broken;
        impl GithubApi for Broken {
            fn get(&self, _: &str, _: Option<&str>) -> Result<super::super::types::ApiResponse> {
                Ok(super::super::types::ApiResponse { status: 404, etag: None, poll_interval: None, body: "{\"message\":\"Not Found\"}".into() })
            }
        }
        let err = GithubService::new(&db, &Broken, config()).sync(at("2026-03-01T00:00:00Z")).unwrap_err();
        assert!(format!("{err:#}").contains("sync o/n") && format!("{err:#}").contains("404"));
    }
}
