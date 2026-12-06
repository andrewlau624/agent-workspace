use crate::scheduler::types::{parse_duration, DueReason, Missed, Schedule, Trigger};
use anyhow::{bail, ensure, Context, Result};
use cockpit_core::types::Harness;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
use strum::{Display, EnumString};

cockpit_core::text_enum!(
    /// Where a run's process starts.
    WorkspaceMode { ItemWorktree, Folder, None }
);
cockpit_core::text_enum!(
    /// When the agent must stop and ask through the `request_decision` MCP tool.
    Checkin { Never, OnDecision, BeforePush, Always }
);
cockpit_core::text_enum!(RunStatus { Running, Succeeded, Failed });
cockpit_core::text_enum!(
    /// How tool permissions are handled in a headless run (Claude Code `--permission-mode`).
    PermissionMode { Auto, AcceptEdits, DontAsk, Plan, BypassPermissions }
);

impl PermissionMode {
    pub fn claude_flag(self) -> &'static str {
        match self {
            PermissionMode::Auto => "auto",
            PermissionMode::AcceptEdits => "acceptEdits",
            PermissionMode::DontAsk => "dontAsk",
            PermissionMode::Plan => "plan",
            PermissionMode::BypassPermissions => "bypassPermissions",
        }
    }
}

pub const DEFAULT_TIMEOUT_SECONDS: u32 = 30 * 60;

