//! Apply and undo: the only code that writes outside the database.
use crate::automation::{edit_prompt, prompt_lines};
use cockpit_core::automation::Automations;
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
    /// The target file's text before the change; `None` when the file did not exist.
    pub before: Option<String>,
    /// Branch (or commit) the repo was on before a structural change switched away.
    pub base: Option<String>,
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

/// lessons.py's repo key: the first 12 characters of the repo's root commit. `None` for a repo without commits.
pub fn repo_key(repo: &Path) -> Option<String> {
    let roots = git(repo, &["rev-list", "--max-parents=0", "HEAD"]).ok()?;
    roots.split_whitespace().last().map(|root| root.chars().take(12).collect())
}

/// The user's identity, or a local fallback when git has none configured.
fn identity(repo: &Path) -> Vec<&'static str> {
    if git(repo, &["config", "user.email"]).is_err() { vec!["-c", "user.name=cockpit learn", "-c", "user.email=cockpit-learn@localhost"] } else { vec![] }
}

fn commit(repo: &Path, message: &str, paths: &[&str]) -> Result<String> {
    let mut args = identity(repo);
    args.extend(["commit", "-q", "-m", message, "--"]);
    args.extend(paths);
    git(repo, &args)?;
    git(repo, &["rev-parse", "--short", "HEAD"])
}

/// Makes the profile directory a git repo with the two-section template on first use, and commits
/// whatever was edited by hand since, so the commit of a learned rule holds that rule and nothing else.
fn ensure_profile_repo(paths: &Paths) -> Result<()> {
    let dir = &paths.profile_dir;
    std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    if !dir.join(".git").exists() {
        git(dir, &["init", "-q", "-b", "main"])?;
    }
    let file = paths.profile_file();
    let created = !file.exists();
    if created {
        std::fs::write(&file, PROFILE_TEMPLATE)?;
    }
    if !git(dir, &["status", "--porcelain", "--", crate::config::PROFILE_FILE])?.is_empty() {
        git(dir, &["add", "--", crate::config::PROFILE_FILE])?;
        commit(dir, if created { "learn: create profile" } else { "learn: record edits made by hand" }, &[crate::config::PROFILE_FILE])?;
    }
    Ok(())
}

/// One delta op on a target's text: inside the prompt block for an automation, on the whole file otherwise.
fn delta_on(kind: TargetKind, text: &str, op: Op, delta: &Delta) -> Result<String> {
    if kind == TargetKind::Automation { edit_prompt(text, op, delta) } else { apply_delta(text, op, delta) }
}

/// The lines delta ops see in a one-file target: an automation's prompt, any other file whole.
pub fn target_lines(kind: TargetKind, path: &str) -> Result<Vec<String>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("read {path}"))?;
    if kind == TargetKind::Automation { prompt_lines(&text).with_context(|| path.to_owned()) } else { Ok(text.lines().map(str::to_owned).collect()) }
}

