use crate::scheduler::types::{parse_duration, DueReason, Missed, Schedule, Trigger};
use anyhow::{bail, ensure, Context, Result};
use cockpit_core::tools::{self, Capability, READ_ONLY};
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
cockpit_core::text_enum!(
    /// `Waiting`: parked on a decision, no process and no lock. `Skipped`: a guard stopped it from starting.
    RunStatus { Running, Waiting, Succeeded, Failed, Skipped }
);
cockpit_core::text_enum!(
    /// What the run says happened; an exit code of 0 is not one of these.
    RunOutcome { Done, Blocked, NeedsDecision, NothingToDo }
);
cockpit_core::text_enum!(
    /// Where a waiting run picks up once its decision is answered.
    RunStage { Agent, Publish }
);
cockpit_core::text_enum!(
    /// What an automation may do, in one word for the UI.
    Autonomy { Shell, Reads, Edits, Publishes }
);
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
/// USD one agent run may spend when the file names no `max_cost`.
pub const DEFAULT_MAX_COST: f64 = 1.0;
/// Scheduled and triggered runs per automation per hour when the file names no `max_runs_per_hour`.
pub const DEFAULT_MAX_RUNS_PER_HOUR: u32 = 6;
/// Failed runs in a row after which an automation pauses itself.
pub const DEFAULT_PAUSE_AFTER: u32 = 3;
/// A parked run nobody answered closes after this long.
pub const PARK_SECONDS: i64 = 3 * 86_400;

/// Tools no automation run gets: publishing is the app's step, and merging is the user's.
pub const NEVER_TOOLS: &[&str] = &["Bash(git push:*)", "Bash(gh pr create:*)", "Bash(gh pr merge:*)", "Bash(gh pr ready:*)"];
/// A run that may not edit loses the editing tools and committing too.
const NO_COMMIT: &str = "Bash(git commit:*)";

/// What every agent step must return (`claude -p --json-schema`; the reply's `structured_output`).
pub const OUTCOME_SCHEMA: &str = r#"{"type":"object","properties":{"outcome":{"type":"string","enum":["done","blocked","needs_decision","nothing_to_do"]},"summary":{"type":"string","description":"One line: what you did, or why you could not."}},"required":["outcome","summary"]}"#;

