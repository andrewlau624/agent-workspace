//! One read-only, budgeted, headless model call for reviews, PR analysis, wiki pages and test
//! plans. A thin request builder over the automations' `AgentRunner`; nothing is run here.
use crate::workflows::runner::{ADD_DIRS_ENV, EPHEMERAL_ENV};
use crate::workflows::types::PermissionMode;
use crate::workflows::{AgentOutcome, AgentRequest, AgentRunner};
use anyhow::{Context, Result};
use cockpit_core::types::Harness;
use serde::de::DeserializeOwned;
use std::path::Path;
use std::time::Duration;

/// Tools a read-only run may use. With `dontAsk` everything else is refused without a prompt.
pub const READ_TOOLS: &[&str] = &["Read", "Grep", "Glob"];
const WRITE_TOOLS: &[&str] = &["Bash", "Edit", "Write", "NotebookEdit", "WebFetch", "WebSearch", "Task"];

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
        env: vec![(EPHEMERAL_ENV.to_owned(), "1".to_owned())],
        resume: false,
        max_cost: Some(ask.max_cost),
        json_schema: ask.schema.map(str::to_owned),
        allowed_tools: READ_TOOLS.iter().map(|t| (*t).to_owned()).collect(),
        disallowed_tools: WRITE_TOOLS.iter().map(|t| (*t).to_owned()).collect(),
    }
}

/// Runs the call; a failed or over-budget run is an error that names the cause.
pub fn call(runner: &dyn AgentRunner, ask: &Ask) -> Result<AgentOutcome> {
    call_in(runner, ask, &[])
}

/// Like `call`, with more folders the run may read besides `ask.cwd`.
pub fn call_in(runner: &dyn AgentRunner, ask: &Ask, dirs: &[std::path::PathBuf]) -> Result<AgentOutcome> {
    let mut request = request(ask);
    if !dirs.is_empty() {
        request.env.push((ADD_DIRS_ENV.to_owned(), dirs.iter().map(|d| d.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n")));
    }
    let out = runner.run(&request)?;
    if out.budget_exceeded {
        anyhow::bail!("the model call stopped at its ${:.2} budget (spent ${:.2})", ask.max_cost, out.cost_usd);
    }
    if !out.success {
        anyhow::bail!("{}", out.error.clone().unwrap_or_else(|| "the model call failed".to_owned()));
    }
    Ok(out)
}

/// Runs the call and reads its structured answer as `T`. Returns the cost with it.
pub fn call_json<T: DeserializeOwned>(runner: &dyn AgentRunner, ask: &Ask) -> Result<(T, f64)> {
    call_json_in(runner, ask, &[])
}

/// Like `call_json`, with more folders the run may read besides `ask.cwd`.
pub fn call_json_in<T: DeserializeOwned>(runner: &dyn AgentRunner, ask: &Ask, dirs: &[std::path::PathBuf]) -> Result<(T, f64)> {
    let out = call_in(runner, ask, dirs)?;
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
