//! Workflows ("automations" in the UI): YAML files that run a headless agent, a shell command or
//! a two-pass review on a trigger, with guards around the run (read-only by default, budget,
//! verify, parking on questions) and an app-owned publish step.
pub mod host;
pub mod library;
pub mod publish;
pub mod review;
pub mod runner;
pub mod service;
pub mod store;
pub mod types;

pub use host::WorkflowHost;
pub use library::{Automation, EnableOptions, Proposal};
pub use publish::{FakePrHost, GhPrHost, PrHost};
pub use runner::{CliAgentRunner, FakeAgentRunner};
pub use service::{load_dir, Job, WorkflowService};
pub use types::{Action, AgentOutcome, AgentRequest, AgentRunner, AutomationEvent, Autonomy, Checkin, CostSeries, EventOutcome, EventReason, EventSource, FailureKind, Preflight, Published, RunOutcome, RunStage, RunStatus, Step, TickReport, Workflow, WorkflowRun, WorkspaceMode};