/// Variables every prompt may use.
pub const GLOBAL_VARS: &[&str] = &["workflow.name", "date"];
/// Variables filled from the triggering GitHub event.
pub const EVENT_VARS: &[&str] = &[
    "repo", "pr.url", "pr.number", "pr.title", "pr.branch", "issue.url", "issue.number", "issue.title", "event.kind", "event.author", "event.body", "event.url", "check.name", "check.conclusion",
    // Filled from the item a connector check found (`Trigger::Connector`).
    "item.id", "item.title", "item.url", "connector",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Step {
    /// A headless agent session given this prompt.
    Agent { prompt: String },
    /// A plain `sh -c` command; no model involved.
    Shell { run: String },
    /// Two-pass review of the branch's diff: `model` finds issues, `validator` (a second model)
    /// confirms each against the code and the rest are dropped. `comment` also posts the result on the PR.
    Review { model: String, validator: String, comment: bool },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawReview {
    model: Option<String>,
    validator: Option<String>,
    #[serde(default)]
    comment: bool,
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
    /// The run may change files in its workspace. Off: read-only.
    pub edits: bool,
    /// After the run the app commits, pushes and opens or updates the pull request.
    pub publish: bool,
    /// Shell command the app runs after the agent; the run only counts as done when it passes.
    pub verify: Option<String>,
    /// USD one run may spend.
    pub max_cost: f64,
    pub max_runs_per_hour: u32,
    /// Failed runs in a row that pause the automation.
    pub pause_after: u32,
    /// Extra tools the run may use without asking (`--allowedTools` entries, e.g. `Bash(gh pr view:*)`).
    pub allow: Vec<String>,
    /// Only fire for these projects (work item ids); empty means any.
    pub projects: Vec<String>,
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
    review: Option<RawReview>,
    edits: Option<bool>,
    publish: Option<bool>,
    verify: Option<String>,
    max_cost: Option<f64>,
    max_runs_per_hour: Option<u32>,
    pause_after: Option<u32>,
    #[serde(default)]
    allow: Vec<String>,
    #[serde(default)]
    projects: Vec<String>,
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
        let has_event = matches!(trigger, Trigger::Github { .. } | Trigger::Manual | Trigger::Connector { .. });
        ensure!(raw.review.is_none() || (raw.prompt.is_none() && raw.run.is_none()), "give one of `prompt` (agent step), `run` (shell step) or `review` (two-pass review), not several");
        let (edits, publish) = (raw.edits.unwrap_or(false), raw.publish.unwrap_or(false));
        let step = match (raw.prompt, raw.run) {
            (None, None) if raw.review.is_some() => {
                let review = raw.review.expect("checked");
                for (key, set) in [("model", raw.model.is_some()), ("permission_mode", raw.permission_mode.is_some()), ("edits", edits), ("publish", publish), ("verify", raw.verify.is_some())] {
                    ensure!(!set, "`{key}` does not apply to a `review` step (it only reads; name its models under `review:`)");
                }
                let (model, validator) = (review.model.unwrap_or_else(|| "sonnet".to_owned()), review.validator.unwrap_or_else(|| "opus".to_owned()));
                ensure!(model != validator, "review: `validator` must be a different model from `model` ({model}), or the second pass only agrees with the first");
                Step::Review { model, validator, comment: review.comment }
            }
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
                for (key, set) in [("agent", raw.agent.is_some()), ("model", raw.model.is_some()), ("checkin", raw.checkin.is_some()), ("permission_mode", raw.permission_mode.is_some()), ("edits", raw.edits.is_some()), ("publish", raw.publish.is_some()), ("max_cost", raw.max_cost.is_some()), ("verify", raw.verify.is_some())] {
                    ensure!(!set, "`{key}` only applies to a `prompt` step, not a `run` step");
                }
                ensure!(raw.allow.is_empty(), "`allow` only applies to a `prompt` step, not a `run` step");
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
        // Read-only unless the file says otherwise: editing and publishing are each an explicit yes.
        ensure!(!publish || edits, "`publish: true` needs `edits: true` (there is nothing to publish from a read-only run)");
        ensure!(!publish || workspace != WorkspaceMode::None, "`publish: true` needs a repository to push from: `workspace: item_worktree` or `workspace: folder`");
        let permission_mode = match (raw.permission_mode, edits) {
            // Not `plan`: seen live, plan mode also refuses MCP tools, so a read-only run could neither
            // ask a question nor publish an artifact. `dont_ask` denies everything that is not allowed,
            // and a read-only run is allowed only the read tools, the cockpit MCP server and `allow`.
            (None, false) => PermissionMode::DontAsk,
            (None, true) => PermissionMode::AcceptEdits,
            (Some(mode @ (PermissionMode::Plan | PermissionMode::DontAsk)), _) => mode,
            (Some(mode), true) => mode,
            (Some(mode), false) => bail!("permission_mode: {mode} lets the run change files; add `edits: true` to allow that, or use plan or dont_ask to keep it read-only"),
        };
        let max_cost = raw.max_cost.unwrap_or(DEFAULT_MAX_COST);
        ensure!(max_cost > 0.0 && max_cost.is_finite(), "max_cost must be a positive number of dollars");
        let max_runs_per_hour = raw.max_runs_per_hour.unwrap_or(DEFAULT_MAX_RUNS_PER_HOUR);
        ensure!((1..=60).contains(&max_runs_per_hour), "max_runs_per_hour must be between 1 and 60");
        let pause_after = raw.pause_after.unwrap_or(DEFAULT_PAUSE_AFTER);
        ensure!(pause_after >= 1, "pause_after must be at least 1");
        ensure!(raw.verify.as_deref().is_none_or(|v| !v.trim().is_empty() && placeholders(v).is_empty()), "verify must be a shell command without {{{{variables}}}}");
        // A run that publishes asks before its first push on a project unless the file says otherwise.
        let checkin = raw.checkin.unwrap_or(if publish { Checkin::BeforePush } else { Checkin::OnDecision });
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
            checkin,
            permission_mode,
            timeout_seconds,
            enabled: raw.enabled.unwrap_or(true),
            edits,
            publish,
            verify: raw.verify,
            max_cost,
            max_runs_per_hour,
            pause_after,
            allow: raw.allow,
            projects: raw.projects,
        })
    }

    pub fn load(path: &Path) -> Result<Workflow> {
        let stem = path.file_stem().and_then(|s| s.to_str()).with_context(|| format!("{} has no file name", path.display()))?;
        let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        Self::parse(&text, stem).with_context(|| format!("{}", path.display()))
    }

    pub fn schedule(&self) -> Schedule {
        Schedule { name: self.name.clone(), trigger: self.trigger.clone(), missed: self.missed, agent: self.is_agent() }
    }

    /// The run starts a headless agent session (and so costs money and RAM).
    pub fn is_agent(&self) -> bool {
        !matches!(self.step, Step::Shell { .. })
    }

    pub fn autonomy(&self) -> Autonomy {
        match (&self.step, self.edits, self.publish) {
            (Step::Shell { .. }, _, _) => Autonomy::Shell,
            (_, _, true) => Autonomy::Publishes,
            (_, true, false) => Autonomy::Edits,
            _ => Autonomy::Reads,
        }
    }

    /// `--allowedTools` for this workflow's agent runs: its `allow` list, plus the read tools.
    pub fn allowed_tools(&self) -> Vec<String> {
        let mut allowed = self.allow.clone();
        for tool in tools::names(READ_ONLY) {
            if !allowed.contains(&tool) {
                allowed.push(tool);
            }
        }
        allowed
    }

    /// `--disallowedTools` for this workflow's agent runs.
    pub fn disallowed_tools(&self) -> Vec<String> {
        let mut out: Vec<String> = NEVER_TOOLS.iter().map(|t| (*t).to_owned()).collect();
        if !self.edits {
            out.extend(tools::names(&[Capability::Edits]));
            out.push(NO_COMMIT.to_owned());
        }
        out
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
    /// The issue or pull request the run is about; empty for none. Also its lock.
    pub scope_key: String,
    /// The project the run's session belongs to.
    pub work_item_id: Option<String>,
    pub outcome: Option<RunOutcome>,
    /// One line: what it did.
    pub summary: Option<String>,
    pub cost_usd: f64,
    pub turns: u32,
    /// The decision a waiting run is parked on.
    pub inbox_item_id: Option<String>,
    pub stage: Option<RunStage>,
    pub published: Option<Published>,
    /// The agent call that failed the run hit the account's rate limit. Not stored: it decides how
    /// the run's session stops (`StopCause::RateLimited`, kept on the session) and that the failure
    /// does not count toward the automation's pause.
    #[serde(skip)]
    pub rate_limited: bool,
}

/// What the app's publish step pushed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Published {
    pub branch: String,
    pub commit: String,
    pub pr_url: Option<String>,
    pub draft: bool,
}

