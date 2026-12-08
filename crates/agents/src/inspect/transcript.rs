//! A raw reader of Claude Code transcripts for the inspector. `claude::transcript` parses what is
//! shown as conversation; this one collects what the session loaded and spent. It never fails on a
//! record: Claude Code adds record kinds with every release, and anything unknown is skipped.
use super::types::{Compaction, HookRun, LoadedFile, ModelUsage, NameCount, SkillInvocation, SubagentRun, TokenCounts, ToolCount, ToolFailure, TurnUsage};
use crate::claude::transcript::truncate;
use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Bookkeeping records that start a line with `{"type":"<kind>"` and are read; every other such
/// record (API request logs, file history, queue operations: most of a transcript's bytes) is
/// skipped without being parsed.
const KEPT_BOOKKEEPING: &[&str] = &["cost-state", "tools-used", "permission-mode"];
/// At most this many hook runs and tool failures are kept (the most recent ones).
pub const MAX_LISTED: usize = 200;
const PROMPT_CHARS: usize = 140;
const SNIPPET_CHARS: usize = 400;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct McpSeen {
    /// The name as Claude Code shows it, when a record carried it.
    pub display: Option<String>,
    pub status: Option<String>,
    pub tools: u32,
}

/// Everything the inspector takes from one transcript.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TranscriptFacts {
    pub model: Option<String>,
    pub claude_code_version: Option<String>,
    /// The Agent SDK's spelling, e.g. `acceptEdits`.
    pub permission_mode: Option<String>,
    /// Each time a prompt was sent under another mode than the one before: (when, the SDK's spelling), oldest first.
    pub mode_changes: Vec<(Option<String>, String)>,
    pub effort: Option<String>,
    /// Usage of the latest main-thread response: what is in the context window now.
    pub latest: Option<TokenCounts>,
    pub turns: Vec<TurnUsage>,
    pub totals: TokenCounts,
    pub responses: usize,
    pub by_model: Vec<ModelUsage>,
    pub duration_ms: Option<u64>,
    pub cost_usd: Option<f64>,
    pub compactions: Vec<Compaction>,
    pub memory_files: Vec<LoadedFile>,
    pub system_prompt_bytes: Option<u64>,
    /// The size of the tool definitions sent to the model (name, description, schema), when the transcript records them.
    pub system_tools_bytes: Option<u64>,
    pub skills_available: Vec<String>,
    pub skills_invoked: Vec<SkillInvocation>,
    /// Keyed by the server name as it appears in tool names (`mcp__<key>__tool`).
    pub mcp: BTreeMap<String, McpSeen>,
    pub subagents: Vec<SubagentRun>,
    pub agents_available: Vec<String>,
    pub hooks: Vec<HookRun>,
    pub hooks_total: usize,
    pub tools_used: Vec<String>,
    pub by_tool: Vec<ToolCount>,
    pub failures: Vec<ToolFailure>,
    pub automatic_decisions: Vec<NameCount>,
    /// Text sizes in the context since the last compaction, for estimates.
    pub skills_listing_bytes: u64,
    pub mcp_instructions_bytes: u64,
    pub tool_definition_bytes: u64,
    pub message_bytes: u64,
    pub tool_result_bytes: u64,
    /// Records that were read (not skipped).
    pub records: usize,
}

#[derive(Clone)]
struct Response {
    turn: Option<usize>,
    model: Option<String>,
    tokens: TokenCounts,
}

