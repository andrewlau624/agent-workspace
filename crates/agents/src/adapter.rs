//! The one seam between the app and a harness (spec §3.1).
use crate::types::{AgentEvent, Message, Reply, RequestId, SessionId, SessionSummary, StartOpts};
use anyhow::Result;
use async_trait::async_trait;
use cockpit_core::types::Harness;
use futures::stream::BoxStream;
use std::path::Path;

#[async_trait]
pub trait AgentAdapter: Send + Sync {
    fn harness(&self) -> Harness;
    /// Which `StartOpts` fields this harness honours. `AgentService::start` refuses options it would drop.
    fn capabilities(&self) -> Capabilities;
    /// Sessions for one directory, or all of them. Most recently updated first.
    async fn list_sessions(&self, dir: Option<&Path>) -> Result<Vec<SessionSummary>>;
    async fn messages(&self, id: &SessionId) -> Result<Vec<Message>>;
    /// Live events for sessions this adapter drives. No replay: call `messages` to catch up.
    fn subscribe(&self) -> BoxStream<'static, AgentEvent>;
    async fn start(&self, dir: &Path, prompt: &str, opts: StartOpts) -> Result<SessionId>;
    async fn send(&self, id: &SessionId, text: &str) -> Result<()>;
    /// Makes an existing session drivable again (reopens it) without sending anything.
    async fn resume(&self, id: &SessionId) -> Result<()>;
    async fn fork(&self, id: &SessionId) -> Result<SessionId>;
    async fn interrupt(&self, id: &SessionId) -> Result<()>;
    /// Answers a pending permission or question.
    async fn reply(&self, req: &RequestId, reply: Reply) -> Result<()>;
    /// Gives an existing session MCP servers (the `StartOpts::mcp_servers` shape) in `dir`, for a
    /// harness that keeps them outside the session (OpenCode: per folder, until its server
    /// restarts). Without `replace`, a server that is already connected is left alone. Harnesses
    /// that take MCP servers only at start ignore this.
    async fn attach_mcp(&self, _id: &SessionId, _dir: &Path, _servers: &serde_json::Value, _replace: bool) -> Result<()> {
        Ok(())
    }
}

/// The `StartOpts` fields a harness can honour. A field that is set but not honoured fails the
/// start (`refuse`), so nothing the user, a profile or a project asked for is dropped silently.
/// `model`, `context`, `mcp_servers`, `connectors_off` and `origin` every harness takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    /// The OS sandbox that keeps the session's folders unwritable.
    pub read_only: bool,
    pub permission_mode: bool,
    /// `tools`, `allowed_tools` and `disallowed_tools`.
    pub tool_lists: bool,
    pub additional_dirs: bool,
    /// A per-session process environment. Not honouring it is allowed: the only environment the
    /// launcher sets is the project's ids (`COCKPIT_WORK_ITEM_*`), which the cockpit MCP server of a
    /// harness without it finds from the session's row instead (OpenCode: by folder).
    pub env: bool,
    pub effort: bool,
    /// `thinking_off`.
    pub thinking: bool,
    pub attachments: bool,
    /// Without it the launcher puts the text ahead of the first prompt instead.
    pub append_system_prompt: bool,
    /// `agents`: the agent profiles as subagents its own Agent tool can pick. Without it the
    /// launcher gives none (profiles are still reached through `spawn_session`).
    pub subagents: bool,
    /// Commands can run in the background and wake the session when they exit: the launcher tells the
    /// session to wait that way instead of holding its turn (`launch::WAITING_GUIDANCE`).
    pub background_tasks: bool,
}

impl Capabilities {
    pub const ALL: Capabilities = Capabilities { read_only: true, permission_mode: true, tool_lists: true, additional_dirs: true, env: true, effort: true, thinking: true, attachments: true, append_system_prompt: true, subagents: true, background_tasks: true };

    /// Fails naming every set field of `opts` this harness would not honour.
    pub fn refuse(&self, harness: Harness, opts: &StartOpts) -> Result<()> {
        let dropped: Vec<&str> = [
            (opts.read_only && !self.read_only, "read-only"),
            (opts.permission_mode.is_some() && !self.permission_mode, "a permission mode"),
            ((opts.tools.is_some() || !opts.allowed_tools.is_empty() || !opts.disallowed_tools.is_empty()) && !self.tool_lists, "allowed or removed tools"),
            (!opts.additional_dirs.is_empty() && !self.additional_dirs, "more folders"),
            (opts.effort.is_some() && !self.effort, "an effort level"),
            (opts.thinking_off && !self.thinking, "thinking off"),
            (!opts.attachments.is_empty() && !self.attachments, "attachments"),
            (opts.append_system_prompt.is_some() && !self.append_system_prompt, "appended instructions"),
            (opts.agents.as_ref().is_some_and(|a| !a.is_empty()) && !self.subagents, "subagents"),
        ]
        .into_iter()
        .filter_map(|(dropped, what)| dropped.then_some(what))
        .collect();
        anyhow::ensure!(dropped.is_empty(), "{harness} cannot honour {} for this session; start it in Claude Code or without them", dropped.join(", "));
        Ok(())
    }
}
