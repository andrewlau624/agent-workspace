// Types of the live session path (the "Parity round" in app/WIRING.md), re-exported from ./types.
// They mirror crates/agents/src/live.rs, crates/agents/src/types.rs and crates/agents/src/compose.
import type { Message, PermissionMode } from "./types";

// ── streaming and activity: cockpit_agents::live::LiveEvent ──
export type StreamBlockKind = "text" | "thinking" | "tool_use";
export interface TaskUsage {
  total_tokens: number;
  tool_uses: number;
  duration_ms: number;
}
export interface TaskPatch {
  status: "pending" | "running" | "completed" | "failed" | "killed" | "paused" | null;
  description: string | null;
  error: string | null;
  is_backgrounded: boolean | null;
  end_time: number | null;
}
export interface BackgroundTask {
  task_id: string;
  task_type: string;
  subagent_type: string | null;
  description: string;
  parent_task_id: string | null;
}
export interface SlashCommand {
  name: string; // without the slash
  description: string;
  argument_hint: string;
  aliases: string[];
  builtin: boolean; // false: a skill, a plugin command or an MCP prompt
}
export interface PermissionDenial {
  tool_name: string;
  tool_use_id: string;
  tool_input: unknown;
}
export interface QueuedMessage {
  id: string;
  text: string;
  attachments: number; // how many images or PDFs go with it
  queued_at: string;
}

/** One live event of a session. Switch on `kind`; an unknown kind is an SDK message nobody shaped yet (`other`). */
export type LiveEvent =
  // streaming: `delta.text` is appended to the block (message_id, index); `block_final.uuid` is the
  // `Message.id` of the stored message that replaces the streamed block.
  | { kind: "block_start"; message_id: string; index: number; block: StreamBlockKind; tool_use_id: string | null; tool_name: string | null; parent_tool_use_id: string | null }
  | { kind: "delta"; message_id: string; index: number; block: StreamBlockKind; text: string; parent_tool_use_id: string | null }
  | { kind: "block_final"; message_id: string; index: number; uuid: string | null; parent_tool_use_id: string | null }
  | { kind: "stream_end"; message_id: string; stop_reason: string | null; output_tokens: number | null; parent_tool_use_id: string | null }
  // turns
  | {
      kind: "turn_result";
      ok: boolean;
      subtype: string; // success | error_during_execution | error_max_turns | ...
      terminal_reason: string | null; // completed | aborted_streaming | prompt_too_long | blocking_limit | api_error | ...
      api_error_status: number | null;
      stop_reason: string | null;
      errors: string[];
      permission_denials: PermissionDenial[];
      num_turns: number | null;
      duration_ms: number | null;
      duration_api_ms: number | null;
      total_cost_usd: number | null;
      model_usage: unknown;
      fast_mode_state: string | null;
      local_command: string | null; // set when the turn was a slash command that ran without the model
    }
  | { kind: "assistant_error"; error: string; message_id: string | null; text: string; parent_tool_use_id: string | null }
  | { kind: "local_command_output"; content: string; uuid: string | null }
  | { kind: "command_lifecycle"; command_uuid: string; state: string } // queued | started | completed, per sent message
  // the queue
  | { kind: "queue_changed"; items: QueuedMessage[]; held: boolean }
  | { kind: "queue_delivered"; id: string; uuid: string; text: string }
  // secrets in a sent message, swapped for placeholders before the model saw it (sidecar/claude/secrets.ts)
  | { kind: "secrets_redacted"; names: string[] }
  // activity
  | { kind: "status"; status: "compacting" | "requesting" | null; permission_mode: PermissionMode | null; compact_result: "success" | "failed" | null; compact_error: string | null }
  | { kind: "api_retry"; attempt: number; max_retries: number; retry_delay_ms: number; error_status: number | null; error: string | null }
  | { kind: "tool_progress"; tool_use_id: string; tool_name: string; elapsed_time_seconds: number; parent_tool_use_id: string | null; task_id: string | null; description: string | null; subagent_type: string | null; subagent_retry: unknown }
  | { kind: "thinking_tokens"; estimated_tokens: number; estimated_tokens_delta: number }
  | { kind: "rate_limit"; status: "allowed" | "allowed_warning" | "rejected"; rate_limit_type: string | null; resets_at: number | null; utilization: number | null; overage_status: string | null; is_using_overage: boolean | null; raw: unknown }
  | { kind: "auth_status"; is_authenticating: boolean; output: string[]; error: string | null }
  | { kind: "permission_denied"; tool_name: string; tool_use_id: string; agent_id: string | null; decision_reason_type: string | null; decision_reason: string | null; message: string }
  | { kind: "commands_changed"; commands: SlashCommand[] }
  // subagents and background tasks; `tool_use_id` is the Agent / Bash call the task belongs to
  | { kind: "task_started"; task_id: string; tool_use_id: string | null; description: string; subagent_type: string | null; task_type: string | null; workflow_name: string | null; is_backgrounded: boolean; parent_task_id: string | null; prompt: string | null }
  | { kind: "task_progress"; task_id: string; tool_use_id: string | null; description: string; subagent_type: string | null; usage: TaskUsage; last_tool_name: string | null; summary: string | null }
  | { kind: "task_updated"; task_id: string; patch: TaskPatch }
  | { kind: "task_notification"; task_id: string; tool_use_id: string | null; status: "completed" | "failed" | "stopped"; task_type: string | null; output_file: string; summary: string; usage: TaskUsage | null; duration_ms: number | null }
  | { kind: "background_tasks_changed"; tasks: BackgroundTask[] }
  // the main thread's oldest foreground call still running, once it has run a few seconds (kept on the row as `Session.running_call`)
  | { kind: "tool_running"; call: { tool_use_id: string; tool: string; input: unknown; started_at_ms: number } | null }
  | { kind: "subagent_message"; parent_tool_use_id: string; agent_id: string | null; subagent_type: string | null; message: Message }
  // notices
  | { kind: "notification"; key: string; text: string; priority: string; color: string | null }
  | { kind: "informational"; content: string; level: string; tool_use_id: string | null; tag: string | null }
  | { kind: "hook"; phase: "started" | "progress" | "response"; hook_id: string; hook_name: string; hook_event: string; stdout: string; stderr: string; output: string; exit_code: number | null; outcome: "success" | "error" | "cancelled" | null }
  | { kind: "model_refusal"; original_model: string; fallback_model: string | null; content: string; api_refusal_category: string | null; direction: string | null }
  | { kind: "conversation_reset"; new_conversation_id: string; trigger: string | null }
  | { kind: "prompt_suggestion"; suggestion: string }
  | { kind: "tool_use_summary"; summary: string; preceding_tool_use_ids: string[] }
  | { kind: "memory_recall"; mode: string; memories: unknown[] }
  | { kind: "session_writes_lost"; error_code: string; lost: string[] }
  | { kind: "plugin_install"; status: string; name: string | null; error: string | null }
  | { kind: "other"; sdk_type: string; raw: unknown };

