//! Route: which target a distilled rule belongs in (spec §7 table), as a delta op.
use crate::automation::prompt_target;
use crate::config::Paths;
use crate::evaluate::prove_command;
use crate::text::slug;
use crate::types::*;
use anyhow::Context;
use cockpit_core::automation::SessionAutomation;
use std::path::Path;

pub const LESSONS_GLOBAL: &str = "lessons:global";
pub const LESSONS_REPO: &str = "lessons:repo";
pub const SECTION_CODE: &str = "Code";
pub const SECTION_EXPLANATIONS: &str = "Explanations";
pub const SECTION_CONVENTIONS: &str = "Conventions";
pub const SECTION_SKILL: &str = "Learned corrections";
/// The heading, inside an automation's prompt, of the section whose lines delta ops own.
pub const SECTION_AUTOMATION: &str = "Learned corrections";

/// A project-scoped rule whose repo is unknown: it must wait, not go to the global lessons.
#[derive(Debug, Clone, PartialEq)]
pub struct NeedsRepo(pub String);

#[derive(Debug, Clone, PartialEq)]
pub struct Routed {
    pub target_kind: TargetKind,
    pub target_path: String,
    pub delta: Delta,
}

fn add(target_kind: TargetKind, path: impl AsRef<Path>, section: Option<&str>, new: Vec<String>) -> Routed {
    Routed { target_kind, target_path: path.as_ref().display().to_string(), delta: Delta { section: section.map(str::to_owned), old: vec![], new } }
}

/// Which registry target holds a rule that a machine can check: a code convention goes to a repo lint, how the
/// agent behaves goes to a hook.
pub fn enforcement_kind(kind: RuleKind) -> TargetKind {
    match kind {
        RuleKind::CodeStyle | RuleKind::ProjectConvention => TargetKind::RepoLint,
        RuleKind::ExplanationStyle | RuleKind::Workflow | RuleKind::NeverDo => TargetKind::Hook,
    }
}

/// Where a rule's registry file lives; the file's stem is the id `prove` takes.
pub fn rule_file(paths: &Paths, rule: &str) -> String {
    paths.rules_dir.join(format!("{}.json", slug(rule))).display().to_string()
}

/// A rule file waits for its fixtures and a passing `prove` before anyone can approve it.
pub fn prove_eval(paths: &Paths, rule_file: &str) -> anyhow::Result<EvalInfo> {
    let id = Path::new(rule_file).file_stem().and_then(|s| s.to_str()).with_context(|| format!("{rule_file} has no rule id"))?;
    Ok(EvalInfo {
        status: EvalStatus::NotRun, command: prove_command(&paths.rules_py, id), validation: String::new(), before: None, after: None,
        note: format!("write {rule_file} with a violation fixture and a clean fixture, then run `cockpit learn eval <id>`; approval needs it to pass"),
    })
}

fn skill_file(name: &str, draft: &RuleDraft, steps: &[String]) -> Vec<String> {
    let mut lines = vec!["---".to_owned(), format!("name: {name}"), format!("description: {} Use when this procedure comes up. {}", draft.rule, draft.why).trim().to_owned(), "---".to_owned(), String::new(), format!("# {name}"), String::new(), draft.rule.clone(), String::new(), "## Steps".to_owned(), String::new()];
    lines.extend(steps.iter().enumerate().map(|(i, s)| format!("{}. {s}", i + 1)));
    if !draft.example.is_empty() {
        lines.extend([String::new(), format!("Example: {}", draft.example)]);
    }
    lines
}

/// Owner of a remote URL on any host: `git@host:owner/repo.git`, `https://host/owner/repo`.
fn remote_owner(url: &str) -> Option<String> {
    let path = url.trim_end_matches('/').trim_end_matches(".git");
    let path = path.split_once("://").map_or(path, |(_, rest)| rest);
    let path = path.split_once(':').filter(|(host, _)| !host.contains('/')).map_or(path, |(_, rest)| rest);
    let mut parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    parts.pop()?;
    parts.pop().map(str::to_owned)
}

