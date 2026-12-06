//! Reads Claude Code session transcripts (`~/.claude/projects/<project>/<session>.jsonl` and
//! `<session>/subagents/agent-*.jsonl`). The format is internal and changes between releases,
//! so every field is optional and unknown line types are skipped.
//!
//! The parsing approach is ported from microsoft/AI-Engineering-Coach `src/core/parser-claude.ts`
//! and `parser-claude-responses.ts` (MIT, https://github.com/microsoft/AI-Engineering-Coach):
//! - a skill call is an assistant `tool_use` block named `Skill` with `input.skill`;
//! - Claude Code writes one line per content block and repeats `message.usage` on each, so
//!   usage is counted once per `message.id` (the largest value seen for each field);
//! - subagent work lives in `<session>/subagents/*.jsonl` and rolls up into the parent session;
//! - `isMeta`, compact summaries and non-human `origin` lines are not user prompts.
use anyhow::{Context, Result};
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Tokens {
    pub fn total(&self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolFault {
    Failure,
    Denied,
    Interrupted,
}

/// One thing that happened, in file order.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A prompt the user typed. `slash` is `(command, args)` when it was a `/command`.
    Prompt { uuid: String, ts: String, text: String, slash: Option<(String, String)> },
    /// The user pressed escape.
    Interrupt { uuid: String, ts: String },
    AssistantText { ts: String, text: String },
    ToolUse { id: String, ts: String, name: String, input: Value, model: Option<String> },
    ToolResult { id: String, ts: String, fault: Option<ToolFault>, text: String },
}

#[derive(Debug, Clone, Default)]
pub struct Transcript {
    /// From the lines' `sessionId`. A resumed session repeats its parent's lines, so callers
    /// that know the file name use that instead.
    pub session_id: String,
    pub is_subagent: bool,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    pub title: Option<String>,
    /// The model that answered most often.
    pub model: Option<String>,
    pub tokens: Tokens,
    pub pr_urls: Vec<String>,
    pub first_ts: Option<String>,
    pub last_ts: Option<String>,
    pub items: Vec<Item>,
    /// Lines that were not JSON objects.
    pub bad_lines: usize,
}

/// Text kept per item; transcripts hold whole files and command outputs.
const ITEM_TEXT_MAX: usize = 4000;

/// `2026-10-25T02:02:18.827Z` → the database's second-precision UTC form.
pub fn norm_ts(ts: &str) -> Option<String> {
    let t = chrono::DateTime::parse_from_rfc3339(ts).ok()?;
    Some(t.with_timezone(&chrono::Utc).to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

fn tag(text: &str, name: &str) -> Option<String> {
    let open = format!("<{name}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&format!("</{name}>"))? + start;
    Some(text[start..end].trim().to_owned())
}

/// Harness-written user lines that are not something the user typed.
fn is_harness_text(text: &str) -> bool {
    const PREFIXES: &[&str] = &["<task-notification>", "<local-command-", "<system-reminder>", "<bash-", "<user-memory-input>", "Caveat: The messages below"];
    PREFIXES.iter().any(|p| text.starts_with(p))
}

fn block_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn denial_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)permission (for|to) .{0,80}(denied|not been granted)|was denied|denied by|doesn't want to proceed|tool use was rejected|requested permissions").unwrap())
}

/// Classifies the text of a failed tool result.
pub fn classify_fault(text: &str) -> ToolFault {
    let head: String = text.chars().take(400).collect();
    if head.contains("interrupted by user") {
        ToolFault::Interrupted
    } else if denial_re().is_match(&head) {
        ToolFault::Denied
    } else {
        ToolFault::Failure
    }
}

fn count(usage: &Value, key: &str) -> u64 {
    usage.get(key).and_then(Value::as_u64).unwrap_or(0)
}

/// `is_subagent`: the file is not a session's own transcript (it sits in `<session>/subagents/`).
pub fn parse_file(path: &Path, is_subagent: bool) -> Result<Transcript> {
    let file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    parse_lines(BufReader::new(file), is_subagent)
}

pub fn parse_lines(reader: impl BufRead, is_subagent: bool) -> Result<Transcript> {
    let mut t = Transcript { is_subagent, ..Default::default() };
    let mut usage_by_id: HashMap<String, Tokens> = HashMap::new();
    let mut anonymous = Tokens::default();
    let mut models: HashMap<String, u32> = HashMap::new();

    for line in reader.split(b'\n') {
        let line = line?;
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let Some(v) = serde_json::from_slice::<Value>(&line).ok().filter(Value::is_object) else {
            t.bad_lines += 1;
            continue;
        };
        let text = |k: &str| v.get(k).and_then(Value::as_str);
        let kind = text("type").unwrap_or_default();
        if t.session_id.is_empty() {
            if let Some(id) = text("sessionId") {
                t.session_id = id.to_owned();
            }
        }
        match kind {
            "pr-link" => {
                if let Some(url) = text("prUrl") {
                    if !t.pr_urls.iter().any(|u| u == url) {
                        t.pr_urls.push(url.to_owned());
                    }
                }
                continue;
            }
            "ai-title" | "custom-title" => {
                if let Some(title) = text("aiTitle").or(text("customTitle")) {
                    t.title = Some(title.to_owned());
                }
                continue;
            }
            "user" | "assistant" => {}
            _ => continue,
        }
        let ts = text("timestamp").and_then(norm_ts).unwrap_or_default();
        if !ts.is_empty() {
            t.first_ts.get_or_insert_with(|| ts.clone());
            t.last_ts = Some(ts.clone());
        }
        if let Some(cwd) = text("cwd") {
            t.cwd = Some(cwd.to_owned());
        }
        if let Some(branch) = text("gitBranch").filter(|b| !b.is_empty() && *b != "HEAD") {
            t.branch = Some(branch.to_owned());
        }
        let uuid = text("uuid").unwrap_or_default().to_owned();
        let Some(message) = v.get("message") else { continue };
        let content = message.get("content").cloned().unwrap_or(Value::Null);

        if kind == "assistant" {
            let model = message.get("model").and_then(Value::as_str).filter(|m| !m.starts_with('<')).map(str::to_owned);
            if let Some(m) = &model {
                *models.entry(m.clone()).or_default() += 1;
            }
            if let Some(usage) = message.get("usage").filter(|u| u.is_object()) {
                let seen = Tokens {
                    input: count(usage, "input_tokens"),
                    output: count(usage, "output_tokens"),
                    cache_read: count(usage, "cache_read_input_tokens"),
                    cache_write: count(usage, "cache_creation_input_tokens"),
                };
                match message.get("id").and_then(Value::as_str) {
                    Some(id) => {
                        let e = usage_by_id.entry(id.to_owned()).or_default();
                        *e = Tokens {
                            input: e.input.max(seen.input),
                            output: e.output.max(seen.output),
                            cache_read: e.cache_read.max(seen.cache_read),
                            cache_write: e.cache_write.max(seen.cache_write),
                        };
                    }
                    None => {
                        anonymous.input += seen.input;
                        anonymous.output += seen.output;
                        anonymous.cache_read += seen.cache_read;
                        anonymous.cache_write += seen.cache_write;
                    }
                }
            }
            for block in content.as_array().into_iter().flatten() {
                match block.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let body = block.get("text").and_then(Value::as_str).unwrap_or_default().trim();
                        if !body.is_empty() {
                            t.items.push(Item::AssistantText { ts: ts.clone(), text: crate::model::clip(body, ITEM_TEXT_MAX) });
                        }
                    }
                    Some("tool_use") => {
                        let (Some(id), Some(name)) = (block.get("id").and_then(Value::as_str), block.get("name").and_then(Value::as_str)) else { continue };
                        t.items.push(Item::ToolUse { id: id.to_owned(), ts: ts.clone(), name: name.to_owned(), input: block.get("input").cloned().unwrap_or(Value::Null), model: model.clone() });
                    }
                    _ => {}
                }
            }
            continue;
        }

        // User lines: tool results first, then anything typed.
        let mut typed = String::new();
        match &content {
            Value::String(s) => typed = s.clone(),
            Value::Array(blocks) => {
                for block in blocks {
                    match block.get("type").and_then(Value::as_str) {
                        Some("tool_result") => {
                            let Some(id) = block.get("tool_use_id").and_then(Value::as_str) else { continue };
                            let body = block_text(block.get("content").unwrap_or(&Value::Null));
                            let failed = block.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                            t.items.push(Item::ToolResult { id: id.to_owned(), ts: ts.clone(), fault: failed.then(|| classify_fault(&body)), text: crate::model::clip(&body, 300) });
                        }
                        Some("text") => {
                            if let Some(s) = block.get("text").and_then(Value::as_str) {
                                typed.push_str(s);
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        let typed = typed.trim();
        if typed.is_empty() || is_subagent {
            continue;
        }
        if typed.starts_with("[Request interrupted by user") {
            t.items.push(Item::Interrupt { uuid, ts });
            continue;
        }
        let meta = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        let non_human = v.get("origin").and_then(|o| o.get("kind")).and_then(Value::as_str).is_some_and(|k| k != "human");
        if meta("isMeta") || meta("isCompactSummary") || meta("isSidechain") || non_human {
            continue;
        }
        if let Some(command) = tag(typed, "command-name") {
            let args = tag(typed, "command-args").unwrap_or_default();
            let name = command.trim_start_matches('/').to_owned();
            let shown = crate::model::clip(format!("/{name} {args}").trim(), ITEM_TEXT_MAX);
            t.items.push(Item::Prompt { uuid, ts, text: shown, slash: Some((name, args)) });
        } else if !is_harness_text(typed) {
            t.items.push(Item::Prompt { uuid, ts, text: crate::model::clip(typed, ITEM_TEXT_MAX), slash: None });
        }
    }

    t.tokens = usage_by_id.values().fold(anonymous, |a, b| Tokens {
        input: a.input + b.input,
        output: a.output + b.output,
        cache_read: a.cache_read + b.cache_read,
        cache_write: a.cache_write + b.cache_write,
    });
    t.model = models.into_iter().max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0))).map(|(m, _)| m);
    Ok(t)
}

/// All `.jsonl` files under a projects directory, at any depth.
pub fn find_files(root: &Path) -> Vec<std::path::PathBuf> {
    let mut out = vec![];
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(ft) if ft.is_dir() => stack.push(path),
                Ok(ft) if ft.is_file() && path.extension().is_some_and(|e| e == "jsonl") => out.push(path),
                _ => {}
            }
        }
    }
    out.sort();
    out
}

