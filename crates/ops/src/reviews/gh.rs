//! The `gh` calls reviews need: read a pull request, its diff, and (only from `ReviewService::post`)
//! create one review with line comments. `program` is replaceable so tests run a fake `gh`.
use super::types::{PrCheck, PrDetails, PrFile};
use crate::exec;
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(60);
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
        let out = self.run(args, None)?;
        if !out.success() {
            bail!("gh {} failed: {}", args.join(" "), exec::tail(out.stderr.trim(), 400));
        }
        Ok(out.stdout)
    }

    pub fn pr_view(&self, repo: &str, number: i64) -> Result<PrDetails> {
        let raw = self.ok(&["pr", "view", &number.to_string(), "--repo", repo, "--json", VIEW_FIELDS])?;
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
        self.ok(&["pr", "diff", &number.to_string(), "--repo", repo])
    }

    /// The diff between two commits of the repo, for an incremental review without a local clone.
    pub fn compare_diff(&self, repo: &str, base: &str, head: &str) -> Result<String> {
        self.ok(&["api", &format!("repos/{repo}/compare/{base}...{head}"), "-H", "Accept: application/vnd.github.diff"])
    }

    /// Creates one pull request review (`event: COMMENT`). Returns GitHub's answer.
    pub fn post_review(&self, repo: &str, number: i64, payload: &Value) -> Result<Value> {
        let out = self.run(&["api", &format!("repos/{repo}/pulls/{number}/reviews"), "--method", "POST", "--input", "-"], Some(&payload.to_string()))?;
        if !out.success() {
            let detail = if out.stderr.trim().is_empty() { out.stdout.trim() } else { out.stderr.trim() };
            bail!("GitHub refused the review: {}", exec::tail(detail, 400));
        }
        serde_json::from_str(out.stdout.trim()).context("gh api did not print JSON")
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
