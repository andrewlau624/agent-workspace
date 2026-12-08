//! The publish step. The agent only edits files in its worktree; this code, with no model in it,
//! scans what would go out for secrets, commits, pushes the branch (never the default branch,
//! never with force) and opens or updates the pull request.
//!
//! The split is the "three-job pattern" from Factory's droid-exec recipes
//! (https://docs.factory.com/droid-exec/recipes/dependency-secret-scan) and the secret patterns
//! follow the kinds Droid Shield names (https://docs.factory.com/autonomy-and-safety/droid-shield);
//! ideas only, no code. gitleaks (https://github.com/gitleaks/gitleaks, MIT) does the scan when installed.
use crate::exec;
use crate::github::types::AGENT_MARKER;
use anyhow::{bail, ensure, Context, Result};
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;

fn git(cwd: &Path, args: &[&str]) -> Result<String> {
    exec::run_ok(Command::new("git").arg("-C").arg(cwd).args(args))
}

fn git_try(cwd: &Path, args: &[&str]) -> Option<String> {
    exec::run(Command::new("git").arg("-C").arg(cwd).args(args), None).ok().filter(|o| o.success()).map(|o| o.stdout.trim().to_owned())
}

/// One place that looks like a credential. The value itself is never kept.
#[derive(Debug, Clone, PartialEq)]
pub struct SecretHit {
    pub file: String,
    pub line: u32,
    pub rule: String,
}

/// What a scan found, and which scanner looked.
#[derive(Debug, Clone, PartialEq)]
pub struct Scan {
    pub scanner: &'static str,
    pub hits: Vec<SecretHit>,
}

const PATTERNS: &[(&str, &str)] = &[
    ("private-key", r"-----BEGIN [A-Z ]*PRIVATE KEY-----"),
    ("github-token", r"\b(ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{36,}\b|\bgithub_pat_[A-Za-z0-9_]{22,}"),
    ("anthropic-key", r"\bsk-ant-[A-Za-z0-9_\-]{20,}"),
    ("openai-key", r"\bsk-(proj-)?[A-Za-z0-9_\-]{32,}"),
    ("aws-access-key", r"\b(AKIA|ASIA)[0-9A-Z]{16}\b"),
    ("slack-token", r"\bxox[baprs]-[A-Za-z0-9-]{10,}"),
    ("url-with-password", r"\b[a-z][a-z0-9+.\-]*://[^/\s:@]+:[^/\s:@]{6,}@"),
    ("assigned-secret", r#"(?i)\b(api[_-]?key|secret|token|passw(or)?d)\b["']?\s*[:=]\s*["'][A-Za-z0-9_\-/+=]{20,}["']"#),
];

/// The built-in scan: added lines of a unified diff against a short pattern list.
pub fn scan_diff(diff: &str) -> Vec<SecretHit> {
    let rules: Vec<(&str, regex::Regex)> = PATTERNS.iter().map(|(name, re)| (*name, regex::Regex::new(re).expect("static regex"))).collect();
    let hunk = regex::Regex::new(r"^@@ -\d+(?:,\d+)? \+(\d+)").expect("static regex");
    let (mut file, mut line, mut hits) = (String::new(), 0u32, vec![]);
    for text in diff.lines() {
        if let Some(path) = text.strip_prefix("+++ ") {
            file = path.strip_prefix("b/").unwrap_or(path).to_owned();
        } else if let Some(c) = hunk.captures(text) {
            line = c[1].parse().unwrap_or(0);
        } else if let Some(added) = text.strip_prefix('+') {
            if let Some((rule, _)) = rules.iter().find(|(_, re)| re.is_match(added)) {
                hits.push(SecretHit { file: file.clone(), line, rule: (*rule).to_owned() });
            }
            line += 1;
        } else if !text.starts_with('-') {
            line += 1;
        }
    }
    hits
}

/// Stages everything and scans what a publish would send: the staged changes plus the commits no
/// remote has yet. gitleaks when it is installed, else the built-in patterns.
pub fn scan_outgoing(cwd: &Path) -> Result<Scan> {
    git(cwd, &["add", "-A"])?;
    if let Some(gitleaks) = cockpit_core::env::find_program(&["gitleaks"], &[]) {
        // gitleaks 8: `protect --staged` scans the index; exit 1 means leaks. Not run on this Mac
        // (gitleaks is not installed here): flags are from its README.
        let report = std::env::temp_dir().join(format!("cockpit-gitleaks-{}.json", cockpit_core::new_id()));
        let out = exec::run(Command::new(gitleaks).current_dir(cwd).args(["protect", "--staged", "--no-banner", "--redact", "--report-format", "json", "--report-path"]).arg(&report), None)?;
        let found: Vec<serde_json::Value> = std::fs::read_to_string(&report).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        std::fs::remove_file(&report).ok();
        ensure!(out.code == Some(0) || out.code == Some(1), "gitleaks failed: {}", exec::tail(out.stderr.trim(), 300));
        let mut hits: Vec<SecretHit> = found.iter().map(|f| SecretHit { file: f["File"].as_str().unwrap_or_default().to_owned(), line: f["StartLine"].as_u64().unwrap_or(0) as u32, rule: f["RuleID"].as_str().unwrap_or("secret").to_owned() }).collect();
        if out.code == Some(1) && hits.is_empty() {
            hits.push(SecretHit { file: String::new(), line: 0, rule: "gitleaks".to_owned() });
        }
        // Commits the agent made itself are not in the index: the built-in patterns cover those.
        hits.extend(scan_diff(&git(cwd, &["log", "-p", "--format=", "HEAD", "--not", "--remotes"])?));
        return Ok(Scan { scanner: "gitleaks", hits });
    }
    let mut diff = git(cwd, &["diff", "--cached", "HEAD"])?;
    diff.push('\n');
    diff.push_str(&git(cwd, &["log", "-p", "--format=", "HEAD", "--not", "--remotes"])?);
    Ok(Scan { scanner: "built-in patterns", hits: scan_diff(&diff) })
}

/// What is waiting to go out.
#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    pub branch: String,
    /// `git diff --stat` of the uncommitted changes plus the unpushed commits' subjects.
    pub stat: String,
}

