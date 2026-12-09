//! Builds a `SessionInspection` from the transcript, the database and, for a live session, the
//! sidecar's `inspect` answer. A session nobody is hosting gets the same struct with the SDK-only
//! fields listed as unavailable.
use super::store;
use super::transcript::{self, mcp_key, TranscriptFacts};
use super::types::*;
use crate::claude::adapter::init_info;
use crate::claude::transcript::locate_transcript;
use crate::types::{InitInfo, PermissionMode};
use anyhow::{bail, Result};
use cockpit_core::sessions::SessionService;
use cockpit_core::types::Harness;
use cockpit_core::Db;
use serde_json::Value;
use std::path::Path;

/// What the running Claude Code process said about the session, if one is hosting it.
#[derive(Debug, Clone)]
pub enum LiveData {
    /// The sidecar's `inspect` answer: `{ init, context: {value}|{error}, mcpServers: {value}|{error} }`.
    Live(Value),
    NotLive { reason: String },
}

pub struct InspectService<'a> {
    db: &'a Db,
    projects_root: &'a Path,
}

/// Rough tokens of a text of this many bytes. Only used where Claude Code's own count is unavailable.
fn estimate_tokens(bytes: u64) -> u64 {
    bytes.div_ceil(4)
}

impl<'a> InspectService<'a> {
    pub fn new(db: &'a Db, projects_root: &'a Path) -> Self {
        InspectService { db, projects_root }
    }

    pub fn inspect(&self, session_id: &str, live: LiveData) -> Result<SessionInspection> {
        self.inspect_with(session_id, live, &mut transcript::Reader::default())
    }

    /// `inspect`, reading the transcript through `reader`: a reader kept between calls parses only what was appended.
    pub fn inspect_with(&self, session_id: &str, live: LiveData, reader: &mut transcript::Reader) -> Result<SessionInspection> {
        let row = SessionService::new(self.db).get(session_id)?;
        if let Some(harness) = row.as_ref().map(|r| r.harness).filter(|h| *h != Harness::ClaudeCode) {
            bail!("the session inspector reads Claude Code sessions; it is not supported for {} sessions", harness.label());
        }
        let path = locate_transcript(self.db, self.projects_root, session_id)?;
        let is_live = matches!(live, LiveData::Live(_));
        if row.is_none() && path.is_none() && !is_live {
            bail!("no session {session_id}: no row, no Claude Code transcript, and it is not open here");
        }
        let mut unavailable = Vec::new();
        let facts = match &path {
            Some(path) => reader.read(path)?,
            None => {
                unavailable.push(Unavailable::new("transcript", "the session has no transcript file yet (nothing was sent to it)"));
                TranscriptFacts::default()
            }
        };
        let settings = store::get(self.db, session_id)?;
        let (sdk, init) = match &live {
            LiveData::Live(answer) => {
                let init = answer.get("init").filter(|i| i.is_object()).map(|i| init_info(i, session_id.to_owned()));
                if init.is_none() {
                    unavailable.push(Unavailable::new("init", "Claude Code sends what it loaded with the first message after the session is opened; nothing was sent since"));
                }
                (Some(answer), init)
            }
            LiveData::NotLive { reason } => {
                unavailable.push(Unavailable::new("sdk", reason.clone()));
                (None, None)
            }
        };
        let part = |name: &str| -> Option<std::result::Result<&Value, String>> {
            let part = sdk?.get(name)?;
            Some(match part.get("value") {
                Some(value) => Ok(value),
                None => Err(part.get("error").and_then(Value::as_str).unwrap_or("no answer").to_owned()),
            })
        };

        let mut loaded = self.loaded(session_id, &facts, init.as_ref(), part("mcpServers"), is_live)?;
        let context = context(&facts, &settings, part("context"), &mut loaded, is_live);
        let chosen_model = row.as_ref().and_then(|r| r.model.clone());
        Ok(SessionInspection {
            session_id: session_id.to_owned(),
            harness: Harness::ClaudeCode,
            live: is_live,
            generated_at: cockpit_core::now(),
            transcript_path: path.map(|p| p.to_string_lossy().into_owned()),
            model: init.as_ref().and_then(|i| i.model.clone()).or_else(|| facts.model.clone()).or_else(|| chosen_model.clone()),
            chosen_model,
            permission_mode: init.as_ref().and_then(|i| i.permission_mode).or_else(|| facts.permission_mode.as_deref().and_then(PermissionMode::from_sdk_name)).or(settings.permission_mode),
            chosen_permission_mode: settings.permission_mode,
            mode_changes: facts.mode_changes.iter().filter_map(|(at, mode)| Some(ModeChange { at: at.clone(), mode: PermissionMode::from_sdk_name(mode)? })).collect(),
            effort: facts.effort.clone().or_else(|| init.as_ref().and_then(|i| i.effort.clone())),
            chosen_effort: settings.effort,
            claude_code_version: init.as_ref().and_then(|i| i.claude_code_version.clone()).or_else(|| facts.claude_code_version.clone()),
            context,
            usage: usage(&facts, &settings),
            tools: ToolsSection {
                total_calls: facts.by_tool.iter().map(|t| t.calls).sum(),
                total_failures: facts.by_tool.iter().map(|t| t.failures).sum(),
                by_tool: facts.by_tool,
                failures: facts.failures,
                permission_decisions: store::permission_decisions(self.db, session_id)?,
                automatic_decisions: facts.automatic_decisions,
                unavailable: Vec::new(),
            },
            loaded,
            unavailable,
        })
    }

