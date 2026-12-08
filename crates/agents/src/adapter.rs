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