/// Stages everything; `None` when there is neither a change nor an unpushed commit.
pub fn pending(cwd: &Path) -> Result<Option<Pending>> {
    git(cwd, &["add", "-A"])?;
    let stat = git(cwd, &["diff", "--cached", "--stat", "HEAD"])?;
    let commits = git(cwd, &["log", "--format=%s", "HEAD", "--not", "--remotes"])?;
    if stat.trim().is_empty() && commits.trim().is_empty() {
        return Ok(None);
    }
    let mut text = stat.trim_end().to_owned();
    for subject in commits.lines() {
        text.push_str(&format!("\ncommit: {subject}"));
    }
    Ok(Some(Pending { branch: git(cwd, &["rev-parse", "--abbrev-ref", "HEAD"])?, stat: text.trim().to_owned() }))
}

fn default_branch(cwd: &Path) -> Option<String> {
    git_try(cwd, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]).map(|b| b.trim_start_matches("origin/").to_owned())
}

/// Commits what is staged and pushes the branch. Work found on the default branch (or a detached
/// head) moves to a new `cockpit/<workflow>-<time>` branch first: the default branch is never pushed.
pub fn commit_and_push(cwd: &Path, workflow: &str, message: &str) -> Result<(String, String)> {
    ensure!(git_try(cwd, &["remote", "get-url", "origin"]).is_some(), "{} has no `origin` remote to push to", cwd.display());
    let mut branch = git(cwd, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    let default = default_branch(cwd);
    if branch == "HEAD" || default.as_deref() == Some(branch.as_str()) || (default.is_none() && matches!(branch.as_str(), "main" | "master" | "trunk")) {
        branch = format!("cockpit/{workflow}-{}", chrono::Utc::now().format("%Y%m%d-%H%M%S"));
        git(cwd, &["switch", "-q", "-c", &branch])?;
    }
    git(cwd, &["add", "-A"])?;
    if !git(cwd, &["diff", "--cached", "--name-only", "HEAD"])?.trim().is_empty() {
        let subject = message.lines().next().unwrap_or(workflow).trim();
        git(cwd, &["commit", "-q", "-m", if subject.is_empty() { workflow } else { subject }])?;
    }
    let out = exec::run(Command::new("git").arg("-C").arg(cwd).args(["push", "-q", "-u", "origin", &branch]), None)?;
    if !out.success() {
        bail!("git push was refused: {}", exec::tail(out.stderr.trim(), 400));
    }
    Ok((branch, git(cwd, &["rev-parse", "HEAD"])?))
}

pub struct PrRequest<'a> {
    pub cwd: &'a Path,
    pub branch: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub draft: bool,
}

/// Where pull requests live. The app talks to GitHub through `gh`; tests use the fake.
pub trait PrHost: Send + Sync {
    /// Opens the branch's pull request (a draft when asked), or posts `body` as a comment on the
    /// one already open. Returns its URL; `None` when the remote is not on GitHub.
    fn open_or_update(&self, req: &PrRequest) -> Result<Option<String>>;
    /// Posts a comment on the pull request of the checked-out branch.
    fn comment(&self, cwd: &Path, body: &str) -> Result<()>;
}

/// `gh` on the user's own login. Never merges, never marks a draft ready.
pub struct GhPrHost;

fn marked(body: &str) -> String {
    format!("{}\n\n{AGENT_MARKER}", body.trim_end())
}