export type LiveEventOf<K extends LiveEvent["kind"]> = Extract<LiveEvent, { kind: K }>;

/** What a view that opens in the middle of a turn missed (`sessionLiveState`). */
export interface LiveState {
  live: boolean; // false: the session is not open in the app; everything else is empty
  busy: boolean;
  streaming: LiveEventOf<"delta">[]; // the unfinished blocks with all their text so far
  queue: QueuedMessage[];
  queue_held: boolean;
  tasks: LiveEventOf<"task_started">[];
  permission_mode: PermissionMode | null;
}

/** The end of what a background shell or Monitor wrote (`sessionTaskOutput`). */
export interface TaskOutput {
  text: string;
  truncated: boolean; // only the end of a longer output
  done: boolean; // nothing more will be written: stop polling
}

// ── tool results: cockpit_agents::types::ToolDetail (on `tool_result` blocks) ──
export interface DiffHunk {
  old_start: number;
  old_lines: number;
  new_start: number;
  new_lines: number;
  lines: string[]; // each starts with " ", "-" or "+"
}
export type TodoStatus = "pending" | "in_progress" | "completed";
export interface TodoItem {
  id: string | null; // task-list id; null for TodoWrite entries
  content: string;
  status: TodoStatus;
  active_form: string | null;
}
export type ToolDetail =
  | { kind: "file_change"; file_path: string; created: boolean; hunks: DiffHunk[]; old_string: string | null; new_string: string | null; content: string | null }
  | { kind: "todos"; todos: TodoItem[] }
  | { kind: "task_change"; id: string; content: string | null; status: TodoStatus | null }
  | { kind: "command"; stdout: string; stderr: string; interrupted: boolean; background_task_id: string | null }
  | { kind: "other"; raw: unknown };

// ── sending ──
export interface Attachment {
  media_type: string; // image/png | image/jpeg | image/gif | image/webp | application/pdf
  data: string; // base64 without a data: prefix
  name?: string | null;
}
export interface SendOutcome {
  queued: boolean; // a turn is running: the message waits in the queue
  queue_id: string | null;
  uuid: string | null; // the message's id in the transcript (what a rewind takes); null while queued
}

// ── permissions: extra fields of a permission inbox item's payload ──
export interface PermissionSuggestion {
  kind: string; // addRules | setMode | addDirectories | ...
  behavior: string | null;
  destination: string; // session | localSettings | projectSettings | userSettings
  rules: string[]; // "Bash(npm test:*)"
  mode: PermissionMode | null;
  directories: string[];
  label: string; // ready for a menu: "Always allow Bash(npm test:*) in this project (just you)"
}
/** What `InboxItem.payload` of a permission item from a Claude Code session carries besides tool_name / input. */
export interface PermissionPayload {
  request_kind: "tool" | "plan";
  plan: string | null; // request_kind "plan": the plan as Markdown
  plan_file_path: string | null;
  tool_use_id: string | null;
  display_name: string | null;
  decision_reason: string | null;
  blocked_path: string | null;
  suggestions: PermissionSuggestion[];
  agent_id: string | null; // set when a subagent asks
  mcp_server: { name: string; source: string } | null;
  default_to_no: boolean;
}