#[derive(Clone, Default)]
struct Scan {
    facts: TranscriptFacts,
    /// message id → its usage; a response is written once per content block with the same usage.
    responses: HashMap<String, Response>,
    order: Vec<String>,
    tool_names: HashMap<String, String>,
    tools: BTreeMap<String, (u64, u64)>,
    decisions: BTreeMap<String, u64>,
    model_costs: HashMap<String, f64>,
    turn_durations: HashMap<usize, u64>,
    /// Turns that are a local slash command (`/model`, also written when the model is switched
    /// through the SDK) and its output: no prompt of yours unless the model answered it.
    local_commands: Vec<usize>,
    listing_durations: u64,
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn num(v: &Value, key: &str) -> Option<u64> {
    v.get(key).and_then(Value::as_u64)
}

/// The size of a value's text: a string's length, the sum over an array or object.
fn text_bytes(v: &Value) -> u64 {
    match v {
        Value::String(s) => s.len() as u64,
        Value::Array(items) => items.iter().map(text_bytes).sum(),
        Value::Object(fields) => fields.values().map(text_bytes).sum(),
        _ => 0,
    }
}

fn joined_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().filter_map(|i| i.as_str().map(str::to_owned).or_else(|| text(i, "text"))).collect();
            (!parts.is_empty()).then(|| parts.join("\n"))
        }
        _ => None,
    }
}

fn one_line(s: &str, max: usize) -> String {
    truncate(&s.split_whitespace().collect::<Vec<_>>().join(" "), max)
}

/// A slash command is stored as tagged markup; a turn is named by what was typed: `/explain <args>`.
pub(crate) fn as_typed(prompt: &str) -> String {
    let tag = |name: &str| {
        let (open, close) = (format!("<{name}>"), format!("</{name}>"));
        let start = prompt.find(&open)? + open.len();
        Some(prompt[start..start + prompt[start..].find(&close)?].trim())
    };
    match tag("command-name") {
        Some(name) => format!("{name} {}", tag("command-args").unwrap_or_default()).trim().to_owned(),
        None => prompt.to_owned(),
    }
}

/// `{input_tokens, output_tokens, cache_read_input_tokens, cache_creation_input_tokens}` → counts.
/// Some responses carry zeros at the top and the real numbers in `iterations`: the last one is used.
pub(crate) fn token_counts(usage: &Value) -> Option<TokenCounts> {
    let read = |u: &Value| TokenCounts {
        input_tokens: num(u, "input_tokens").unwrap_or(0),
        output_tokens: num(u, "output_tokens").unwrap_or(0),
        cache_read_tokens: num(u, "cache_read_input_tokens").unwrap_or(0),
        cache_write_tokens: num(u, "cache_creation_input_tokens").unwrap_or(0),
    };
    if !usage.is_object() {
        return None;
    }
    let top = read(usage);
    if top.prompt_tokens() == 0 {
        if let Some(last) = usage.get("iterations").and_then(Value::as_array).and_then(|i| i.last()) {
            return Some(read(last));
        }
    }
    Some(top)
}

/// `mcp__server__tool` → `server`.
fn mcp_server_of(tool: &str) -> Option<&str> {
    let rest = tool.strip_prefix("mcp__")?;
    rest.split_once("__").map(|(server, _)| server)
}

/// The key a server's display name has in tool names: every char outside `[A-Za-z0-9_-]` is `_`.
pub(crate) fn mcp_key(display: &str) -> String {
    display.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect()
}