impl PrHost for GhPrHost {
    fn open_or_update(&self, req: &PrRequest) -> Result<Option<String>> {
        let remote = git(req.cwd, &["remote", "get-url", "origin"]).context("the worktree has no origin remote")?;
        if !remote.contains("github.com") {
            return Ok(None);
        }
        let view = exec::run(Command::new("gh").current_dir(req.cwd).args(["pr", "view", req.branch, "--json", "url,state"]), None)?;
        let open = serde_json::from_str::<serde_json::Value>(view.stdout.trim()).ok().filter(|v| view.success() && v["state"] == "OPEN").and_then(|v| v["url"].as_str().map(str::to_owned));
        if let Some(url) = open {
            exec::run_ok(Command::new("gh").current_dir(req.cwd).args(["pr", "comment", &url, "--body", &marked(req.body)]))?;
            return Ok(Some(url));
        }
        let mut cmd = Command::new("gh");
        cmd.current_dir(req.cwd).args(["pr", "create", "--head", req.branch, "--title", req.title, "--body", &marked(req.body)]);
        if req.draft {
            cmd.arg("--draft");
        }
        let created = exec::run_ok(&mut cmd)?;
        Ok(created.lines().rev().find(|l| l.starts_with("https://")).map(str::to_owned))
    }

    fn comment(&self, cwd: &Path, body: &str) -> Result<()> {
        exec::run_ok(Command::new("gh").current_dir(cwd).args(["pr", "comment", "--body", &marked(body)])).map(|_| ())
    }
}

/// Records what would have gone to GitHub.
#[derive(Default)]
pub struct FakePrHost {
    /// `open <branch> draft=<bool>: <title>` and `comment: <body>`.
    pub calls: Mutex<Vec<String>>,
}

impl PrHost for FakePrHost {
    fn open_or_update(&self, req: &PrRequest) -> Result<Option<String>> {
        self.calls.lock().expect("fake host lock").push(format!("open {} draft={}: {}", req.branch, req.draft, req.title));
        Ok(Some(format!("https://github.com/fake/repo/pull/1#{}", req.branch)))
    }

    fn comment(&self, _cwd: &Path, body: &str) -> Result<()> {
        self.calls.lock().expect("fake host lock").push(format!("comment: {body}"));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspaces::service::tests::temp_repo;

    #[test]
    fn the_built_in_scan_reads_added_lines_only() {
        // Assembled at run time so this file never holds something a scanner would flag.
        let token = format!("gh{}_{}", "p", "a".repeat(36));
        let key = format!("-----BEGIN {} KEY-----", "RSA PRIVATE");
        let diff = format!("diff --git a/x.env b/x.env\n--- a/x.env\n+++ b/x.env\n@@ -1,2 +1,4 @@\n keep\n-OLD={token}\n+TOKEN={token}\n+fine = 1\n+{key}\n+++ b/app.py\n@@ -0,0 +10,2 @@\n+db = \"postgres://app:hunter2hunter2@db.internal/app\"\n+api_key = \"{}\"\n", "Z9".repeat(12));
        let hits = scan_diff(&diff);
        let seen: Vec<(String, u32, String)> = hits.into_iter().map(|h| (h.file, h.line, h.rule)).collect();
        assert_eq!(seen, [("x.env".into(), 2, "github-token".into()), ("x.env".into(), 4, "private-key".into()), ("app.py".into(), 10, "url-with-password".into()), ("app.py".into(), 11, "assigned-secret".into())]);
        assert!(scan_diff("+++ b/a.rs\n@@ -0,0 +1 @@\n+let token = read_env(\"TOKEN\");\n+url = \"https://example.com/a@b\"\n").is_empty());
    }

    #[test]
    fn pushes_a_new_branch_to_the_remote_and_never_the_default_one() {
        let dir = tempfile::tempdir().unwrap();
        let origin = temp_repo(dir.path());
        let bare = dir.path().join("remote.git");
        exec::run_ok(Command::new("git").args(["clone", "-q", "--bare"]).arg(&origin).arg(&bare)).unwrap();
        let work = dir.path().join("work");
        exec::run_ok(Command::new("git").args(["clone", "-q"]).arg(&bare).arg(&work)).unwrap();
        for args in [["config", "user.email", "t@example.com"], ["config", "user.name", "T"], ["config", "commit.gpgsign", "false"]] {
            git(&work, &args).unwrap();
        }
        assert_eq!(pending(&work).unwrap(), None);
        std::fs::write(work.join("NOTES.md"), "new\n").unwrap();
        let waiting = pending(&work).unwrap().unwrap();
        assert!(waiting.branch == "trunk" && waiting.stat.contains("NOTES.md"));
        assert!(scan_outgoing(&work).unwrap().hits.is_empty());

        let (branch, commit) = commit_and_push(&work, "tidy", "Add notes\n\nmore").unwrap();
        assert!(branch.starts_with("cockpit/tidy-"), "{branch}");
        assert_eq!(git(&bare, &["rev-parse", &branch]).unwrap(), commit);
        assert_eq!(git(&bare, &["log", "-1", "--format=%s", &branch]).unwrap(), "Add notes");
        assert_eq!(git(&bare, &["rev-parse", "trunk"]).unwrap(), git(&origin, &["rev-parse", "HEAD"]).unwrap(), "the default branch did not move");
        assert_eq!(pending(&work).unwrap(), None);

        // A later change on the same branch is a second commit on the same remote branch.
        std::fs::write(work.join("NOTES.md"), "new\nmore\n").unwrap();
        assert_eq!(commit_and_push(&work, "tidy", "More notes").unwrap().0, branch);
        assert_eq!(git(&bare, &["rev-list", "--count", &branch]).unwrap(), "3");
    }
}
