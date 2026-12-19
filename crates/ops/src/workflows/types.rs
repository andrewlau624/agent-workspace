use crate::scheduler::types::{parse_duration, DueReason, Missed, Recurrence, Schedule, Trigger};
use anyhow::{bail, ensure, Context, Result};
use cockpit_core::tools::{self, Capability, READ_ONLY};
use cockpit_core::types::Harness;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
use strum::{Display, EnumString};

cockpit_core::text_enum!(
    /// What an inbox notice from the automations is about, in its payload's `source`.
    PauseNoticeSource { AutomationPaused }
);

/// The payload of the notice that an automation paused itself, found again through this type, never by its words.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PauseNotice {
    pub source: PauseNoticeSource,
    pub workflow: String,
    /// The connector whose checks failed, for a pause by `PauseKind::ConnectorChecks`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector: Option<String>,
}

impl PauseNotice {
    pub fn payload(workflow: &str, connector: Option<&str>) -> serde_json::Value {
        serde_json::to_value(PauseNotice { source: PauseNoticeSource::AutomationPaused, workflow: workflow.to_owned(), connector: connector.map(str::to_owned) }).expect("a pause notice serializes")
    }

    /// Whether `payload` is the pause notice of `workflow`. A payload of any other notice is not one.
    pub fn is_for(payload: &serde_json::Value, workflow: &str) -> bool {
        serde_json::from_value::<PauseNotice>(payload.clone()).is_ok_and(|n| n.workflow == workflow)
    }
}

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
cockpit_core::text_enum!(
    /// Why a run failed. Only `Step` (the automation's own work went wrong) counts toward its
    /// auto-pause: the others are the account, the budget cap, or the machine's setup.
    /// `MissingClone`: the repository has no local clone. `Workspace`: its worktree or folder could
    /// not be made ready (worktree add, git fetch, a folder that is gone).
    FailureKind { Step, RateLimit, Budget, MissingClone, Workspace }
);

impl FailureKind {
    pub fn counts_toward_pause(self) -> bool {
        match self {
            FailureKind::Step => true,
            FailureKind::RateLimit | FailureKind::Budget | FailureKind::MissingClone | FailureKind::Workspace => false,
        }
    }
}

/// A failure of the machine's setup rather than of the automation, raised where the code prepares
/// a run's place (`WorkflowService::place`) and found again in the error chain by its type.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct EnvironmentError {
    pub kind: FailureKind,
    pub message: String,
}

impl EnvironmentError {
    pub fn wrap(kind: FailureKind, error: &anyhow::Error) -> anyhow::Error {
        EnvironmentError { kind, message: format!("{error:#}") }.into()
    }

    /// The kind of the first `EnvironmentError` in the chain, if any.
    pub fn kind_of(error: &anyhow::Error) -> Option<FailureKind> {
        error.chain().find_map(|cause| cause.downcast_ref::<EnvironmentError>()).map(|e| e.kind)
    }
}

cockpit_core::text_enum!(
    /// A preflight check the app knows how to do. `Clone`: the run's repository has a local clone
    /// (or its folder is a git checkout). `Worktree`: the run's worktree can be created.
    BuiltinCheck { Clone, Worktree }
);

/// A cheap check before a run. When it fails the event is `skipped` with the reason: it does not
/// count toward the auto-pause, starts no session, and a connector item stays new for the next check.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Preflight {
    /// `sh -c` in the run's working directory; a non-zero exit skips the event.
    Shell { run: String },
    Check { check: BuiltinCheck },
}

/// How long a shell preflight may take.
pub const PREFLIGHT_TIMEOUT_SECONDS: u64 = 120;

/// What an agent step does with its prompt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// A headless session of its own (the default).
    NewSession,
    /// A message to the user's live session on the project the event is about.
    ProjectSession,
    /// A message to one existing session.
    Session { id: String },
}

