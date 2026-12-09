//! Distill: the one model wrapper of this crate. `claude -p --model <cheap> --output-format json`
//! on the user's subscription login, behind a trait so tests use a fake. Never called from a hook.
use crate::types::{Candidate, Distilled, HookSpec, Rule};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

/// Set on the child `claude` process so a `cockpit hook` fired inside it never captures the
/// distillation prompt as a user correction.
pub const CHILD_ENV: &str = "COCKPIT_LEARN_CHILD";

pub trait Distiller {
    /// Generalises one correction into a rule, or rejects it. `existing` are rules already in force.
    fn distill(&self, candidate: &Candidate, existing: &[Rule]) -> Result<Distilled>;
    /// Rewrites a SKILL.md so the listed corrections stop recurring (structural tier).
    fn rewrite_skill(&self, current: &str, corrections: &[String]) -> Result<String>;
    /// Turns a rule that prose failed to enforce into a hookify pattern (structural tier).
    fn draft_hook(&self, rule: &str, quotes: &[String]) -> Result<HookSpec>;
}

pub struct ClaudeDistiller {
    pub bin: String,
    pub model: String,
}

const DISTILL_PROMPT: &str = r#"You turn one correction a user gave a coding agent into a reusable rule for the agent, or reject it.

Verdict:
- "one_off": a fix for this one situation, a question, a new task, or not a critique at all. Most short corrections are one-offs.
- "already_covered": an existing rule below already says this. Set covered_by to that rule's id.
- "accept": a preference, convention or prohibition that should hold in future sessions.

When you accept:
- rule: one imperative sentence, at most 25 words. Generalise the situation but keep concrete names (tools, files, commands).
- why: one line with the reason. example: one short concrete example of following the rule.
- kind: code_style (how code is written) | explanation_style (how the agent writes or explains) | project_convention (holds only in this repo) | workflow (how the agent works: steps, tools, checks) | never_do (a prohibition).
- scope: "project" if it only makes sense in this repo, else "global".
- confidence: 0.3 tentative (vague, said once) | 0.5 clear single correction | 0.7 explicit always/never | 0.9 emphatic or repeated.
- steps: only when the user describes a procedure of 3 or more steps to repeat; otherwise [].
- hook: only for never_do, and only when a regex over a Bash command line (event "bash") or over edited file text (event "file") reliably detects the violation; otherwise null. action is "warn" or "block".
- contradicts: the id of an existing rule that this correction reverses, else null.
When you reject, give reason in a few words and leave the other fields null.

A correction with source="measured" is not the user's words: it is behaviour the app measured in the session
(the agent output shows the measured calls). Judge the pattern, not the wording: accept it when the measured
behaviour cost the user time in a way a rule would prevent next time, as a workflow rule.
"#;

fn distill_schema() -> Value {
    let nullable = |t: &str| json!({"type": [t, "null"]});
    json!({
        "type": "object",
        "properties": {
            "verdict": {"type": "string", "enum": ["accept", "one_off", "already_covered"]},
            "rule": nullable("string"), "why": nullable("string"), "example": nullable("string"),
            "kind": {"type": ["string", "null"], "enum": ["code_style", "explanation_style", "project_convention", "workflow", "never_do", null]},
            "scope": {"type": ["string", "null"], "enum": ["project", "global", null]},
            "confidence": nullable("number"),
            "steps": {"type": "array", "items": {"type": "string"}},
            "hook": {"type": ["object", "null"], "properties": {"event": {"type": "string", "enum": ["bash", "file"]}, "pattern": {"type": "string"}, "action": {"type": "string", "enum": ["warn", "block"]}}, "required": ["event", "pattern", "action"]},
            "covered_by": nullable("string"), "contradicts": nullable("string"), "reason": nullable("string")
        },
        "required": ["verdict"]
    })
}

