//! Apply: the only code that writes outside the database, and only for an approved proposal.
use crate::config::{Paths, PROFILE_BUDGET, PROFILE_TEMPLATE};
use crate::route::{LESSONS_GLOBAL, LESSONS_REPO};
use crate::text::{apply_delta, unified_diff};
use crate::types::*;
use anyhow::{bail, ensure, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Applied {
    pub commit: Option<String>,
    pub branch: Option<String>,
    /// Id the target store gave the rule (lessons.py `L<n>`).
    pub target_ref: Option<String>,
}

pub fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().context("run git")?;
    if !out.status.success() {
        bail!("git {} in {} failed: {}", args.join(" "), dir.display(), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Root of the git repo that holds `dir` (or its nearest existing ancestor).
pub fn git_toplevel(dir: &Path) -> Option<PathBuf> {
    let existing = dir.ancestors().find(|p| p.is_dir())?;
    git(existing, &["rev-parse", "--show-toplevel"]).ok().filter(|s| !s.is_empty()).map(PathBuf::from)
}

/// Commits `paths` with the user's identity, or a local fallback when git has none configured.
fn commit(repo: &Path, message: &str, paths: &[&str]) -> Result<String> {
    let mut args = Vec::new();
    if git(repo, &["config", "user.email"]).is_err() {
        args.extend(["-c", "user.name=cockpit learn", "-c", "user.email=cockpit-learn@localhost"]);
    }
    args.extend(["commit", "-q", "-m", message, "--"]);
    args.extend(paths);
    git(repo, &args)?;
    git(repo, &["rev-parse", "--short", "HEAD"])
}

/// Makes the profile directory a git repo with the two-section template on first use.
fn ensure_profile_repo(paths: &Paths) -> Result<()> {
    let dir = &paths.profile_dir;
    std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    if !dir.join(".git").exists() {
        git(dir, &["init", "-q", "-b", "main"])?;
    }
    let file = paths.profile_file();
    if !file.exists() {
        std::fs::write(&file, PROFILE_TEMPLATE)?;
        git(dir, &["add", "--", crate::config::PROFILE_FILE])?;
        commit(dir, "learn: create profile", &[crate::config::PROFILE_FILE])?;
    }
    Ok(())
}

fn before_text(p: &Proposal) -> Result<String> {
    let path = Path::new(&p.target_path);
    if path.exists() {
        return std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()));
    }
    Ok(if p.target_kind == TargetKind::Profile { PROFILE_TEMPLATE.to_owned() } else { String::new() })
}

/// `enforce_budget` is false for previews: an over-budget add is still shown, it just cannot be applied.
fn after_text(p: &Proposal, before: &str, enforce_budget: bool) -> Result<String> {
    match p.structural {
        // A structural rewrite replaces the file; it lands on a branch instead of in place.
        Some(StructuralKind::RewriteSkill) => Ok(format!("{}\n", p.delta.new.join("\n").trim_end())),
        Some(StructuralKind::RetireSkill) => Ok(before.to_owned()),
        _ => {
            if matches!(p.target_kind, TargetKind::NewSkill | TargetKind::Hook) {
                ensure!(!Path::new(&p.target_path).exists(), "{} already exists", p.target_path);
            }
            let after = apply_delta(before, p.op, &p.delta)?;
            if enforce_budget && p.target_kind == TargetKind::Profile {
                let lines = after.lines().count();
                // Only growth is refused: merges and deletes must stay possible on a profile that is already over.
                ensure!(lines <= PROFILE_BUDGET || lines <= before.lines().count(), "profile would be {lines} lines, over the {PROFILE_BUDGET}-line budget; run `cockpit learn prune` first");
            }
            Ok(after)
        }
    }
}

fn is_lessons(p: &Proposal) -> bool {
    p.target_kind == TargetKind::Lessons
}

/// The unified diff a reviewer sees. Computed against the file as it is now.
pub fn preview(p: &Proposal) -> Result<String> {
    if is_lessons(p) {
        let mut diff = format!("--- a/{0}\n+++ b/{0}\n@@ lessons store @@\n", p.target_path);
        diff.extend(p.delta.old.iter().map(|l| format!("-- {l}\n")));
        diff.extend(p.delta.new.iter().map(|l| format!("+- {l}\n")));
        return Ok(diff);
    }
    if p.structural == Some(StructuralKind::RetireSkill) {
        return Ok(format!("rename {0} -> {0}.retired\n", p.target_path));
    }
    let before = before_text(p)?;
    Ok(unified_diff(&p.target_path, &before, &after_text(p, &before, false)?))
}

fn lessons(paths: &Paths, p: &Proposal, lessons_ref: Option<&str>) -> Result<Applied> {
    let global = match p.target_path.as_str() {
        LESSONS_GLOBAL => true,
        LESSONS_REPO => false,
        other => bail!("unknown lessons target {other}"),
    };
    ensure!(paths.lessons_py.is_file(), "lessons store CLI not found at {}", paths.lessons_py.display());
    let mut cmd = Command::new("python3");
    cmd.arg(&paths.lessons_py);
    match p.op {
        Op::Add => {
            let text = p.delta.new.first().context("lessons add has no text")?;
            cmd.arg("add");
            if !p.quote.is_empty() {
                cmd.args(["--evidence", &p.quote]);
            }
            cmd.arg(text);
        }
        Op::Delete => {
            cmd.args(["rm", lessons_ref.context("lessons delete needs the lesson id")?]);
        }
        op => bail!("the lessons store supports add and delete, not {op}"),
    }
    if global {
        cmd.arg("--global");
    }
    match (&p.cwd, global) {
        (Some(cwd), _) => {
            cmd.current_dir(cwd);
        }
        (None, true) => {
            cmd.current_dir(std::env::temp_dir());
        }
        (None, false) => bail!("a repo lesson needs the directory the correction was made in"),
    }
    let out = cmd.output().context("run python3 lessons.py")?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    ensure!(out.status.success(), "lessons.py failed: {stdout} {}", String::from_utf8_lossy(&out.stderr).trim());
    let target_ref = match p.op {
        Op::Add => {
            let mut words = stdout.split_whitespace();
            ensure!(matches!(words.next(), Some("added" | "updated")), "unexpected lessons.py output: {stdout}");
            words.next().map(str::to_owned)
        }
        _ => None,
    };
    Ok(Applied { target_ref, ..Default::default() })
}

fn message(p: &Proposal) -> String {
    let what = p.structural.map(|s| s.to_string()).unwrap_or_else(|| p.op.to_string());
    let subject: String = p.rule.as_ref().map(|r| r.rule.clone()).or_else(|| p.delta.old.first().cloned()).unwrap_or_else(|| p.target_path.clone()).chars().take(60).collect();
    format!("learn: {what} {subject}\n\nProposal: {}\nQuote: {}", p.id, p.quote)
}

fn write(path: &Path, text: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    std::fs::write(path, text).with_context(|| format!("write {}", path.display()))
}

/// A structural change is committed on a new branch of the repo that holds the target, so the
/// user can run with it for a few days, then merge it or delete the branch.
fn structural(p: &Proposal, kind: StructuralKind) -> Result<Applied> {
    let target = PathBuf::from(&p.target_path);
    let target = target.canonicalize().unwrap_or(target);
    let repo = git_toplevel(target.parent().context("target has no parent directory")?)
        .with_context(|| format!("{} is not inside a git repo; a structural change needs one to branch (run `git init` there)", target.display()))?;
    let branch = format!("learn/{}-{}", kind.to_string().replace('_', "-"), &p.id[..8.min(p.id.len())]);
    let path = target.to_string_lossy().into_owned();
    let before = if target.exists() { std::fs::read_to_string(&target)? } else { String::new() };
    let after = after_text(p, &before, true)?;
    git(&repo, &["switch", "-q", "-c", &branch])?;
    let mut paths = vec![path.clone()];
    match kind {
        StructuralKind::RewriteSkill | StructuralKind::NewSkill | StructuralKind::RuleToHook => write(&target, &after)?,
        StructuralKind::RetireSkill => {
            let retired = format!("{path}.retired");
            std::fs::rename(&target, &retired).with_context(|| format!("rename {path}"))?;
            if git(&repo, &["ls-files", "--error-unmatch", "--", &path]).is_err() {
                paths.clear();
            }
            paths.push(retired);
        }
        StructuralKind::MergeSkills | StructuralKind::SplitSkill => bail!("applying {kind} is not implemented; do it by hand on a branch"),
    }
    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    // -f: hookify rule files are `*.local.md`, which projects usually gitignore.
    git(&repo, &[&["add", "-f", "-A", "--"], refs.as_slice()].concat())?;
    let sha = commit(&repo, &message(p), &refs)?;
    Ok(Applied { commit: Some(sha), branch: Some(branch), target_ref: None })
}

/// Writes an approved proposal to its target.
pub fn apply(paths: &Paths, p: &Proposal, lessons_ref: Option<&str>) -> Result<Applied> {
    if is_lessons(p) {
        return lessons(paths, p, lessons_ref);
    }
    if let Some(kind) = p.structural {
        return structural(p, kind);
    }
    let profile = p.target_kind == TargetKind::Profile;
    if profile {
        ensure_profile_repo(paths)?;
    }
    let before = before_text(p)?;
    let after = after_text(p, &before, true)?;
    ensure!(after != before, "proposal changes nothing in {}", p.target_path);
    write(Path::new(&p.target_path), &after)?;
    let mut applied = Applied::default();
    if profile {
        // One commit per approval, so each learned rule can be reverted on its own.
        git(&paths.profile_dir, &["add", "--", crate::config::PROFILE_FILE])?;
        applied.commit = Some(commit(&paths.profile_dir, &message(p), &[crate::config::PROFILE_FILE])?);
    }
    Ok(applied)
}