cockpit_core::text_enum!(
    /// Where an event an automation saw came from.
    EventSource { Github, Schedule, Connector, Manual }
);
cockpit_core::text_enum!(
    /// What became of an event. `Fired`: it started a run (or reached a session). `Queued`: it waits
    /// for its item's lock or an agent slot. `Dropped`: it will never run. `Expired`: its run waited
    /// on a question nobody answered.
    EventOutcome { Fired, Skipped, Queued, Dropped, Failed, Expired }
);
cockpit_core::text_enum!(
    /// Why an event did not simply fire. The failure kinds mirror `FailureKind`.
    EventReason {
        Paused, NotInProjects, HourlyCap, DailyBudget, Preflight, AlreadyRunning, Superseded, Missed, SessionBusy, NoSession, NoMessenger, CheckFailed, Unanswered, Dismissed,
        Step, RateLimit, Budget, MissingClone, Workspace
    }
);

impl From<FailureKind> for EventReason {
    fn from(kind: FailureKind) -> Self {
        match kind {
            FailureKind::Step => EventReason::Step,
            FailureKind::RateLimit => EventReason::RateLimit,
            FailureKind::Budget => EventReason::Budget,
            FailureKind::MissingClone => EventReason::MissingClone,
            FailureKind::Workspace => EventReason::Workspace,
        }
    }
}

/// One event an automation saw, and what became of it (the automation's Events tab).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationEvent {
    pub id: String,
    pub workflow: String,
    pub source: EventSource,
    /// The event's identity within its source (`github:42`, `schedule:<time>`, `connector:linear:ENG-1`, `manual:<run>`).
    pub source_key: String,
    /// One line: what the event was.
    pub title: String,
    pub outcome: EventOutcome,
    pub reason: Option<EventReason>,
    /// The reason in words.
    pub detail: Option<String>,
    pub run_id: Option<String>,
    /// The session it started or was delivered to.
    pub session_id: Option<String>,
    /// What its run cost (0 without a run).
    pub cost_usd: f64,
    pub occurred_at: String,
    pub updated_at: String,
}

/// What an automation spent per local day over the last `COST_DAYS` days, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CostSeries {
    pub total_usd: f64,
    pub days: Vec<f64>,
}

/// Days the cost series of an automation covers.
pub const COST_DAYS: usize = 30;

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
    /// A calendar rule it also runs on, apart from its trigger.
    pub schedule: Option<Recurrence>,
    pub preflight: Option<Preflight>,
    pub action: Action,
}