impl WorkflowRun {
    pub fn new(workflow: &str, reason: DueReason, scope_key: &str) -> Self {
        WorkflowRun {
            id: cockpit_core::new_id(), workflow: workflow.to_owned(), reason, status: RunStatus::Running, pid: Some(std::process::id()), session_id: None, event_id: None, cwd: None,
            output_tail: String::new(), error: None, started_at: cockpit_core::now(), finished_at: None, scope_key: scope_key.to_owned(), work_item_id: None, outcome: None, summary: None,
            cost_usd: 0.0, turns: 0, inbox_item_id: None, stage: None, published: None, rate_limited: false,
        }
    }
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
    /// Continue `session_id` (`--resume`) instead of starting it.
    pub resume: bool,
    /// USD this call may spend (`--max-budget-usd`).
    pub max_cost: Option<f64>,
    /// JSON Schema the final answer must match (`--json-schema`).
    pub json_schema: Option<String>,
    pub allowed_tools: Vec<String>,
    pub disallowed_tools: Vec<String>,
    /// More folders the run may read besides `cwd` (Claude Code's `--add-dir`).
    pub additional_dirs: Vec<std::path::PathBuf>,
    /// No session file on disk (`--no-session-persistence`): one-off runs (reviews, wiki pages).
    pub ephemeral: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AgentOutcome {
    pub success: bool,
    pub session_id: Option<String>,
    pub output: String,
    pub error: Option<String>,
    pub cost_usd: f64,
    pub turns: u32,
    /// The answer in the requested schema, when the harness returned one.
    pub structured: Option<serde_json::Value>,
    /// The call stopped because it reached `max_cost`.
    pub budget_exceeded: bool,
    /// The call failed on the account's rate limit (the harness's API error status was 429).
    pub rate_limited: bool,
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
        assert_eq!(wf.trigger, Trigger::Github { kinds: vec![GithubEventKind::PrReviewComment], repos: vec!["acme/*".into()], label: None });
        assert_eq!((wf.missed, wf.agent, wf.workspace, wf.checkin, wf.timeout_seconds, wf.enabled), (Missed::RunOnce, Harness::ClaudeCode, WorkspaceMode::ItemWorktree, Checkin::BeforePush, 1200, true));
        assert_eq!(wf.model.as_deref(), Some("sonnet"));
        let shell = Workflow::parse("name: digest\ntrigger: { at: \"16:00\", days: [fri] }\nrun: echo hi\n", "digest").unwrap();
        assert_eq!(shell.step, Step::Shell { run: "echo hi".into() });
        assert_eq!((shell.missed, shell.checkin, shell.permission_mode, shell.timeout_seconds), (Missed::RunOnce, Checkin::OnDecision, PermissionMode::DontAsk, DEFAULT_TIMEOUT_SECONDS));
        assert_eq!(shell.autonomy(), Autonomy::Shell);
    }

