//! Route: which target a distilled rule belongs in (spec §7 table), as a delta op.
use crate::apply::git_toplevel;
use crate::config::Paths;
use crate::text::slug;
use crate::types::*;
use std::path::Path;

pub const LESSONS_GLOBAL: &str = "lessons:global";
pub const LESSONS_REPO: &str = "lessons:repo";
pub const SECTION_CODE: &str = "Code";
pub const SECTION_EXPLANATIONS: &str = "Explanations";
pub const SECTION_CONVENTIONS: &str = "Conventions";
pub const SECTION_SKILL: &str = "Learned corrections";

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

/// Picks the target for one accepted correction.
pub fn route(paths: &Paths, c: &Candidate, draft: &RuleDraft, d: &Distilled) -> Routed {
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
    if draft.kind == RuleKind::NeverDo {
        return match (&d.hook, &repo) {
            (Some(hook), Some(root)) => {
                let name = slug(&draft.rule);
                add(TargetKind::Hook, root.join(format!(".claude/hookify.{name}.local.md")), None, hook_file(&name, hook, &draft.rule, &draft.why))
            }
            _ => lessons(),
        };
    }
    // A correction made while a skill was running fixes that skill.
    if let Some(file) = c.skill.as_deref().and_then(|s| paths.skill_file(s, cwd)) {
        return add(TargetKind::Skill, file, Some(SECTION_SKILL), vec![draft.line()]);
    }
    match draft.kind {
        RuleKind::CodeStyle => add(TargetKind::Profile, paths.profile_file(), Some(SECTION_CODE), vec![draft.line()]),
        RuleKind::ExplanationStyle => add(TargetKind::Profile, paths.profile_file(), Some(SECTION_EXPLANATIONS), vec![draft.line()]),
        RuleKind::ProjectConvention => match &repo {
            Some(root) => add(TargetKind::AgentsMd, root.join("AGENTS.md"), Some(SECTION_CONVENTIONS), vec![draft.line()]),
            None => lessons(),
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
