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
        // `claude --resume` of a conversation it does not have prints a plain-text line and exits: no JSON to read. The
        // conversation is a transcript file under the project folder of the working directory, so look for that instead.
        if req.resume && !claude_transcript(&req.cwd, &req.session_id).is_file() {
            let error = format!("no Claude Code conversation {} for {}", req.session_id, req.cwd.display());
            return Ok(AgentOutcome { success: false, session_id: Some(req.session_id.clone()), error: Some(error), conversation_missing: true, ..Default::default() });
        }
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
        if req.ephemeral {
            cmd.arg("--no-session-persistence");
        }
        for dir in &req.additional_dirs {
            cmd.arg("--add-dir").arg(dir);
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
        let program = cockpit_core::env::find_program(&["opencode", "opencode2"], &extra).context("the opencode CLI was not found on PATH or in ~/.opencode/bin")?;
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

/// Where Claude Code keeps a conversation: `<projects>/<cwd with every non-alphanumeric char as '-'>/<id>.jsonl`, the
/// projects folder being `$COCKPIT_CLAUDE_PROJECTS` or `~/.claude/projects` (`cockpit_agents` reads the same place).
fn claude_transcript(cwd: &std::path::Path, session_id: &str) -> std::path::PathBuf {
    let root = std::env::var_os("COCKPIT_CLAUDE_PROJECTS").map(std::path::PathBuf::from).unwrap_or_else(|| dirs::home_dir().expect("no home directory").join(".claude").join("projects"));
    let cwd = std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    let slug: String = cwd.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    root.join(slug).join(format!("{session_id}.jsonl"))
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
        conversation_missing: false,
    }
}

impl CliAgentRunner {
    /// `codex exec --json` flags were checked against codex-cli 0.142.5 (`codex exec --help`,
    /// `codex exec resume --help`) and one live run (2026-12-08, not logged in, so it failed with
    /// `turn.failed`). The output is JSON lines: `thread.started {thread_id}`, `turn.started`,
    /// `item.started|updated|completed {item}`, `turn.completed {usage}`, `turn.failed {error}` and
    /// `error {message}` (retries, also seen live). The thread id is Codex's own, not
    /// `req.session_id`; a resumed run continues `req.session_id`. Codex reports no cost and has no
    /// tool allow-lists, so `max_cost`, `allowed_tools` and `disallowed_tools` do not apply.
    /// `resume` takes neither `-s` nor `-C`, so the sandbox is set as config and the folder as cwd.
    fn codex(&self, req: &AgentRequest) -> Result<AgentOutcome> {
        let program = match std::env::var_os("COCKPIT_CODEX_BIN") {
            Some(bin) => PathBuf::from(bin),
            None => cockpit_core::env::find_program(&["codex"], &[PathBuf::from(CODEX_APP_DIR)]).context("the codex CLI was not found on PATH or in Codex.app")?,
        };
        let mut cmd = Command::new(program);
        cmd.arg("exec");
        if req.resume {
            cmd.args(["resume", &req.session_id]);
        }
        cmd.args(["--json", "--skip-git-repo-check"]);
        match req.permission_mode {
            PermissionMode::BypassPermissions => drop(cmd.arg("--dangerously-bypass-approvals-and-sandbox")),
            mode => drop(cmd.args(["-c", &format!("sandbox_mode=\"{}\"", if mode == PermissionMode::Plan { "read-only" } else { "workspace-write" })])),
        }
        if let Some(model) = &req.model {
            cmd.args(["-m", model]);
        }
        for (key, value) in req.mcp_config.as_deref().map(codex_mcp_overrides).transpose()?.unwrap_or_default() {
            cmd.args(["-c", &format!("{key}={value}")]);
        }
        // One-off runs (reviews, wiki pages) ask for no thread on disk.
        if req.ephemeral {
            cmd.arg("--ephemeral");
        }
        if !req.resume {
            for dir in &req.additional_dirs {
                cmd.arg("--add-dir").arg(dir);
            }
        }
        let schema_file = req.json_schema.as_ref().map(|schema| -> Result<PathBuf> {
            let path = std::env::temp_dir().join(format!("cockpit-schema-{}.json", uuid::Uuid::new_v4()));
            std::fs::write(&path, schema).with_context(|| format!("write {}", path.display()))?;
            Ok(path)
        });
        let schema_file = schema_file.transpose()?;
        if let Some(path) = &schema_file {
            cmd.arg("--output-schema").arg(path);
        }
        // `-` reads the prompt from stdin: as an argument, a prompt starting with `-` is read as a flag.
        cmd.arg("-").current_dir(&req.cwd).envs(req.env.iter().cloned());
        let out = exec::run_with_input(&mut cmd, Some(&req.prompt), Some(req.timeout));
        if let Some(path) = &schema_file {
            std::fs::remove_file(path).with_context(|| format!("remove {}", path.display()))?;
        }
        let out = out?;
        let mut outcome = codex_outcome(&out.stdout, req.json_schema.is_some());
        if outcome.session_id.is_none() && req.resume {
            outcome.session_id = Some(req.session_id.clone());
        }
        if out.timed_out {
            outcome.success = false;
            outcome.error = Some(format!("timed out after {}s", req.timeout.as_secs()));
        } else if !out.success() && outcome.error.is_none() {
            outcome.success = false;
            outcome.error = Some(format!("codex exited {:?}: {}", out.code, exec::tail(out.stderr.trim(), 500)));
        }
        Ok(outcome)
    }
}

/// Where Codex.app keeps its bundled CLI.
const CODEX_APP_DIR: &str = "/Applications/Codex.app/Contents/Resources";