impl ClaudeDistiller {
    /// One structured-output call. Flags checked against `claude -p --help` (2.x): tools, slash
    /// commands, MCP and all settings sources (so the user's hooks) are off; nothing is persisted.
    fn call(&self, prompt: &str, schema: &Value) -> Result<Value> {
        let mut child = Command::new(&self.bin)
            .args(["-p", "--model", &self.model, "--output-format", "json", "--json-schema", &schema.to_string()])
            .args(["--no-session-persistence", "--tools", "", "--disable-slash-commands", "--strict-mcp-config", "--setting-sources", ""])
            .env(CHILD_ENV, "1")
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("start `{}` (is Claude Code installed and on PATH?)", self.bin))?;
        child.stdin.take().context("claude stdin")?.write_all(prompt.as_bytes())?;
        let out = child.wait_with_output()?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let excerpt = |s: &str| s.chars().take(600).collect::<String>();
        let reply: Value = serde_json::from_str(stdout.trim()).with_context(|| {
            format!("`{} -p` exited {} without JSON. stdout: {} stderr: {}", self.bin, out.status, excerpt(&stdout), excerpt(&String::from_utf8_lossy(&out.stderr)))
        })?;
        if !out.status.success() || reply.get("is_error").and_then(Value::as_bool) == Some(true) {
            bail!("`{} -p` failed ({}): {}", self.bin, out.status, excerpt(&reply.get("result").map(Value::to_string).unwrap_or_else(|| stdout.to_string())));
        }
        reply.get("structured_output").filter(|v| v.is_object()).cloned().with_context(|| format!("claude reply has no structured_output: {}", excerpt(&stdout)))
    }
}

impl Distiller for ClaudeDistiller {
    fn distill(&self, c: &Candidate, existing: &[Rule]) -> Result<Distilled> {
        let rules: String = existing.iter().map(|r| format!("[{}] {}\n", r.id, r.draft.rule)).collect();
        let prompt = format!(
            "{DISTILL_PROMPT}\n<existing_rules>\n{rules}</existing_rules>\n\n<agent_output_being_corrected>\n{}\n</agent_output_being_corrected>\n\n<correction source=\"{}\">\n{}\n</correction>\n",
            c.evidence, c.source, c.quote
        );
        let out = self.call(&prompt, &distill_schema())?;
        serde_json::from_value(out.clone()).with_context(|| format!("distiller output does not match the schema: {out}"))
    }

    fn rewrite_skill(&self, current: &str, corrections: &[String]) -> Result<String> {
        let list: String = corrections.iter().map(|q| format!("- {q}\n")).collect();
        // "Preserve concrete detail" is the ACE rule that still applies inside a rewrite (spec §7).
        let prompt = format!(
            "Rewrite this SKILL.md so an agent following it would not draw the corrections listed below. Keep the YAML frontmatter keys and the skill name. Preserve every concrete detail (commands, paths, numbers, examples); do not compress it into generic advice. Return the full new file in `skill_md`.\n\n<corrections>\n{list}</corrections>\n\n<skill_md>\n{current}\n</skill_md>\n"
        );
        let out = self.call(&prompt, &json!({"type": "object", "properties": {"skill_md": {"type": "string"}}, "required": ["skill_md"]}))?;
        let text = out.get("skill_md").and_then(Value::as_str).context("no skill_md in reply")?;
        ensure!(text.trim_start().starts_with("---"), "rewritten skill lost its frontmatter");
        Ok(text.to_owned())
    }

    fn draft_hook(&self, rule: &str, quotes: &[String]) -> Result<HookSpec> {
        let list: String = quotes.iter().map(|q| format!("- {q}\n")).collect();
        let prompt = format!(
            "A coding agent keeps breaking this rule although it is written down:\n{rule}\n\nUser corrections:\n{list}\nWrite a hookify rule that detects the violation: event \"bash\" (regex over the Bash command line) or \"file\" (regex over edited file text), a Python regex `pattern`, and action \"warn\" or \"block\". Prefer a narrow pattern over a broad one.\n"
        );
        let schema = json!({"type": "object", "properties": {"event": {"type": "string", "enum": ["bash", "file"]}, "pattern": {"type": "string"}, "action": {"type": "string", "enum": ["warn", "block"]}}, "required": ["event", "pattern", "action"]});
        let out = self.call(&prompt, &schema)?;
        serde_json::from_value(out.clone()).with_context(|| format!("hook draft does not match the schema: {out}"))
    }
}