    fn loaded(&self, session_id: &str, facts: &TranscriptFacts, init: Option<&InitInfo>, mcp: Option<std::result::Result<&Value, String>>, is_live: bool) -> Result<LoadedSection> {
        let mut unavailable = vec![Unavailable::new("system_prompt_append", "the transcript does not record a system-prompt append as its own field (sessions started by Agent Cockpit carry `launch::WAITING_GUIDANCE` and their profile's text)")];
        let not_live = "needs the running Claude Code process; the session is not open in Agent Cockpit";
        let mcp_servers = match mcp {
            Some(Ok(servers)) => servers
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| {
                    let text = |k: &str| s.get(k).and_then(Value::as_str).map(str::to_owned);
                    Some(McpServerInfo { name: text("name")?, status: text("status"), tool_count: s.get("toolCount").and_then(Value::as_u64).map(|n| n as u32), error: text("error") })
                })
                .collect(),
            other => {
                let reason = match other {
                    Some(Err(error)) => format!("Claude Code did not answer the MCP status request: {error}"),
                    _ => format!("connection status {not_live}. The servers listed are the ones the transcript mentions"),
                };
                unavailable.push(Unavailable::new("mcp_servers.status", reason));
                let mut servers: Vec<McpServerInfo> = facts.mcp.iter().map(|(key, seen)| McpServerInfo { name: seen.display.clone().unwrap_or_else(|| key.clone()), status: seen.status.clone(), tool_count: (seen.tools > 0).then_some(seen.tools), error: None }).collect();
                // What the SDK said when the session was opened beats what the transcript implies.
                for server in init.map(|i| i.mcp_servers.as_slice()).unwrap_or_default() {
                    match servers.iter_mut().find(|s| mcp_key(&s.name) == mcp_key(&server.name)) {
                        Some(known) => known.status = Some(server.status.clone()),
                        None => servers.push(McpServerInfo { name: server.name.clone(), status: Some(server.status.clone()), tool_count: None, error: None }),
                    }
                }
                servers
            }
        };
        if facts.system_prompt_bytes.is_none() {
            unavailable.push(Unavailable::new("system_prompt_bytes", "this transcript does not record the system prompt text (sessions driven through the SDK record only the tool definitions)"));
        }
        if init.is_none() {
            let reason = if is_live { "arrives with the first message after the session is opened".to_owned() } else { not_live.to_owned() };
            unavailable.push(Unavailable::new("slash_commands", reason.clone()));
            unavailable.push(Unavailable::new("tools_available", format!("the full tool list {reason}; listed are the tools the session used")));
        }
        Ok(LoadedSection {
            memory_files: facts.memory_files.clone(),
            system_prompt_bytes: facts.system_prompt_bytes,
            system_prompt_append: None,
            skills_available: init.map(|i| i.skills.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| facts.skills_available.clone()),
            skills_invoked: facts.skills_invoked.clone(),
            mcp_servers,
            subagents: facts.subagents.clone(),
            agents_available: init.map(|i| i.agents.clone()).filter(|a| !a.is_empty()).unwrap_or_else(|| facts.agents_available.clone()),
            hooks: facts.hooks.clone(),
            hooks_total: facts.hooks_total,
            hook_events: store::hook_event_counts(self.db, session_id)?,
            tools_available: init.map(|i| i.tools.clone()).unwrap_or_else(|| facts.tools_used.clone()),
            slash_commands: init.map(|i| i.slash_commands.clone()).unwrap_or_default(),
            unavailable,
        })
    }
}