/// `--mcp-config` JSON (`{"mcpServers": {name: {command, args, env}}}`) as `codex -c` overrides
/// (`mcp_servers.<name>=<TOML inline table>`), which add to the servers in the user's config.
fn codex_mcp_overrides(config: &str) -> Result<Vec<(String, String)>> {
    let config: serde_json::Value = serde_json::from_str(config).context("MCP config JSON")?;
    let servers = config.get("mcpServers").and_then(serde_json::Value::as_object).cloned().unwrap_or_default();
    servers
        .into_iter()
        .map(|(name, server)| {
            let value = toml::Value::try_from(&server).with_context(|| format!("MCP server {name} as TOML"))?;
            Ok((format!("mcp_servers.{name}"), value.to_string()))
        })
        .collect()
}

/// `codex exec --json` output → the outcome. The last agent message is the output (and, with a
/// schema, the structured answer); `turn.failed` is the error.
fn codex_outcome(stdout: &str, structured: bool) -> AgentOutcome {
    let mut outcome = AgentOutcome { success: true, ..Default::default() };
    let mut last_error: Option<String> = None;
    for event in stdout.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l.trim()).ok()) {
        let text = |pointer: &str| event.pointer(pointer).and_then(serde_json::Value::as_str).map(str::to_owned);
        match event["type"].as_str().unwrap_or_default() {
            "thread.started" => outcome.session_id = text("/thread_id"),
            "item.completed" if event.pointer("/item/type").and_then(serde_json::Value::as_str) == Some("agent_message") => outcome.output = text("/item/text").unwrap_or_default(),
            "turn.completed" => outcome.turns += 1,
            "turn.failed" => {
                outcome.success = false;
                outcome.error = Some(format!("codex reported an error: {}", text("/error/message").unwrap_or_else(|| "the turn failed".into())));
            }
            "error" => last_error = text("/message"),
            _ => {}
        }
    }
    if outcome.success && outcome.turns == 0 {
        outcome.success = false;
        outcome.error = Some(format!("codex finished no turn{}", last_error.map(|e| format!(": {e}")).unwrap_or_default()));
    }
    if structured {
        outcome.structured = serde_json::from_str::<serde_json::Value>(outcome.output.trim()).ok().filter(serde_json::Value::is_object);
    }
    outcome
}

impl AgentRunner for CliAgentRunner {
    fn run(&self, req: &AgentRequest) -> Result<AgentOutcome> {
        match req.harness {
            Harness::ClaudeCode => self.claude(req),
            Harness::Opencode => self.opencode(req),
            Harness::Codex => self.codex(req),
        }
    }
}

#[cfg(test)]
mod codex_tests {
    use super::*;

    #[test]
    fn a_failed_run_reports_codex_error_and_its_thread() {
        // Captured live from codex-cli 0.142.5 on 2026-12-08 (no login; URLs and ids shortened).
        let stdout = r#"{"type":"thread.started","thread_id":"01a25614-2b9e-7cd2-a6e8-4e0b17a6a8b1"}
{"type":"turn.started"}
{"type":"error","message":"Reconnecting... 1/5 (unexpected status 401 Unauthorized)"}
{"type":"turn.failed","error":{"message":"unexpected status 401 Unauthorized: {\"detail\":\"Unauthorized\"}"}}"#;
        let outcome = codex_outcome(stdout, true);
        assert!(!outcome.success);
        assert_eq!(outcome.session_id.as_deref(), Some("01a25614-2b9e-7cd2-a6e8-4e0b17a6a8b1"));
        assert_eq!(outcome.error.as_deref(), Some(r#"codex reported an error: unexpected status 401 Unauthorized: {"detail":"Unauthorized"}"#));
    }

    #[test]
    fn a_finished_run_gives_the_last_message_and_its_structured_outcome() {
        // The success events follow `codex exec --json`'s documented shape; not captured live (no login).
        let stdout = r#"{"type":"thread.started","thread_id":"t1"}
{"type":"turn.started"}
{"type":"item.completed","item":{"id":"item_0","type":"reasoning","text":"thinking"}}
{"type":"item.completed","item":{"id":"item_1","type":"command_execution","command":"ls","aggregated_output":"a","exit_code":0,"status":"completed"}}
{"type":"item.completed","item":{"id":"item_2","type":"agent_message","text":"{\"outcome\":\"done\",\"summary\":\"Fixed it\"}"}}
{"type":"turn.completed","usage":{"input_tokens":10,"cached_input_tokens":0,"output_tokens":5}}"#;
        let outcome = codex_outcome(stdout, true);
        assert!(outcome.success && outcome.error.is_none());
        assert_eq!((outcome.session_id.as_deref(), outcome.turns), (Some("t1"), 1));
        assert_eq!(outcome.structured, Some(serde_json::json!({"outcome": "done", "summary": "Fixed it"})));
        assert!(!codex_outcome(r#"{"type":"thread.started","thread_id":"t1"}"#, false).success, "no finished turn is no success");
    }

    #[test]
    fn mcp_config_becomes_toml_overrides() {
        let config = mcp_config(std::path::Path::new("/bin/cockpit"), "run1", "s1");
        let overrides = codex_mcp_overrides(&config).unwrap();
        assert_eq!(overrides.len(), 1);
        let (key, value) = &overrides[0];
        assert_eq!(key, "mcp_servers.cockpit");
        let parsed: toml::Table = toml::from_str(&format!("x = {value}")).unwrap();
        assert_eq!(parsed["x"]["command"].as_str(), Some("/bin/cockpit"));
        assert_eq!(parsed["x"]["env"]["COCKPIT_RUN_ID"].as_str(), Some("run1"));
        assert!(!value.contains('\n'), "one line, for one -c argument: {value}");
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
