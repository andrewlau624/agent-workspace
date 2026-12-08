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
/// `COCKPIT_RUN_ID` tells the server this is a headless run: `request_decision` then parks the
/// question (returns at once) instead of blocking the process until someone answers.
pub fn mcp_config(cockpit: &std::path::Path, run_id: &str, session_id: &str) -> String {
    serde_json::json!({ "mcpServers": { MCP_SERVER: {
        "command": cockpit.to_string_lossy(),
        "args": MCP_ARGS,
        "env": { "COCKPIT_HOME": cockpit_core::paths::home().to_string_lossy(), "COCKPIT_ORIGIN": "workflow", "COCKPIT_RUN_ID": run_id, "COCKPIT_SESSION_ID": session_id },
    } } })
    .to_string()
}

/// Put this in `AgentRequest::env` (any value) and the Claude Code run saves no session file.
pub const EPHEMERAL_ENV: &str = "COCKPIT_EPHEMERAL";
/// Put this in `AgentRequest::env` with folders separated by newlines and the Claude Code run may
/// also read them (`--add-dir`).
pub const ADD_DIRS_ENV: &str = "COCKPIT_ADD_DIRS";

/// Runs agents through their command-line programs, on the user's own logins.
#[derive(Default)]
pub struct CliAgentRunner;

impl CliAgentRunner {
    /// `claude -p` flags were checked against Claude Code 2.1.337 (`claude -p --help`) and one live
    /// run each. The reply is one JSON object with `result`, `is_error`, `subtype`, `session_id`,
    /// `total_cost_usd`, `num_turns`, `duration_ms` and, with `--json-schema`, `structured_output`.
    /// Seen live: a run that passes `--max-budget-usd` ends with `subtype: error_max_budget_usd`,
    /// `is_error: true` and exit code 0 (the turn in flight is finished first, so the cap can be
    /// overshot by one turn); with `--resume`, `total_cost_usd` is the session's total so far, not
    /// this call's, and the budget is compared against that total.
    fn claude(&self, req: &AgentRequest) -> Result<AgentOutcome> {
        let mut cmd = Command::new("claude");
        // The prompt goes in on stdin: as an argument, a prompt starting with `-` is read as a flag.
        cmd.args(["-p", "--output-format", "json", if req.resume { "--resume" } else { "--session-id" }, &req.session_id, "--permission-mode", req.permission_mode.claude_flag()]);
        if let Some(model) = &req.model {
            cmd.args(["--model", model]);
        }
        if let Some(max) = req.max_cost {
            cmd.args(["--max-budget-usd", &format!("{max:.2}")]);
        }
        if let Some(schema) = &req.json_schema {
            cmd.args(["--json-schema", schema]);
        }
        let mut allowed = req.allowed_tools.clone();
        if let Some(config) = &req.mcp_config {
            cmd.args(["--mcp-config", config]);
            allowed.push(format!("mcp__{MCP_SERVER}"));
        }
        if !allowed.is_empty() {
            cmd.arg("--allowedTools").args(&allowed);
        }
        if !req.disallowed_tools.is_empty() {
            cmd.arg("--disallowedTools").args(&req.disallowed_tools);
        }
        // One-off runs (reviews, wiki pages) ask for no transcript on disk.
        if req.env.iter().any(|(k, _)| k == EPHEMERAL_ENV) {
            cmd.arg("--no-session-persistence");
        }
        for (_, dirs) in req.env.iter().filter(|(k, _)| k == ADD_DIRS_ENV) {
            for dir in dirs.lines().filter(|d| !d.trim().is_empty()) {
                cmd.args(["--add-dir", dir]);
            }
        }
        cmd.current_dir(&req.cwd).envs(req.env.iter().cloned());
        let out = exec::run_with_input(&mut cmd, Some(&req.prompt), Some(req.timeout))?;
        let fail = |output: String, error: String| AgentOutcome { success: false, session_id: Some(req.session_id.clone()), output, error: Some(error), ..Default::default() };
        if out.timed_out {
            return Ok(fail(out.stdout, format!("timed out after {}s", req.timeout.as_secs())));
        }
        let Ok(reply) = serde_json::from_str::<serde_json::Value>(out.stdout.trim()) else {
            let detail = if out.stderr.trim().is_empty() { exec::tail(&out.stdout, 500) } else { exec::tail(&out.stderr, 500) };
            return Ok(fail(out.stdout.clone(), format!("claude exited {:?} without a JSON result: {}", out.code, detail.trim())));
        };
        Ok(claude_outcome(&reply, out.success(), &req.session_id))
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
        Ok(AgentOutcome { success: error.is_none(), session_id, output: out.stdout, error, ..Default::default() })
    }
}

