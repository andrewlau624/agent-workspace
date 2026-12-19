//! GitHub access through the user's `gh` login, behind a trait so tests use a fake.
//! Read-only: search, view and list calls only.
use anyhow::{bail, Context, Result};
use cockpit_core::refs::{self, Ref};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::process::Command;
use strum::{Display, EnumString};

cockpit_core::text_enum!(PrState { Open, Closed, Merged });
cockpit_core::text_enum!(CiState { Green, Failed, Pending, None });

/// GitHub answered 404 for the pull request: it does not exist, or this login cannot see it. No later answer will differ.
#[derive(Debug, thiserror::Error)]
#[error("{url} does not exist, or the gh login cannot see it")]
pub struct PrNotFound {
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GhPr {
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: PrState,
    pub created_at: String,
    /// Close or merge time.
    pub closed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GhReview {
    pub pr: GhPr,
    pub author: String,
    /// Reviews the user submitted on this PR.
    pub count: u32,
    /// Of those: requested changes, or left a written body.
    pub substantive: u32,
    pub last_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GhIssue {
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub closed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GhRelease {
    pub repo: String,
    pub tag: String,
    pub name: String,
    pub url: String,
    pub published_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PrOutcome {
    pub title: String,
    pub state: PrState,
    pub ci: CiState,
    pub review_count: u32,
    /// A later PR titled `Revert "<title>"` exists in the repo.
    pub reverted: bool,
}

/// `since` is a `YYYY-MM-DD` date everywhere.
pub trait GitHub {
    fn login(&self) -> Result<String>;
    /// PRs the user opened or merged since the date.
    fn authored_prs(&self, since: &str) -> Result<Vec<GhPr>>;
    /// Other people's PRs the user reviewed, updated since the date.
    fn reviews_given(&self, since: &str) -> Result<Vec<GhReview>>;
    /// Issues assigned to the user that were closed since the date.
    fn issues_closed(&self, since: &str) -> Result<Vec<GhIssue>>;
    /// Releases the user published in one repo since the date.
    fn releases(&self, repo: &str, since: &str) -> Result<Vec<GhRelease>>;
    fn pr_outcome(&self, url: &str) -> Result<PrOutcome>;
}

/// The real thing: shells out to `gh`.
#[derive(Default)]
pub struct GhCli;

fn gh(args: &[&str]) -> Result<Value> {
    let out = Command::new("gh").args(args).output().context("spawn `gh` (is the GitHub CLI installed?)")?;
    if !out.status.success() {
        bail!("gh {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    serde_json::from_slice(&out.stdout).with_context(|| format!("gh {} did not print JSON", args.join(" ")))
}

/// The HTTP status GitHub gives the pull request's REST resource: the one typed answer that tells a pull request that
/// is not there from a network or rate-limit failure. `None` when the probe itself got no status line.
fn pr_http_status(repo: &str, number: i64) -> Option<u16> {
    let out = Command::new("gh").args(["api", "--include", &format!("repos/{repo}/pulls/{number}")]).output().ok()?;
    let head = String::from_utf8_lossy(&out.stdout);
    head.lines().next()?.split_whitespace().nth(1)?.parse().ok()
}

fn s(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// `gh search` prints the zero time for "not closed".
fn time(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).filter(|t| !t.starts_with("0001-")).map(str::to_owned)
}

fn repo_of(v: &Value) -> String {
    v.get("repository").map(|r| s(r, "nameWithOwner")).unwrap_or_default()
}

fn pr_from_search(v: &Value) -> Result<GhPr> {
    let state = s(v, "state").to_lowercase();
    Ok(GhPr {
        repo: repo_of(v),
        number: v.get("number").and_then(Value::as_u64).context("PR without a number")?,
        title: s(v, "title"),
        url: s(v, "url"),
        state: state.parse().with_context(|| format!("unknown PR state `{state}`"))?,
        created_at: s(v, "createdAt"),
        closed_at: time(v, "closedAt"),
    })
}

const PR_FIELDS: &str = "number,title,url,repository,state,createdAt,closedAt,author";

fn search_prs(extra: &[&str]) -> Result<Vec<Value>> {
    let mut args = vec!["search", "prs", "--json", PR_FIELDS, "-L", "100"];
    args.extend_from_slice(extra);
    Ok(gh(&args)?.as_array().cloned().unwrap_or_default())
}

impl GitHub for GhCli {
    fn login(&self) -> Result<String> {
        Ok(s(&gh(&["api", "user"])?, "login"))
    }

    fn authored_prs(&self, since: &str) -> Result<Vec<GhPr>> {
        let date = format!(">={since}");
        let mut rows = search_prs(&["--author=@me", "--created", &date])?;
        rows.extend(search_prs(&["--author=@me", "--merged", "--merged-at", &date])?);
        let mut prs: Vec<GhPr> = vec![];
        for row in &rows {
            let pr = pr_from_search(row)?;
            if !prs.iter().any(|p| p.url == pr.url) {
                prs.push(pr);
            }
        }
        Ok(prs)
    }

    fn reviews_given(&self, since: &str) -> Result<Vec<GhReview>> {
        let me = self.login()?;
        let date = format!(">={since}");
        let rows = search_prs(&["--reviewed-by=@me", "--updated", &date, "--", "-author:@me"])?;
        let mut out = vec![];
        for row in &rows {
            let pr = pr_from_search(row)?;
            let reviews = gh(&["api", &format!("repos/{}/pulls/{}/reviews?per_page=100", pr.repo, pr.number)])?;
            let mine: Vec<&Value> = reviews
                .as_array()
                .map(|a| a.iter().filter(|r| r.get("user").map(|u| s(u, "login")) == Some(me.clone()) && s(r, "submitted_at").as_str() >= since).collect())
                .unwrap_or_default();
            if mine.is_empty() {
                continue;
            }
            let substantive = mine.iter().filter(|r| s(r, "state") == "CHANGES_REQUESTED" || s(r, "body").trim().len() >= 40).count() as u32;
            let last_at = mine.iter().map(|r| s(r, "submitted_at")).max().unwrap_or_default();
            out.push(GhReview { author: row.get("author").map(|a| s(a, "login")).unwrap_or_default(), pr, count: mine.len() as u32, substantive, last_at });
        }
        Ok(out)
    }

    fn issues_closed(&self, since: &str) -> Result<Vec<GhIssue>> {
        let date = format!(">={since}");
        let rows = gh(&["search", "issues", "--assignee=@me", "--state", "closed", "--closed", &date, "--json", "number,title,url,repository,closedAt", "-L", "100"])?;
        rows.as_array()
            .map(|a| a.iter())
            .into_iter()
            .flatten()
            .map(|v| {
                Ok(GhIssue {
                    repo: repo_of(v),
                    number: v.get("number").and_then(Value::as_u64).context("issue without a number")?,
                    title: s(v, "title"),
                    url: s(v, "url"),
                    closed_at: s(v, "closedAt"),
                })
            })
            .collect()
    }

    fn releases(&self, repo: &str, since: &str) -> Result<Vec<GhRelease>> {
        let me = self.login()?;
        let rows = gh(&["api", &format!("repos/{repo}/releases?per_page=30")])?;
        Ok(rows
            .as_array()
            .map(|a| a.iter())
            .into_iter()
            .flatten()
            .filter(|r| r.get("author").map(|a| s(a, "login")) == Some(me.clone()) && r.get("draft").and_then(Value::as_bool) != Some(true))
            .filter(|r| s(r, "published_at").as_str() >= since)
            .map(|r| GhRelease { repo: repo.to_owned(), tag: s(r, "tag_name"), name: s(r, "name"), url: s(r, "html_url"), published_at: s(r, "published_at") })
            .collect())
    }

    fn pr_outcome(&self, url: &str) -> Result<PrOutcome> {
        let Some(Ref::GithubPr { repo, number }) = refs::parse(url) else { bail!("not a GitHub PR URL: {url}") };
        let v = gh(&["pr", "view", url, "--json", "state,title,statusCheckRollup,reviews"]).map_err(|e| match pr_http_status(&repo, number) {
            Some(404) => PrNotFound { url: url.to_owned() }.into(),
            _ => e,
        })?;
        let title = s(&v, "title");
        let state: PrState = s(&v, "state").to_lowercase().parse().context("unknown PR state")?;
        let checks = v.get("statusCheckRollup").and_then(Value::as_array).cloned().unwrap_or_default();
        // Check runs carry status/conclusion, commit statuses carry state.
        let verdict = |c: &Value| -> CiState {
            let concl = format!("{}{}", s(c, "conclusion"), s(c, "state")).to_uppercase();
            match concl.as_str() {
                "SUCCESS" | "NEUTRAL" | "SKIPPED" => CiState::Green,
                "" | "PENDING" | "EXPECTED" => CiState::Pending,
                _ => CiState::Failed,
            }
        };
        let ci = if checks.is_empty() {
            CiState::None
        } else if checks.iter().any(|c| verdict(c) == CiState::Failed) {
            CiState::Failed
        } else if checks.iter().any(|c| verdict(c) == CiState::Pending) {
            CiState::Pending
        } else {
            CiState::Green
        };
        let reverted = if state == PrState::Merged {
            let query = format!("Revert \"{}\" in:title", title.replace('"', ""));
            let hits = gh(&["pr", "list", "--repo", &repo, "--state", "all", "--search", &query, "--json", "number,title", "-L", "5"])?;
            hits.as_array().is_some_and(|a| a.iter().any(|h| h.get("number").and_then(Value::as_i64) != Some(number) && s(h, "title").starts_with("Revert")))
        } else {
            false
        };
        Ok(PrOutcome { title, state, ci, review_count: v.get("reviews").and_then(Value::as_array).map_or(0, |a| a.len() as u32), reverted })
    }
}

#[cfg(test)]
pub mod fake {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    pub struct FakeGitHub {
        pub prs: Vec<GhPr>,
        pub reviews: Vec<GhReview>,
        pub issues: Vec<GhIssue>,
        pub releases: Vec<GhRelease>,
        pub outcomes: HashMap<String, PrOutcome>,
        /// Pull requests GitHub answers 404 for.
        pub missing: Vec<String>,
    }

    pub fn pr(repo: &str, number: u64, title: &str, state: PrState) -> GhPr {
        GhPr {
            repo: repo.into(),
            number,
            title: title.into(),
            url: format!("https://github.com/{repo}/pull/{number}"),
            state,
            created_at: "2026-12-01T10:00:00Z".into(),
            closed_at: (state != PrState::Open).then(|| "2026-12-02T10:00:00Z".into()),
        }
    }

    impl GitHub for FakeGitHub {
        fn login(&self) -> Result<String> {
            Ok("me".into())
        }
        fn authored_prs(&self, _since: &str) -> Result<Vec<GhPr>> {
            Ok(self.prs.clone())
        }
        fn reviews_given(&self, _since: &str) -> Result<Vec<GhReview>> {
            Ok(self.reviews.clone())
        }
        fn issues_closed(&self, _since: &str) -> Result<Vec<GhIssue>> {
            Ok(self.issues.clone())
        }
        fn releases(&self, repo: &str, _since: &str) -> Result<Vec<GhRelease>> {
            Ok(self.releases.iter().filter(|r| r.repo == repo).cloned().collect())
        }
        fn pr_outcome(&self, url: &str) -> Result<PrOutcome> {
            if self.missing.iter().any(|m| m == url) {
                return Err(PrNotFound { url: url.to_owned() }.into());
            }
            self.outcomes.get(url).cloned().with_context(|| format!("no PR {url}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_search_rows() {
        let row = serde_json::json!({"closedAt":"0001-01-01T00:00:00Z","createdAt":"2026-12-02T09:45:49Z","number":41,
            "repository":{"name":"r","nameWithOwner":"o/r"},"state":"open","title":"t","url":"https://github.com/o/r/pull/41"});
        let pr = pr_from_search(&row).unwrap();
        assert_eq!((pr.repo.as_str(), pr.number, pr.state, pr.closed_at), ("o/r", 41, PrState::Open, None));
    }
}