// ── slash menu, account, MCP ──
export interface AgentInfo {
  name: string;
  description: string;
  model: string | null;
}
export interface CommandList {
  commands: SlashCommand[];
  agents: AgentInfo[];
  skills: string[]; // the names in `commands` that are skills (live sessions only)
  source: "live" | "cached" | "probe";
}
export interface AccountInfo {
  email: string | null;
  organization: string | null;
  subscription_type: string | null;
  token_source: string | null;
  api_key_source: string | null;
  api_provider: string | null;
}
export interface McpServerDetail {
  name: string;
  status: string; // connected | failed | needs-auth | pending | disabled
  error: string | null;
  scope: string | null;
  tools: { name: string; description: string | null }[];
  server_info: unknown;
}

// ── composer helpers ──
export interface FileSuggestion {
  path: string; // relative to the folder, "/"-separated; a folder ends in "/"
  is_dir: boolean;
}
export interface PromptEntry {
  text: string;
  session_id: string | null;
  created_at: string;
}

// ── rewind ──
export interface Checkpoint {
  message_id: string; // the prompt's Message.id
  prompt: string;
  timestamp: string | null;
  files: boolean; // files can be restored to this prompt
  resume_at: string | null; // null: the first prompt, the conversation cannot be rewound past it
}
export interface RewindPreview {
  can_rewind: boolean;
  error: string | null;
  files_changed: string[];
  insertions: number;
  deletions: number;
}
export interface RewindOptions {
  files: boolean;
  conversation: boolean;
}
export interface RewindOutcome {
  files: RewindPreview | null;
  conversation: boolean;
  prompt: string; // the prompt that was rewound to, to put back in the composer
}

// ── the Changes tab and a pull request's Files: cockpit_core::patch (a session's folder against its base, or `gh pr diff`) ──
export interface FileChange {
  path: string; // relative to the repository root
  status: "added" | "modified" | "deleted" | "renamed";
  insertions: number;
  deletions: number;
  binary: boolean;
  hunks: DiffHunk[]; // empty for a binary or very large file
}
export interface SessionChanges {
  is_repo: boolean; // false: the folder is not a git repository; everything else is empty
  branch: string | null;
  base: string | null; // what it is compared with: "origin/main", "main", "HEAD"
  insertions: number;
  deletions: number;
  files: FileChange[];
}

// ── a reducer for the streamed blocks, so every view reconciles them the same way ──
export interface StreamedBlock {
  message_id: string;
  index: number;
  block: StreamBlockKind;
  text: string;
  tool_name: string | null;
  parent_tool_use_id: string | null;
  /** Set once the block is complete: hide it as soon as a stored message with this id is on screen. */
  final_uuid: string | null;
}

/**
 * Folds a live event into the list of blocks being streamed. Render the result after the stored
 * messages, leaving out blocks whose `final_uuid` is the id of a message already shown; pass those
 * ids as `stored` to drop them from the list for good. A finished block stays until its stored
 * message arrives (the transcript file is read a moment behind the stream); a block that will
 * never be stored (empty, or a subagent's) goes at once, and what is unfinished when the turn ends
 * (an interrupted response) goes with the turn.
 */
export function applyStream(blocks: StreamedBlock[], event: LiveEvent, stored?: ReadonlySet<string>): StreamedBlock[] {
  const kept = stored ? blocks.filter((b) => !(b.final_uuid && stored.has(b.final_uuid))) : blocks;
  const same = (b: StreamedBlock, e: { message_id: string; index: number }) => b.message_id === e.message_id && b.index === e.index;
  switch (event.kind) {
    case "block_start":
      return kept.some((b) => same(b, event)) ? kept : [...kept, { message_id: event.message_id, index: event.index, block: event.block, text: "", tool_name: event.tool_name, parent_tool_use_id: event.parent_tool_use_id, final_uuid: null }];
    case "delta":
      return kept.some((b) => same(b, event))
        ? kept.map((b) => (same(b, event) ? { ...b, text: b.text + event.text } : b))
        : [...kept, { message_id: event.message_id, index: event.index, block: event.block, text: event.text, tool_name: null, parent_tool_use_id: event.parent_tool_use_id, final_uuid: null }];
    case "block_final": {
      const uuid = event.uuid;
      const waits = (b: StreamedBlock) => uuid !== null && b.parent_tool_use_id === null && (b.block === "tool_use" || b.text.trim().length > 0);
      return kept.flatMap((b) => (!same(b, event) ? [b] : waits(b) ? [{ ...b, final_uuid: uuid }] : []));
    }
    case "turn_result":
      return kept.filter((b) => b.final_uuid !== null);
    default:
      return kept;
  }
}
