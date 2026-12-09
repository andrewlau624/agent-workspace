//! The `gh` calls reviews need: read a pull request, its diff, and (only from `ReviewService::post`)
//! create one review with line comments. `program` is replaceable so tests run a fake `gh`.
use super::types::{GhFailure, MergeMethod, PrChange, PrCheck, PrDetails, PrFile, ReviewEvent};
use crate::exec;
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(60);
/// gh's exit status when it has no signed-in account (`gh help exit-codes`).
const EXIT_AUTH: i32 = 4;
const VIEW_FIELDS: &str = "number,title,state,isDraft,author,baseRefName,headRefName,headRefOid,url,changedFiles,additions,deletions,files,statusCheckRollup";

#[derive(Debug, Clone)]
pub struct Gh {
    pub program: PathBuf,
}

impl Default for Gh {
    fn default() -> Self {
        Self { program: PathBuf::from("gh") }
    }
}

impl Gh {
    fn run(&self, args: &[&str], input: Option<&str>) -> Result<exec::Output> {
        exec::run_with_input(Command::new(&self.program).args(args), input, Some(TIMEOUT))
    }

    fn ok(&self, args: &[&str]) -> Result<String> {
        self.ok_for(args, None)
    }

    /// Runs a call about pull request `target` (repo, number): when it fails, GitHub is asked about that number to say why.
    fn ok_for(&self, args: &[&str], target: Option<(&str, i64)>) -> Result<String> {
        let out = self.run(args, None)?;
        if !out.success() {
            return Err(self.failure(args, &out, target).into());
        }
        Ok(out.stdout)
    }

    /// A call that changes pull request `repo`#`number` on GitHub; `input` goes to gh's standard input.
    fn write(&self, args: &[&str], input: Option<&str>, repo: &str, number: i64) -> Result<()> {
        let out = self.run(args, input)?;
        if !out.success() {
            return Err(self.failure(args, &out, Some((repo, number))).into());
        }
        Ok(())
    }

    /// Submits a review (`gh pr review`); `body` is read from standard input, never from an argument.
    pub fn pr_review(&self, repo: &str, number: i64, event: ReviewEvent, body: &str) -> Result<()> {
        let n = number.to_string();
        let flag = match event {
            ReviewEvent::Comment => "--comment",
            ReviewEvent::Approve => "--approve",
            ReviewEvent::RequestChanges => "--request-changes",
        };
        let mut args = vec!["pr", "review", n.as_str(), "--repo", repo, flag];
        if !body.trim().is_empty() {
            args.extend(["--body-file", "-"]);
        }
        self.write(&args, (!body.trim().is_empty()).then_some(body), repo, number)
    }

    /// Merges the pull request now, or with `auto` once its requirements are met (`gh pr merge`). `head_sha` is the head
    /// the user saw: GitHub refuses the merge if a push moved it since.
    pub fn pr_merge(&self, repo: &str, number: i64, method: MergeMethod, auto: bool, head_sha: &str) -> Result<()> {
        let n = number.to_string();
        let flag = match method {
            MergeMethod::Squash => "--squash",
            MergeMethod::Merge => "--merge",
            MergeMethod::Rebase => "--rebase",
        };
        let mut args = vec!["pr", "merge", n.as_str(), "--repo", repo, flag, "--match-head-commit", head_sha];
        if auto {
            args.push("--auto");
        }
        self.write(&args, None, repo, number)
    }

    /// `gh pr update-branch`, `gh pr ready`, `gh pr close` or `gh pr reopen`.
    pub fn pr_change(&self, repo: &str, number: i64, change: PrChange) -> Result<()> {
        let verb = match change {
            PrChange::UpdateBranch => "update-branch",
            PrChange::ReadyForReview => "ready",
            PrChange::Close => "close",
            PrChange::Reopen => "reopen",
        };
        self.write(&["pr", verb, &number.to_string(), "--repo", repo], None, repo, number)
    }

    /// The workflow runs on commit `sha` of `repo` that ended failed (GitHub's run conclusions `failure`, `timed_out`,
    /// `startup_failure`): the ones `gh run rerun --failed` can start again. Read only.
    pub fn failed_runs(&self, repo: &str, number: i64, sha: &str) -> Result<Vec<i64>> {
        let raw = self.ok_for(&["run", "list", "--repo", repo, "--commit", sha, "--json", "databaseId,status,conclusion", "--limit", "100"], Some((repo, number)))?;
        let runs: Vec<Value> = serde_json::from_str(raw.trim()).context("gh run list did not print a JSON list")?;
        Ok(runs.iter().filter(|r| r["status"] == "completed" && matches!(r["conclusion"].as_str(), Some("failure" | "timed_out" | "startup_failure"))).filter_map(|r| r["databaseId"].as_i64()).collect())
    }

