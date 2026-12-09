//! One read-only, budgeted, headless model call for reviews, PR analysis, wiki pages and test
//! plans. A thin request builder over the automations' `AgentRunner`; nothing is run here.
use crate::workflows::types::PermissionMode;
use crate::workflows::{AgentOutcome, AgentRequest, AgentRunner};
use anyhow::{Context, Result};
use cockpit_core::tools::{self, BEYOND_READS, READ_ONLY};
use cockpit_core::types::Harness;
use serde::de::DeserializeOwned;
use std::path::Path;
use std::time::Duration;

/// Set on every `claude -p` the app runs for its own model calls. That run fires the user's
/// Claude Code hooks like any session; the hook sees this and records nothing, so the run is
/// not listed as the user's chat.
pub const INTERNAL_ENV: &str = "COCKPIT_INTERNAL";

/// The environment of an internal model call (see `INTERNAL_ENV`).
pub fn internal_env() -> Vec<(String, String)> {
    vec![(INTERNAL_ENV.to_owned(), "1".to_owned())]
}

pub struct Ask<'a> {
    pub prompt: String,
    pub cwd: &'a Path,
    pub model: &'a str,
    pub max_cost: f64,
    pub schema: Option<&'a str>,
    pub timeout: Duration,
}

pub fn request(ask: &Ask) -> AgentRequest {
    AgentRequest {
        harness: Harness::ClaudeCode,
        model: Some(ask.model.to_owned()),
        prompt: ask.prompt.clone(),
        cwd: ask.cwd.to_path_buf(),
        session_id: uuid::Uuid::new_v4().to_string(),
        mcp_config: None,
        permission_mode: PermissionMode::DontAsk,
        timeout: ask.timeout,
        env: internal_env(),
        resume: false,
        max_cost: Some(ask.max_cost),
        json_schema: ask.schema.map(str::to_owned),
        // A read-only run: with `dontAsk` everything not allowed is refused without a prompt.
        allowed_tools: tools::names(READ_ONLY),
        disallowed_tools: tools::names(BEYOND_READS),
        additional_dirs: vec![],
        ephemeral: true,
    }
}

/// Runs the call; a failed or over-budget run is an error that names the cause.
pub fn call(runner: &dyn AgentRunner, ask: &Ask) -> Result<AgentOutcome> {
    call_in(runner, ask, &[])
}

/// Like `call`, with more folders the run may read besides `ask.cwd`.
pub fn call_in(runner: &dyn AgentRunner, ask: &Ask, dirs: &[std::path::PathBuf]) -> Result<AgentOutcome> {
    run(runner, &AgentRequest { additional_dirs: dirs.to_vec(), ..request(ask) })
}

/// Runs a request built by `request` (and adjusted, e.g. by `no_tools`); a failed or over-budget
/// run is an error that names the cause.
pub fn run(runner: &dyn AgentRunner, request: &AgentRequest) -> Result<AgentOutcome> {
    let out = runner.run(request)?;
    if out.budget_exceeded {
        anyhow::bail!("the model call stopped at its ${:.2} budget (spent ${:.2})", request.max_cost.unwrap_or_default(), out.cost_usd);
    }
    if !out.success {
        anyhow::bail!("{}", out.error.clone().unwrap_or_else(|| "the model call failed".to_owned()));
    }
    Ok(out)
}

/// The request with no tool at all: the model answers from its prompt in one turn, which keeps a
/// cheap call quick (a model given read tools may explore for minutes first).
pub fn no_tools(mut request: AgentRequest) -> AgentRequest {
    request.allowed_tools.clear();
    request.disallowed_tools.extend(tools::names(READ_ONLY));
    request
}

/// Runs a prepared request and reads its structured answer as `T`. Returns the cost with it.
pub fn run_json<T: DeserializeOwned>(runner: &dyn AgentRunner, request: &AgentRequest) -> Result<(T, f64)> {
    parse_json(run(runner, request)?)
}

/// Runs the call and reads its structured answer as `T`. Returns the cost with it.
pub fn call_json<T: DeserializeOwned>(runner: &dyn AgentRunner, ask: &Ask) -> Result<(T, f64)> {
    call_json_in(runner, ask, &[])
}

/// Like `call_json`, with more folders the run may read besides `ask.cwd`.
pub fn call_json_in<T: DeserializeOwned>(runner: &dyn AgentRunner, ask: &Ask, dirs: &[std::path::PathBuf]) -> Result<(T, f64)> {
    parse_json(call_in(runner, ask, dirs)?)
}

fn parse_json<T: DeserializeOwned>(out: AgentOutcome) -> Result<(T, f64)> {
    let value = match out.structured {
        Some(v) => v,
        // A harness without structured output: the answer may still be JSON text.
        None => serde_json::from_str(strip_fence(&out.output)).context("the model returned no structured answer")?,
    };
    Ok((serde_json::from_value(value).context("the model's answer does not match the schema")?, out.cost_usd))
}

fn strip_fence(text: &str) -> &str {
    let t = text.trim();
    let t = t.strip_prefix("```json").or_else(|| t.strip_prefix("```")).unwrap_or(t);
    t.strip_suffix("```").unwrap_or(t).trim()
}

/// At most `max` characters of `text`, and whether it was cut.
pub fn clip(text: &str, max: usize) -> (String, bool) {
    let cut = text.chars().count() > max;
    (text.chars().take(max).collect(), cut)
}