impl Scan {
    fn line(&mut self, line: &str) {
        if let Some(rest) = line.strip_prefix("{\"type\":\"") {
            let kind = rest.split('"').next().unwrap_or_default();
            if !KEPT_BOOKKEEPING.contains(&kind) {
                return;
            }
        }
        let Ok(record) = serde_json::from_str::<Value>(line) else { return };
        // Subagent chatter older versions wrote into the main file.
        if record.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            return;
        }
        self.facts.records += 1;
        if let Some(version) = text(&record, "version") {
            self.facts.claude_code_version = Some(version);
        }
        let at = text(&record, "timestamp");
        match record.get("type").and_then(Value::as_str).unwrap_or_default() {
            "assistant" => self.assistant(&record, at),
            "user" => self.user(&record, at),
            "system" => self.system(&record, at),
            "attachment" => self.attachment(record.get("attachment").unwrap_or(&Value::Null), at),
            "cost-state" => {
                self.facts.cost_usd = record.get("totalCostUSD").and_then(Value::as_f64).or(self.facts.cost_usd);
                self.facts.duration_ms = num(&record, "totalDuration").or(self.facts.duration_ms);
                for (model, usage) in record.get("modelUsage").and_then(Value::as_object).into_iter().flatten() {
                    if let Some(cost) = usage.get("costUSD").and_then(Value::as_f64) {
                        self.model_costs.insert(model.clone(), cost);
                    }
                }
            }
            "tools-used" => {
                for tool in record.get("tools").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                    push_unique(&mut self.facts.tools_used, tool);
                }
            }
            "permission-mode" => self.facts.permission_mode = text(&record, "permissionMode").or(self.facts.permission_mode.take()),
            _ => {}
        }
    }

    fn assistant(&mut self, record: &Value, at: Option<String>) {
        let Some(message) = record.get("message") else { return };
        if let Some(effort) = text(record, "effort") {
            self.facts.effort = Some(effort);
        }
        let model = text(message, "model").filter(|m| m != "<synthetic>");
        if let (Some(model), Some(tokens)) = (&model, message.get("usage").and_then(token_counts)) {
            self.facts.model = Some(model.clone());
            self.facts.latest = Some(tokens.clone());
            let id = text(message, "id").or_else(|| text(record, "uuid")).unwrap_or_else(|| format!("#{}", self.order.len()));
            if !self.responses.contains_key(&id) {
                self.order.push(id.clone());
            }
            self.responses.insert(id, Response { turn: self.facts.turns.len().checked_sub(1), model: Some(model.clone()), tokens });
        }
        for block in message.get("content").and_then(Value::as_array).into_iter().flatten() {
            match block.get("type").and_then(Value::as_str) {
                Some("tool_use") => {
                    let (Some(id), Some(name)) = (text(block, "id"), text(block, "name")) else { continue };
                    let input = block.get("input").unwrap_or(&Value::Null);
                    self.facts.message_bytes += text_bytes(input);
                    self.tools.entry(name.clone()).or_default().0 += 1;
                    if let Some(server) = mcp_server_of(&name) {
                        self.facts.mcp.entry(server.to_owned()).or_default();
                    }
                    match name.as_str() {
                        "Agent" | "Task" => self.facts.subagents.push(SubagentRun {
                            tool_use_id: id.clone(),
                            agent_type: text(input, "subagent_type"),
                            description: text(input, "description"),
                            at: at.clone(),
                            tokens: None,
                            responses: None,
                            model: None,
                        }),
                        "Skill" => {
                            if let Some(skill) = text(input, "skill").or_else(|| text(input, "command")) {
                                self.facts.skills_invoked.push(SkillInvocation { name: skill, at: at.clone(), via: "tool".into() });
                            }
                        }
                        _ => {}
                    }
                    self.tool_names.insert(id, name);
                }
                Some("text") => self.facts.message_bytes += block.get("text").map(text_bytes).unwrap_or(0),
                _ => {}
            }
        }
    }

    fn user(&mut self, record: &Value, at: Option<String>) {
        let flag = |k: &str| record.get(k).and_then(Value::as_bool).unwrap_or(false);
        if let Some(mode) = text(record, "permissionMode") {
            if self.facts.mode_changes.last().map(|(_, last)| last) != Some(&mode) {
                self.facts.mode_changes.push((at.clone(), mode.clone()));
            }
            self.facts.permission_mode = Some(mode);
        }
        if let Some(decision) = record.get("permissionDecision").filter(|d| d.is_object()) {
            let part = |k: &str| decision.get(k).and_then(Value::as_str).unwrap_or("unknown").to_owned();
            let reason = text(decision, "reasonType").map(|r| format!("/{r}")).unwrap_or_default();
            *self.decisions.entry(format!("{}/{}{reason}", part("decision"), part("source"))).or_default() += 1;
        }
        let content = record.pointer("/message/content").unwrap_or(&Value::Null);
        let mut has_result = false;
        for block in content.as_array().into_iter().flatten() {
            if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                continue;
            }
            has_result = true;
            let result = block.get("content").unwrap_or(&Value::Null);
            self.facts.tool_result_bytes += text_bytes(result);
            if block.get("is_error").and_then(Value::as_bool) == Some(true) {
                let tool = text(block, "tool_use_id").and_then(|id| self.tool_names.get(&id).cloned()).unwrap_or_else(|| "unknown".into());
                self.tools.entry(tool.clone()).or_default().1 += 1;
                let error = joined_text(result).unwrap_or_default();
                self.facts.failures.push(ToolFailure { tool, at: at.clone(), error: one_line(&error, SNIPPET_CHARS) });
            }
        }
        if has_result {
            return;
        }
        let Some(prompt) = joined_text(content) else { return };
        self.facts.message_bytes += prompt.len() as u64;
        // Compaction summaries, hook feedback and other injected rows are context, not a prompt of yours.
        if flag("isCompactSummary") || flag("isMeta") || flag("hookText") {
            return;
        }
        if ["<command-name>", "<local-command-"].iter().any(|tag| prompt.trim_start().starts_with(tag)) {
            self.local_commands.push(self.facts.turns.len());
        }
        self.facts.turns.push(TurnUsage {
            index: self.facts.turns.len(),
            started_at: at,
            prompt: one_line(&as_typed(&prompt), PROMPT_CHARS),
            model: None,
            tokens: TokenCounts::default(),
            cache_hit_ratio: None,
            responses: 0,
            duration_ms: None,
        });
    }

    fn system(&mut self, record: &Value, at: Option<String>) {
        match record.get("subtype").and_then(Value::as_str).unwrap_or_default() {
            "compact_boundary" => {
                let meta = record.get("compactMetadata").or_else(|| record.get("compact_metadata")).unwrap_or(&Value::Null);
                let either = |a: &str, b: &str| num(meta, a).or_else(|| num(meta, b));
                self.facts.compactions.push(Compaction {
                    at,
                    trigger: text(meta, "trigger"),
                    pre_tokens: either("preTokens", "pre_tokens"),
                    post_tokens: either("postTokens", "post_tokens"),
                    duration_ms: either("durationMs", "duration_ms"),
                });
                // What was said before is no longer in the context; the summary that follows is.
                self.facts.message_bytes = 0;
                self.facts.tool_result_bytes = 0;
            }
            "turn_duration" => {
                if let (Some(turn), Some(ms)) = (self.facts.turns.len().checked_sub(1), num(record, "durationMs")) {
                    *self.turn_durations.entry(turn).or_default() += ms;
                    self.listing_durations += ms;
                }
            }
            "stop_hook_summary" => {
                let failed: Vec<u64> = record.get("failedHookErrorIndexes").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
                for (i, info) in record.get("hookInfos").and_then(Value::as_array).into_iter().flatten().enumerate() {
                    self.hook(HookRun {
                        event: "Stop".into(),
                        name: None,
                        command: text(info, "command"),
                        at: at.clone(),
                        outcome: if failed.contains(&(i as u64)) { "error" } else { "ran" }.into(),
                        exit_code: None,
                        duration_ms: num(info, "durationMs"),
                        injected: None,
                        injected_bytes: 0,
                    });
                }
            }
            _ => {}
        }
    }

    fn attachment(&mut self, a: &Value, at: Option<String>) {
        let kind = a.get("type").and_then(Value::as_str).unwrap_or_default();
        let names = |key: &str| a.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(|n| n.as_str().map(str::to_owned).or_else(|| text(n, "name"))).collect::<Vec<_>>();
        match kind {
            "instructions" => {
                for file in a.get("files").and_then(Value::as_array).into_iter().flatten() {
                    self.memory_file(file);
                }
            }
            "nested_memory" => match a.get("content").filter(|c| c.is_object()) {
                Some(file) => self.memory_file(file),
                None => self.memory_file(a),
            },
            "skill_listing" => {
                for name in names("names") {
                    push_unique(&mut self.facts.skills_available, &name);
                }
                self.facts.skills_listing_bytes += a.get("content").map(text_bytes).unwrap_or(0);
            }
            "invoked_skills" => {
                for name in names("skills") {
                    if !self.facts.skills_invoked.iter().any(|s| s.name == name) {
                        self.facts.skills_invoked.push(SkillInvocation { name, at: at.clone(), via: "loaded".into() });
                    }
                }
            }
            "skill_mention" => {
                if let Some(name) = text(a, "skillName") {
                    self.facts.skills_invoked.push(SkillInvocation { name, at, via: "mention".into() });
                }
            }
            "mcp_instructions_delta" => {
                for name in names("addedNames") {
                    let key = mcp_key(&name);
                    self.facts.mcp.entry(key).or_default().display = Some(name);
                }
                self.facts.mcp_instructions_bytes += a.get("addedBlocks").map(text_bytes).unwrap_or(0);
            }
            "deferred_tools_delta" => {
                for tool in names("addedNames") {
                    if let Some(server) = mcp_server_of(&tool) {
                        self.facts.mcp.entry(server.to_owned()).or_default().tools += 1;
                    }
                }
                for (key, status) in [("failedMcpServers", "failed"), ("pendingMcpServers", "pending"), ("needsAuthMcpServers", "needs-auth")] {
                    for name in names(key) {
                        let server = self.facts.mcp.entry(mcp_key(&name)).or_default();
                        server.display = Some(name);
                        server.status = Some(status.into());
                    }
                }
                self.facts.tool_definition_bytes += a.get("surfacedDefinitions").map(text_bytes).unwrap_or(0);
            }
            "deferred_tools_record" => self.facts.tool_definition_bytes += a.get("entries").map(text_bytes).unwrap_or(0),
            "agent_listing_delta" => {
                for name in names("addedTypes") {
                    push_unique(&mut self.facts.agents_available, &name);
                }
            }
            "prompt_snapshot" => {
                // Either may be absent or empty in a snapshot: the last one that carries text counts.
                if let Some(bytes) = a.get("systemPrompt").map(text_bytes).filter(|b| *b > 0) {
                    self.facts.system_prompt_bytes = Some(bytes);
                }
                if let Some(bytes) = a.get("tools").map(text_bytes).filter(|b| *b > 0) {
                    self.facts.system_tools_bytes = Some(bytes);
                }
            }
            _ if kind.starts_with("hook_") => {
                let blocking = a.get("blockingError").unwrap_or(&Value::Null);
                let injected = a.get("content").and_then(joined_text).or_else(|| text(blocking, "blockingError")).filter(|c| !c.is_empty());
                self.hook(HookRun {
                    event: text(a, "hookEvent").unwrap_or_else(|| "unknown".into()),
                    name: text(a, "hookName"),
                    command: text(a, "command").or_else(|| text(blocking, "command")),
                    at,
                    outcome: kind.trim_start_matches("hook_").to_owned(),
                    exit_code: a.get("exitCode").and_then(Value::as_i64),
                    duration_ms: num(a, "durationMs"),
                    injected_bytes: injected.as_ref().map(|c| c.len() as u64).unwrap_or(0),
                    injected: injected.map(|c| truncate(&c, SNIPPET_CHARS)),
                });
            }
            _ => {}
        }
    }

    fn memory_file(&mut self, file: &Value) {
        let Some(path) = text(file, "path") else { return };
        let loaded = LoadedFile { kind: text(file, "type"), bytes: file.get("content").map(text_bytes).unwrap_or(0), tokens: None, path };
        match self.facts.memory_files.iter_mut().find(|f| f.path == loaded.path) {
            Some(known) => *known = loaded,
            None => self.facts.memory_files.push(loaded),
        }
    }

    fn hook(&mut self, run: HookRun) {
        self.facts.hooks_total += 1;
        self.facts.hooks.push(run);
        if self.facts.hooks.len() > MAX_LISTED {
            self.facts.hooks.remove(0);
        }
    }

    fn finish(mut self) -> TranscriptFacts {
        let mut by_model: Vec<ModelUsage> = Vec::new();
        for id in &self.order {
            let response = &self.responses[id];
            self.facts.totals.add(&response.tokens);
            self.facts.responses += 1;
            if let Some(turn) = response.turn.and_then(|t| self.facts.turns.get_mut(t)) {
                turn.tokens.add(&response.tokens);
                turn.responses += 1;
                turn.model = response.model.clone().or(turn.model.take());
            }
            let model = response.model.clone().unwrap_or_default();
            let entry = match by_model.iter().position(|m| m.model == model) {
                Some(i) => &mut by_model[i],
                None => {
                    by_model.push(ModelUsage { cost_usd: self.model_costs.get(&model).copied(), model, tokens: TokenCounts::default(), responses: 0 });
                    by_model.last_mut().expect("just pushed")
                }
            };
            entry.tokens.add(&response.tokens);
            entry.responses += 1;
        }
        for (i, turn) in self.facts.turns.iter_mut().enumerate() {
            turn.cache_hit_ratio = turn.tokens.cache_hit_ratio();
            turn.duration_ms = self.turn_durations.get(&i).copied();
        }
        let local = std::mem::take(&mut self.local_commands);
        self.facts.turns.retain(|t| t.responses > 0 || !local.contains(&t.index));
        self.facts.turns.iter_mut().enumerate().for_each(|(i, t)| t.index = i);
        if self.facts.duration_ms.is_none() && self.listing_durations > 0 {
            self.facts.duration_ms = Some(self.listing_durations);
        }
        self.facts.by_model = by_model;
        self.facts.by_tool = self.tools.into_iter().map(|(name, (calls, failures))| ToolCount { name, calls, failures }).collect();
        self.facts.by_tool.sort_by(|a, b| b.calls.cmp(&a.calls).then_with(|| a.name.cmp(&b.name)));
        self.facts.automatic_decisions = self.decisions.into_iter().map(|(name, count)| NameCount { name, count }).collect();
        let excess = self.facts.failures.len().saturating_sub(MAX_LISTED);
        self.facts.failures.drain(..excess);
        self.facts
    }
}