    #[test]
    fn read_only_unless_the_file_opts_in() {
        let parse = |extra: &str| Workflow::parse(&format!("name: w\ntrigger: manual\nprompt: hi\n{extra}"), "w");
        let err = |extra: &str| format!("{:#}", parse(extra).unwrap_err());
        let plain = parse("").unwrap();
        assert_eq!((plain.autonomy(), plain.permission_mode, plain.edits, plain.publish, plain.checkin), (Autonomy::Reads, PermissionMode::DontAsk, false, false, Checkin::OnDecision));
        assert_eq!(parse("permission_mode: plan\n").unwrap().permission_mode, PermissionMode::Plan);
        assert_eq!((plain.max_cost, plain.max_runs_per_hour, plain.pause_after), (DEFAULT_MAX_COST, DEFAULT_MAX_RUNS_PER_HOUR, DEFAULT_PAUSE_AFTER));
        assert!(plain.disallowed_tools().contains(&"Edit".to_owned()) && plain.disallowed_tools().contains(&"Bash(git push:*)".to_owned()));
        assert!(err("permission_mode: auto\n").contains("add `edits: true`"), "a mode that edits is never the silent default");
        assert_eq!(parse("permission_mode: dont_ask\nallow: [\"Bash(gh pr view:*)\"]\n").unwrap().autonomy(), Autonomy::Reads);

        let edits = parse("edits: true\nverify: cargo test\nmax_cost: 2.5\n").unwrap();
        assert_eq!((edits.autonomy(), edits.permission_mode, edits.verify.as_deref(), edits.max_cost), (Autonomy::Edits, PermissionMode::AcceptEdits, Some("cargo test"), 2.5));
        assert!(!edits.disallowed_tools().contains(&"Edit".to_owned()) && edits.disallowed_tools().contains(&"Bash(git push:*)".to_owned()), "even an editing run never pushes");
        assert_eq!(parse("edits: true\npermission_mode: auto\n").unwrap().permission_mode, PermissionMode::Auto);

        assert!(err("publish: true\n").contains("needs `edits: true`"));
        assert!(err("edits: true\npublish: true\n").contains("needs a repository"));
        let publishes = parse("edits: true\npublish: true\nworkspace: folder\nfolder: /tmp\n").unwrap();
        assert_eq!((publishes.autonomy(), publishes.checkin), (Autonomy::Publishes, Checkin::BeforePush), "publishing asks before the first push by default");
        assert!(err("max_cost: 0\n").contains("max_cost") && err("max_runs_per_hour: 0\n").contains("between 1 and 60") && err("verify: \"echo {{pr.url}}\"\n").contains("verify"));

        let review = Workflow::parse("name: r\ntrigger: manual\nworkspace: folder\nfolder: /tmp\nreview: { validator: haiku }\n", "r").unwrap();
        assert_eq!((review.step.clone(), review.autonomy()), (Step::Review { model: "sonnet".into(), validator: "haiku".into(), comment: false }, Autonomy::Reads));
        let bad = |yaml: &str| format!("{:#}", Workflow::parse(yaml, "r").unwrap_err());
        assert!(bad("name: r\ntrigger: manual\nreview: { model: opus, validator: opus }\n").contains("different model"));
        assert!(bad("name: r\ntrigger: manual\nreview: {}\nprompt: hi\n").contains("not several"));
        assert!(bad("name: r\ntrigger: manual\nreview: {}\nedits: true\n").contains("does not apply"));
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
        assert!(err(&with("prompt: hi\nagent: gemini\n"), "w").contains("unknown variant `gemini`"));
        assert_eq!(Workflow::parse(&with("prompt: hi\nagent: codex\n"), "w").unwrap().agent, Harness::Codex);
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