    /// Starts the failed jobs of run `run` of pull request `repo`#`number` again (`gh run rerun --failed`).
    pub fn rerun_failed(&self, repo: &str, number: i64, run: i64) -> Result<()> {
        self.write(&["run", "rerun", &run.to_string(), "--failed", "--repo", repo], None, repo, number)
    }

    /// The failure of a call, classified only from typed answers: gh's exit status, and for a call about one pull
    /// request the HTTP status and rate-limit headers of `GET repos/{repo}/issues/{number}` (an issue and a pull
    /// request share that endpoint; only a pull request has `pull_request`). gh's error text is kept as the detail.
    fn failure(&self, args: &[&str], out: &exec::Output, target: Option<(&str, i64)>) -> GhError {
        let said = if out.stderr.trim().is_empty() { out.stdout.trim() } else { out.stderr.trim() };
        let detail = if out.timed_out { format!("no answer within {} s", TIMEOUT.as_secs()) } else { exec::tail(said, 400) };
        let failure = if out.code == Some(EXIT_AUTH) {
            GhFailure::NotAuthenticated
        } else if let (Some((repo, number)), false) = (target, out.timed_out) {
            // The probe is best effort: when it cannot run either, the call's own error is what the user gets.
            self.run(&["api", "--include", &format!("repos/{repo}/issues/{number}")], None).map(|p| probe_failure(&p)).unwrap_or(GhFailure::Failed)
        } else {
            GhFailure::Failed
        };
        GhError { failure, command: format!("gh {}", args.join(" ")), target: target.map(|(r, n)| format!("{r}#{n}")), detail }
    }

    pub fn pr_view(&self, repo: &str, number: i64) -> Result<PrDetails> {
        let raw = self.ok_for(&["pr", "view", &number.to_string(), "--repo", repo, "--json", VIEW_FIELDS], Some((repo, number)))?;
        let v: Value = serde_json::from_str(raw.trim()).context("gh pr view did not print JSON")?;
        parse_view(repo, &v)
    }

    /// Open pull requests (`what`: `prs`) or issues (`issues`) the user is involved in, across GitHub. Read only.
    pub fn search_open(&self, what: &str, limit: u32) -> Result<Vec<Value>> {
        let fields = if what == "prs" { "number,title,url,repository,state,isDraft,updatedAt" } else { "number,title,url,repository,state,updatedAt" };
        let raw = self.ok(&["search", what, "--involves", "@me", "--state", "open", "--json", fields, "--limit", &limit.to_string()])?;
        serde_json::from_str(raw.trim()).with_context(|| format!("gh search {what} did not print a JSON list"))
    }

    /// The pull requests (any state) whose head branch is `branch`, with the issues they close. Read only.
    pub fn prs_for_branch(&self, repo: &str, branch: &str) -> Result<Vec<Value>> {
        let raw = self.ok(&["pr", "list", "--repo", repo, "--head", branch, "--state", "all", "--json", "number,title,url,state,closingIssuesReferences", "--limit", "5"])?;
        serde_json::from_str(raw.trim()).context("gh pr list did not print a JSON list")
    }

    pub fn pr_diff(&self, repo: &str, number: i64) -> Result<String> {
        self.ok_for(&["pr", "diff", &number.to_string(), "--repo", repo], Some((repo, number)))
    }

    /// The diff between two commits of the repo, for an incremental review without a local clone.
    pub fn compare_diff(&self, repo: &str, base: &str, head: &str) -> Result<String> {
        self.ok(&["api", &format!("repos/{repo}/compare/{base}...{head}"), "-H", "Accept: application/vnd.github.diff"])
    }

    /// Creates one pull request review (`event: COMMENT`). Returns GitHub's answer.
    pub fn post_review(&self, repo: &str, number: i64, payload: &Value) -> Result<Value> {
        let args = ["api", &format!("repos/{repo}/pulls/{number}/reviews"), "--method", "POST", "--input", "-"];
        let out = self.run(&args, Some(&payload.to_string()))?;
        if !out.success() {
            let failed = self.failure(&args, &out, Some((repo, number)));
            if failed.failure == GhFailure::Failed {
                bail!("GitHub refused the review: {}", failed.detail);
            }
            return Err(failed.into());
        }
        serde_json::from_str(out.stdout.trim()).context("gh api did not print JSON")
    }
}