fn push_unique(list: &mut Vec<String>, item: &str) {
    if !list.iter().any(|known| known == item) {
        list.push(item.to_owned());
    }
}

/// Folds lines into a scan state.
trait Lines: Clone + Default {
    fn line(&mut self, line: &str);
}

impl Lines for Scan {
    fn line(&mut self, line: &str) {
        Scan::line(self, line)
    }
}

/// A file read up to `offset`, the way `claude::transcript::follow` tails one: only whole lines are consumed, and
/// a file that is another one (device and inode) or shorter than what was read is read again from the start.
#[derive(Clone, Default)]
struct Tail<S> {
    file: Option<(u64, u64)>,
    offset: u64,
    /// A line that was not UTF-8: `BufRead::lines` stops there, so the scan does too.
    stopped: bool,
    state: S,
}

impl<S: Lines> Tail<S> {
    /// Folds the whole lines appended since the last call into the state and returns the state with the line still
    /// being written (no newline yet) folded into a copy, which is what a read from the start would give now.
    fn advance(&mut self, path: &Path) -> Result<S> {
        let mut file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
        let meta = file.metadata().with_context(|| format!("stat {}", path.display()))?;
        let identity = Some((meta.dev(), meta.ino()));
        if self.file != identity || meta.len() < self.offset {
            *self = Tail { file: identity, ..Tail::default() };
        }
        let mut bytes = Vec::new();
        if !self.stopped {
            file.seek(SeekFrom::Start(self.offset))?;
            file.read_to_end(&mut bytes).with_context(|| format!("read {}", path.display()))?;
        }
        let whole = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        self.offset += whole as u64;
        if whole > 0 {
            for line in bytes[..whole - 1].split(|b| *b == b'\n') {
                if !self.feed(line) {
                    break;
                }
            }
        }
        let mut now = self.state.clone();
        if !self.stopped && whole < bytes.len() {
            if let Ok(rest) = std::str::from_utf8(&bytes[whole..]) {
                now.line(rest.strip_suffix('\r').unwrap_or(rest));
            }
        }
        Ok(now)
    }