fn usage(facts: &TranscriptFacts, settings: &store::SessionSettings) -> UsageSection {
    let mut unavailable = vec![Unavailable::new("turns.cost_usd", "Claude Code reports cost for the session, not per turn")];
    // Both are session totals from Claude Code: the transcript's `cost-state` record and the SDK's turn result.
    let cost_usd = match (facts.cost_usd, settings.cost_usd) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    if cost_usd.is_none() {
        unavailable.push(Unavailable::new("cost_usd", "Claude Code writes the session cost to the transcript when its process exits, and the SDK reports it when a turn ends in Agent Cockpit; neither has happened for this session"));
    }
    if !facts.turns.is_empty() && facts.turns.iter().all(|t| t.duration_ms.is_none()) {
        unavailable.push(Unavailable::new("turns.duration_ms", "the transcript has no turn-duration records (Claude Code does not write them for sessions driven through the SDK); a live turn's duration is in its usage event"));
    }
    if facts.duration_ms.is_none() {
        unavailable.push(Unavailable::new("duration_ms", "the transcript has no turn-duration or cost record yet"));
    }
    UsageSection {
        turns: facts.turns.clone(),
        cache_hit_ratio: facts.totals.cache_hit_ratio(),
        totals: facts.totals.clone(),
        responses: facts.responses,
        duration_ms: facts.duration_ms,
        cost_usd,
        by_model: facts.by_model.clone(),
        unavailable,
    }
}

fn context(facts: &TranscriptFacts, settings: &store::SessionSettings, sdk: Option<std::result::Result<&Value, String>>, loaded: &mut LoadedSection, is_live: bool) -> ContextSection {
    let mut section = ContextSection { compactions: facts.compactions.clone(), ..Default::default() };
    match sdk {
        Some(Ok(answer)) => {
            let num = |k: &str| answer.get(k).and_then(Value::as_u64);
            section.source = Some(InspectSource::Sdk);
            section.used_tokens = num("totalTokens");
            section.window_tokens = num("maxTokens");
            section.auto_compact_threshold = num("autoCompactThreshold");
            for category in answer.get("categories").and_then(Value::as_array).into_iter().flatten() {
                let text = |k: &str| category.get(k).and_then(Value::as_str).map(str::to_owned);
                // Free space is the window minus the rest, not something that was loaded.
                if text("kind").as_deref() == Some("free") {
                    continue;
                }
                let Some(name) = text("name") else { continue };
                section.categories.push(ContextCategory { id: text("id").unwrap_or_else(|| name.to_lowercase().replace(' ', "_")), name, tokens: category.get("tokens").and_then(Value::as_u64).unwrap_or(0), estimated: false });
            }
            for file in answer.get("memoryFiles").and_then(Value::as_array).into_iter().flatten() {
                let Some(path) = file.get("path").and_then(Value::as_str) else { continue };
                let tokens = file.get("tokens").and_then(Value::as_u64);
                match loaded.memory_files.iter_mut().find(|f| f.path == path) {
                    Some(known) => known.tokens = tokens,
                    None => loaded.memory_files.push(LoadedFile { path: path.to_owned(), kind: file.get("type").and_then(Value::as_str).map(str::to_owned), bytes: std::fs::metadata(path).map(|m| m.len()).unwrap_or(0), tokens }),
                }
            }
        }
        other => {
            let why = match other {
                Some(Err(error)) => format!("Claude Code did not answer the context request ({error})"),
                _ if is_live => "Claude Code gave no context answer".to_owned(),
                _ => "exact counts need the running Claude Code process and the session is not open in Agent Cockpit".to_owned(),
            };
            section.source = Some(InspectSource::Transcript);
            section.used_tokens = facts.latest.as_ref().map(TokenCounts::prompt_tokens);
            section.window_tokens = settings.context_window;
            if section.used_tokens.is_none() {
                section.unavailable.push(Unavailable::new("used_tokens", "the transcript has no model response with usage yet"));
            }
            if section.window_tokens.is_none() {
                section.unavailable.push(Unavailable::new("window_tokens", "the model's context window size is reported by the SDK when a turn ends in Agent Cockpit; this session has not finished a turn here"));
            }
            section.unavailable.push(Unavailable::new("auto_compact_threshold", why.clone()));
            section.unavailable.push(Unavailable::new("categories", format!("{why}; the categories are estimates from text sizes in the transcript (bytes / 4), and a category the transcript has no text for is left out")));
            let memory: u64 = loaded.memory_files.iter().map(|f| f.bytes).sum();
            for (id, name, bytes) in [
                ("system_prompt", "System prompt", facts.system_prompt_bytes.unwrap_or(0)),
                ("system_tools", "Tool definitions", facts.system_tools_bytes.unwrap_or(0)),
                ("memory_files", "Memory files", memory),
                ("skills", "Skills listing", facts.skills_listing_bytes),
                ("mcp_instructions", "MCP instructions", facts.mcp_instructions_bytes),
                ("mcp_tools", "Loaded tool definitions", facts.tool_definition_bytes),
                ("messages", "Messages", facts.message_bytes),
                ("tool_results", "Tool results", facts.tool_result_bytes),
            ] {
                if bytes > 0 {
                    section.categories.push(ContextCategory { id: id.into(), name: name.into(), tokens: estimate_tokens(bytes), estimated: true });
                }
            }
        }
    }
    section.percent = match (section.used_tokens, section.window_tokens) {
        (Some(used), Some(window)) if window > 0 => Some((used as f64 / window as f64 * 1000.0).round() / 10.0),
        _ => None,
    };
    section
}