/// A failed `gh` call in the user's words, with what to do next. `detail` is gh's own text (in the `errors` log).
#[derive(Debug)]
pub struct GhError {
    pub failure: GhFailure,
    pub command: String,
    /// `owner/name#number` when the call was about one pull request.
    pub target: Option<String>,
    pub detail: String,
}

impl GhError {
    /// The line for the `errors` log: the message and gh's own words.
    pub fn log_line(&self) -> String {
        format!("{self} [{}: {}]", self.command, self.detail)
    }
}

impl std::fmt::Display for GhError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let what = self.target.as_deref().unwrap_or("it");
        match self.failure {
            GhFailure::NotAuthenticated => write!(f, "The GitHub CLI is not signed in. Run `gh auth login` in a terminal, then try again."),
            GhFailure::NotFound => write!(f, "GitHub has no {what} that your gh account can see. Check the repository and number, or ask for access to the repository."),
            GhFailure::NotAPullRequest => write!(f, "{what} is an issue, not a pull request: open it as an issue."),
            GhFailure::RateLimited => write!(f, "GitHub's rate limit for your account is used up. Wait a few minutes, then try again."),
            GhFailure::Failed => write!(f, "{} failed: {}", self.command, self.detail),
        }
    }
}

impl std::error::Error for GhError {}

/// What `gh api --include repos/{repo}/issues/{number}` says about that number: 404 (missing, or a repository the
/// account cannot see), 401 (a bad token), 403/429 with `x-ratelimit-remaining: 0` or `retry-after` (GitHub's
/// documented primary and secondary rate limits), or 200 without `pull_request` (an issue).
fn probe_failure(out: &exec::Output) -> GhFailure {
    if out.code == Some(EXIT_AUTH) {
        return GhFailure::NotAuthenticated;
    }
    let text = out.stdout.replace("\r\n", "\n");
    let (head, body) = text.split_once("\n\n").unwrap_or((text.as_str(), ""));
    let mut lines = head.lines();
    let status: Option<u16> = lines.next().and_then(|l| l.split_whitespace().nth(1)).and_then(|c| c.parse().ok());
    let header = |name: &str| head.lines().skip(1).filter_map(|l| l.split_once(':')).find(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_owned());
    match status {
        Some(401) => GhFailure::NotAuthenticated,
        Some(404) => GhFailure::NotFound,
        Some(403 | 429) if header("x-ratelimit-remaining").as_deref() == Some("0") || header("retry-after").is_some() => GhFailure::RateLimited,
        Some(200) => match serde_json::from_str::<Value>(body.trim()) {
            Ok(v) if v.get("pull_request").is_none() => GhFailure::NotAPullRequest,
            _ => GhFailure::Failed,
        },
        _ => GhFailure::Failed,
    }
}

