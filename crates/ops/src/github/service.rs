use super::store::{CacheRow, CheckRow, GithubStore, ItemUpsert};
use super::types::{GithubApi, GithubEvent, GithubEventKind, NewGithubEvent, PrMerge, SyncReport, AGENT_MARKER};
use crate::chat_tidy::ChatTidyService;
use crate::config::{Config, GithubConfig};
use crate::repos::RepoService;
use crate::work_items::store::WorkItemStore;
use crate::work_items::types::{CheckOutcome, CheckSource, MergeState, Mergeable, UpstreamState, WorkItemKind, WorkItemRole, WorkItemStatus};
use crate::work_items::WorkItemService;
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, Utc};
use cockpit_core::archive::{Archivable, ArchiveService};
use cockpit_core::Db;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

/// How long a pull request's review-thread state is trusted before GraphQL is asked again,
/// unless something new arrived on the pull request in the meantime.
const REVIEW_STATE_TTL_SECS: i64 = 120;
/// Page size of every list request (`per_page`): a full page means there may be more.
const PER_PAGE: usize = 100;
/// How far before the last successful sync comment pages are still followed, for clock skew between this
/// machine and GitHub (the comments themselves are deduplicated by key).
const COMMENT_OVERLAP_SECS: i64 = 600;
const REVIEW_STATE_QUERY: &str = "query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){headRefOid reviewDecision isDraft mergeable mergeStateStatus reviewThreads(first:100){nodes{isResolved}}}}}";

/// What GraphQL says about a pull request beyond REST: its review state and whether it can merge.
struct ReviewState {
    decision: Option<String>,
    unresolved: i64,
    /// `None` from a cached answer older than the mergeability fields: left as stored.
    merge: Option<PrMerge>,
}


pub struct GithubService<'a> {
    db: &'a Db,
    store: GithubStore<'a>,
    api: &'a dyn GithubApi,
    config: GithubConfig,
    /// The whole file, for the repos it links the older way.
    file: Config,
    report: RefCell<SyncReport>,
    /// Pull requests (by number) that got a new event in this pass.
    touched: RefCell<HashSet<i64>>,
}

/// One tracked issue or PR in a repo.
struct Item {
    work_item_id: String,
    title: String,
    url: String,
    is_pr: bool,
    open: bool,
    role: Option<WorkItemRole>,
    body: String,
}

/// An issue or pull request as one of GitHub's list or detail endpoints describes it.
struct Seen {
    number: i64,
    is_pr: bool,
    state: UpstreamState,
    title: String,
    url: String,
    body: String,
    author: String,
    created_at: String,
    updated_at: String,
    closed_at: Option<String>,
}

impl Seen {
    /// From the issues API, which lists pull requests too (marked by `pull_request`).
    fn from_issue(v: &Value) -> Option<Self> {
        let is_pr = v.get("pull_request").is_some();
        Self::from(v, is_pr, v["pull_request"]["merged_at"].is_string())
    }

    fn from_pull(v: &Value) -> Option<Self> {
        Self::from(v, true, v["merged_at"].is_string())
    }