#[cfg(test)]
mod tests {
    use super::*;
    use cockpit_core::inbox::{InboxService, NewInboxItem};
    use cockpit_core::sessions::SessionSeen;
    use cockpit_core::types::{InboxKind, SessionOrigin, SessionState};
    use serde_json::json;

    /// A transcript in the shapes Claude Code 2.x writes (trimmed from real sessions), plus noise.
    pub(crate) fn fixture_lines() -> Vec<String> {
        let usage = |input: u64, output: u64, read: u64, write: u64| json!({"input_tokens": input, "output_tokens": output, "cache_read_input_tokens": read, "cache_creation_input_tokens": write});
        let assistant = |id: &str, model: &str, usage: Value, content: Value| json!({"type": "assistant", "isSidechain": false, "version": "2.1.0", "effort": "medium", "timestamp": "2026-12-01T10:00:05Z", "message": {"id": id, "model": model, "role": "assistant", "content": content, "usage": usage}});
        vec![
            json!({"type": "permission-mode", "permissionMode": "acceptEdits", "sessionId": "s1"}).to_string(),
            // Skipped without parsing: bookkeeping that starts with `{"type":"`.
            "{\"type\":\"api-request\",\"params\":{\"usage\":\"not json at all".to_owned(),
            "not json".to_owned(),
            json!({"type": "attachment", "attachment": {"type": "instructions", "files": [{"path": "/home/u/.claude/CLAUDE.md", "type": "User", "content": "x".repeat(400)}]}}).to_string(),
            json!({"type": "attachment", "attachment": {"type": "nested_memory", "path": "/work/app/CLAUDE.md", "content": {"path": "/work/app/CLAUDE.md", "type": "Project", "content": "y".repeat(100)}}}).to_string(),
            json!({"type": "attachment", "attachment": {"type": "skill_listing", "content": "- learn: ...\n- explain: ...", "names": ["learn", "explain"], "skillCount": 2}}).to_string(),
            json!({"type": "attachment", "attachment": {"type": "mcp_instructions_delta", "addedNames": ["claude.ai Docs"], "addedBlocks": ["## claude.ai Docs\nuse it"], "removedNames": []}}).to_string(),
            json!({"type": "attachment", "attachment": {"type": "deferred_tools_delta", "addedNames": ["WebSearch", "mcp__claude_ai_Docs__read", "mcp__claude_ai_Docs__write", "mcp__cockpit__notify"], "failedMcpServers": ["broken"], "pendingMcpServers": []}}).to_string(),
            json!({"type": "attachment", "attachment": {"type": "prompt_snapshot", "systemPrompt": ["a".repeat(800), "b".repeat(200)], "tools": [{"name": "Read", "description": "d".repeat(396)}]}}).to_string(),
            json!({"type": "attachment", "attachment": {"type": "prompt_snapshot", "systemPrompt": []}}).to_string(),
            json!({"type": "attachment", "timestamp": "2026-12-01T10:00:00Z", "attachment": {"type": "hook_success", "hookName": "SessionStart:startup", "hookEvent": "SessionStart", "content": "Lessons from past corrections", "exitCode": 0, "command": "python3 lessons.py", "durationMs": 80}}).to_string(),
            json!({"type": "user", "timestamp": "2026-12-01T10:00:01Z", "permissionMode": "acceptEdits", "message": {"role": "user", "content": "read the notes\nand list files"}}).to_string(),
            json!({"type": "attachment", "attachment": {"type": "hook_additional_context", "content": ["Short prompt: restate"], "hookName": "UserPromptSubmit", "hookEvent": "UserPromptSubmit"}}).to_string(),
            // One response written as two records (one per content block) with the same usage: counted once.
            assistant("m1", "claude-haiku-4-5", usage(10, 50, 1000, 200), json!([{"type": "text", "text": "Reading."}])).to_string(),
            assistant("m1", "claude-haiku-4-5", usage(10, 50, 1000, 200), json!([{"type": "tool_use", "id": "t1", "name": "Read", "input": {"file_path": "/work/app/notes.txt"}}])).to_string(),
            json!({"type": "user", "timestamp": "2026-12-01T10:00:06Z", "permissionDecision": {"decision": "accept", "source": "config", "reasonType": "mode"}, "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "content": "alpha beta", "is_error": false}]}}).to_string(),
            assistant("m2", "claude-haiku-4-5", usage(5, 20, 1300, 100), json!([{"type": "tool_use", "id": "t2", "name": "Read", "input": {"file_path": "/work/app/missing.txt"}}, {"type": "tool_use", "id": "t3", "name": "Agent", "input": {"subagent_type": "Explore", "description": "Find the config", "prompt": "..."}}, {"type": "tool_use", "id": "t4", "name": "Skill", "input": {"skill": "learn"}}])).to_string(),
            json!({"type": "user", "timestamp": "2026-12-01T10:00:08Z", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t2", "content": [{"type": "text", "text": "File does not exist."}], "is_error": true}]}}).to_string(),
            // Subagent chatter in the main file is not this session's usage.
            json!({"type": "assistant", "isSidechain": true, "message": {"id": "side", "model": "claude-haiku-4-5", "content": [], "usage": usage(999, 999, 999, 999)}}).to_string(),
            json!({"type": "assistant", "message": {"id": "syn", "model": "<synthetic>", "content": [{"type": "text", "text": "API error"}], "usage": usage(0, 0, 0, 0)}}).to_string(),
            json!({"type": "system", "subtype": "stop_hook_summary", "timestamp": "2026-12-01T10:00:09Z", "hookCount": 1, "hookInfos": [{"command": "python3 verify.py", "durationMs": 60}], "hookErrors": []}).to_string(),
            json!({"type": "system", "subtype": "turn_duration", "durationMs": 8000}).to_string(),
            json!({"type": "system", "subtype": "compact_boundary", "timestamp": "2026-12-01T10:05:00Z", "compactMetadata": {"trigger": "auto", "preTokens": 150000, "postTokens": 20000, "durationMs": 4000}}).to_string(),
            json!({"type": "user", "isCompactSummary": true, "message": {"role": "user", "content": "This session is being continued from a previous conversation."}}).to_string(),
            json!({"type": "user", "isMeta": true, "hookText": true, "message": {"role": "user", "content": "Stop hook feedback: fix it"}}).to_string(),
            // What a model switch leaves behind: a local command and its output, not prompts.
            json!({"type": "user", "noCommandRan": true, "message": {"role": "user", "content": "<command-name>/model</command-name>\n<command-args>sonnet</command-args>"}}).to_string(),
            json!({"type": "user", "message": {"role": "user", "content": "<local-command-stdout>Set model to sonnet</local-command-stdout>"}}).to_string(),
            json!({"type": "user", "timestamp": "2026-12-01T10:06:00Z", "message": {"role": "user", "content": [{"type": "text", "text": "now summarize"}]}}).to_string(),
            // Zeros at the top, the real numbers in `iterations`.
            assistant("m3", "claude-sonnet-5", json!({"input_tokens": 0, "output_tokens": 0, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0, "iterations": [{"input_tokens": 2, "output_tokens": 30, "cache_read_input_tokens": 20000, "cache_creation_input_tokens": 500}]}), json!([{"type": "text", "text": "Done."}])).to_string(),
            json!({"type": "something-new", "payload": {"deep": [1, 2, 3]}}).to_string(),
            json!({"type": "cost-state", "totalCostUSD": 0.0421, "totalDuration": 12000, "modelUsage": {"claude-haiku-4-5": {"costUSD": 0.01}, "claude-sonnet-5": {"costUSD": 0.0321}}}).to_string(),
            json!({"type": "tools-used", "tools": ["Read", "Agent"]}).to_string(),
        ]
    }

    fn setup() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        let project = dir.path().join("projects").join("-work-app");
        std::fs::create_dir_all(project.join("s1").join("subagents")).unwrap();
        std::fs::write(project.join("s1.jsonl"), fixture_lines().join("\n")).unwrap();
        std::fs::write(project.join("s1/subagents/agent-a1.meta.json"), json!({"agentType": "Explore", "toolUseId": "t3", "description": "Find the config"}).to_string()).unwrap();
        let sub = json!({"type": "assistant", "isSidechain": true, "message": {"id": "sm1", "model": "claude-haiku-4-5", "content": [], "usage": {"input_tokens": 7, "output_tokens": 9, "cache_read_input_tokens": 100, "cache_creation_input_tokens": 0}}});
        std::fs::write(project.join("s1/subagents/agent-a1.jsonl"), format!("{sub}\n{sub}\n")).unwrap();
        (dir, db)
    }

    #[test]
    fn a_cold_session_is_inspected_from_its_transcript_and_the_database() {
        let (dir, db) = setup();
        let root = dir.path().join("projects");
        SessionService::new(&db).seen(&SessionSeen { id: "s1", harness: Harness::ClaudeCode, origin: SessionOrigin::Terminal, state: SessionState::Idle, cwd: Some("/work/app"), transcript_path: None }).unwrap();
        let inbox = InboxService::new(&db);
        let item = inbox.create(NewInboxItem { kind: InboxKind::Permission, session_id: Some("s1".into()), work_item_id: None, title: "Allow Bash?".into(), body: "ls".into(), payload: json!({"tool_name": "Bash"}) }).unwrap();
        inbox.answer(&item, &json!({"type": "allow", "session": true})).unwrap();
        inbox.create(NewInboxItem { kind: InboxKind::Permission, session_id: Some("s1".into()), work_item_id: None, title: "Allow Edit?".into(), body: String::new(), payload: json!({"tool_name": "Edit"}) }).unwrap();
        for name in ["PreToolUse", "PreToolUse", "Stop"] {
            cockpit_core::hook::HookEvent::parse(Harness::ClaudeCode, &json!({"hook_event_name": name, "session_id": "s1"}).to_string()).unwrap().store(&db).unwrap();
        }

        let i = InspectService::new(&db, &root).inspect("s1", LiveData::NotLive { reason: "not open here".into() }).unwrap();
        assert!(!i.live);
        assert_eq!((i.model.as_deref(), i.permission_mode, i.effort.as_deref(), i.claude_code_version.as_deref()), (Some("claude-sonnet-5"), Some(PermissionMode::AcceptEdits), Some("medium"), Some("2.1.0")));
        assert_eq!(i.unavailable, [Unavailable::new("sdk", "not open here")]);
        assert_eq!(i.mode_changes, [ModeChange { at: Some("2026-12-01T10:00:01Z".into()), mode: PermissionMode::AcceptEdits }]);

        // Context: the latest response's prompt tokens; no window without the SDK; estimated categories.
        assert_eq!((i.context.source, i.context.used_tokens, i.context.window_tokens, i.context.percent), (Some(InspectSource::Transcript), Some(20502), None, None));
        assert!(i.context.unavailable.iter().any(|u| u.field == "window_tokens"));
        assert_eq!(i.context.compactions, [Compaction { at: Some("2026-12-01T10:05:00Z".into()), trigger: Some("auto".into()), pre_tokens: Some(150000), post_tokens: Some(20000), duration_ms: Some(4000) }]);
        let category = |id: &str| i.context.categories.iter().find(|c| c.id == id).map(|c| (c.tokens, c.estimated));
        assert_eq!((category("system_prompt"), category("system_tools"), category("memory_files")), (Some((250, true)), Some((100, true)), Some((125, true))));
        assert_eq!(category("tool_results"), None, "what came before the compaction is no longer in the context");

        // Usage: two turns, the duplicated response counted once, the sidechain and synthetic records not at all.
        assert_eq!(i.usage.turns.len(), 2);
        let first = &i.usage.turns[0];
        assert_eq!((first.prompt.as_str(), first.responses, first.model.as_deref(), first.duration_ms), ("read the notes and list files", 2, Some("claude-haiku-4-5"), Some(8000)));
        assert_eq!(first.tokens, TokenCounts { input_tokens: 15, output_tokens: 70, cache_read_tokens: 2300, cache_write_tokens: 300 });
        assert_eq!((i.usage.turns[1].index, i.usage.turns[1].prompt.as_str()), (1, "now summarize"));
        assert_eq!(i.usage.turns[1].tokens, TokenCounts { input_tokens: 2, output_tokens: 30, cache_read_tokens: 20000, cache_write_tokens: 500 });
        assert_eq!((i.usage.totals.cache_read_tokens, i.usage.responses, i.usage.cost_usd, i.usage.duration_ms), (22300, 3, Some(0.0421), Some(12000)));
        assert!((i.usage.cache_hit_ratio.unwrap() - 22300.0 / 23117.0).abs() < 1e-9);
        assert_eq!(i.usage.by_model.iter().map(|m| (m.model.as_str(), m.responses, m.cost_usd)).collect::<Vec<_>>(), [("claude-haiku-4-5", 2, Some(0.01)), ("claude-sonnet-5", 1, Some(0.0321))]);

        // Loaded.
        assert_eq!(i.loaded.memory_files.iter().map(|f| (f.path.as_str(), f.kind.as_deref(), f.bytes)).collect::<Vec<_>>(), [("/home/u/.claude/CLAUDE.md", Some("User"), 400), ("/work/app/CLAUDE.md", Some("Project"), 100)]);
        assert_eq!((i.loaded.system_prompt_bytes, &i.loaded.skills_available), (Some(1000), &vec!["learn".to_owned(), "explain".to_owned()]));
        assert_eq!(i.loaded.skills_invoked, [SkillInvocation { name: "learn".into(), at: Some("2026-12-01T10:00:05Z".into()), via: "tool".into() }]);
        let servers: Vec<_> = i.loaded.mcp_servers.iter().map(|s| (s.name.as_str(), s.status.as_deref(), s.tool_count)).collect();
        assert_eq!(servers, [("broken", Some("failed"), None), ("claude.ai Docs", None, Some(2)), ("cockpit", None, Some(1))]);
        let sub = &i.loaded.subagents[0];
        assert_eq!((sub.agent_type.as_deref(), sub.description.as_deref(), sub.responses, sub.tokens.as_ref().map(|t| t.cache_read_tokens)), (Some("Explore"), Some("Find the config"), Some(1), Some(100)));
        assert_eq!(i.loaded.hooks.iter().map(|h| (h.event.as_str(), h.outcome.as_str(), h.injected.as_deref())).collect::<Vec<_>>(), [("SessionStart", "success", Some("Lessons from past corrections")), ("UserPromptSubmit", "additional_context", Some("Short prompt: restate")), ("Stop", "ran", None)]);
        assert_eq!(i.loaded.hook_events, [NameCount { name: "PreToolUse".into(), count: 2 }, NameCount { name: "Stop".into(), count: 1 }]);
        assert_eq!(i.loaded.tools_available, ["Read", "Agent"]);
        for field in ["system_prompt_append", "mcp_servers.status", "slash_commands", "tools_available"] {
            assert!(i.loaded.unavailable.iter().any(|u| u.field == field), "{field}");
        }

        // Tools.
        assert_eq!(i.tools.by_tool.iter().map(|t| (t.name.as_str(), t.calls, t.failures)).collect::<Vec<_>>(), [("Read", 2, 1), ("Agent", 1, 0), ("Skill", 1, 0)]);
        assert_eq!((i.tools.total_calls, i.tools.total_failures, i.tools.failures[0].error.as_str()), (4, 1, "File does not exist."));
        assert_eq!(i.tools.permission_decisions.iter().map(|d| (d.tool.as_str(), d.decision.as_str())).collect::<Vec<_>>(), [("Bash", "allow_session"), ("Edit", "open")]);
        assert_eq!(i.tools.automatic_decisions, [NameCount { name: "accept/config/mode".into(), count: 1 }]);
    }

    #[test]
    fn a_live_session_takes_context_and_mcp_status_from_the_sdk() {
        let (dir, db) = setup();
        let root = dir.path().join("projects");
        let live = json!({
            "live": true,
            "init": {"model": "claude-opus-5", "permissionMode": "plan", "claudeCodeVersion": "2.2.0", "tools": ["Read", "Bash"], "mcpServers": [{"name": "cockpit", "status": "connected"}], "skills": ["learn"], "slashCommands": ["compact"], "agents": ["Explore"]},
            "context": {"value": {"totalTokens": 50000, "maxTokens": 200000, "autoCompactThreshold": 180000, "categories": [
                {"id": "system_prompt", "name": "System prompt", "tokens": 3000, "kind": "used"}, {"name": "Messages", "tokens": 40000, "kind": "used"}, {"id": "free_space", "name": "Free space", "tokens": 150000, "kind": "free"}],
                "memoryFiles": [{"path": "/home/u/.claude/CLAUDE.md", "type": "User", "tokens": 110}]}},
            "mcpServers": {"value": [{"name": "cockpit", "status": "connected", "toolCount": 4, "error": null}]},
        });
        let i = InspectService::new(&db, &root).inspect("s1", LiveData::Live(live)).unwrap();
        assert!(i.live && i.unavailable.is_empty());
        assert_eq!((i.model.as_deref(), i.permission_mode, i.claude_code_version.as_deref()), (Some("claude-opus-5"), Some(PermissionMode::Plan), Some("2.2.0")));
        assert_eq!((i.context.source, i.context.used_tokens, i.context.window_tokens, i.context.percent, i.context.auto_compact_threshold), (Some(InspectSource::Sdk), Some(50000), Some(200000), Some(25.0), Some(180000)));
        assert_eq!(i.context.categories.iter().map(|c| (c.id.as_str(), c.tokens, c.estimated)).collect::<Vec<_>>(), [("system_prompt", 3000, false), ("messages", 40000, false)]);
        assert_eq!(i.loaded.memory_files[0].tokens, Some(110));
        assert_eq!(i.loaded.mcp_servers, [McpServerInfo { name: "cockpit".into(), status: Some("connected".into()), tool_count: Some(4), error: None }]);
        assert_eq!((&i.loaded.tools_available, &i.loaded.slash_commands), (&vec!["Read".to_owned(), "Bash".to_owned()], &vec!["compact".to_owned()]));
        assert_eq!(i.loaded.unavailable.iter().map(|u| u.field.as_str()).collect::<Vec<_>>(), ["system_prompt_append"]);

        // The SDK did not answer one request: that part falls back to the transcript and says why.
        let partial = json!({"live": true, "init": null, "context": {"error": "no answer from Claude Code within 8000 ms"}, "mcpServers": {"error": "busy"}});
        let i = InspectService::new(&db, &root).inspect("s1", LiveData::Live(partial)).unwrap();
        assert_eq!((i.context.source, i.context.used_tokens), (Some(InspectSource::Transcript), Some(20502)));
        assert!(i.context.unavailable.iter().any(|u| u.field == "categories" && u.reason.contains("8000 ms")));
        assert!(i.loaded.unavailable.iter().any(|u| u.field == "mcp_servers.status" && u.reason.contains("busy")));
        assert_eq!(i.unavailable[0].field, "init");
    }

    #[test]
    fn unknown_and_opencode_sessions_are_refused_and_settings_round_trip() {
        let (dir, db) = setup();
        let root = dir.path().join("projects");
        let service = InspectService::new(&db, &root);
        assert!(service.inspect("nope", LiveData::NotLive { reason: "x".into() }).unwrap_err().to_string().contains("no session nope"));
        SessionService::new(&db).seen(&SessionSeen { id: "ses_1", harness: Harness::Opencode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: None, transcript_path: None }).unwrap();
        assert!(service.inspect("ses_1", LiveData::NotLive { reason: "x".into() }).unwrap_err().to_string().contains("not supported for OpenCode"));

        // A session with a row and no transcript yet: an empty inspection that says so.
        SessionService::new(&db).seen(&SessionSeen { id: "fresh", harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: None, transcript_path: None }).unwrap();
        SessionService::new(&db).set_field("fresh", "model", Some("haiku")).unwrap();
        store::set_permission_mode(&db, "fresh", PermissionMode::Plan).unwrap();
        store::set_effort(&db, "fresh", Effort::Xhigh).unwrap();
        store::set_reported(&db, "fresh", Some(0.5), Some(200000)).unwrap();
        store::set_reported(&db, "fresh", None, None).unwrap();
        assert_eq!(store::get(&db, "fresh").unwrap(), store::SessionSettings { permission_mode: Some(PermissionMode::Plan), effort: Some(Effort::Xhigh), cost_usd: Some(0.5), context_window: Some(200000) });
        let i = service.inspect("fresh", LiveData::NotLive { reason: "x".into() }).unwrap();
        assert_eq!((i.model.as_deref(), i.chosen_model.as_deref(), i.permission_mode, i.chosen_effort, i.usage.cost_usd, i.context.window_tokens), (Some("haiku"), Some("haiku"), Some(PermissionMode::Plan), Some(Effort::Xhigh), Some(0.5), Some(200000)));
        assert_eq!(i.unavailable.iter().map(|u| u.field.as_str()).collect::<Vec<_>>(), ["transcript", "sdk"]);
        assert!(i.usage.turns.is_empty() && i.context.used_tokens.is_none());
    }
}
