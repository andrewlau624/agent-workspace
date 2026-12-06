use super::types::{AgentOutcome, AgentRequest, AgentRunner, PermissionMode};
use crate::exec;
use anyhow::{Context, Result};
use cockpit_core::types::Harness;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;

/// MCP server name the agent sees; its tools are `mcp__cockpit__request_decision` and `mcp__cockpit__notify`.
pub const MCP_SERVER: &str = "cockpit";
/// Arguments that make the `cockpit` binary serve MCP over stdio (owned by the agents crate).
pub const MCP_ARGS: &[&str] = &["mcp"];

/// The `cockpit` binary agents should launch as their MCP server: `$COCKPIT_BIN`, else this
/// process if it is `cockpit`, else the one on PATH.
pub fn cockpit_bin() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("COCKPIT_BIN") {
        return Some(PathBuf::from(explicit));
    }
    let me = std::env::current_exe().ok().filter(|p| p.file_stem().is_some_and(|s| s == "cockpit"));
    me.or_else(|| exec::find_program(&["cockpit"], &[]))
}

/// `--mcp-config` JSON attaching the cockpit MCP server, bound to the same `$COCKPIT_HOME`.
pub fn mcp_config(cockpit: &std::path::Path) -> String {
    serde_json::json!({ "mcpServers": { MCP_SERVER: {
        "command": cockpit.to_string_lossy(),
        "args": MCP_ARGS,
        "env": { "COCKPIT_HOME": cockpit_core::paths::home().to_string_lossy(), "COCKPIT_ORIGIN": "workflow" },
    } } })
    .to_string()
}

/// Runs agents through their command-line programs, on the user's own logins.
#[derive(Default)]
pub struct CliAgentRunner;

impl CliAgentRunner {
    /// `claude -p` flags were checked against Claude Code 2.1.337 (`claude --help`).
    fn claude(&self, req: &AgentRequest) -> Result<AgentOutcome> {
        let mut cmd = Command::new("claude");
        // The prompt goes in on stdin: as an argument, a prompt starting with `-` is read as a flag.
        cmd.args(["-p", "--output-format", "json", "--session-id", &req.session_id, "--permission-mode", req.permission_mode.claude_flag()]);
        if let Some(model) = &req.model {
            cmd.args(["--model", model]);
        }
        if let Some(config) = &req.mcp_config {
            cmd.args(["--mcp-config", config, "--allowedTools", &format!("mcp__{MCP_SERVER}")]);
        }
        cmd.current_dir(&req.cwd).envs(req.env.iter().cloned());
        let out = exec::run_with_input(&mut cmd, Some(&req.prompt), Some(req.timeout))?;
        if out.timed_out {
            return Ok(AgentOutcome { success: false, session_id: Some(req.session_id.clone()), output: out.stdout, error: Some(format!("timed out after {}s", req.timeout.as_secs())) });
        }
        // One JSON object: { result, is_error, session_id, ... }.
        let Ok(reply) = serde_json::from_str::<serde_json::Value>(out.stdout.trim()) else {
            let detail = if out.stderr.trim().is_empty() { exec::tail(&out.stdout, 500) } else { exec::tail(&out.stderr, 500) };
            return Ok(AgentOutcome { success: false, session_id: Some(req.session_id.clone()), output: out.stdout, error: Some(format!("claude exited {:?} without a JSON result: {}", out.code, detail.trim())) });
        };
        let failed = reply["is_error"].as_bool().unwrap_or(false) || !out.success();
        let output = reply["result"].as_str().unwrap_or_default().to_owned();
        Ok(AgentOutcome {
            success: !failed,
            session_id: reply["session_id"].as_str().map(str::to_owned).or_else(|| Some(req.session_id.clone())),
            error: failed.then(|| format!("claude reported an error ({}): {}", reply["subtype"].as_str().unwrap_or("unknown"), exec::tail(&output, 500))),
            output,
        })
    }

    /// `opencode run` flags were read from `opencode2 run --help` (v0.0.0-beta-19425); the JSON
    /// event format is not parsed beyond finding a session id. OpenCode takes MCP servers from
    /// its own config, so the cockpit server must be registered there rather than per run.
    fn opencode(&self, req: &AgentRequest) -> Result<AgentOutcome> {
        let extra = dirs::home_dir().map(|h| h.join(".opencode/bin")).into_iter().collect::<Vec<_>>();
        let program = exec::find_program(&["opencode", "opencode2"], &extra).context("the opencode CLI was not found on PATH or in ~/.opencode/bin")?;
        let mut cmd = Command::new(program);
        cmd.args(["run", "--format", "json"]);
        if let Some(model) = &req.model {
            cmd.args(["--model", model]);
        }
        if req.permission_mode != PermissionMode::Plan {
            cmd.arg("--auto");
        }
        // `--` ends the flags, so a prompt starting with `-` stays a message.
        cmd.arg("--").arg(&req.prompt).current_dir(&req.cwd).envs(req.env.iter().cloned());
        let out = exec::run(&mut cmd, Some(req.timeout))?;
        let session_id = regex::Regex::new(r#""sessionID"\s*:\s*"([^"]+)""#).expect("static regex").captures(&out.stdout).map(|c| c[1].to_owned());
        let error = match (out.timed_out, out.success()) {
            (true, _) => Some(format!("timed out after {}s", req.timeout.as_secs())),
            (_, false) => Some(format!("opencode exited {:?}: {}", out.code, exec::tail(out.stderr.trim(), 500))),
            _ => None,
        };
        Ok(AgentOutcome { success: error.is_none(), session_id, output: out.stdout, error })
    }
}

impl AgentRunner for CliAgentRunner {
    fn run(&self, req: &AgentRequest) -> Result<AgentOutcome> {
        match req.harness {
            Harness::ClaudeCode => self.claude(req),
            Harness::Opencode => self.opencode(req),
        }
    }
}

/// Records requests and answers from a script (default: success with output "ok").
#[derive(Default)]
pub struct FakeAgentRunner {
    pub requests: Mutex<Vec<AgentRequest>>,
    pub outcomes: Mutex<Vec<Result<AgentOutcome, String>>>,
}

impl AgentRunner for FakeAgentRunner {
    fn run(&self, req: &AgentRequest) -> Result<AgentOutcome> {
        self.requests.lock().expect("fake runner lock").push(req.clone());
        let mut outcomes = self.outcomes.lock().expect("fake runner lock");
        match if outcomes.is_empty() { None } else { Some(outcomes.remove(0)) } {
            None => Ok(AgentOutcome { success: true, session_id: Some(req.session_id.clone()), output: "ok".into(), error: None }),
            Some(Ok(outcome)) => Ok(outcome),
            Some(Err(message)) => anyhow::bail!(message),
        }
    }
}