fn parse_view(repo: &str, v: &Value) -> Result<PrDetails> {
    let text = |key: &str| v[key].as_str().map(str::to_owned).with_context(|| format!("gh pr view: no `{key}`"));
    let int = |key: &str| v[key].as_i64().unwrap_or(0);
    let files = v["files"].as_array().map(|a| a.iter().map(|f| PrFile { path: f["path"].as_str().unwrap_or_default().to_owned(), additions: f["additions"].as_i64().unwrap_or(0), deletions: f["deletions"].as_i64().unwrap_or(0) }).collect()).unwrap_or_default();
    let lower = |x: &Value| x.as_str().filter(|s| !s.is_empty()).map(str::to_lowercase);
    let checks = v["statusCheckRollup"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|c| match c["__typename"].as_str() {
                    // A commit status has one `state` (SUCCESS, FAILURE, PENDING, ERROR) and no run.
                    Some("StatusContext") => {
                        let state = lower(&c["state"]).unwrap_or_else(|| "pending".into());
                        let done = state != "pending" && state != "expected";
                        PrCheck { name: c["context"].as_str().unwrap_or("status").to_owned(), status: if done { "completed" } else { "in_progress" }.into(), conclusion: done.then_some(state), url: c["targetUrl"].as_str().map(str::to_owned) }
                    }
                    _ => PrCheck { name: c["name"].as_str().unwrap_or("check").to_owned(), status: lower(&c["status"]).unwrap_or_else(|| "queued".into()), conclusion: lower(&c["conclusion"]), url: c["detailsUrl"].as_str().map(str::to_owned) },
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(PrDetails {
        repo: repo.to_owned(),
        number: v["number"].as_i64().context("gh pr view: no `number`")?,
        title: text("title")?,
        state: text("state")?,
        is_draft: v["isDraft"].as_bool().unwrap_or(false),
        author: v["author"]["login"].as_str().map(str::to_owned),
        base_ref: text("baseRefName")?,
        head_ref: text("headRefName")?,
        head_sha: text("headRefOid")?,
        url: text("url")?,
        changed_files: int("changedFiles"),
        additions: int("additions"),
        deletions: int("deletions"),
        files,
        checks,
        analysis: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::os::unix::fs::PermissionsExt;

    /// A `gh` whose `pr view` fails as `$PR_EXIT`, and whose `api --include repos/acme/api/issues/<n>` answers per number.
    fn fake_gh(dir: &std::path::Path, pr_exit: i32) -> Gh {
        let program = dir.join("gh");
        let script = format!(
            "#!/bin/sh\ncase \"$*\" in\n  'pr view'*) echo 'some gh text' >&2; exit {pr_exit};;\n  *issues/8) printf 'HTTP/2.0 200 OK\\r\\nContent-Type: application/json\\r\\n\\r\\n{{\"number\":8}}';;\n  *issues/9) printf 'HTTP/2.0 404 Not Found\\n\\n{{\"message\":\"Not Found\"}}'; exit 1;;\n  *issues/10) printf 'HTTP/2.0 403 Forbidden\\nX-Ratelimit-Remaining: 0\\n\\n{{}}'; exit 1;;\n  *issues/11) printf 'HTTP/2.0 200 OK\\n\\n{{\"number\":11,\"pull_request\":{{}}}}';;\nesac\n"
        );
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        Gh { program }
    }

    fn failure_of(gh: &Gh, number: i64) -> (GhFailure, String) {
        let e = gh.pr_view("acme/api", number).unwrap_err();
        let g = e.downcast_ref::<GhError>().expect("a GhError");
        (g.failure, g.to_string())
    }

    #[test]
    fn a_failed_call_says_why_from_gh_exit_status_and_githubs_answer() {
        let tmp = tempfile::tempdir().unwrap();
        let gh = fake_gh(tmp.path(), 1);
        let (f, msg) = failure_of(&gh, 8);
        assert_eq!(f, GhFailure::NotAPullRequest);
        assert!(msg.starts_with("acme/api#8 is an issue"), "{msg}");
        assert_eq!(failure_of(&gh, 9).0, GhFailure::NotFound);
        assert_eq!(failure_of(&gh, 10).0, GhFailure::RateLimited);
        // GitHub knows it as a pull request: the call failed for another reason, and says so in gh's words.
        let (f, msg) = failure_of(&gh, 11);
        assert_eq!(f, GhFailure::Failed);
        assert!(msg.contains("gh pr view 11 --repo acme/api") && msg.contains("some gh text"), "{msg}");
        // Exit status 4: not signed in, whatever the number.
        let (f, msg) = failure_of(&fake_gh(tmp.path(), 4), 11);
        assert_eq!(f, GhFailure::NotAuthenticated);
        assert!(msg.contains("gh auth login"), "{msg}");
    }

    #[test]
    fn parses_pr_view_with_both_kinds_of_check() {
        let v = serde_json::json!({
            "number": 7, "title": "Add retry", "state": "OPEN", "isDraft": true, "author": { "login": "mona" },
            "baseRefName": "main", "headRefName": "retry", "headRefOid": "abc123", "url": "https://github.com/acme/api/pull/7",
            "changedFiles": 2, "additions": 30, "deletions": 4,
            "files": [{ "path": "src/a.rs", "additions": 28, "deletions": 4 }, { "path": "README.md", "additions": 2, "deletions": 0 }],
            "statusCheckRollup": [
                { "__typename": "CheckRun", "name": "test", "status": "COMPLETED", "conclusion": "FAILURE", "detailsUrl": "https://ci/1" },
                { "__typename": "CheckRun", "name": "lint", "status": "IN_PROGRESS", "conclusion": "" },
                { "__typename": "StatusContext", "context": "deploy/preview", "state": "SUCCESS", "targetUrl": "https://preview" }
            ]
        });
        let pr = parse_view("acme/api", &v).unwrap();
        assert_eq!((pr.author.as_deref(), pr.base_ref.as_str(), pr.head_ref.as_str(), pr.is_draft, pr.files.len()), (Some("mona"), "main", "retry", true, 2));
        assert_eq!(pr.checks[0], PrCheck { name: "test".into(), status: "completed".into(), conclusion: Some("failure".into()), url: Some("https://ci/1".into()) });
        assert_eq!((pr.checks[1].status.as_str(), pr.checks[1].conclusion.clone()), ("in_progress", None));
        assert_eq!((pr.checks[2].status.as_str(), pr.checks[2].conclusion.as_deref()), ("completed", Some("success")));
    }
}
