//! Route: which target a distilled rule belongs in (spec §7 table), as a delta op.
use crate::apply::git_toplevel;
use crate::automation::prompt_target;
use crate::config::Paths;
use crate::text::slug;
use crate::types::*;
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

#[derive(Debug, Clone, PartialEq)]
pub struct Routed {
    pub target_kind: TargetKind,
    pub target_path: String,
    pub delta: Delta,
}

fn add(target_kind: TargetKind, path: impl AsRef<Path>, section: Option<&str>, new: Vec<String>) -> Routed {
    Routed { target_kind, target_path: path.as_ref().display().to_string(), delta: Delta { section: section.map(str::to_owned), old: vec![], new } }
}

/// hookify rule file (format from https://github.com/anthropics/claude-plugins-official, plugins/hookify).
pub fn hook_file(name: &str, hook: &HookSpec, draft_rule: &str, why: &str) -> Vec<String> {
    let mut lines = vec!["---".to_owned(), format!("name: {name}"), "enabled: true".to_owned(), format!("event: {}", hook.event), format!("pattern: {}", hook.pattern), format!("action: {}", hook.action), "---".to_owned(), String::new(), format!("**{draft_rule}**")];
    if !why.is_empty() {
        lines.extend([String::new(), why.to_owned()]);
    }
    lines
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
pub fn route(paths: &Paths, c: &Candidate, draft: &RuleDraft, d: &Distilled, automation: Option<&SessionAutomation>) -> Routed {
    let cwd = c.cwd.as_deref();
    let repo = cwd.and_then(|dir| git_toplevel(Path::new(dir)));
    let lessons = || {
        let global = draft.scope == Scope::Global || repo.is_none();
        let mut text = draft.rule.clone();
        if !draft.why.is_empty() {
            text.push_str(&format!(" (why: {})", draft.why));
        }
        add(TargetKind::Lessons, if global { LESSONS_GLOBAL } else { LESSONS_REPO }, None, vec![text])
    };
    // A prohibition goes to a hook when one can detect it: prose is not enforced.
    if let (RuleKind::NeverDo, Some(hook), Some(root)) = (draft.kind, &d.hook, &repo) {
        let name = slug(&draft.rule);
        return add(TargetKind::Hook, root.join(format!(".claude/hookify.{name}.local.md")), None, hook_file(&name, hook, &draft.rule, &draft.why));
    }
    let skill = c.skill.as_deref().and_then(|s| paths.skill_file(s, cwd));
    // A correction made while a skill was running fixes that skill (a prohibition no hook detects goes to lessons).
    if let (Some(file), false) = (&skill, draft.kind == RuleKind::NeverDo) {
        return add(TargetKind::Skill, file, Some(SECTION_SKILL), vec![draft.line()]);
    }
    // How an automation works, the conventions of the code it touches and what it must never do, said in a session
    // the automation started, fix that automation's prompt (a `run:` automation has none). Code and explanation
    // style are the user's taste, not the automation's, and keep their own targets.
    let about_the_run = matches!(draft.kind, RuleKind::Workflow | RuleKind::ProjectConvention | RuleKind::NeverDo);
    if let (true, None, Some(file)) = (about_the_run, &skill, automation.and_then(prompt_target)) {
        return add(TargetKind::Automation, file, Some(SECTION_AUTOMATION), vec![draft.line()]);
    }
    match draft.kind {
        RuleKind::CodeStyle => add(TargetKind::Profile, paths.profile_file(), Some(SECTION_CODE), vec![draft.line()]),
        RuleKind::ExplanationStyle => add(TargetKind::Profile, paths.profile_file(), Some(SECTION_EXPLANATIONS), vec![draft.line()]),
        // A repo's AGENTS.md is shared with everyone who works in it: write it only in the user's own repos.
        // In an org's or someone else's repo the convention goes to the user's lessons for that repo.
        RuleKind::ProjectConvention => match &repo {
            Some(root) if owned_by_user(root, &paths.owners) => add(TargetKind::AgentsMd, root.join("AGENTS.md"), Some(SECTION_CONVENTIONS), vec![draft.line()]),
            _ => lessons(),
        },
        RuleKind::Workflow if d.steps.len() >= 3 => {
            let name = slug(&draft.rule);
            let base = match (&repo, draft.scope) {
                (Some(root), Scope::Project) => root.join(".claude/skills"),
                _ => paths.claude_dir.join("skills"),
            };
            add(TargetKind::NewSkill, base.join(&name).join("SKILL.md"), None, skill_file(&name, draft, &d.steps))
        }
        RuleKind::Workflow | RuleKind::NeverDo => lessons(),
    }
}
