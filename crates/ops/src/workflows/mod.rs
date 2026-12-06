//! Workflows: YAML files that run a headless agent (or a shell command) on a trigger.
pub mod runner;
pub mod service;
pub mod store;
pub mod types;

pub use runner::{CliAgentRunner, FakeAgentRunner};
pub use service::WorkflowService;
pub use types::{AgentOutcome, AgentRequest, AgentRunner, Checkin, RunStatus, Step, TickReport, Workflow, WorkflowRun, WorkspaceMode};