    fn from(v: &Value, is_pr: bool, merged: bool) -> Option<Self> {
        let state = match (text(v, &["state"]).as_str(), merged) {
            (_, true) => UpstreamState::Merged,
            ("open", _) => UpstreamState::Open,
            _ => UpstreamState::Closed,
        };
        Some(Self {
            number: v["number"].as_i64()?, is_pr, state, title: text(v, &["title"]), url: text(v, &["html_url"]), body: text(v, &["body"]), author: text(v, &["user", "login"]),
            created_at: text(v, &["created_at"]), updated_at: text(v, &["updated_at"]), closed_at: v["closed_at"].as_str().map(str::to_owned),
        })
    }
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

/// Issue numbers a pull request says it closes (`Fixes #12`, `closes: #3`), in its own repo.
pub fn closing_refs(body: &str) -> Vec<i64> {
    static PATTERN: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let pattern = PATTERN.get_or_init(|| regex::Regex::new(r"(?i)\b(?:close[sd]?|fix(?:e[sd])?|resolve[sd]?):?\s+#(\d+)").expect("valid pattern"));
    let mut numbers: Vec<i64> = pattern.captures_iter(body).filter_map(|c| c[1].parse().ok()).collect();
    numbers.dedup();
    numbers
}

/// The issue a branch made by `work_item_start` belongs to: `cockpit/37-slug` → 37.
fn branch_issue(head_ref: &str) -> Option<i64> {
    let rest = head_ref.strip_prefix("cockpit/")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    rest[digits.len()..].starts_with('-').then(|| digits.parse().ok()).flatten()
}

impl<'a> GithubService<'a> {
    pub fn new(db: &'a Db, api: &'a dyn GithubApi, config: &Config) -> Self {
        Self { db, store: GithubStore { db }, api, config: config.github.clone(), file: config.clone(), report: RefCell::default(), touched: RefCell::default() }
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
                // The body is the one cached: it is not written again.
                self.store.cache_not_modified(path, response.etag.as_deref(), response.poll_interval, &rfc3339(now))?;
                row.body
            }
            (200, _) => {
                self.store.cache_put(path, &CacheRow { etag: response.etag, body: response.body.clone(), poll_interval: response.poll_interval, fetched_at: rfc3339(now) })?;
                response.body
            }
            (304, None) => bail!("GitHub answered 304 for {path} but nothing is cached"),
            (status, _) => bail!("GitHub answered {status} for {path}: {}", response.body.chars().take(300).collect::<String>()),
        };
        serde_json::from_str(&body).with_context(|| format!("GitHub body for {path} is not JSON"))
    }

    fn list(&self, path: &str, now: DateTime<Utc>) -> Result<Vec<Value>> {
        match self.fetch(path, now)? {
            Value::Array(items) => Ok(items),
            other => bail!("expected a JSON array from {path}, got {}", other.to_string().chars().take(120).collect::<String>()),
        }
    }

    /// Every item of a list: page 1 keeps its plain path (in the usual pass it is the only request and answers 304),
    /// then `&page=n` is read while a full page came back.
    fn list_all(&self, path: &str, now: DateTime<Utc>) -> Result<Vec<Value>> {
        let mut all = self.list(path, now)?;
        let mut page = 1;
        let mut last_len = all.len();
        while last_len == PER_PAGE {
            page += 1;
            let more = self.list(&format!("{path}&page={page}"), now)?;
            last_len = more.len();
            all.extend(more);
        }
        Ok(all)
    }

    /// A list sorted newest first by `created_at`, followed page by page while a full page still reaches back to
    /// `cutoff`. Page 1 keeps its plain path, so in the usual pass it is the only request and answers 304.
    fn list_back_to(&self, path: &str, cutoff: &str, now: DateTime<Utc>) -> Result<Vec<Value>> {
        let mut all = self.list(path, now)?;
        let mut page = 1;
        let mut last_len = all.len();
        // Both sides are `YYYY-MM-DDTHH:MM:SSZ`, so text order is time order.
        while last_len == PER_PAGE && all.last().is_some_and(|v| text(v, &["created_at"]).as_str() >= cutoff) {
            page += 1;
            let more = self.list(&format!("{path}&page={page}"), now)?;
            last_len = more.len();
            all.extend(more);
        }
        Ok(all)
    }

    /// Every item of a list GitHub wraps in an object (`check_runs` of a commit, `statuses` of its combined status),
    /// followed page by page like the plain lists. `path` already has `per_page=100`.
    fn pages(&self, path: &str, key: &str, now: DateTime<Utc>) -> Result<Vec<Value>> {
        let mut all: Vec<Value> = vec![];
        for page in 1.. {
            let body = self.fetch(&if page == 1 { path.to_owned() } else { format!("{path}&page={page}") }, now)?;
            let batch = body[key].as_array().with_context(|| format!("GitHub body for {path} has no {key} list"))?;
            all.extend(batch.iter().cloned());
            if batch.len() < PER_PAGE || body["total_count"].as_u64().is_some_and(|total| all.len() as u64 >= total) {
                break;
            }
        }
        Ok(all)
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

    /// Syncs every linked repo (see `RepoService`); a repo that fails is reported and the others
    /// go on. Only open issues and pull requests are imported: the user's own, the ones assigned
    /// to them, and pull requests waiting for their review. One that is already tracked keeps
    /// being followed until it closes or merges. Comment lists are followed back to the last successful sync; the
    /// issue and pull request lists read their first page (the 100 most recently updated).
    pub fn sync(&self, now: DateTime<Utc>) -> Result<SyncReport> {
        *self.report.borrow_mut() = SyncReport::default();
        let repos = RepoService::new(self.db);
        repos.import_config(&self.file)?;
        let linked = repos.list()?;
        if linked.is_empty() {
            return Ok(SyncReport::default());
        }
        let at = rfc3339(now);
        let login = match self.login(now) {
            Ok(login) => login,
            Err(e) => {
                repos.record_run(&at, None, Some(&format!("{e:#}")))?;
                return Err(e);
            }
        };
        for repo in linked {
            self.touched.borrow_mut().clear();
            match self.sync_repo(&repo.repo, &login, repo.last_ok_at.as_deref(), now) {
                Ok(()) => {
                    repos.record_sync(&repo.repo, &at, None)?;
                    self.report.borrow_mut().repos += 1;
                }
                Err(e) => {
                    let why = format!("{e:#}");
                    repos.record_sync(&repo.repo, &at, Some(&why))?;
                    self.report.borrow_mut().errors.push(format!("{}: {why}", repo.repo));
                }
            }
        }
        repos.record_run(&at, Some(&login), None)?;
        Ok(self.report.borrow().clone())
    }

    /// Stores what GitHub says about one issue or PR. A change of state becomes an event, and the
    /// project it belongs to is brought in line (done once all of its pull requests and issues are).
    fn track(&self, ctx: &RepoCtx, repo: &str, seen: Seen, role: Option<WorkItemRole>) -> Result<Item> {
        let upserted = self.store.upsert_work_item(&ItemUpsert {
            kind: if seen.is_pr { WorkItemKind::Pr } else { WorkItemKind::Issue },
            title: &seen.title, url: &seen.url, repo, number: seen.number, state: seen.state, created_at: &seen.created_at, updated_at: &seen.updated_at,
            closed_at: seen.closed_at.as_deref(), body: &seen.body, author: &seen.author, role,
        })?;
        if let Some(previous) = upserted.previous.filter(|p| *p != seen.state) {
            // The state is stored already; what follows from the change must not be lost with it. If a step fails, the
            // state goes back, so the next sync sees the same change and does it again (every step can be redone).
            if let Err(e) = self.on_state_change(ctx, repo, &seen, &upserted.id, previous) {
                let undone = self.take_back_state(&upserted.id, previous);
                if let Err(undo) = undone {
                    self.db.log_error("github.sync", &format!("{repo}#{}: could not take back the state after a failed step ({undo:#}); the change is not retried", seen.number));
                }
                return Err(e);
            }
        }
        Ok(Item { work_item_id: upserted.id, title: seen.title, url: seen.url, is_pr: seen.is_pr, open: seen.state == UpstreamState::Open, role: upserted.role, body: seen.body })
    }

    /// Puts an item back as it was before `on_state_change` began: its GitHub state, its own status when it is attached to
    /// a project (the step sets it from the new state), and the project's status.
    fn take_back_state(&self, id: &str, previous: UpstreamState) -> Result<()> {
        self.store.set_upstream_state(id, previous)?;
        let items = WorkItemStore { db: self.db };
        let project = items.project_of(id)?;
        if project != id {
            self.db.conn()?.execute("UPDATE work_items SET status = ?2 WHERE id = ?1", rusqlite::params![id, previous])?;
        }
        items.recompute_status(&project)
    }

    /// What a pull request or issue changing state sets off: the event, the project's status and, when its work is over,
    /// the cleanup of its worktrees; or its return from the archive when it reopened.
    fn on_state_change(&self, ctx: &RepoCtx, repo: &str, seen: &Seen, id: &str, previous: UpstreamState) -> Result<()> {
            let kind = match seen.state {
                UpstreamState::Merged => GithubEventKind::Merged,
                UpstreamState::Closed => GithubEventKind::Closed,
                UpstreamState::Open => GithubEventKind::Reopened,
            };
            if seen.is_pr {
                self.report.borrow_mut().pr_state_changes += 1;
            }
            let occurred_at = seen.closed_at.clone().filter(|_| seen.state != UpstreamState::Open).unwrap_or_else(|| seen.updated_at.clone());
            self.emit(ctx, NewGithubEvent {
                key: format!("state:{repo}:{}:{}:{occurred_at}", seen.number, seen.state),
                kind, repo: repo.to_owned(), number: Some(seen.number), work_item_id: Some(id.to_owned()), url: Some(seen.url.clone()), author: None,
                title: seen.title.clone(), body: String::new(), payload: json!({ "item_url": seen.url, "from": previous.to_string(), "to": seen.state.to_string() }), occurred_at,
            })?;
            let items = WorkItemStore { db: self.db };
            let project = items.project_of(&id)?;
            if project != id {
                // An attached issue or pull request is not a project: its own status is just GitHub's.
                self.db.conn()?.execute("UPDATE work_items SET status = ?2 WHERE id = ?1", rusqlite::params![id, seen.state])?;
            }
            let before = items.get(&project)?.map(|p| p.status);
            items.recompute_status(&project)?;
            // Every pull request and issue of the project just merged or closed: its work is over. Its worktrees go,
            // but it stays listed, shown merged or closed until the user archives it (or the app does, seven days on:
            // `App.tsx`). One reopened brings the project back from the archive.
            let after = items.get(&project)?.map(|p| p.status);
            let done = |s: Option<WorkItemStatus>| matches!(s, Some(WorkItemStatus::Merged | WorkItemStatus::Closed));
            if before == Some(WorkItemStatus::Open) && done(after) {
                WorkItemService::new(self.db).complete(&self.file, &project)?;
            } else if done(before) && after == Some(WorkItemStatus::Open) {
                ArchiveService::new(self.db).unarchive(Archivable::WorkItem, &project)?;
            }
            // A chat the chat tidy archived because this pull request was done is back at work (`ChatTidyService`); one the
            // user archived stays archived.
            if seen.is_pr && seen.state == UpstreamState::Open {
                ChatTidyService::new(self.db, cockpit_core::paths::scratch()).restore_for_reopened(&id)?;
            }
            if seen.state != UpstreamState::Open {
                self.store.replace_checks(id, &[])?;
            }
        Ok(())
    }

    /// `pr_opened`, `issue_assigned` and `label_added`: each once per item (and per label), read
    /// from the issue JSON the sync already has. They are the user's own acts, so they carry no author.
    fn emit_item_events(&self, ctx: &RepoCtx, repo: &str, issue: &Value, work_item_id: &str) -> Result<()> {
        let Some(number) = issue["number"].as_i64() else { return Ok(()) };
        let url = text(issue, &["html_url"]);
        let is_pr = issue.get("pull_request").is_some_and(|p| !p.is_null());
        let event = |key: String, kind: GithubEventKind, occurred_at: String, payload: Value| NewGithubEvent {
            key, kind, repo: repo.to_owned(), number: Some(number), work_item_id: Some(work_item_id.to_owned()), url: Some(url.clone()), author: None,
            title: text(issue, &["title"]), body: String::new(), payload, occurred_at,
        };
        let mine = |list: &Value| list.as_array().is_some_and(|l| l.iter().any(|u| text(u, &["login"]).eq_ignore_ascii_case(ctx.login)));
        if is_pr && text(issue, &["user", "login"]).eq_ignore_ascii_case(ctx.login) {
            self.emit(ctx, event(format!("pr_opened:{repo}:{number}"), GithubEventKind::PrOpened, text(issue, &["created_at"]), json!({ "item_url": url, "draft": issue["draft"] })))?;
        }
        if !is_pr && mine(&issue["assignees"]) {
            self.emit(ctx, event(format!("issue_assigned:{repo}:{number}:{}", ctx.login), GithubEventKind::IssueAssigned, text(issue, &["updated_at"]), json!({ "item_url": url })))?;
        }
        for label in issue["labels"].as_array().into_iter().flatten().map(|l| text(l, &["name"])).filter(|l| !l.is_empty()) {
            self.emit(ctx, event(format!("label_added:{repo}:{number}:{label}"), GithubEventKind::LabelAdded, text(issue, &["updated_at"]), json!({ "item_url": url, "label": label })))?;
        }
        Ok(())
    }

    fn sync_repo(&self, repo: &str, login: &str, last_ok_at: Option<&str>, now: DateTime<Utc>) -> Result<()> {
        let since = self.store.first_synced_at(repo, &rfc3339(now))?;
        let ctx = RepoCtx { login, since: &since };
        // Comments older than this were read by an earlier pass (or are history).
        let overlap = last_ok_at.and_then(|t| t.parse::<DateTime<Utc>>().ok()).map(|t| rfc3339(t - Duration::seconds(COMMENT_OVERLAP_SECS)));
        let comment_cutoff = overlap.filter(|t| t.as_str() > since.as_str()).unwrap_or_else(|| since.clone());
        let mut items: HashMap<i64, Item> = HashMap::new();
        for (param, role) in [("creator", WorkItemRole::Author), ("assignee", WorkItemRole::Assignee)] {
            for issue in self.list_all(&format!("repos/{repo}/issues?state=open&{param}={login}&sort=updated&direction=desc&per_page=100"), now)? {
                let Some(seen) = Seen::from_issue(&issue) else { bail!("issue without a number in {repo}") };
                let number = seen.number;
                if !items.contains_key(&number) {
                    items.insert(number, self.track(&ctx, repo, seen, Some(role))?);
                }
                self.emit_item_events(&ctx, repo, &issue, &items[&number].work_item_id)?;
            }
        }

        // Every open pull request of the repo: the head of each tracked one, and the ones waiting for the user's review.
        let mut pulls: HashMap<i64, Value> = HashMap::new();
        for pr in self.list_all(&format!("repos/{repo}/pulls?state=open&sort=updated&direction=desc&per_page=100"), now)? {
            let Some(seen) = Seen::from_pull(&pr) else { continue };
            let number = seen.number;
            let requested = pr["requested_reviewers"].as_array().is_some_and(|r| r.iter().any(|u| text(u, &["login"]).eq_ignore_ascii_case(login)));
            if requested {
                if !items.contains_key(&number) {
                    items.insert(number, self.track(&ctx, repo, seen, Some(WorkItemRole::Review))?);
                }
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
            pulls.insert(number, pr);
        }

        // Tracked items the lists no longer show: still open (unassigned, or attached by URL), or closed or merged since.
        for (_, number, _) in self.store.tracked_open(repo)? {
            if items.contains_key(&number) {
                continue;
            }
            let seen = match pulls.get(&number) {
                Some(pr) => Seen::from_pull(pr),
                None => Seen::from_issue(&self.fetch(&format!("repos/{repo}/issues/{number}"), now)?),
            };
            let Some(seen) = seen else { continue };
            let item = self.track(&ctx, repo, seen, None)?;
            if item.open {
                items.insert(number, item);
            }
        }
        self.report.borrow_mut().work_items += items.len();

        let mut item_review: Vec<(i64, Option<String>)> = vec![];
        for (number, item) in items.iter().filter(|(_, i)| i.is_pr && i.open) {
            let Some(pr) = pulls.get(number) else { continue };
            let (head_ref, head_sha) = (text(pr, &["head", "ref"]), text(pr, &["head", "sha"]));
            self.store.set_heads(&item.work_item_id, &head_ref, &head_sha, &text(pr, &["base", "ref"]), &text(pr, &["head", "repo", "full_name"]))?;
            // Someone else's pull request the user reviews: its state is kept, but nothing on it is an event for the user's agents.
            let mine = item.role != Some(WorkItemRole::Review);
            let extras = |more: Value| {
                let mut payload = json!({ "item_url": item.url, "head_ref": head_ref, "head_sha": head_sha });
                payload.as_object_mut().expect("object").extend(more.as_object().cloned().unwrap_or_default());
                payload
            };
            // The latest verdict of each reviewer, for when GraphQL cannot say.
            let mut verdicts: HashMap<String, String> = HashMap::new();
            // A review moves the pull request's `updated_at`; when neither it nor the head moved since the reviews were
            // last read, they are not asked for again and the verdict read then stands.
            let marker_key = format!("reviews-read:{repo}#{number}");
            let seen = format!("{} {head_sha} {mine}", text(pr, &["updated_at"]));
            let marker = self.store.cache_get(&marker_key)?.map(|row| serde_json::from_str::<Value>(&row.body)).transpose().with_context(|| format!("bad {marker_key}"))?;
            let unchanged = marker.as_ref().filter(|m| m["seen"].as_str() == Some(seen.as_str()));
            let mut stored_fallback = None;
            if let Some(m) = unchanged {
                stored_fallback = Some(m["fallback"].as_str().map(str::to_owned));
            } else if mine {
                for review in self.list(&format!("repos/{repo}/pulls/{number}/reviews?per_page=100"), now)? {
                    let (state, body, author) = (text(&review, &["state"]), text(&review, &["body"]), text(&review, &["user", "login"]));
                    match state.as_str() {
                        "APPROVED" | "CHANGES_REQUESTED" | "DISMISSED" => {
                            verdicts.insert(author.clone(), state.to_lowercase());
                        }
                        _ => {}
                    }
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
                        payload: extras(json!({ "state": state.to_lowercase(), "bot": bot, "review_id": review["id"] })),
                        occurred_at: text(&review, &["submitted_at"]),
                    })?;
                }
            }
            // The current state of every check run, running ones included; completed ones are also events.
            let mut rows: Vec<CheckRow> = vec![];
            for check in &self.pages(&format!("repos/{repo}/commits/{head_sha}/check-runs?per_page=100"), "check_runs", now)? {
                let (name, status, conclusion) = (text(check, &["name"]), text(check, &["status"]), text(check, &["conclusion"]));
                // A status or conclusion GitHub does not document is this pull request's check problem, told to whoever waits on it.
                let outcome = CheckOutcome::of(&status, &conclusion).unwrap_or_else(|e| {
                    self.report.borrow_mut().errors.push(format!("{repo}#{number}: check {name:?}: {e:#}"));
                    CheckOutcome::Unrecognized
                });
                let check_id = check["id"].as_i64().with_context(|| format!("check {name:?} of {repo}#{number} has no id"))?;
                let when = |field: &str| check[field].as_str().map(str::to_owned);
                // Every run is kept: two workflows can run a job of the same name, and one passing must not hide the other failing.
                rows.push(CheckRow { source: CheckSource::CheckRun, check_id, name: name.clone(), status: status.clone(), conclusion: conclusion.clone(), outcome, url: when("html_url"), started_at: when("started_at"), completed_at: when("completed_at") });
                if status != "completed" || !mine {
                    continue;
                }
                self.emit(&ctx, NewGithubEvent {
                    key: format!("check:{repo}:{}", check["id"]),
                    kind: if outcome == CheckOutcome::Failed { GithubEventKind::CiFailed } else { GithubEventKind::CiCompleted },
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
            // CI that reports as a commit status (Vercel, Buildkite, CircleCI, Jenkins) is a check too.
            for status in &self.pages(&format!("repos/{repo}/commits/{head_sha}/status?per_page=100"), "statuses", now)? {
                let (name, state) = (text(status, &["context"]), text(status, &["state"]));
                let outcome = CheckOutcome::of_status_state(&state).unwrap_or_else(|e| {
                    self.report.borrow_mut().errors.push(format!("{repo}#{number}: status {name:?}: {e:#}"));
                    CheckOutcome::Unrecognized
                });
                let check_id = status["id"].as_i64().with_context(|| format!("status {name:?} of {repo}#{number} has no id"))?;
                let when = |field: &str| status[field].as_str().map(str::to_owned);
                let pending = outcome == CheckOutcome::Running;
                rows.push(CheckRow {
                    source: CheckSource::Status,
                    check_id,
                    name,
                    status: if pending { "pending" } else { "completed" }.to_owned(),
                    conclusion: if pending { String::new() } else { state },
                    outcome,
                    url: when("target_url"),
                    started_at: when("created_at"),
                    completed_at: if pending { None } else { when("updated_at") },
                });
            }
            self.store.replace_checks(&item.work_item_id, &rows)?;
            let fallback = match () {
                _ if stored_fallback.is_some() => stored_fallback.flatten(),
                _ if verdicts.values().any(|v| v == "changes_requested") => Some("changes_requested".to_owned()),
                _ if verdicts.values().any(|v| v == "approved") => Some("approved".to_owned()),
                _ => None,
            };
            if unchanged.is_none() {
                let body = json!({ "seen": seen, "fallback": fallback }).to_string();
                self.store.cache_put(&marker_key, &CacheRow { etag: None, body, poll_interval: None, fetched_at: rfc3339(now) })?;
            }
            item_review.push((*number, fallback));
        }

        let comment_lists = [("pulls", "pull_request_url", "review_comment"), ("issues", "issue_url", "issue_comment")];
        for (collection, parent_field, key_prefix) in comment_lists {
            for comment in self.list_back_to(&format!("repos/{repo}/{collection}/comments?sort=created&direction=desc&per_page={PER_PAGE}"), &comment_cutoff, now)? {
                let Some(number) = trailing_number(&text(&comment, &[parent_field])) else { continue };
                let Some(item) = items.get(&number).filter(|i| i.role != Some(WorkItemRole::Review)) else { continue };
                let author = text(&comment, &["user", "login"]);
                let bot = self.is_bot(&author);
                let kind = match (collection, bot && item.is_pr) {
                    ("pulls", _) => GithubEventKind::PrReviewComment,
                    (_, true) => GithubEventKind::BotReview,
                    _ => GithubEventKind::IssueComment,
                };
                let mut payload = json!({ "item_url": item.url, "bot": bot, "path": comment["path"], "line": comment["line"], "review_id": comment["pull_request_review_id"] });
                if let Some(pr) = pulls.get(&number) {
                    payload["head_ref"] = json!(text(pr, &["head", "ref"]));
                    payload["head_sha"] = json!(text(pr, &["head", "sha"]));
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

        // Review state last, so a comment that just arrived refreshes the thread count in the same pass.
        for (number, fallback) in item_review {
            let item = &items[&number];
            let (decision, unresolved, merge) = match self.review_state(repo, number, now) {
                Some(state) => (state.decision.or(fallback), Some(state.unresolved), state.merge),
                None => (fallback, None, None),
            };
            self.store.set_review(&item.work_item_id, decision.as_deref(), unresolved)?;
            match merge {
                Some(merge) => self.store.set_merge(&item.work_item_id, &merge)?,
                // Nothing fresh to say: the merge state stored may be of an older commit or an older moment.
                None => self.store.forget_merge_state(&item.work_item_id)?,
            }
        }
        self.link_pull_requests(repo, &items, &pulls)
    }

    /// The review decision, unresolved review threads and mergeability of a pull request, from GraphQL: the REST API
    /// does not say whether a thread is resolved or whether it can merge. `None` when it cannot be asked (and never was).
    fn review_state(&self, repo: &str, number: i64, now: DateTime<Utc>) -> Option<ReviewState> {
        let key = format!("graphql:review:{repo}#{number}");
        let cached = self.store.cache_get(&key).ok().flatten();
        let parse = |body: &str| {
            serde_json::from_str::<Value>(body).ok().map(|v| ReviewState {
                decision: v["decision"].as_str().map(str::to_owned),
                unresolved: v["unresolved"].as_i64().unwrap_or(0),
                merge: v.get("draft").map(|draft| PrMerge { is_draft: draft.as_bool().unwrap_or(false), mergeable: v["mergeable"].as_str().and_then(|m| m.parse().ok()), merge_state: v["merge_state"].as_str().and_then(|m| m.parse().ok()), head_sha: v["head_sha"].as_str().map(str::to_owned) }),
            })
        };
        if let Some(row) = &cached {
            let fresh = row.fetched_at.parse::<DateTime<Utc>>().is_ok_and(|at| now < at + Duration::seconds(REVIEW_STATE_TTL_SECS));
            // An answer without the commit it was read for (an older cache), or GitHub's "not computed yet", is asked again.
            let settled = serde_json::from_str::<Value>(&row.body).is_ok_and(|v| v.get("head_sha").is_some() && v["merge_state"].as_str() != Some("unknown"));
            if fresh && settled && !self.touched.borrow().contains(&number) {
                return parse(&row.body);
            }
        }
        let (owner, name) = repo.split_once('/')?;
        match self.api.graphql(REVIEW_STATE_QUERY, &[("owner", owner.to_owned()), ("name", name.to_owned()), ("number", number.to_string())]) {
            Ok(data) => {
                self.report.borrow_mut().requests += 1;
                let pr = &data["repository"]["pullRequest"];
                let unresolved = pr["reviewThreads"]["nodes"].as_array().map_or(0, |nodes| nodes.iter().filter(|n| n["isResolved"] == false).count() as i64);
                let decision = pr["reviewDecision"].as_str().map(str::to_lowercase);
                // GitHub documents both as closed enums; a value the app does not know is reported, and stored as not known.
                let known = |field: &str| pr[field].as_str().map(str::to_lowercase);
                let mergeable = known("mergeable").and_then(|m| m.parse::<Mergeable>().inspect_err(|_| self.report.borrow_mut().errors.push(format!("{repo}#{number}: unknown mergeable {m}"))).ok());
                let merge_state = known("mergeStateStatus").and_then(|m| m.parse::<MergeState>().inspect_err(|_| self.report.borrow_mut().errors.push(format!("{repo}#{number}: unknown mergeStateStatus {m}"))).ok());
                let is_draft = pr["isDraft"].as_bool().unwrap_or(false);
                let head_sha = pr["headRefOid"].as_str().map(str::to_owned);
                let body = json!({ "decision": decision, "unresolved": unresolved, "draft": is_draft, "mergeable": mergeable, "merge_state": merge_state, "head_sha": head_sha }).to_string();
                // The poll interval marks `fetched_at` as the freshness this row is trusted by, so it is kept current.
                if let Err(e) = self.store.cache_put(&key, &CacheRow { etag: None, body, poll_interval: Some(REVIEW_STATE_TTL_SECS as u32), fetched_at: rfc3339(now) }) {
                    self.fail(repo, number, &format!("could not keep the review state: {e:#}"));
                }
                Some(ReviewState { decision, unresolved, merge: Some(PrMerge { is_draft, mergeable, merge_state, head_sha }) })
            }
            // The review state may be old, the merge state is dropped: it is only worth something fresh.
            Err(e) => {
                self.fail(repo, number, &format!("could not read the review state from GitHub: {e:#}"));
                cached.and_then(|row| parse(&row.body)).map(|state| ReviewState { merge: None, ..state })
            }
        }
    }

    /// A step of the pass for one pull request failed and the pass goes on without it: said in the report and in the
    /// errors the attention feed shows, so the user is not left to guess why its merge state never arrives.
    fn fail(&self, repo: &str, number: i64, why: &str) {
        let message = format!("{repo}#{number}: {why}");
        self.db.log_error("github.sync", &message);
        self.report.borrow_mut().errors.push(message);
    }

    /// Makes an issue and the pull request that closes it one project: a pull request whose text
    /// says `Fixes #n`, whose branch was cut for issue n (`cockpit/<n>-…`), or whose head branch is
    /// a worktree branch of a project, is attached to that project. One the user detached stays out.
    fn link_pull_requests(&self, repo: &str, items: &HashMap<i64, Item>, pulls: &HashMap<i64, Value>) -> Result<()> {
        let projects = WorkItemStore { db: self.db };
        for (number, item) in items.iter().filter(|(_, i)| i.is_pr && i.open && i.role != Some(WorkItemRole::Review)) {
            if projects.project_of(&item.work_item_id)? != item.work_item_id || self.store.was_detached(&item.work_item_id)? {
                continue;
            }
            let head_ref = pulls.get(number).map(|pr| text(pr, &["head", "ref"])).unwrap_or_default();
            let issue = closing_refs(&item.body).into_iter().chain(branch_issue(&head_ref)).find_map(|n| items.get(&n).filter(|i| !i.is_pr && n != *number));
            let target = match issue {
                Some(issue) => Some(issue.work_item_id.clone()),
                None if !head_ref.is_empty() => self.store.project_on_branch(repo, &head_ref, &item.work_item_id)?,
                None => None,
            };
            let Some(target) = target else { continue };
            let project = projects.project_of(&target)?;
            if project != item.work_item_id {
                projects.attach(&project, &item.work_item_id, &item.url)?;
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
            self.touched.borrow_mut().extend(event.number);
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
    use crate::work_items::types::ChecksOutcome;
    use crate::work_items::WorkItemService;

    const ISSUES: &str = "repos/o/n/issues?state=open&creator=me&sort=updated&direction=desc&per_page=100";
    const PULLS: &str = "repos/o/n/pulls?state=open&sort=updated&direction=desc&per_page=100";
    const REVIEW_COMMENTS: &str = "repos/o/n/pulls/comments?sort=created&direction=desc&per_page=100";
    const ISSUE_COMMENTS: &str = "repos/o/n/issues/comments?sort=created&direction=desc&per_page=100";

    fn at(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn config() -> Config {
        let mut config = Config::default();
        config.github.repos = vec!["o/n".into()];
        config.github.login = Some("me".into());
        config
    }

    fn pr5() -> Value {
        json!({ "number": 5, "title": "Add CI", "state": "open", "html_url": "https://github.com/o/n/pull/5", "body": "Fixes #3", "user": { "login": "me" }, "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-02T00:00:00Z", "pull_request": { "merged_at": null } })
    }

    fn issue3() -> Value {
        json!({ "number": 3, "title": "No CI", "state": "open", "html_url": "https://github.com/o/n/issues/3", "body": "We have no CI.", "user": { "login": "me" }, "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z" })
    }

    fn seed(api: &FakeGithub) {
        api.set(ISSUES, json!([pr5(), issue3()]));
        api.set(PULLS, json!([
            { "number": 5, "title": "Add CI", "state": "open", "html_url": "https://github.com/o/n/pull/5", "updated_at": "2026-01-02T00:00:00Z", "user": { "login": "me" }, "head": { "ref": "ci", "sha": "abc", "repo": { "full_name": "o/n" } }, "base": { "ref": "main" }, "requested_reviewers": [] },
            { "number": 9, "title": "Theirs", "state": "open", "html_url": "https://github.com/o/n/pull/9", "body": "", "created_at": "2026-01-20T00:00:00Z", "updated_at": "2026-02-02T00:00:00Z", "user": { "login": "ann" }, "head": { "ref": "x", "sha": "def", "repo": { "full_name": "ann/n" } }, "base": { "ref": "main" }, "requested_reviewers": [{ "login": "Me" }] }
        ]));
    }

    /// The pull request list as set, with `number`'s `updated_at` moved.
    fn api_pulls_with_updated(api: &FakeGithub, number: i64, updated_at: &str) -> Value {
        let mut pulls: Value = serde_json::from_str(&api.get(PULLS, None).unwrap().body).unwrap();
        for pr in pulls.as_array_mut().unwrap().iter_mut().filter(|p| p["number"] == number) {
            pr["updated_at"] = json!(updated_at);
        }
        pulls
    }

    #[test]
    fn a_pull_request_from_a_child_sessions_worktree_belongs_to_its_project() {
        let (_dir, db) = test_db();
        let project = WorkItemService::new(&db).create("Speed up").unwrap();
        let conn = db.conn().unwrap();
        // A child session's worktree has no project of its own; the session does.
        conn.execute("INSERT INTO workspaces (id, kind, path, repo, branch, work_item_id, created_at) VALUES ('ws-child', 'worktree', '/wt/web/child-x', 'acme/web', 'child/x', NULL, '2026-01-01T00:00:00Z')", []).unwrap();
        conn.execute("INSERT INTO sessions (id, harness, origin, state, workspace_id, work_item_id, started_at, updated_at) VALUES ('child', 'claude_code', 'app', 'idle', 'ws-child', ?1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')", [&project.id]).unwrap();
        let store = GithubStore { db: &db };
        assert_eq!(store.project_on_branch("acme/web", "child/x", "pr-1").unwrap().as_deref(), Some(project.id.as_str()));
        assert_eq!(store.project_on_branch("acme/web", "other", "pr-1").unwrap(), None);
        assert_eq!(store.project_on_branch("acme/web", "child/x", &project.id).unwrap(), None, "never the pull request itself");
    }

    #[test]
    fn a_review_state_github_could_not_give_is_reported() {
        let (_dir, db) = test_db();
        let api = FakeGithub::default();
        seed(&api);
        api.set_pull_request_graph("o/n", 9, json!({ "reviewDecision": null, "reviewThreads": { "nodes": [] } }));
        let report = GithubService::new(&db, &api, &config()).sync(at("2026-02-01T00:00:00Z")).unwrap();
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert!(report.errors[0].starts_with("o/n#5: could not read the review state from GitHub") && report.errors[0].contains("no GraphQL answer"), "{:?}", report.errors);
        let logged: String = db.conn().unwrap().query_row("SELECT message FROM errors WHERE origin = 'github.sync'", [], |r| r.get(0)).unwrap();
        assert_eq!(logged, report.errors[0]);
    }

    #[test]
    fn open_pull_requests_past_the_first_page_are_read_too() {
        let (_dir, db) = test_db();
        let api = FakeGithub::default();
        seed(&api);
        let mut page1: Vec<Value> = serde_json::from_str(&api.get(PULLS, None).unwrap().body).unwrap();
        let theirs = page1[1].clone();
        let other = |number: i64, reviewers: Value| {
            let mut pr = theirs.clone();
            pr["number"] = json!(number);
            pr["html_url"] = json!(format!("https://github.com/o/n/pull/{number}"));
            pr["requested_reviewers"] = reviewers;
            pr
        };
        page1.truncate(1);
        page1.extend((100..199).map(|n| other(n, json!([]))));
        assert_eq!(page1.len(), PER_PAGE);
        api.set(PULLS, json!(page1));
        for number in [5, 300] {
            api.set_pull_request_graph("o/n", number, json!({ "reviewDecision": null, "reviewThreads": { "nodes": [] } }));
        }
        api.set(&format!("{PULLS}&page=2"), json!([other(300, json!([{ "login": "me" }]))]));
        api.set("repos/o/n/commits/abc/check-runs?per_page=100", json!({ "check_runs": [] }));
        let svc = GithubService::new(&db, &api, &config());
        let report = svc.sync(at("2026-02-01T00:00:00Z")).unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let role: Option<String> = db.conn().unwrap().query_row("SELECT role FROM work_items WHERE number = 300", [], |r| r.get(0)).unwrap();
        assert_eq!(role.as_deref(), Some("review"), "a review request on page 2 is seen");
    }

    #[test]
    fn syncs_open_items_with_their_heads_and_uses_etags() {
        let (_dir, db) = test_db();
        let api = FakeGithub::default();
        seed(&api);
        for number in [5, 9] {
            api.set_pull_request_graph("o/n", number, json!({ "reviewDecision": null, "reviewThreads": { "nodes": [] } }));
        }
        api.set("repos/o/n/commits/abc/check-runs?per_page=100", json!({ "check_runs": [
            { "id": 30, "name": "build", "status": "completed", "conclusion": "success", "html_url": "u30", "started_at": "2026-01-02T00:00:00Z", "completed_at": "2026-01-02T00:05:00Z", "app": { "slug": "github-actions" } }
        ] }));
        let svc = GithubService::new(&db, &api, &config());
        let first = svc.sync(at("2026-02-01T00:00:00Z")).unwrap();
        assert_eq!((first.repos, first.work_items, first.not_modified, first.errors.len()), (1, 3, 0, 0));
        assert_eq!(first.new_events, 1, "review requested on #9 happened after the first sync started");
        type Row = (i64, String, String, String, Option<String>, Option<String>, Option<String>);
        let rows: Vec<Row> = db.conn().unwrap().prepare("SELECT number, kind, status, role, head_ref, base_ref, body FROM work_items ORDER BY number").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(rows, [
            (3, "issue".into(), "open".into(), "author".into(), None, None, Some("We have no CI.".into())),
            (5, "pr".into(), "open".into(), "author".into(), Some("ci".into()), Some("main".into()), Some("Fixes #3".into())),
            (9, "pr".into(), "open".into(), "review".into(), Some("x".into()), Some("main".into()), Some(String::new())),
        ]);
        // The state GitHub shows today is there after the first sync: checks that ran before it included.
        let items = WorkItemService::new(&db);
        let all = items.list().unwrap();
        let by = |n: i64| all.iter().find(|i| i.number == Some(n)).unwrap().clone();
        assert_eq!(items.checks(&by(5).id).unwrap().iter().map(|c| (c.name.as_str(), c.conclusion.as_str(), c.outcome)).collect::<Vec<_>>(), [("build", "success", CheckOutcome::Passed)]);
        // The pull request that says `Fixes #3` is part of issue 3's project, not a second card.
        assert_eq!(by(5).parent_id, Some(by(3).id.clone()));
        assert_eq!((by(9).parent_id, by(9).needs_attention), (None, false));
        assert_eq!(items.pull_requests(&by(3).id).unwrap().iter().map(|p| p.number).collect::<Vec<_>>(), [Some(5)]);

        let second = svc.sync(at("2026-02-01T00:01:00Z")).unwrap();
        assert_eq!(second.requests, first.requests - 3, "the reviews of #5 and the GraphQL answers of both pull requests are not asked for again: nothing moved");
        assert!(!api.calls.borrow().iter().skip(first.requests).any(|(path, _)| path.contains("/reviews")));
        assert_eq!(second.not_modified, second.requests, "every repeat request must be a 304");
        assert_eq!((second.new_events, second.work_items), (0, 3));
        assert!(api.calls.borrow().iter().skip(first.requests).all(|(_, etag)| etag.is_some()));
        assert_eq!(db.conn().unwrap().query_row("SELECT COUNT(*) FROM work_items", [], |r| r.get::<_, i64>(0)).unwrap(), 3);
        let status = RepoService::new(&db).status().unwrap();
        assert_eq!((status.login.as_deref(), status.last_error, status.repos[0].open_items, status.repos[0].last_error.clone()), (Some("me"), None, 3, None));

        // A title the user set survives the next sync.
        items.update(&by(3).id, &crate::work_items::ProjectPatch { title: Some("Set up CI".into()), ..Default::default() }).unwrap();
        let mut renamed = issue3();
        renamed["title"] = json!("No CI at all");
        api.set(ISSUES, json!([pr5(), renamed]));
        svc.sync(at("2026-02-01T00:02:00Z")).unwrap();
        assert_eq!(items.get(&by(3).id).unwrap().unwrap().title, "Set up CI");
    }

    #[test]
    fn a_failed_step_after_a_state_change_is_done_again_by_the_next_sync() {
        let (_dir, db) = test_db();
        let api = FakeGithub::default();
        seed(&api);
        let svc = GithubService::new(&db, &api, &config());
        svc.sync(at("2026-02-01T00:00:00Z")).unwrap();
        // The pull request is attached to a project: its own status follows GitHub's, and must go back with the state.
        let conn = db.conn().unwrap();
        let attached: String = conn.query_row("SELECT id FROM work_items WHERE number = 5", [], |r| r.get(0)).unwrap();
        conn.execute("INSERT INTO work_items (id, source, title, status, created_at, updated_at) VALUES ('proj', 'manual', 'P', 'open', 't', 't')", []).unwrap();
        conn.execute("INSERT INTO project_resources (id, work_item_id, kind, value, ref_id, created_at) VALUES ('res', 'proj', 'github', 'https://github.com/o/n/pull/5', ?1, 't')", [&attached]).unwrap();
        drop(conn);
        let status_of_5 = || db.conn().unwrap().query_row("SELECT status FROM work_items WHERE number = 5", [], |r| r.get::<_, String>(0)).unwrap();
        let state_of_5 = || db.conn().unwrap().query_row("SELECT upstream_state FROM work_items WHERE number = 5", [], |r| r.get::<_, String>(0)).unwrap();
        api.set(ISSUES, json!([issue3()]));
        api.set(PULLS, json!([]));
        let mut merged = pr5();
        merged["state"] = json!("closed");
        merged["closed_at"] = json!("2026-02-02T00:00:00Z");
        merged["pull_request"] = json!({ "merged_at": "2026-02-02T00:00:00Z" });
        api.set("repos/o/n/issues/5", merged);
        api.set("repos/o/n/issues/9", json!({ "number": 9, "title": "Theirs", "state": "open", "html_url": "https://github.com/o/n/pull/9", "user": { "login": "ann" }, "created_at": "2026-01-20T00:00:00Z", "updated_at": "2026-02-02T00:00:00Z", "pull_request": {} }));

        // The event cannot be written: the merge is not kept as done, so it is not lost.
        db.conn().unwrap().execute("ALTER TABLE github_events RENAME TO github_events_gone", []).unwrap();
        let report = svc.sync(at("2026-02-03T00:00:00Z")).unwrap();
        assert!(report.errors.iter().any(|e| e.starts_with("o/n: ")), "{:?}", report.errors);
        assert_eq!((state_of_5(), status_of_5().as_str()), ("open".to_owned(), "open"), "the state and the attached item's own status go back together");

        db.conn().unwrap().execute("ALTER TABLE github_events_gone RENAME TO github_events", []).unwrap();
        let report = svc.sync(at("2026-02-03T00:01:00Z")).unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(state_of_5(), "merged");
        assert!(svc.events(None, 10).unwrap().iter().any(|e| e.kind == GithubEventKind::Merged && e.number == Some(5)));
    }

    #[test]
    fn tracked_items_that_close_finish_their_project_and_history_is_not_imported() {
        let (_dir, db) = test_db();
        let api = FakeGithub::default();
        seed(&api);
        let svc = GithubService::new(&db, &api, &config());
        svc.sync(at("2026-02-01T00:00:00Z")).unwrap();
        let items = WorkItemService::new(&db);
        let id = |n: i64| items.list().unwrap().into_iter().chain(items.list_archived().unwrap()).find(|i| i.number == Some(n)).unwrap().id;
        let status = |n: i64| items.get(&id(n)).unwrap().unwrap().status.to_string();
        let archived = |n: i64| items.list_archived().unwrap().iter().any(|i| i.number == Some(n));

        // The pull request merges: it leaves both lists, so it is asked for by number.
        api.set(ISSUES, json!([issue3()]));
        api.set(PULLS, json!([]));
        let mut merged = pr5();
        merged["state"] = json!("closed");
        merged["closed_at"] = json!("2026-02-02T00:00:00Z");
        merged["pull_request"] = json!({ "merged_at": "2026-02-02T00:00:00Z" });
        api.set("repos/o/n/issues/5", merged);
        let mut theirs = json!({ "number": 9, "title": "Theirs", "state": "closed", "html_url": "https://github.com/o/n/pull/9", "user": { "login": "ann" }, "created_at": "2026-01-20T00:00:00Z", "updated_at": "2026-02-02T00:00:00Z", "closed_at": "2026-02-02T01:00:00Z", "pull_request": { "merged_at": null } });
        api.set("repos/o/n/issues/9", theirs.clone());
        let report = svc.sync(at("2026-02-03T00:00:00Z")).unwrap();
        assert_eq!((report.work_items, report.new_events, report.pr_state_changes), (1, 2, 2));
        assert_eq!((status(5), status(9)), ("merged".to_owned(), "closed".to_owned()));
        assert_eq!(status(3), "open", "the project of issue 3 holds the merged pull request and the issue, which is still open");
        assert_eq!((archived(3), archived(9)), (false, false), "a project whose work is all merged or closed is finished, but stays listed until it is archived (by the user, or by the app a week on)");
        let kinds: Vec<GithubEventKind> = svc.events(None, 5).unwrap().into_iter().filter(|e| e.kind != GithubEventKind::ReviewRequested).map(|e| e.kind).collect();
        assert_eq!(kinds.len(), 2);
        assert!(kinds.contains(&GithubEventKind::Merged) && kinds.contains(&GithubEventKind::Closed));

        // The issue closes too: now everything in the project is closed, and it is done.
        api.set(ISSUES, json!([]));
        let mut closed = issue3();
        closed["state"] = json!("closed");
        closed["closed_at"] = json!("2026-02-03T01:00:00Z");
        api.set("repos/o/n/issues/3", closed);
        svc.sync(at("2026-02-04T00:00:00Z")).unwrap();
        assert_eq!(status(3), "merged");
        assert!(!archived(3));
        // Closed items are not asked about again, and nothing closed was ever imported from history.
        let before = api.calls.borrow().len();
        svc.sync(at("2026-02-05T00:00:00Z")).unwrap();
        assert!(api.calls.borrow().iter().skip(before).all(|(path, _)| !path.contains("issues/3") && !path.contains("issues/5") && !path.contains("issues/9")));
        assert_eq!(db.conn().unwrap().query_row("SELECT COUNT(*) FROM work_items", [], |r| r.get::<_, i64>(0)).unwrap(), 3);

        // The user archives the closed one; reopened upstream, the project opens again and comes back from the archive.
        ArchiveService::new(&db).archive(Archivable::WorkItem, &id(9), cockpit_core::types::ArchivedBy::User, None).unwrap();
        assert!(archived(9));
        // Two chats of that pull request, put away: one by the chat tidy rule, one by the user.
        let sessions = cockpit_core::sessions::SessionService::new(&db);
        for id in ["auto", "mine"] {
            sessions.seen(&cockpit_core::sessions::SessionSeen { id, harness: cockpit_core::types::Harness::ClaudeCode, origin: cockpit_core::types::SessionOrigin::App, state: cockpit_core::types::SessionState::Idle, cwd: None, transcript_path: None }).unwrap();
            cockpit_core::session_links::SessionLinkService::new(&db).record(id, "https://github.com/o/n/pull/9", cockpit_core::session_links::LinkSource::Transcript, None).unwrap();
        }
        let put_away = ArchiveService::new(&db);
        put_away.archive(Archivable::Session, "auto", cockpit_core::types::ArchivedBy::Rule, Some(cockpit_core::types::ArchiveReason::FinishedStale)).unwrap();
        put_away.archive(Archivable::Session, "mine", cockpit_core::types::ArchivedBy::User, None).unwrap();
        theirs["state"] = json!("open");
        api.set(PULLS, json!([{ "number": 9, "title": "Theirs", "state": "open", "html_url": "https://github.com/o/n/pull/9", "updated_at": "2026-02-06T00:00:00Z", "user": { "login": "ann" }, "head": { "ref": "x", "sha": "def" }, "base": { "ref": "main" }, "requested_reviewers": [{ "login": "me" }] }]));
        svc.sync(at("2026-02-07T00:00:00Z")).unwrap();
        assert_eq!(status(9), "open");
        assert!(!archived(9), "reopened work comes back from the archive");
        let is_archived = |id: &str| sessions.get(id).unwrap().unwrap().archive.is_some();
        assert_eq!((is_archived("auto"), is_archived("mine")), (false, true), "a chat a rule archived returns with its reopened pull request; the user's stays away");
    }

    #[test]
    fn a_standalone_pull_request_that_merges_stays_its_sessions_shown_merged() {
        use crate::places::PlaceService;
        use cockpit_core::session_links::{LinkSource, SessionLinkService};
        use cockpit_core::sessions::{SessionSeen, SessionService};
        use cockpit_core::types::{Harness, SessionOrigin, SessionState};
        let (dir, db) = test_db();
        let api = FakeGithub::default();
        seed(&api);
        let svc = GithubService::new(&db, &api, &config());
        svc.sync(at("2026-02-01T00:00:00Z")).unwrap();
        // A chat that acted on #9, a pull request that is a project of its own (no issue holds it).
        SessionService::new(&db).seen(&SessionSeen { id: "s", harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: None, transcript_path: None }).unwrap();
        SessionLinkService::new(&db).record("s", "https://github.com/o/n/pull/9", LinkSource::Transcript, None).unwrap();
        let places = PlaceService::new(&db, dir.path().join("scratch"));
        let states = || places.pull_requests("s").unwrap().into_iter().map(|p| (p.number, p.upstream_state.map(|s| s.to_string()))).collect::<Vec<_>>();
        assert_eq!(states(), [(Some(9), Some("open".to_owned()))]);

        // It merges: the sync stores it, and the chat still has it, merged.
        api.set(PULLS, json!([api_pulls_with_updated(&api, 5, "2026-01-02T00:00:00Z")[0]]));
        api.set("repos/o/n/issues/9", json!({ "number": 9, "title": "Theirs", "state": "closed", "html_url": "https://github.com/o/n/pull/9", "user": { "login": "ann" }, "created_at": "2026-01-20T00:00:00Z", "updated_at": "2026-02-02T00:00:00Z", "closed_at": "2026-02-02T01:00:00Z", "pull_request": { "merged_at": "2026-02-02T01:00:00Z" } }));
        svc.sync(at("2026-02-03T00:00:00Z")).unwrap();
        assert_eq!(states(), [(Some(9), Some("merged".to_owned()))], "a merged pull request is shown merged, not dropped");
        let items = WorkItemService::new(&db);
        let pr9 = items.list().unwrap().into_iter().find(|i| i.number == Some(9)).expect("still listed: finishing is not archiving");
        assert_eq!(pr9.status.to_string(), "merged");
        assert!(items.list_archived().unwrap().is_empty());
    }

    #[test]
    fn opening_a_pull_request_an_assignment_and_a_label_are_events_once() {
        let (_dir, db) = test_db();
        let api = FakeGithub::default();
        seed(&api);
        let svc = GithubService::new(&db, &api, &config());
        svc.sync(at("2026-03-01T00:00:00Z")).unwrap();
        assert!(svc.events(None, 50).unwrap().is_empty(), "items that were there before the first sync are history");

        let pr7 = json!({ "number": 7, "title": "New thing", "state": "open", "html_url": "https://github.com/o/n/pull/7", "body": "", "user": { "login": "me" }, "created_at": "2026-03-02T00:00:00Z", "updated_at": "2026-03-02T00:00:00Z", "pull_request": { "merged_at": null }, "draft": true, "labels": [] });
        let issue8 = json!({ "number": 8, "title": "Crash", "state": "open", "html_url": "https://github.com/o/n/issues/8", "body": "", "user": { "login": "ann" }, "created_at": "2026-03-02T00:00:00Z", "updated_at": "2026-03-02T01:00:00Z", "assignees": [{ "login": "Me" }], "labels": [{ "name": "agent" }, { "name": "bug" }] });
        api.set(ISSUES, json!([pr5(), issue3(), pr7]));
        api.set("repos/o/n/issues?state=open&assignee=me&sort=updated&direction=desc&per_page=100", json!([issue8]));
        let seen = |svc: &GithubService| {
            let mut kinds: Vec<(String, i64, String)> = svc.events(None, 50).unwrap().into_iter().map(|e| (e.kind.to_string(), e.number.unwrap(), e.payload["label"].as_str().unwrap_or_default().to_owned())).collect();
            kinds.sort();
            kinds
        };
        svc.sync(at("2026-03-02T02:00:00Z")).unwrap();
        let expected = [("issue_assigned".to_owned(), 8, String::new()), ("label_added".into(), 8, "agent".into()), ("label_added".into(), 8, "bug".into()), ("pr_opened".into(), 7, String::new())];
        assert_eq!(seen(&svc), expected);
        let assigned = svc.events(Some(GithubEventKind::IssueAssigned), 1).unwrap().remove(0);
        assert!(assigned.work_item_id.is_some() && assigned.author.is_none(), "it is the user's own act, so the own-author guard must not drop it");
        svc.sync(at("2026-03-02T03:00:00Z")).unwrap();
        assert_eq!(seen(&svc), expected, "a later sync repeats nothing");
    }

    #[test]
    fn emits_each_event_once_and_guards_loops() {
        let (_dir, db) = test_db();
        let api = FakeGithub::default();
        seed(&api);
        let svc = GithubService::new(&db, &api, &config());
        svc.sync(at("2026-03-01T00:00:00Z")).unwrap();
        assert!(svc.events(None, 50).unwrap().is_empty(), "everything before the first sync is history");

        api.set(REVIEW_COMMENTS, json!([
            { "id": 1, "pull_request_url": "https://api.github.com/repos/o/n/pulls/5", "user": { "login": "ann" }, "body": "rename this", "html_url": "u1", "created_at": "2026-03-01T01:00:00Z", "path": "a.rs", "line": 3, "pull_request_review_id": 20 },
            { "id": 2, "pull_request_url": "https://api.github.com/repos/o/n/pulls/5", "user": { "login": "me" }, "body": "done", "html_url": "u2", "created_at": "2026-03-01T01:01:00Z" },
            { "id": 3, "pull_request_url": "https://api.github.com/repos/o/n/pulls/5", "user": { "login": "greptile-apps[bot]" }, "body": "possible bug", "html_url": "u3", "created_at": "2026-03-01T01:02:00Z" },
            { "id": 4, "pull_request_url": "https://api.github.com/repos/o/n/pulls/77", "user": { "login": "ann" }, "body": "not my PR", "html_url": "u4", "created_at": "2026-03-01T01:03:00Z" },
            { "id": 5, "pull_request_url": "https://api.github.com/repos/o/n/pulls/5", "user": { "login": "ann" }, "body": "ancient", "html_url": "u5", "created_at": "2026-01-01T01:03:00Z" },
            { "id": 6, "pull_request_url": "https://api.github.com/repos/o/n/pulls/9", "user": { "login": "bob" }, "body": "on the pull request I only review", "html_url": "u6", "created_at": "2026-03-01T01:04:00Z" }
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
        // Reviews move the pull request's `updated_at`, which is what tells the sync to read them again.
        api.set(PULLS, api_pulls_with_updated(&api, 5, "2026-03-01T03:00:00Z"));
        api.set("repos/o/n/commits/abc/check-runs?per_page=100", json!({ "check_runs": [
            { "id": 30, "name": "test", "status": "completed", "conclusion": "failure", "html_url": "u30", "started_at": "2026-03-01T03:50:00Z", "completed_at": "2026-03-01T04:00:00Z", "app": { "slug": "github-actions" } },
            { "id": 31, "name": "lint", "status": "completed", "conclusion": "success", "html_url": "u31", "started_at": "2026-03-01T03:50:00Z", "completed_at": "2026-03-01T04:00:00Z", "app": { "slug": "github-actions" } },
            { "id": 32, "name": "deploy", "status": "in_progress", "conclusion": null, "html_url": "u32", "started_at": "2026-03-01T04:00:00Z", "completed_at": null, "app": { "slug": "github-actions" } }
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

        // What the pull request looks like now: every check with its state, the reviewers' verdict, and that it needs the user.
        let items = WorkItemService::new(&db);
        let pr = items.list().unwrap().into_iter().find(|i| i.number == Some(5)).unwrap();
        let project = items.get(pr.parent_id.as_deref().unwrap()).unwrap().unwrap();
        assert_eq!(items.checks(&pr.id).unwrap().iter().map(|c| (c.name.as_str(), c.status.as_str(), c.outcome)).collect::<Vec<_>>(), [("deploy", "in_progress", CheckOutcome::Running), ("lint", "completed", CheckOutcome::Passed), ("test", "completed", CheckOutcome::Failed)]);
        assert_eq!((pr.review_decision.as_deref(), pr.unresolved_threads, project.needs_attention), (Some("changes_requested"), None, true), "without GraphQL the thread count is unknown, not zero");
        let feed = items.activity(&project.id, 50).unwrap();
        assert_eq!(feed.len(), 9, "six comments and reviews across the issue and its pull request, three checks");
        assert!(feed.windows(2).all(|w| w[0].occurred_at >= w[1].occurred_at));

        // Same facts again, plus a body change that defeats the ETag: nothing fires twice.
        api.set(ISSUE_COMMENTS, json!([{ "id": 10, "issue_url": "https://api.github.com/repos/o/n/issues/3", "user": { "login": "ann" }, "body": "still broken (edited)", "html_url": "u10", "created_at": "2026-03-01T02:00:00Z" }]));
        // GraphQL answers now: two threads are open, and it knows the decision.
        api.set_pull_request_graph("o/n", 5, json!({ "reviewDecision": "CHANGES_REQUESTED", "reviewThreads": { "nodes": [{ "isResolved": false }, { "isResolved": true }, { "isResolved": false }] } }));
        assert_eq!(svc.sync(at("2026-03-01T05:01:00Z")).unwrap().new_events, 0);
        assert_eq!(items.get(&pr.id).unwrap().unwrap().unresolved_threads, Some(2));
        // Resolved upstream: trusted for two minutes, then asked again.
        api.set_pull_request_graph("o/n", 5, json!({ "reviewDecision": "APPROVED", "isDraft": true, "mergeable": "CONFLICTING", "mergeStateStatus": "DIRTY", "reviewThreads": { "nodes": [{ "isResolved": true }] } }));
        svc.sync(at("2026-03-01T05:02:00Z")).unwrap();
        assert_eq!(items.get(&pr.id).unwrap().unwrap().unresolved_threads, Some(2));
        svc.sync(at("2026-03-01T05:04:00Z")).unwrap();
        let now = items.get(&pr.id).unwrap().unwrap();
        assert_eq!((now.unresolved_threads, now.review_decision.as_deref()), (Some(0), Some("approved")));
        // Its mergeability comes with it: a draft with conflicts.
        assert_eq!((now.is_draft, now.mergeable, now.merge_state), (true, Some(Mergeable::Conflicting), Some(MergeState::Dirty)));
        // A state GitHub adds later is reported, not guessed at.
        api.set_pull_request_graph("o/n", 5, json!({ "reviewDecision": "APPROVED", "isDraft": false, "mergeable": "MERGEABLE", "mergeStateStatus": "QUEUED_SOMEHOW", "reviewThreads": { "nodes": [] } }));
        let report = svc.sync(at("2026-03-01T05:07:00Z")).unwrap();
        assert!(report.errors.iter().any(|e| e.contains("unknown mergeStateStatus queued_somehow")), "{:?}", report.errors);
        let now = items.get(&pr.id).unwrap().unwrap();
        assert_eq!((now.is_draft, now.mergeable, now.merge_state), (false, Some(Mergeable::Mergeable), None));
    }

    #[test]
    fn honors_poll_interval_and_keeps_going_past_a_repo_that_fails() {
        let (_dir, db) = test_db();
        let api = FakeGithub::default();
        api.set("x", json!({ "a": 1 }));
        api.set_poll_interval("x", 60);
        let svc = GithubService::new(&db, &api, &config());
        svc.fetch("x", at("2026-03-01T00:00:00Z")).unwrap();
        assert_eq!(svc.fetch("x", at("2026-03-01T00:00:30Z")).unwrap()["a"], 1);
        assert_eq!(api.calls.borrow().len(), 1, "inside x-poll-interval no request is made");
        svc.fetch("x", at("2026-03-01T00:01:00Z")).unwrap();
        assert_eq!(api.calls.borrow().len(), 2);

        // One repo answers 404 (access lost): the other is still synced, and the failure is kept where a screen can show it.
        struct OneBroken(FakeGithub);
        impl GithubApi for OneBroken {
            fn get(&self, path: &str, etag: Option<&str>) -> Result<super::super::types::ApiResponse> {
                if path.starts_with("repos/gone/") {
                    return Ok(super::super::types::ApiResponse { status: 404, etag: None, poll_interval: None, body: "{\"message\":\"Not Found\"}".into() });
                }
                self.0.get(path, etag)
            }
            fn graphql(&self, query: &str, vars: &[(&str, String)]) -> Result<Value> {
                self.0.graphql(query, vars)
            }
        }
        let broken = OneBroken(FakeGithub::default());
        seed(&broken.0);
        for number in [5, 9] {
            broken.0.set_pull_request_graph("o/n", number, json!({ "reviewDecision": null, "reviewThreads": { "nodes": [] } }));
        }
        let mut both = config();
        both.github.repos = vec!["gone/repo".into(), "o/n".into()];
        let report = GithubService::new(&db, &broken, &both).sync(at("2026-03-01T00:00:00Z")).unwrap();
        assert_eq!((report.repos, report.work_items, report.errors.len()), (1, 3, 1));
        assert!(report.errors[0].starts_with("gone/repo: ") && report.errors[0].contains("404"), "{:?}", report.errors);
        let status = RepoService::new(&db).status().unwrap();
        assert!(status.repos[0].last_error.as_deref().is_some_and(|e| e.contains("404")) && status.repos[0].last_ok_at.is_none());
        assert!(status.repos[1].last_error.is_none() && status.repos[1].last_ok_at.is_some());

        // No login at all stops the whole sync, and that is recorded too.
        struct NoAuth;
        impl GithubApi for NoAuth {
            fn get(&self, _: &str, _: Option<&str>) -> Result<super::super::types::ApiResponse> {
                bail!("gh: To get started with GitHub CLI, please run: gh auth login")
            }
        }
        let mut anonymous = config();
        anonymous.github.login = None;
        assert!(GithubService::new(&db, &NoAuth, &anonymous).sync(at("2026-03-01T00:02:00Z")).is_err());
        assert!(RepoService::new(&db).status().unwrap().last_error.is_some_and(|e| e.contains("gh auth login")));
    }

    /// A repo with two open pull requests (one the user's, one to review), an issue, comments, reviews and checks.
    fn busy_fixture(api: &FakeGithub) {
        seed(api);
        api.set(REVIEW_COMMENTS, json!([{ "id": 1, "pull_request_url": "https://api.github.com/repos/o/n/pulls/5", "user": { "login": "ann" }, "body": "rename this", "html_url": "u1", "created_at": "2026-03-01T01:00:00Z" }]));
        api.set(ISSUE_COMMENTS, json!([{ "id": 10, "issue_url": "https://api.github.com/repos/o/n/issues/3", "user": { "login": "ann" }, "body": "still broken", "html_url": "u10", "created_at": "2026-03-01T02:00:00Z" }]));
        api.set("repos/o/n/pulls/5/reviews?per_page=100", json!([{ "id": 20, "state": "CHANGES_REQUESTED", "body": "see comments", "user": { "login": "ann" }, "html_url": "u20", "submitted_at": "2026-03-01T03:00:00Z" }]));
        let checks = json!({ "check_runs": [
            { "id": 30, "name": "test", "status": "completed", "conclusion": "failure", "html_url": "u30", "started_at": "2026-03-01T03:50:00Z", "completed_at": "2026-03-01T04:00:00Z", "app": { "slug": "github-actions" } },
            { "id": 31, "name": "lint", "status": "completed", "conclusion": "success", "html_url": "u31", "started_at": "2026-03-01T03:50:00Z", "completed_at": "2026-03-01T04:00:00Z", "app": { "slug": "github-actions" } }
        ] });
        api.set("repos/o/n/commits/abc/check-runs?per_page=100", checks.clone());
        api.set("repos/o/n/commits/def/check-runs?per_page=100", checks);
        api.set_pull_request_graph("o/n", 5, json!({ "reviewDecision": "CHANGES_REQUESTED", "reviewThreads": { "nodes": [{ "isResolved": false }] } }));
        api.set_pull_request_graph("o/n", 9, json!({ "reviewDecision": null, "reviewThreads": { "nodes": [] } }));
    }

    /// Row writes (trigger-counted), changed topics and API requests of one sync pass.
    fn measure(db: &Db, api: &FakeGithub, svc: &GithubService, now: &str) -> (i64, Vec<String>, usize, usize) {
        let before = cockpit_core::changes::versions(&db.conn().unwrap()).unwrap();
        let (calls, graphql) = (api.calls.borrow().len(), *api.graphql_calls.borrow());
        let report = svc.sync(at(now)).unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let after = cockpit_core::changes::versions(&db.conn().unwrap()).unwrap();
        let (rest, graphql) = (api.calls.borrow().len() - calls, *api.graphql_calls.borrow() - graphql);
        (cockpit_core::changes::total(&after) - cockpit_core::changes::total(&before), cockpit_core::changes::changed(&before, &after), rest, graphql)
    }

    #[test]
    fn measure_one_sync_pass() {
        let (_dir, db) = test_db();
        let api = FakeGithub::default();
        busy_fixture(&api);
        let svc = GithubService::new(&db, &api, &config());
        let first = measure(&db, &api, &svc, "2026-03-01T00:00:00Z");
        let unchanged = measure(&db, &api, &svc, "2026-03-01T00:00:30Z");
        let later = measure(&db, &api, &svc, "2026-03-01T00:05:00Z");
        eprintln!("first pass: {first:?}\nunchanged pass (30s later): {unchanged:?}\nunchanged pass (5 min later): {later:?}");
        assert_eq!((unchanged.0, unchanged.1.clone()), (0, vec![]), "nothing changed upstream: no row is written, so no view is told to reload");
        assert_eq!(unchanged.3, 0, "review state is trusted for two minutes");
        // Later, only bookkeeping moves: the review state's freshness and the minute-resolution "synced at" times.
        assert_eq!(later.1, ["github_cache", "github_repos", "kv"]);

        // Something does change (a new comment on #3): the topics it lands in move, nothing else.
        api.set(ISSUE_COMMENTS, json!([
            { "id": 11, "issue_url": "https://api.github.com/repos/o/n/issues/3", "user": { "login": "bob" }, "body": "me too", "html_url": "u11", "created_at": "2026-03-01T00:05:10Z" },
            { "id": 10, "issue_url": "https://api.github.com/repos/o/n/issues/3", "user": { "login": "ann" }, "body": "still broken", "html_url": "u10", "created_at": "2026-03-01T02:00:00Z" }
        ]));
        let news = measure(&db, &api, &svc, "2026-03-01T00:05:30Z");
        assert_eq!(news.1, ["github_cache", "github_events"]);
    }

    fn check_run(id: i64, name: &str, status: &str, conclusion: Option<&str>) -> Value {
        json!({ "id": id, "name": name, "status": status, "conclusion": conclusion, "html_url": format!("u{id}"), "started_at": "2026-03-01T03:50:00Z", "completed_at": "2026-03-01T04:00:00Z", "app": { "slug": "github-actions" } })
    }

    #[test]
    fn every_check_run_is_kept_even_when_two_share_a_name_and_the_list_has_pages() {
        let (_dir, db) = test_db();
        let api = FakeGithub::default();
        seed(&api);
        // Two workflows each run a job called "build": one passes, one fails. Then 148 more runs fill a second page.
        let mut runs = vec![check_run(1, "build", "completed", Some("success")), check_run(2, "build", "completed", Some("failure")), check_run(3, "e2e", "completed", Some("cancelled"))];
        runs.extend((4..=150).map(|id| check_run(id, &format!("job{id}"), "completed", Some("skipped"))));
        let path = "repos/o/n/commits/abc/check-runs?per_page=100";
        api.set(path, json!({ "total_count": 150, "check_runs": runs[..100] }));
        api.set(&format!("{path}&page=2"), json!({ "total_count": 150, "check_runs": runs[100..] }));
        GithubService::new(&db, &api, &config()).sync(at("2026-03-01T00:00:00Z")).unwrap();

        let items = WorkItemService::new(&db);
        let pr = items.list().unwrap().into_iter().find(|i| i.number == Some(5)).unwrap();
        let checks = items.checks(&pr.id).unwrap();
        assert_eq!(checks.len(), 150, "the second page is read");
        let named = |name: &str| checks.iter().filter(|c| c.name == name).map(|c| c.outcome).collect::<Vec<_>>();
        assert_eq!(named("build"), [CheckOutcome::Passed, CheckOutcome::Failed], "a passing run does not hide the failing one of the same name");
        assert_eq!(named("e2e"), [CheckOutcome::Cancelled]);
        assert_eq!(named("job150"), [CheckOutcome::Skipped]);
        assert_eq!(pr.checks_failed, 1);
    }

    #[test]
    fn a_conclusion_github_does_not_document_is_that_pull_requests_problem_and_reaches_the_watcher() {
        let (_dir, db) = test_db();
        let api = FakeGithub::default();
        seed(&api);
        api.set("repos/o/n/commits/abc/check-runs?per_page=100", json!({ "total_count": 2, "check_runs": [check_run(1, "build", "completed", Some("surprise")), check_run(2, "lint", "completed", Some("success"))] }));
        let report = GithubService::new(&db, &api, &config()).sync(at("2026-03-01T00:00:00Z")).unwrap();
        assert!(report.errors.iter().any(|e| e.contains("surprise")), "{:?}", report.errors);
        assert_eq!(report.work_items, 3, "the repo's sync goes on");
        let items = WorkItemService::new(&db);
        let pr = items.list().unwrap().into_iter().find(|i| i.number == Some(5)).unwrap();
        assert_eq!(items.checks(&pr.id).unwrap().iter().map(|c| (c.name.as_str(), c.outcome)).collect::<Vec<_>>(), [("build", CheckOutcome::Unrecognized), ("lint", CheckOutcome::Passed)]);
        let news = items.checks_outcome_at("o/n", 5, "2026-02-28T23:59:00Z", at("2026-03-01T02:00:00Z")).unwrap().news("https://github.com/o/n/pull/5").unwrap();
        assert_eq!(news, "The CI checks of https://github.com/o/n/pull/5 finished: 1 with a status Agent Cockpit does not recognise: build (completed surprise); 1 passed.");
    }

    #[test]
    fn a_red_commit_status_is_read_beside_green_check_runs() {
        let (_dir, db) = test_db();
        let api = FakeGithub::default();
        seed(&api);
        api.set("repos/o/n/commits/abc/check-runs?per_page=100", json!({ "total_count": 1, "check_runs": [check_run(7, "build", "completed", Some("success"))] }));
        // Statuses have ids of their own: id 7 is no check run.
        let status = |id: i64, context: &str, state: &str| json!({ "id": id, "context": context, "state": state, "target_url": format!("t{id}"), "created_at": "2026-03-01T03:50:00Z", "updated_at": "2026-03-01T04:00:00Z" });
        api.set("repos/o/n/commits/abc/status?per_page=100", json!({ "state": "failure", "total_count": 3, "statuses": [status(7, "vercel", "failure"), status(8, "buildkite", "pending"), status(9, "jenkins", "success")] }));
        api.set_pull_request_graph("o/n", 5, json!({ "headRefOid": "abc", "mergeStateStatus": "CLEAN", "isDraft": false, "mergeable": "MERGEABLE", "reviewThreads": { "nodes": [] } }));
        GithubService::new(&db, &api, &config()).sync(at("2026-03-01T00:00:00Z")).unwrap();
        let items = WorkItemService::new(&db);
        let pr = items.list().unwrap().into_iter().find(|i| i.number == Some(5)).unwrap();
        let rows = |items: &WorkItemService| items.checks(&pr.id).unwrap().iter().map(|c| (c.name.clone(), c.status.clone(), c.outcome)).collect::<Vec<_>>();
        assert_eq!(rows(&items), [("build".into(), "completed".into(), CheckOutcome::Passed), ("buildkite".into(), "pending".into(), CheckOutcome::Running), ("jenkins".into(), "completed".into(), CheckOutcome::Passed), ("vercel".into(), "completed".into(), CheckOutcome::Failed)]);
        assert_eq!(items.checks_outcome_at("o/n", 5, "2026-02-28T23:59:00Z", at("2026-03-01T02:00:00Z")).unwrap(), ChecksOutcome::Running, "a pending status is a check still running");

        api.set("repos/o/n/commits/abc/status?per_page=100", json!({ "state": "failure", "total_count": 3, "statuses": [status(7, "vercel", "failure"), status(8, "buildkite", "success"), status(9, "jenkins", "success")] }));
        GithubService::new(&db, &api, &config()).sync(at("2026-03-01T01:00:00Z")).unwrap();
        let news = items.checks_outcome_at("o/n", 5, "2026-02-28T23:59:00Z", at("2026-03-01T02:00:00Z")).unwrap().news("https://github.com/o/n/pull/5");
        assert_eq!(news.as_deref(), Some("The CI checks of https://github.com/o/n/pull/5 finished: 1 of 4 failed: vercel; 3 passed."));
    }

    fn all_green_pull_request(api: &FakeGithub, head: &str, merge_state: &str) {
        api.set("repos/o/n/commits/abc/check-runs?per_page=100", json!({ "total_count": 1, "check_runs": [check_run(1, "build", "completed", Some("success"))] }));
        api.set_pull_request_graph("o/n", 5, json!({ "headRefOid": head, "mergeStateStatus": merge_state, "isDraft": false, "mergeable": "MERGEABLE", "reviewThreads": { "nodes": [] } }));
    }

    #[test]
    fn a_merge_state_counts_only_for_the_commit_it_was_read_for_and_only_while_github_can_still_be_asked() {
        let (_dir, db) = test_db();
        let api = FakeGithub::default();
        seed(&api);
        let items = WorkItemService::new(&db);
        let outcome = || items.checks_outcome_at("o/n", 5, "2026-02-28T23:59:00Z", at("2026-03-01T02:00:00Z")).unwrap();
        // The checks just finished, so the watch is still inside its wait for the merge state.
        let fresh = || {
            let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            db.conn().unwrap().execute("UPDATE pr_checks SET completed_at = ?1", [&now]).unwrap();
        };
        let passed = || matches!(outcome(), ChecksOutcome::Finished(s) if s.all_passed());

        all_green_pull_request(&api, "abc", "CLEAN");
        GithubService::new(&db, &api, &config()).sync(at("2026-03-01T00:00:00Z")).unwrap();
        assert!(passed(), "clean for the head commit");

        // The answer is for a commit that is no longer the head: it says nothing about this one.
        all_green_pull_request(&api, "an-older-commit", "CLEAN");
        GithubService::new(&db, &api, &config()).sync(at("2026-03-01T01:00:00Z")).unwrap();
        fresh();
        assert_eq!(outcome(), ChecksOutcome::Running);

        all_green_pull_request(&api, "abc", "CLEAN");
        GithubService::new(&db, &api, &config()).sync(at("2026-03-01T02:00:00Z")).unwrap();
        assert!(passed());

        // GraphQL cannot be asked later: the merge state stored is not kept as if it still held.
        let broken = FakeGithub::default();
        seed(&broken);
        broken.set("repos/o/n/commits/abc/check-runs?per_page=100", json!({ "total_count": 1, "check_runs": [check_run(1, "build", "completed", Some("success"))] }));
        GithubService::new(&db, &broken, &config()).sync(at("2026-03-01T03:00:00Z")).unwrap();
        fresh();
        assert_eq!(outcome(), ChecksOutcome::Running);

        // GitHub's "not computed yet" is asked again at the next pass, inside the trust window.
        all_green_pull_request(&api, "abc", "UNKNOWN");
        GithubService::new(&db, &api, &config()).sync(at("2026-03-01T04:00:00Z")).unwrap();
        fresh();
        assert_eq!(outcome(), ChecksOutcome::Running);
        all_green_pull_request(&api, "abc", "CLEAN");
        GithubService::new(&db, &api, &config()).sync(at("2026-03-01T04:00:30Z")).unwrap();
        assert!(passed());
    }

    #[test]
    fn comment_pages_are_followed_back_to_the_last_sync() {
        let (_dir, db) = test_db();
        let api = FakeGithub::default();
        seed(&api);
        let svc = GithubService::new(&db, &api, &config());
        svc.sync(at("2026-03-01T00:00:00Z")).unwrap();

        // 150 new comments on #3 since: the oldest 50 are on page 2.
        let comment = |id: i64| json!({ "id": id, "issue_url": "https://api.github.com/repos/o/n/issues/3", "user": { "login": "ann" }, "body": format!("c{id}"), "html_url": "u", "created_at": format!("2026-03-01T01:{:02}:{:02}Z", id / 60, id % 60) });
        let newest_first: Vec<Value> = (1..=150).rev().map(comment).collect();
        api.set(ISSUE_COMMENTS, json!(newest_first[..100]));
        api.set(&format!("{ISSUE_COMMENTS}&page=2"), json!(newest_first[100..]));
        let report = svc.sync(at("2026-03-01T02:00:00Z")).unwrap();
        assert_eq!(report.new_events, 150, "the comment on page 2 is seen");
        assert!(svc.events(Some(GithubEventKind::IssueComment), 200).unwrap().iter().any(|e| e.body == "c1"));

        // The next pass: page 1 now reaches back past the last sync, so page 2 is not asked for.
        let before = api.calls.borrow().len();
        svc.sync(at("2026-03-01T02:30:00Z")).unwrap();
        assert!(!api.calls.borrow().iter().skip(before).any(|(path, _)| path.ends_with("&page=2")));
        assert!(api.calls.borrow().iter().skip(before).any(|(path, _)| path == ISSUE_COMMENTS));
    }

    #[test]
    fn reviews_are_read_again_once_the_pull_request_moves() {
        let (_dir, db) = test_db();
        let api = FakeGithub::default();
        seed(&api);
        let svc = GithubService::new(&db, &api, &config());
        svc.sync(at("2026-03-01T00:00:00Z")).unwrap();
        let reviews = "repos/o/n/pulls/5/reviews?per_page=100";
        let asked = |from: usize| api.calls.borrow().iter().skip(from).filter(|(p, _)| p == reviews).count();
        let before = api.calls.borrow().len();
        svc.sync(at("2026-03-01T00:01:00Z")).unwrap();
        assert_eq!(asked(before), 0);

        api.set(reviews, json!([{ "id": 20, "state": "APPROVED", "body": "ship it", "user": { "login": "ann" }, "html_url": "u20", "submitted_at": "2026-03-01T00:01:30Z" }]));
        api.set(PULLS, api_pulls_with_updated(&api, 5, "2026-03-01T00:01:30Z"));
        let before = api.calls.borrow().len();
        assert_eq!(svc.sync(at("2026-03-01T00:02:00Z")).unwrap().new_events, 1);
        assert_eq!(asked(before), 1);
        let decision = |svc: &GithubService| WorkItemService::new(svc.db).list().unwrap().into_iter().find(|i| i.number == Some(5)).unwrap().review_decision;
        assert_eq!(decision(&svc).as_deref(), Some("approved"));
        // Not asked again, and the verdict read then still stands (GraphQL is not answering here).
        let before = api.calls.borrow().len();
        svc.sync(at("2026-03-01T00:03:00Z")).unwrap();
        assert_eq!((asked(before), decision(&svc).as_deref()), (0, Some("approved")));
    }

    #[test]
    fn reads_closing_references_and_start_branches() {
        assert_eq!(closing_refs("Fixes #12 and closes: #3.\nresolved #44, prefix #9, unfixes #5"), [12, 3, 44]);
        assert_eq!((branch_issue("cockpit/37-live-ratings"), branch_issue("cockpit/tidy"), branch_issue("feat/37-x")), (Some(37), None, None));
    }
}