/// What `claude -p --output-format json` answered (`reply`, the SDK's result message), as an outcome.
fn claude_outcome(reply: &serde_json::Value, exited_ok: bool, session_id: &str) -> AgentOutcome {
    let failed = reply["is_error"].as_bool().unwrap_or(false) || !exited_ok;
    let subtype = reply["subtype"].as_str().unwrap_or("unknown");
    let output = reply["result"].as_str().unwrap_or_default().to_owned();
    let detail = reply["errors"].as_array().map(|e| e.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join("; ")).filter(|d| !d.is_empty()).unwrap_or_else(|| exec::tail(&output, 500));
    AgentOutcome {
        success: !failed,
        session_id: reply["session_id"].as_str().map(str::to_owned).or_else(|| Some(session_id.to_owned())),
        error: failed.then(|| format!("claude reported an error ({subtype}): {detail}")),
        output,
        cost_usd: reply["total_cost_usd"].as_f64().unwrap_or(0.0),
        turns: reply["num_turns"].as_u64().unwrap_or(0) as u32,
        structured: reply.get("structured_output").filter(|v| v.is_object()).cloned(),
        budget_exceeded: subtype == "error_max_budget_usd",
        // The HTTP status of the API error that ended the run (`SDKResultMessage.api_error_status`).
        rate_limited: failed && reply["api_error_status"].as_u64() == Some(429),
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
    /// What the "agent" does to the world on each call (edit a file, file a decision).
    #[allow(clippy::type_complexity)]
    pub effect: Mutex<Option<Box<dyn Fn(&AgentRequest) + Send + Sync>>>,
}

impl FakeAgentRunner {
    /// A successful reply carrying the structured outcome.
    pub fn said(outcome: &str, summary: &str) -> Result<AgentOutcome, String> {
        Ok(AgentOutcome { success: true, output: summary.to_owned(), structured: Some(serde_json::json!({ "outcome": outcome, "summary": summary })), ..Default::default() })
    }
}

impl AgentRunner for FakeAgentRunner {
    fn run(&self, req: &AgentRequest) -> Result<AgentOutcome> {
        self.requests.lock().expect("fake runner lock").push(req.clone());
        if let Some(effect) = self.effect.lock().expect("fake runner lock").as_ref() {
            effect(req);
        }
        let mut outcomes = self.outcomes.lock().expect("fake runner lock");
        match if outcomes.is_empty() { None } else { Some(outcomes.remove(0)) } {
            None => Ok(AgentOutcome { success: true, session_id: Some(req.session_id.clone()), output: "ok".into(), structured: Some(serde_json::json!({ "outcome": "done", "summary": "ok" })), ..Default::default() }),
            Some(Ok(outcome)) => Ok(AgentOutcome { session_id: outcome.session_id.clone().or_else(|| Some(req.session_id.clone())), ..outcome }),
            Some(Err(message)) => anyhow::bail!(message),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_429_from_the_api_is_a_rate_limit_and_other_failures_are_not() {
        let limited = claude_outcome(&json!({ "type": "result", "subtype": "success", "is_error": true, "api_error_status": 429, "result": "", "session_id": "s1", "num_turns": 1 }), true, "s0");
        assert_eq!((limited.success, limited.rate_limited, limited.session_id.as_deref()), (false, true, Some("s1")));
        let overloaded = claude_outcome(&json!({ "subtype": "success", "is_error": true, "api_error_status": 529 }), true, "s0");
        assert_eq!((overloaded.success, overloaded.rate_limited), (false, false));
        let done = claude_outcome(&json!({ "subtype": "success", "is_error": false, "api_error_status": null, "result": "ok", "total_cost_usd": 0.5 }), true, "s0");
        assert_eq!((done.success, done.rate_limited, done.session_id.as_deref(), done.cost_usd), (true, false, Some("s0"), 0.5));
    }
}