#[cfg(test)]
pub mod fixtures {
    /// A real-shaped session: a model-invoked skill, a correction, a failed Bash, an interrupt,
    /// a slash command, a PR link, and usage repeated across the lines of one response.
    pub const SESSION: &str = r#"{"type":"permission-mode","permissionMode":"default","sessionId":"sess-1"}
{"parentUuid":null,"isSidechain":false,"type":"user","message":{"role":"user","content":"please review my diff with codex"},"uuid":"u1","timestamp":"2026-12-01T10:00:00.100Z","origin":{"kind":"human"},"cwd":"/work/app","sessionId":"sess-1","gitBranch":"feat/x"}
{"type":"assistant","message":{"model":"claude-opus-5-5","id":"msg_1","role":"assistant","content":[{"type":"text","text":"I'll use the codex skill."}],"usage":{"input_tokens":10,"cache_creation_input_tokens":100,"cache_read_input_tokens":1000,"output_tokens":5}},"uuid":"a1","timestamp":"2026-12-01T10:00:02.000Z","sessionId":"sess-1"}
{"type":"assistant","message":{"model":"claude-opus-5-5","id":"msg_1","role":"assistant","content":[{"type":"tool_use","id":"toolu_skill1","name":"Skill","input":{"skill":"codex","args":"review"}}],"usage":{"input_tokens":10,"cache_creation_input_tokens":100,"cache_read_input_tokens":1000,"output_tokens":50}},"uuid":"a2","timestamp":"2026-12-01T10:00:03.000Z","sessionId":"sess-1"}
{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_skill1","content":"Launching skill: codex"}]},"uuid":"u2","timestamp":"2026-12-01T10:00:04.500Z","toolUseResult":{"success":true,"commandName":"codex"},"sessionId":"sess-1"}
{"type":"user","isMeta":true,"message":{"role":"user","content":[{"type":"text","text":"Base directory for this skill: /x/codex\n\n# Codex"}]},"uuid":"u3","timestamp":"2026-12-01T10:00:04.600Z","sessionId":"sess-1"}
{"type":"assistant","message":{"model":"claude-opus-5-5","id":"msg_2","role":"assistant","content":[{"type":"tool_use","id":"toolu_bash1","name":"Bash","input":{"command":"codex review","description":"Run codex review"}}],"usage":{"input_tokens":3,"cache_read_input_tokens":1100,"output_tokens":20}},"uuid":"a3","timestamp":"2026-12-01T10:00:06.000Z","sessionId":"sess-1"}
{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_bash1","content":"Exit code 1\ncodex: not logged in","is_error":true}]},"uuid":"u4","timestamp":"2026-12-01T10:00:07.000Z","sessionId":"sess-1"}
not json at all
{"type":"user","message":{"role":"user","content":"no, that's wrong - I said review only the staged files"},"uuid":"u5","timestamp":"2026-12-01T10:01:00.000Z","origin":{"kind":"human"},"sessionId":"sess-1"}
{"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]},"uuid":"u6","timestamp":"2026-12-01T10:01:30.000Z","sessionId":"sess-1"}
{"type":"user","message":{"role":"user","content":"<command-message>fast-commit</command-message>\n<command-name>/fast-commit</command-name>\n<command-args>staged only</command-args>"},"uuid":"u7","timestamp":"2026-12-01T10:02:00.000Z","origin":{"kind":"human"},"sessionId":"sess-1"}
{"type":"user","message":{"role":"user","content":"<command-name>/clear</command-name>"},"uuid":"u8","timestamp":"2026-12-01T10:02:30.000Z","sessionId":"sess-1"}
{"type":"user","message":{"role":"user","content":"<task-notification>\n<task-id>x</task-id>"},"uuid":"u9","timestamp":"2026-12-01T10:02:40.000Z","sessionId":"sess-1"}
{"type":"assistant","message":{"model":"claude-opus-5-5","id":"msg_3","role":"assistant","content":[{"type":"text","text":"Committed the staged files and opened the PR."}],"usage":{"input_tokens":1,"output_tokens":9}},"uuid":"a4","timestamp":"2026-12-01T10:03:00.000Z","sessionId":"sess-1"}
{"type":"pr-link","sessionId":"sess-1","prNumber":7,"prUrl":"https://github.com/o/app/pull/7","prRepository":"o/app","timestamp":"2026-12-01T10:03:05.000Z"}
{"type":"ai-title","aiTitle":"Codex review of staged diff","sessionId":"sess-1"}
"#;

    pub const SUBAGENT: &str = r#"{"type":"user","isSidechain":true,"agentId":"a1","message":{"role":"user","content":"explore the repo"},"uuid":"s1","timestamp":"2026-12-01T10:00:10.000Z","sessionId":"sess-1"}
{"type":"assistant","isSidechain":true,"agentId":"a1","message":{"model":"claude-haiku-5","id":"msg_s1","role":"assistant","content":[{"type":"tool_use","id":"toolu_sub_skill","name":"Skill","input":{"skill":"research"}}],"usage":{"input_tokens":7,"output_tokens":70}},"uuid":"s2","timestamp":"2026-12-01T10:00:11.000Z","sessionId":"sess-1"}
"#;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_real_shaped_session() {
        let t = parse_lines(fixtures::SESSION.as_bytes(), false).unwrap();
        assert_eq!(t.session_id, "sess-1");
        assert_eq!(t.bad_lines, 1);
        assert_eq!((t.cwd.as_deref(), t.branch.as_deref()), (Some("/work/app"), Some("feat/x")));
        assert_eq!(t.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(t.title.as_deref(), Some("Codex review of staged diff"));
        assert_eq!(t.pr_urls, vec!["https://github.com/o/app/pull/7"]);
        // msg_1 is written twice and counted once, at its largest values.
        assert_eq!(t.tokens, Tokens { input: 14, output: 79, cache_read: 2100, cache_write: 100 });
        assert_eq!((t.first_ts.as_deref(), t.last_ts.as_deref()), (Some("2026-12-01T10:00:00Z"), Some("2026-12-01T10:03:00Z")));

        let prompts: Vec<&str> = t.items.iter().filter_map(|i| if let Item::Prompt { text, .. } = i { Some(text.as_str()) } else { None }).collect();
        assert_eq!(prompts, vec!["please review my diff with codex", "no, that's wrong - I said review only the staged files", "/fast-commit staged only", "/clear"]);
        assert!(t.items.iter().any(|i| matches!(i, Item::ToolUse { name, input, .. } if name == "Skill" && input["skill"] == "codex")));
        assert!(t.items.iter().any(|i| matches!(i, Item::ToolResult { id, fault: Some(ToolFault::Failure), .. } if id == "toolu_bash1")));
        assert!(t.items.iter().any(|i| matches!(i, Item::ToolResult { id, fault: None, .. } if id == "toolu_skill1")));
        assert_eq!(t.items.iter().filter(|i| matches!(i, Item::Interrupt { .. })).count(), 1);
    }

    #[test]
    fn subagent_lines_are_never_prompts() {
        let t = parse_lines(fixtures::SUBAGENT.as_bytes(), true).unwrap();
        assert!(t.items.iter().all(|i| !matches!(i, Item::Prompt { .. })));
        assert_eq!(t.tokens.total(), 77);
    }

    #[test]
    fn classifies_faults() {
        assert_eq!(classify_fault("Permission for this action was denied by the Claude Code auto mode classifier."), ToolFault::Denied);
        assert_eq!(classify_fault("The user doesn't want to proceed with this tool use."), ToolFault::Denied);
        assert_eq!(classify_fault("[Request interrupted by user for tool use]"), ToolFault::Interrupted);
        assert_eq!(classify_fault("Exit code 1"), ToolFault::Failure);
    }
}