/// The file as written. Unknown keys are errors, so a typo cannot silently change behaviour.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWorkflow {
    name: String,
    #[serde(default)]
    description: String,
    trigger: Option<serde_yaml_ng::Value>,
    schedule: Option<serde_yaml_ng::Value>,
    preflight: Option<serde_yaml_ng::Value>,
    action: Option<serde_yaml_ng::Value>,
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
        let schedule = raw.schedule.as_ref().map(Recurrence::from_yaml).transpose()?;
        let trigger = match (&raw.trigger, &schedule) {
            (Some(t), _) => Trigger::from_yaml(t)?,
            // A schedule alone is enough; by hand it runs too.
            (None, Some(_)) => Trigger::Manual,
            (None, None) => bail!("missing field `trigger`: say what starts it (a trigger, or a `schedule:` rule)"),
        };
        ensure!(schedule.is_none() || matches!(trigger, Trigger::Manual | Trigger::Github { .. }), "`schedule` goes with a `github` or `manual` trigger; an `every` or `at` trigger or a connector check already has its own clock");
        let has_event = matches!(trigger, Trigger::Github { .. } | Trigger::Manual | Trigger::Connector { .. }) && schedule.is_none();
        let preflight = match &raw.preflight {
            None => None,
            Some(serde_yaml_ng::Value::String(run)) => {
                ensure!(!run.trim().is_empty() && placeholders(run).is_empty(), "preflight must be a shell command without {{{{variables}}}}, or {{ check: clone }} / {{ check: worktree }}");
                Some(Preflight::Shell { run: run.clone() })
            }
            Some(value) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct RawCheck {
                    check: BuiltinCheck,
                }
                let raw: RawCheck = serde_yaml_ng::from_value(value.clone()).context("preflight: use a shell command, { check: clone } or { check: worktree }")?;
                Some(Preflight::Check { check: raw.check })
            }
        };
        let action = match &raw.action {
            None => Action::NewSession,
            Some(serde_yaml_ng::Value::String(word)) => match word.as_str() {
                "new_session" => Action::NewSession,
                "project_session" => Action::ProjectSession,
                other => bail!("action `{other}` is not known; use new_session, project_session or {{ session: <session id> }}"),
            },
            Some(value) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct RawSession {
                    session: String,
                }
                let raw: RawSession = serde_yaml_ng::from_value(value.clone()).context("action: use new_session, project_session or { session: <session id> }")?;
                ensure!(!raw.session.trim().is_empty(), "action: the session id is empty");
                Action::Session { id: raw.session.trim().to_owned() }
            }
        };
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
                    ensure!(!event_var || has_event, "prompt uses {{{{{var}}}}}, which only a github trigger (or a manual run with --event/--var) can fill{}", if schedule.is_some() { "; a scheduled run has no event to fill it" } else { "" });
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
                ensure!(raw.action.is_none(), "`action` only applies to a `prompt` step, not a `run` step");
                Step::Shell { run }
            }
            (Some(_), Some(_)) => bail!("give either `prompt` (agent step) or `run` (shell step), not both"),
            (None, None) => bail!("a workflow needs `prompt` (agent step) or `run` (shell step)"),
        };
        ensure!(action == Action::NewSession || matches!(step, Step::Agent { .. }), "`action` only applies to a `prompt` step");
        ensure!(action != Action::ProjectSession || (matches!(trigger, Trigger::Github { .. }) && schedule.is_none()), "action: project_session needs a github trigger (and no schedule), which names the project");
        ensure!(action == Action::NewSession || !(raw.edits.is_some() || raw.publish.is_some() || raw.verify.is_some() || preflight.is_some()), "`edits`, `publish`, `verify` and `preflight` apply to a run's own session; a message to an existing session runs under that session's rules");
        let workspace = raw.workspace.unwrap_or(WorkspaceMode::None);
        ensure!(!matches!(preflight, Some(Preflight::Check { .. })) || workspace != WorkspaceMode::None, "a built-in preflight check needs a repository: `workspace: item_worktree` or `workspace: folder`");
        ensure!(!matches!(preflight, Some(Preflight::Check { check: BuiltinCheck::Worktree })) || workspace == WorkspaceMode::ItemWorktree, "preflight check `worktree` needs `workspace: item_worktree`");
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
            schedule,
            preflight,
            action,
        })
    }

    pub fn load(path: &Path) -> Result<Workflow> {
        let stem = path.file_stem().and_then(|s| s.to_str()).with_context(|| format!("{} has no file name", path.display()))?;
        let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        Self::parse(&text, stem).with_context(|| format!("{}", path.display()))
    }

    pub fn schedule(&self) -> Schedule {
        let clock = match &self.schedule {
            Some(rule) => Some(crate::scheduler::types::Clock::Rule { rule: rule.clone() }),
            None => self.trigger.clock(),
        };
        Schedule { name: self.name.clone(), trigger: self.trigger.clone(), clock, missed: self.missed, agent: self.is_agent() }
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
    /// Why a failed run failed; decides whether it counts toward the auto-pause, and how its
    /// session stops (`RateLimit` → `StopCause::RateLimited`).
    pub failure: Option<FailureKind>,
    /// Why a run that came back `skipped` from its step was skipped. Not stored: it goes to the
    /// run's event (`automation_events.reason`); the run keeps the words in `error`.
    #[serde(skip)]
    pub skipped_because: Option<EventReason>,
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
            cost_usd: 0.0, turns: 0, inbox_item_id: None, stage: None, published: None, failure: None, skipped_because: None,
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
    /// A resumed call found no conversation to continue (history cleared, another machine): nothing ran.
    pub conversation_missing: bool,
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
    fn reads_schedules_preflights_and_actions_and_old_files_unchanged() {
        let parse = |yaml: &str| Workflow::parse(&format!("name: w\n{yaml}"), "w");
        let err = |yaml: &str| format!("{:#}", parse(yaml).unwrap_err());
        // Files written before schedules existed read as they did: an `every`/`at` trigger is its own clock.
        for (name, text) in crate::workflows::library::LIBRARY {
            let wf = Workflow::parse(text, name).unwrap();
            assert_eq!((wf.schedule.clone(), wf.preflight.clone(), wf.action.clone()), (None, None, Action::NewSession), "{name}");
            assert_eq!(wf.schedule().clock, wf.trigger.clock(), "{name}");
        }
        let old = parse("trigger: { at: \"09:00\", days: weekdays }\nrun: echo hi\n").unwrap();
        assert_eq!(old.schedule().clock, Some(crate::scheduler::types::Clock::At { hour: 9, minute: 0, days: crate::scheduler::types::Day::ALL[..5].to_vec() }));

        // A schedule alone is enough; next to a GitHub trigger it is a second way in.
        let alone = parse("schedule: \"FREQ=MONTHLY;BYDAY=1MO;BYHOUR=9\"\nprompt: Plan the month\n").unwrap();
        assert_eq!((alone.trigger.clone(), alone.schedule.as_ref().unwrap().summary.as_str()), (Trigger::Manual, "Monthly on the first Mon at 09:00"));
        assert!(matches!(alone.schedule().clock, Some(crate::scheduler::types::Clock::Rule { .. })));
        let both = parse("trigger: { github: ci_failed }\nschedule: { rrule: \"FREQ=DAILY;BYHOUR=8\", start: 2026-01-05 }\nrun: echo hi\n").unwrap();
        assert!(matches!(both.trigger, Trigger::Github { .. }) && both.schedule.is_some());
        assert!(err("prompt: hi\n").contains("missing field `trigger`"));
        assert!(err("trigger: { every: 5m }\nschedule: \"FREQ=DAILY;BYHOUR=8\"\nprompt: hi\n").contains("its own clock"));
        assert!(err("trigger: { github: ci_failed }\nschedule: \"FREQ=DAILY;BYHOUR=8\"\nprompt: Fix {{pr.url}}\n").contains("a scheduled run has no event"));
        assert!(err("schedule: { rrule: \"FREQ=DAILY;BYHOUR=8\", when: soon }\nprompt: hi\n").contains("unknown field `when`"));

        // Preflight: a shell command, or a typed built-in check that needs a repository.
        assert_eq!(parse("trigger: manual\npreflight: test -f ok\nprompt: hi\n").unwrap().preflight, Some(Preflight::Shell { run: "test -f ok".into() }));
        assert_eq!(parse("trigger: { github: ci_failed }\nworkspace: item_worktree\npreflight: { check: worktree }\nprompt: Fix {{pr.url}}\n").unwrap().preflight, Some(Preflight::Check { check: BuiltinCheck::Worktree }));
        assert!(err("trigger: manual\npreflight: { check: clone }\nprompt: hi\n").contains("needs a repository"));
        assert!(err("trigger: manual\nworkspace: folder\nfolder: /tmp\npreflight: { check: worktree }\nprompt: hi\n").contains("needs `workspace: item_worktree`"));
        assert!(err("trigger: manual\npreflight: { check: network }\nprompt: hi\n").contains("preflight"));
        assert!(err("trigger: manual\npreflight: \"echo {{pr.url}}\"\nprompt: hi\n").contains("without {{variables}}"));

        // Action: a message to an existing session, typed.
        assert_eq!(parse("trigger: manual\naction: { session: abc }\nprompt: hi\n").unwrap().action, Action::Session { id: "abc".into() });
        assert_eq!(parse("trigger: { github: pr_review }\naction: project_session\nprompt: hi\n").unwrap().action, Action::ProjectSession);
        assert!(err("trigger: manual\naction: project_session\nprompt: hi\n").contains("needs a github trigger"));
        assert!(err("trigger: manual\naction: email\nprompt: hi\n").contains("not known"));
        assert!(err("trigger: manual\naction: { session: abc }\nrun: ls\n").contains("only applies to a `prompt` step"));
        assert!(err("trigger: manual\naction: { session: abc }\nedits: true\nprompt: hi\n").contains("that session's rules"));
        assert!(err("trigger: manual\naction: { session: abc }\npreflight: test -f x\nprompt: hi\n").contains("that session's rules"));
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