    fn feed(&mut self, line: &[u8]) -> bool {
        match std::str::from_utf8(line) {
            Ok(line) => {
                self.state.line(line.strip_suffix('\r').unwrap_or(line));
                true
            }
            Err(_) => {
                self.stopped = true;
                false
            }
        }
    }
}

/// A session's transcript and its subagents' transcripts as read so far: a later `read` parses only what was
/// appended since. `inspect_follow` keeps one per follower; a fresh one reads everything.
#[derive(Default)]
pub struct Reader {
    main: Option<(PathBuf, Tail<Scan>)>,
    subagents: HashMap<PathBuf, Tail<SubagentScan>>,
}

impl Reader {
    /// Reads a session's transcript and, for the subagents it spawned, their own transcripts beside it
    /// (`<session>/subagents/agent-<id>.{jsonl,meta.json}`): from the start the first time, then what was appended.
    pub fn read(&mut self, path: &Path) -> Result<TranscriptFacts> {
        if self.main.as_ref().map(|(known, _)| known.as_path()) != Some(path) {
            *self = Reader { main: Some((path.to_path_buf(), Tail::default())), subagents: HashMap::new() };
        }
        let (_, main) = self.main.as_mut().expect("set above");
        let mut facts = main.advance(path)?.finish();
        let subagents = path.with_extension("").join("subagents");
        for entry in std::fs::read_dir(subagents).into_iter().flatten().flatten() {
            let meta_path = entry.path();
            let Some(stem) = meta_path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".meta.json")).map(str::to_owned) else { continue };
            let Some(meta) = std::fs::read_to_string(&meta_path).ok().and_then(|m| serde_json::from_str::<Value>(&m).ok()) else { continue };
            let Some(run) = text(&meta, "toolUseId").and_then(|id| facts.subagents.iter_mut().find(|s| s.tool_use_id == id)) else { continue };
            run.agent_type = run.agent_type.take().or_else(|| text(&meta, "agentType"));
            run.description = run.description.take().or_else(|| text(&meta, "description"));
            let own = meta_path.with_file_name(format!("{stem}.jsonl"));
            if !own.is_file() {
                self.subagents.remove(&own);
                continue;
            }
            let usage = self.subagents.entry(own.clone()).or_default().advance(&own)?;
            run.tokens = Some(usage.totals());
            run.responses = Some(usage.seen.len());
            run.model = usage.model;
        }
        Ok(facts)
    }
}