/// A changed workflow file must still load as one before it is written (ops' validation, through the app).
fn check_automation(automations: Option<&dyn Automations>, p: &Proposal, text: &str) -> Result<()> {
    let automations = automations.context("changing an automation needs its workflow check; apply it from the app or the `cockpit` CLI")?;
    automations.check(Path::new(&p.target_path), text).with_context(|| format!("{} would no longer be a valid automation", p.target_path))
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
            if p.target_kind == TargetKind::NewSkill {
                ensure!(!Path::new(&p.target_path).exists(), "{} already exists", p.target_path);
            }
            let after = delta_on(p.target_kind, before, p.op, &p.delta)?;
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
    if p.target_kind.is_rule_file() {
        return Ok(format!("rule file {}: authored in the agentmaxx rule registry, not written by cockpit; approval needs its `prove` command to pass\n", p.target_path));
    }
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

/// Runs the lessons store CLI for the store `p` targets and returns what it printed.
fn lessons_cli(paths: &Paths, p: &Proposal, args: &[&str]) -> Result<String> {
    let global = match p.target_path.as_str() {
        LESSONS_GLOBAL => true,
        LESSONS_REPO => false,
        other => bail!("unknown lessons target {other}"),
    };
    ensure!(paths.lessons_py.is_file(), "lessons store CLI not found at {}", paths.lessons_py.display());
    let mut cmd = Command::new("python3");
    cmd.arg(&paths.lessons_py).args(args);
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
    Ok(stdout)
}

/// Adds a lesson and returns the id the store gave it.
fn lessons_add(paths: &Paths, p: &Proposal, text: &str) -> Result<Option<String>> {
    let mut args = vec!["add"];
    if !p.quote.is_empty() {
        args.extend(["--evidence", &p.quote]);
    }
    args.push(text);
    let stdout = lessons_cli(paths, p, &args)?;
    let mut words = stdout.split_whitespace();
    ensure!(matches!(words.next(), Some("added" | "updated")), "unexpected lessons.py output: {stdout}");
    Ok(words.next().map(str::to_owned))
}

fn lessons(paths: &Paths, p: &Proposal, lessons_ref: Option<&str>) -> Result<Applied> {
    let target_ref = match p.op {
        Op::Add => lessons_add(paths, p, p.delta.new.first().context("lessons add has no text")?)?,
        Op::Delete => {
            lessons_cli(paths, p, &["rm", lessons_ref.context("lessons delete needs the lesson id")?])?;
            None
        }
        op => bail!("the lessons store supports add and delete, not {op}"),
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

/// Where a skill really lives when its directory or its SKILL.md is a symlink (`scripts/install.sh` links
/// `~/.claude/skills/learn` into the app's own checkout); `None` for a skill that lives where it is found.
pub fn linked_skill(file: &Path) -> Option<PathBuf> {
    let is_link = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink());
    (is_link(file) || file.parent().is_some_and(is_link)).then(|| file.canonicalize().ok()).flatten()
}

/// Why a structural change is not made to a linked skill. A one-rule change writes through the link (undo
/// puts the text back); a structural one would switch the repo behind the link to a branch of its own, and
/// that repo is another checkout (the app's source, where the user may be working), not a skill folder.
pub fn linked_skill_reason(file: &Path, real: &Path) -> String {
    format!(
        "{} is a link to {}; a structural change would branch the repo behind the link. Change the skill there by hand, or replace the link with a copy to make it yours",
        file.display(), real.display()
    )
}

/// A structural change is committed on a new branch of the repo that holds the target, so the
/// user can run with it for a few days, then merge it or delete the branch.
fn structural(p: &Proposal, kind: StructuralKind) -> Result<Applied> {
    if let Some(real) = linked_skill(Path::new(&p.target_path)) {
        bail!("{}", linked_skill_reason(Path::new(&p.target_path), &real));
    }
    let target = PathBuf::from(&p.target_path);
    let target = target.canonicalize().unwrap_or(target);
    let repo = git_toplevel(target.parent().context("target has no parent directory")?)
        .with_context(|| format!("{} is not inside a git repo; a structural change needs one to branch (run `git init` there)", target.display()))?;
    let branch = format!("learn/{}-{}", kind.to_string().replace('_', "-"), &p.id[..8.min(p.id.len())]);
    let path = target.to_string_lossy().into_owned();
    let before = if target.exists() { std::fs::read_to_string(&target)? } else { String::new() };
    let after = after_text(p, &before, true)?;
    let base = match git(&repo, &["branch", "--show-current"])? {
        detached if detached.is_empty() => git(&repo, &["rev-parse", "HEAD"])?,
        current => current,
    };
    git(&repo, &["switch", "-q", "-c", &branch])?;
    let mut paths = vec![path.clone()];
    match kind {
        StructuralKind::RewriteSkill | StructuralKind::NewSkill => write(&target, &after)?,
        StructuralKind::RetireSkill => {
            let retired = format!("{path}.retired");
            std::fs::rename(&target, &retired).with_context(|| format!("rename {path}"))?;
            if git(&repo, &["ls-files", "--error-unmatch", "--", &path]).is_err() {
                paths.clear();
            }
            paths.push(retired);
        }
        StructuralKind::RuleToHook | StructuralKind::TightenCheck => bail!("{kind} changes a rule file, which the rule registry owns; cockpit never writes it"),
        StructuralKind::MergeSkills | StructuralKind::SplitSkill => bail!("applying {kind} is not implemented; do it by hand on a branch"),
    }
    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    git(&repo, &[&["add", "-A", "--"], refs.as_slice()].concat())?;
    let sha = commit(&repo, &message(p), &refs)?;
    Ok(Applied { commit: Some(sha), branch: Some(branch), base: Some(base), ..Default::default() })
}

/// Writes a proposal to its target. `automations` checks a changed workflow file before it is written.
pub fn apply(paths: &Paths, p: &Proposal, lessons_ref: Option<&str>, automations: Option<&dyn Automations>) -> Result<Applied> {
    // A registry rule file is authored with its fixtures elsewhere; approval only gates on its `prove`.
    if p.target_kind.is_rule_file() {
        return Ok(Applied::default());
    }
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
    let existed = Path::new(&p.target_path).exists();
    let before = before_text(p)?;
    let after = after_text(p, &before, true)?;
    ensure!(after != before, "proposal changes nothing in {}", p.target_path);
    if p.target_kind == TargetKind::Automation {
        check_automation(automations, p, &after)?;
    }
    write(Path::new(&p.target_path), &after)?;
    let mut applied = Applied { before: existed.then_some(before), ..Default::default() };
    if profile {
        // One commit per change, so each learned rule can be reverted on its own.
        git(&paths.profile_dir, &["add", "--", crate::config::PROFILE_FILE])?;
        applied.commit = Some(commit(&paths.profile_dir, &message(p), &[crate::config::PROFILE_FILE])?);
    }
    Ok(applied)
}

/// Takes a structural change back: the repo returns to where it was and the change's branch is deleted.
fn undo_structural(p: &Proposal, kind: StructuralKind, info: &UndoInfo) -> Result<()> {
    let (branch, base) = (p.branch.as_deref().context("the change has no branch recorded")?, info.base.as_deref().context("the change was applied before undo was recorded; delete its branch by hand")?);
    let target = PathBuf::from(&p.target_path);
    let target = target.canonicalize().unwrap_or(target);
    let repo = git_toplevel(target.parent().context("target has no parent directory")?).with_context(|| format!("{} is no longer inside a git repo", target.display()))?;
    ensure!(git(&repo, &["rev-parse", "--verify", "-q", &format!("refs/heads/{branch}")]).is_ok(), "branch {branch} is gone; revert the change by hand");
    // Only the change's own commit may go with the branch: anything the user committed on it since is theirs.
    let recorded = p.commit.as_deref().context("the change has no commit recorded; delete its branch by hand")?;
    let tip = git(&repo, &["rev-parse", &format!("refs/heads/{branch}")])?;
    let own = git(&repo, &["rev-parse", "--verify", "-q", &format!("{recorded}^{{commit}}")])?;
    ensure!(tip == own, "branch {branch} has commits since the change was applied ({recorded}); merge or move them, or delete the branch by hand");
    // A repo without a commit when the change was applied: its branch was never born.
    let unborn = git(&repo, &["rev-parse", "--verify", "-q", base]).is_err();
    ensure!(unborn || git(&repo, &["merge-base", "--is-ancestor", branch, base]).is_err(), "branch {branch} is already merged into {base}; revert the merge by hand");
    // A retired skill that git never tracked exists only as the renamed file: keep its text.
    let retired = (kind == StructuralKind::RetireSkill).then(|| std::fs::read_to_string(format!("{}.retired", target.display())).ok()).flatten();
    if git(&repo, &["branch", "--show-current"])? == branch {
        git(&repo, &if unborn { vec!["switch", "-q", "--orphan", base] } else { vec!["switch", "-q", base] })?;
    }
    git(&repo, &["branch", "-q", "-D", branch])?;
    if let (Some(text), false) = (retired, target.exists()) {
        write(&target, &text)?;
    }
    Ok(())
}

/// Takes a one-file change back. While the file is still what the change wrote, its previous text
/// is restored exactly (a file the change created is removed). Once the file has moved on, only the
/// change's own lines are taken out, so later rules stay.
fn undo_file(paths: &Paths, p: &Proposal, info: &UndoInfo, automations: Option<&dyn Automations>) -> Result<Applied> {
    let profile = p.target_kind == TargetKind::Profile;
    if let (true, Some(sha)) = (profile, &p.commit) {
        let dir = &paths.profile_dir;
        if git(dir, &[identity(dir).as_slice(), &["revert", "--no-edit", sha]].concat()).is_ok() {
            return Ok(Applied { commit: Some(git(dir, &["rev-parse", "--short", "HEAD"])?), ..Default::default() });
        }
        // git cannot revert a line whose neighbours changed since (the next rule sits right below it).
        let _ = git(dir, &["revert", "--abort"]);
    }
    let path = Path::new(&p.target_path);
    let current = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let written = delta_on(p.target_kind, info.before.as_deref().unwrap_or_default(), p.op, &p.delta).ok();
    let restored = if written.as_deref() == Some(current.as_str()) {
        info.before.clone()
    } else {
        ensure!(p.target_kind != TargetKind::NewSkill, "{} was edited after it was written; remove it by hand", p.target_path);
        let inverse = |op, old: &[String], new: &[String]| delta_on(p.target_kind, &current, op, &Delta { section: None, old: old.to_vec(), new: new.to_vec() });
        Some(match p.op {
            Op::Add => inverse(Op::Delete, &p.delta.new, &[])?,
            Op::Edit | Op::Merge => inverse(Op::Edit, &p.delta.new, &p.delta.old)?,
            Op::Delete => bail!("{} changed after the rule was removed; put the line back by hand: {}", p.target_path, p.delta.old.join(" / ")),
        })
    };
    // The previous text was a valid automation; taking lines out of one that moved on is checked like any change.
    if let (TargetKind::Automation, Some(text), false) = (p.target_kind, &restored, restored == info.before) {
        check_automation(automations, p, text)?;
    }
    match restored {
        Some(text) => write(path, &text)?,
        None => {
            std::fs::remove_file(path).with_context(|| format!("remove {}", path.display()))?;
            if p.target_kind == TargetKind::NewSkill {
                // The skill's own directory, when the file was all it held.
                let _ = path.parent().map(std::fs::remove_dir);
            }
        }
    }
    let mut undone = Applied::default();
    if profile {
        git(&paths.profile_dir, &["add", "--", crate::config::PROFILE_FILE])?;
        undone.commit = Some(commit(&paths.profile_dir, &format!("learn: undo {}", message(p).trim_start_matches("learn: ")), &[crate::config::PROFILE_FILE])?);
    }
    Ok(undone)
}

/// Takes an applied proposal back out of its target: a git revert in the profile repo, `rm` in
/// the lessons store, the previous text for any other file, the branch for a structural change.
/// `lessons_ref` is the id the lessons store gave the rule this proposal added. Returns the revert
/// commit, and the new id of a lesson that a delete had removed.
pub fn undo(paths: &Paths, p: &Proposal, info: &UndoInfo, lessons_ref: Option<&str>, automations: Option<&dyn Automations>) -> Result<Applied> {
    // Cockpit never wrote a registry rule file, so it never deletes one. (A hookify rule applied before the
    // registry existed has a branch to take back.)
    if p.target_kind.is_rule_file() && p.branch.is_none() {
        return Ok(Applied::default());
    }
    if is_lessons(p) {
        let target_ref = match p.op {
            Op::Add => {
                lessons_cli(paths, p, &["rm", lessons_ref.context("the lesson's id was not recorded; remove it with lessons.py rm")?])?;
                None
            }
            _ => lessons_add(paths, p, p.delta.old.first().context("lessons delete has no text")?)?,
        };
        return Ok(Applied { target_ref, ..Default::default() });
    }
    if let Some(kind) = p.structural {
        undo_structural(p, kind, info)?;
        return Ok(Applied::default());
    }
    undo_file(paths, p, info, automations)
}