/// A repo is the user's own when it has no remote at all, or every remote's owner is one of `owners`.
pub fn owned_by_user(root: &Path, owners: &[String]) -> bool {
    let remotes = crate::apply::git(root, &["remote"]).unwrap_or_default();
    remotes.lines().filter(|r| !r.is_empty()).all(|name| {
        let url = crate::apply::git(root, &["remote", "get-url", name]).unwrap_or_default();
        remote_owner(&url).is_some_and(|o| owners.iter().any(|w| w.eq_ignore_ascii_case(&o)))
    })
}

/// Picks the target for one accepted correction. `automation` started the session it came from, if one did.
/// `repo` is the repo the correction belongs to (see `LearnService::repo_of`). `level` is how high on the ladder
/// the distiller put the rule: anything above prose is enforced by a registry rule, not written as a line.
/// A project-scoped rule with no repo is an error: it is never written to the global lessons instead.
pub fn route(paths: &Paths, c: &Candidate, repo: Option<&Path>, draft: &RuleDraft, level: Level, d: &Distilled, automation: Option<&SessionAutomation>) -> Result<Routed, NeedsRepo> {
    let cwd = c.cwd.as_deref();
    let lessons = || {
        let mut text = draft.rule.clone();
        if !draft.why.is_empty() {
            text.push_str(&format!(" (why: {})", draft.why));
        }
        let global = draft.scope == Scope::Global;
        if !global && repo.is_none() {
            return Err(NeedsRepo(format!("needs a repo: the project rule \"{}\" has no repo (the session is in {} and is linked to no project repo)", draft.rule, cwd.unwrap_or("no directory"))));
        }
        Ok(add(TargetKind::Lessons, if global { LESSONS_GLOBAL } else { LESSONS_REPO }, None, vec![text]))
    };
    if level != Level::Prose {
        return Ok(add(enforcement_kind(draft.kind), rule_file(paths, &draft.rule), None, vec![]));
    }
    let skill = c.skill.as_deref().and_then(|s| paths.skill_file(s, cwd));
    // A correction made while a skill was running fixes that skill (a prohibition no hook detects goes to lessons).
    if let (Some(file), false) = (&skill, draft.kind == RuleKind::NeverDo) {
        return Ok(add(TargetKind::Skill, file, Some(SECTION_SKILL), vec![draft.line()]));
    }
    // How an automation works, the conventions of the code it touches and what it must never do, said in a session
    // the automation started, fix that automation's prompt (a `run:` automation has none). Code and explanation
    // style are the user's taste, not the automation's, and keep their own targets.
    let about_the_run = matches!(draft.kind, RuleKind::Workflow | RuleKind::ProjectConvention | RuleKind::NeverDo);
    if let (true, None, Some(file)) = (about_the_run, &skill, automation.and_then(prompt_target)) {
        return Ok(add(TargetKind::Automation, file, Some(SECTION_AUTOMATION), vec![draft.line()]));
    }
    Ok(match draft.kind {
        RuleKind::CodeStyle => add(TargetKind::Profile, paths.profile_file(), Some(SECTION_CODE), vec![draft.line()]),
        RuleKind::ExplanationStyle => add(TargetKind::Profile, paths.profile_file(), Some(SECTION_EXPLANATIONS), vec![draft.line()]),
        // A repo's AGENTS.md is shared with everyone who works in it: write it only in the user's own repos.
        // In an org's or someone else's repo the convention goes to the user's lessons for that repo.
        RuleKind::ProjectConvention => match repo {
            Some(root) if owned_by_user(root, &paths.owners) => add(TargetKind::AgentsMd, root.join("AGENTS.md"), Some(SECTION_CONVENTIONS), vec![draft.line()]),
            _ => lessons()?,
        },
        RuleKind::Workflow if d.steps.len() >= 3 => {
            let name = slug(&draft.rule);
            let base = match (repo, draft.scope) {
                (Some(root), Scope::Project) => root.join(".claude/skills"),
                _ => paths.claude_dir.join("skills"),
            };
            add(TargetKind::NewSkill, base.join(&name).join("SKILL.md"), None, skill_file(&name, draft, &d.steps))
        }
        RuleKind::Workflow | RuleKind::NeverDo => lessons()?,
    })
}