/// Token totals, response count and model of a subagent's transcript (every record there is a sidechain record).
#[derive(Clone, Default)]
struct SubagentScan {
    seen: HashMap<String, TokenCounts>,
    model: Option<String>,
}

impl SubagentScan {
    fn totals(&self) -> TokenCounts {
        let mut totals = TokenCounts::default();
        self.seen.values().for_each(|t| totals.add(t));
        totals
    }
}

impl Lines for SubagentScan {
    fn line(&mut self, line: &str) {
        if !line.contains("\"usage\"") {
            return;
        }
        let Ok(record) = serde_json::from_str::<Value>(line) else { return };
        let Some(message) = record.get("message") else { return };
        let (Some(id), Some(tokens)) = (text(message, "id"), message.get("usage").and_then(token_counts)) else { return };
        self.model = text(message, "model").filter(|m| m != "<synthetic>").or(self.model.take());
        self.seen.insert(id, tokens);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    /// What reading every line of the files from the start gives, the way the inspector read before it kept state.
    fn full(path: &Path) -> TranscriptFacts {
        Reader::default().read(path).unwrap()
    }

    fn append(path: &Path, text: &str) {
        std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap().write_all(text.as_bytes()).unwrap();
    }

    /// Records lead with another field: a line starting `{"type":"…` is bookkeeping (see `KEPT_BOOKKEEPING`).
    fn assistant(id: &str, tool: Option<(&str, &str)>, input: u64) -> String {
        let content = match tool {
            Some((tool_id, name)) => format!(r#"[{{"type":"tool_use","id":"{tool_id}","name":"{name}","input":{{"subagent_type":"Explore","description":"look"}}}}]"#),
            None => r#"[{"type":"text","text":"ok"}]"#.to_owned(),
        };
        format!(r#"{{"timestamp":"2026-12-08T10:00:00Z","type":"assistant","message":{{"id":"{id}","model":"claude-opus","usage":{{"input_tokens":{input},"output_tokens":5}},"content":{content}}}}}"#) + "\n"
    }

    fn prompt(text: &str) -> String {
        format!(r#"{{"timestamp":"2026-12-08T10:00:00Z","type":"user","message":{{"role":"user","content":"{text}"}}}}"#) + "\n"
    }

    #[test]
    fn a_kept_reader_gives_what_a_full_read_gives_after_every_append() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        let subagents = dir.path().join("s1").join("subagents");
        std::fs::create_dir_all(&subagents).unwrap();
        let mut kept = Reader::default();

        append(&path, &(prompt("first") + &assistant("m1", None, 10)));
        assert_eq!(kept.read(&path).unwrap(), full(&path));

        // A subagent starts: its tool call in the main file, its own transcript and meta beside it.
        append(&path, &(prompt("second") + &assistant("m2", Some(("tu1", "Agent")), 20)));
        std::fs::write(subagents.join("agent-a.meta.json"), r#"{"toolUseId":"tu1","agentType":"Explore"}"#).unwrap();
        append(&subagents.join("agent-a.jsonl"), &assistant("sa1", None, 7));
        assert_eq!(kept.read(&path).unwrap(), full(&path));

        // Both files grow; the main one ends in a line still being written.
        append(&subagents.join("agent-a.jsonl"), &assistant("sa2", None, 8));
        let last = assistant("m3", None, 30);
        let (head, rest) = last.split_at(40);
        append(&path, &(assistant("m2", None, 20) + head));
        let partial = kept.read(&path).unwrap();
        assert_eq!(partial, full(&path));
        let read_to = kept.main.as_ref().map(|(_, tail)| tail.offset).unwrap();
        assert_eq!(read_to, std::fs::metadata(&path).unwrap().len() - head.len() as u64, "kept state up to the last whole line, not reread");
        append(&path, rest);
        let grown = kept.read(&path).unwrap();
        assert_eq!(grown, full(&path));
        assert_eq!((grown.responses, grown.totals.input_tokens), (3, 60));
        assert_eq!(grown.subagents[0].tokens.as_ref().map(|t| t.input_tokens), Some(15));

        // And equals a plain line-by-line scan of the main file.
        let mut scan = Scan::default();
        BufReader::new(std::fs::File::open(&path).unwrap()).lines().map_while(|l| l.ok()).for_each(|l| scan.line(&l));
        assert_eq!(grown.turns, scan.finish().turns);
    }

    #[test]
    fn a_shorter_or_replaced_transcript_is_read_again_from_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        let mut kept = Reader::default();
        append(&path, &(prompt("one") + &assistant("m1", None, 10) + &prompt("two") + &assistant("m2", None, 10)));
        assert_eq!(kept.read(&path).unwrap().responses, 2);

        std::fs::write(&path, prompt("rewritten") + &assistant("n1", None, 3)).unwrap();
        let again = kept.read(&path).unwrap();
        assert_eq!(again, full(&path));
        assert_eq!((again.responses, again.turns.len()), (1, 1));

        // Same length or longer but another file (replaced by rename): its identity changed, so it is read whole.
        let other = dir.path().join("other.jsonl");
        std::fs::write(&other, prompt("swapped") + &assistant("x1", None, 4) + &assistant("x2", None, 4)).unwrap();
        std::fs::rename(&other, &path).unwrap();
        let swapped = kept.read(&path).unwrap();
        assert_eq!(swapped, full(&path));
        assert_eq!(swapped.turns[0].prompt, "swapped");
    }

    #[test]
    fn a_slash_command_turn_is_named_as_typed() {
        let stored = "<command-message>explain</command-message>\n<command-name>/explain</command-name>\n<command-args>https://example.com/pull/3 picking this up</command-args>";
        assert_eq!(as_typed(stored), "/explain https://example.com/pull/3 picking this up");
        assert_eq!(as_typed("<command-name>/clear</command-name>"), "/clear");
        assert_eq!(as_typed("plain words"), "plain words");
    }
}