/// Variables every prompt may use.
pub const GLOBAL_VARS: &[&str] = &["workflow.name", "date"];
/// Variables filled from the triggering GitHub event.
pub const EVENT_VARS: &[&str] = &[
    "repo", "pr.url", "pr.number", "pr.title", "pr.branch", "issue.url", "issue.number", "issue.title", "event.kind", "event.author", "event.body", "event.url", "check.name", "check.conclusion",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Step {
    /// A headless agent session given this prompt.
    Agent { prompt: String },
    /// A plain `sh -c` command; no model involved.
    Shell { run: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workflow {
    pub name: String,
    pub description: String,
    pub trigger: Trigger,
    pub missed: Missed,
    pub agent: Harness,
    pub model: Option<String>,
    pub workspace: WorkspaceMode,
    pub folder: Option<String>,
    pub step: Step,
    pub checkin: Checkin,
    pub permission_mode: PermissionMode,
    pub timeout_seconds: u32,
    pub enabled: bool,
}

/// The file as written. Unknown keys are errors, so a typo cannot silently change behaviour.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWorkflow {
    name: String,
    #[serde(default)]
    description: String,
    trigger: serde_yaml_ng::Value,
    missed: Option<Missed>,
    agent: Option<Harness>,
    model: Option<String>,
    workspace: Option<WorkspaceMode>,
    folder: Option<String>,
    prompt: Option<String>,
    run: Option<String>,
    checkin: Option<Checkin>,
    permission_mode: Option<PermissionMode>,
    timeout: Option<String>,
    enabled: Option<bool>,
}

/// The `{{ name }}` placeholders in a template, in order.
pub fn placeholders(template: &str) -> Vec<String> {
    let re = regex::Regex::new(r"\{\{\s*([^{}]*?)\s*\}\}").expect("static regex");
    re.captures_iter(template).map(|c| c[1].to_owned()).collect()
}

impl Workflow {
    /// Parses and validates one workflow file's text. `file_stem` is the file name without `.yaml`.
    pub fn parse(yaml: &str, file_stem: &str) -> Result<Workflow> {
        let raw: RawWorkflow = serde_yaml_ng::from_str(yaml)?;
        ensure!(!raw.name.is_empty() && raw.name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_'), "name `{}` may only contain a-z, 0-9, - and _", raw.name);
        ensure!(raw.name == file_stem, "name `{}` must match the file name `{file_stem}.yaml`", raw.name);
        let trigger = Trigger::from_yaml(&raw.trigger)?;
        let has_event = matches!(trigger, Trigger::Github { .. } | Trigger::Manual);
        let step = match (raw.prompt, raw.run) {
            (Some(prompt), None) => {
                ensure!(!prompt.trim().is_empty(), "prompt is empty");
                for var in placeholders(&prompt) {
                    let event_var = EVENT_VARS.contains(&var.as_str());
                    ensure!(event_var || GLOBAL_VARS.contains(&var.as_str()), "prompt uses unknown variable {{{{{var}}}}}; known: {}, {}", GLOBAL_VARS.join(", "), EVENT_VARS.join(", "));
                    ensure!(!event_var || has_event, "prompt uses {{{{{var}}}}}, which only a github trigger (or a manual run with --event/--var) can fill");
                }
                Step::Agent { prompt }
            }
            (None, Some(run)) => {
                ensure!(!run.trim().is_empty(), "run is empty");
                ensure!(placeholders(&run).is_empty(), "run: shell commands do not take {{{{variables}}}} (event text must never reach a shell)");
                for (key, set) in [("agent", raw.agent.is_some()), ("model", raw.model.is_some()), ("checkin", raw.checkin.is_some()), ("permission_mode", raw.permission_mode.is_some())] {
                    ensure!(!set, "`{key}` only applies to a `prompt` step, not a `run` step");
                }
                Step::Shell { run }
            }
            (Some(_), Some(_)) => bail!("give either `prompt` (agent step) or `run` (shell step), not both"),
            (None, None) => bail!("a workflow needs `prompt` (agent step) or `run` (shell step)"),
        };
        let workspace = raw.workspace.unwrap_or(WorkspaceMode::None);
        match (workspace, &raw.folder) {
            (WorkspaceMode::Folder, None) => bail!("workspace: folder needs `folder: <path>`"),
            (WorkspaceMode::Folder, Some(_)) => {}
            (_, Some(_)) => bail!("`folder` only applies to workspace: folder"),
            (WorkspaceMode::ItemWorktree, None) => ensure!(has_event, "workspace: item_worktree needs a github trigger, which names the issue or PR"),
            (WorkspaceMode::None, None) => {}
        }
        let timeout_seconds = match &raw.timeout {
            Some(t) => parse_duration(t).context("timeout")?,
            None => DEFAULT_TIMEOUT_SECONDS,
        };
        ensure!(timeout_seconds > 0, "timeout must be positive");
        Ok(Workflow {
            name: raw.name,
            description: raw.description,
            trigger,
            missed: raw.missed.unwrap_or(Missed::RunOnce),
            agent: raw.agent.unwrap_or(Harness::ClaudeCode),
            model: raw.model,
            workspace,
            folder: raw.folder,
            step,
            checkin: raw.checkin.unwrap_or(Checkin::OnDecision),
            permission_mode: raw.permission_mode.unwrap_or(PermissionMode::Auto),
            timeout_seconds,
            enabled: raw.enabled.unwrap_or(true),
        })
    }

    pub fn load(path: &Path) -> Result<Workflow> {
        let stem = path.file_stem().and_then(|s| s.to_str()).with_context(|| format!("{} has no file name", path.display()))?;
        let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        Self::parse(&text, stem).with_context(|| format!("{}", path.display()))
    }

    pub fn schedule(&self) -> Schedule {
        Schedule { name: self.name.clone(), trigger: self.trigger.clone(), missed: self.missed }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowRun {
    pub id: String,
    pub workflow: String,
    pub reason: DueReason,
    pub status: RunStatus,
    pub pid: Option<u32>,
    pub session_id: Option<String>,
    pub event_id: Option<i64>,
    pub cwd: Option<String>,
    /// The end of the agent's reply or the command's output.
    pub output_tail: String,
    pub error: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentRequest {
    pub harness: Harness,
    pub model: Option<String>,
    pub prompt: String,
    pub cwd: PathBuf,
    /// Pre-assigned id for harnesses that accept one (Claude Code).
    pub session_id: String,
    /// JSON for `--mcp-config`, attaching the cockpit MCP server.
    pub mcp_config: Option<String>,
    pub permission_mode: PermissionMode,
    pub timeout: Duration,
    pub env: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AgentOutcome {
    pub success: bool,
    pub session_id: Option<String>,
    pub output: String,
    pub error: Option<String>,
}

/// Runs one headless agent session to completion.
pub trait AgentRunner: Send + Sync {
    fn run(&self, request: &AgentRequest) -> Result<AgentOutcome>;
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TickReport {
    pub runs: Vec<WorkflowRun>,
    /// Workflow files that failed validation, and runs that could not start.
    pub errors: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::GithubEventKind;

    const GOOD: &str = "name: pr-feedback\ntrigger: { github: pr_review_comment, repos: [acme/*] }\nmissed: run_once\nagent: claude_code\nmodel: sonnet\nworkspace: item_worktree\nprompt: |\n  Address new review comments on {{pr.url}} ({{ event.author }}).\ncheckin: before_push\ntimeout: 20m\n";

    #[test]
    fn parses_the_spec_shape() {
        let wf = Workflow::parse(GOOD, "pr-feedback").unwrap();
        assert_eq!(wf.trigger, Trigger::Github { kind: GithubEventKind::PrReviewComment, repos: vec!["acme/*".into()] });
        assert_eq!((wf.missed, wf.agent, wf.workspace, wf.checkin, wf.timeout_seconds, wf.enabled), (Missed::RunOnce, Harness::ClaudeCode, WorkspaceMode::ItemWorktree, Checkin::BeforePush, 1200, true));
        assert_eq!(wf.model.as_deref(), Some("sonnet"));
        let shell = Workflow::parse("name: digest\ntrigger: { at: \"16:00\", days: [fri] }\nrun: echo hi\n", "digest").unwrap();
        assert_eq!(shell.step, Step::Shell { run: "echo hi".into() });
        assert_eq!((shell.missed, shell.checkin, shell.permission_mode, shell.timeout_seconds), (Missed::RunOnce, Checkin::OnDecision, PermissionMode::Auto, DEFAULT_TIMEOUT_SECONDS));
    }

    #[test]
    fn rejects_mistakes_with_clear_errors() {
        let err = |yaml: &str, stem: &str| format!("{:#}", Workflow::parse(yaml, stem).unwrap_err());
        let with = |extra: &str| format!("name: w\ntrigger: {{ every: 5m }}\n{extra}");
        assert!(err(&with("prompt: hi\nchekin: never\n"), "w").contains("unknown field `chekin`"));
        assert!(err(&with("prompt: hi\n"), "other").contains("must match the file name `other.yaml`"));
        assert!(err("name: Bad Name\ntrigger: manual\nprompt: hi\n", "Bad Name").contains("may only contain"));
        assert!(err(&with(""), "w").contains("needs `prompt`"));
        assert!(err(&with("prompt: hi\nrun: ls\n"), "w").contains("not both"));
        assert!(err(&with("prompt: hi\nmissed: sometimes\n"), "w").contains("unknown variant `sometimes`"));
        assert!(err(&with("prompt: hi\nagent: codex\n"), "w").contains("unknown variant `codex`"));
        assert!(err(&with("prompt: hi\ncheckin: maybe\n"), "w").contains("unknown variant `maybe`"));
        assert!(err(&with("prompt: fix {{pr.url}}\n"), "w").contains("only a github trigger"));
        assert!(err(&with("prompt: fix {{pr.link}}\n"), "w").contains("unknown variable {{pr.link}}"));
        assert!(err(&with("prompt: hi\nworkspace: folder\n"), "w").contains("needs `folder"));
        assert!(err(&with("prompt: hi\nfolder: /tmp\n"), "w").contains("only applies to workspace: folder"));
        assert!(err(&with("prompt: hi\nworkspace: item_worktree\n"), "w").contains("needs a github trigger"));
        assert!(err(&with("run: ls\nmodel: haiku\n"), "w").contains("only applies to a `prompt` step"));
        assert!(err(&with("run: echo {{event.body}}\n"), "w").contains("never reach a shell"));
        assert!(err(&with("prompt: hi\ntimeout: soon\n"), "w").contains("timeout"));
        assert!(err("name: w\nprompt: hi\n", "w").contains("missing field `trigger`"));
        assert!(err("name: w\ntrigger: { every: 1s }\nprompt: hi\n", "w").contains("shorter than"));
    }
}
