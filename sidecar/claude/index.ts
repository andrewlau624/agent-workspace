// Agent Cockpit sidecar: one process hosting the Claude Agent SDK for every app-driven session.
//
// Protocol: newline-delimited JSON-RPC 2.0 over stdio.
//   requests  (stdin):  start, send, resume, fork, interrupt, close, list, messages, reply, ping, shutdown,
//                       models, set_model, set_permission_mode, set_effort, inspect,
//                       commands, account, mcp_status, plan_usage, live_state, stop_task, task_output, background_tasks,
//                       queue_list, queue_remove, queue_send_now, rewind_preview, rewind_files, rewind_conversation, live_sessions
//   responses (stdout): { jsonrpc, id, result } | { jsonrpc, id, error: { code, message } }
//   events    (stdout): { jsonrpc, method: "event", params: { type, sessionId, ... } }
//     type = message | state | permission_requested | question_asked | request_cancelled | finished
//            | closed (a session's process is about to go away: why, and what it held; see lifecycle.ts)
//            | init (what the session loaded) | usage (per assistant response and per turn) | compacted
//            | live (`event`: something the sidecar shaped itself: streamed text, a turn's result, the queue;
//              see stream.ts) | sdk (`sdkType`, `payload`: every other SDK message, as the SDK sent it)
// Nothing the SDK sends is dropped here: which `sdk` types the app shows is decided in
// crates/agents/src/live.rs, next to a test that fails when the SDK adds a type nobody decided on.
// stdout carries protocol lines only; diagnostics go to stderr.
//
// Runs under bun (`bun index.ts`) or node >= 22.6 (`node --experimental-strip-types index.ts`):
// the file uses erasable TypeScript syntax only.
import {
  query,
  forkSession,
  listSessions,
  getSessionMessages,
  type CanUseTool,
  type HookCallback,
  type ModelInfo,
  type Options,
  type PermissionResult,
  type PermissionUpdate,
  type Query,
  type SDKMessage,
  type SDKUserMessage,
} from "@anthropic-ai/claude-agent-sdk";
import { randomUUID } from "node:crypto";
import { createInterface } from "node:readline";
import { StreamState } from "./stream.ts";
import { overCap, singleFlight } from "./limits.ts";
import { Vault, mask, maskLine, redactMessage, reveal } from "./secrets.ts";
import { type CloseReason, type Json, type SessionState, type Tracked, closedEvent, newTurnSignals, nextAfterTurn, noteSignal, queueItems, restingState, runningTasks, startTurn, trackTask, turnFailure } from "./lifecycle.ts";

/** What the Rust side sends in `reply`. */
type Reply =
  | {
      type: "allow";
      always?: boolean;
      session?: boolean;
      updated_input?: Json | null;
      /** The permission mode to continue in (a plan approval: `accept_edits`, `auto`, `default`). */
      mode?: string | null;
      /** Which of the request's `suggestions` to apply, by index. Without it `always` applies them all. */
      suggestions?: number[] | null;
    }
  | { type: "deny"; message?: string | null; interrupt?: boolean }
  | { type: "answers"; answers: Record<string, string | string[]> }
  | { type: "cancel" };

interface Pending {
  sessionId: string;
  toolName: string;
  input: Json;
  suggestions?: PermissionUpdate[];
  resolve: (result: PermissionResult) => void;
}

interface Live extends Tracked<Queued> {
  query: Query;
  push: (message: SDKUserMessage) => void;
  end: () => void;
  idleTimer?: ReturnType<typeof setTimeout>;
  /** When the session last became idle (or was opened): the one idle longest is hibernated first. */
  idleSince: number;
  /** The SDK's `system:init` message, as sent in the `init` event; kept for `inspect`. */
  init?: Json;
  /** The model of the latest main-thread response. */
  lastModel?: string;
  stream: StreamState;
  /** Next-turn context not yet sent (`StartParams.context`, `send`'s `context`): it goes with the next message pushed. */
  context?: string;
}

/** An image or PDF sent along with a message. */
interface Attachment {
  mediaType: string;
  /** Base64, without a `data:` prefix. */
  data: string;
  name?: string;
}

interface Queued {
  id: string;
  text: string;
  attachments: Attachment[];
  queuedAt: string;
}

/** A read-only session: every Bash command runs in the OS sandbox, which cannot be switched off from inside, and cannot write to the session's folders. */
function readOnlySandbox(folders: string[]): NonNullable<Options["sandbox"]> {
  return { enabled: true, failIfUnavailable: true, allowUnsandboxedCommands: false, autoAllowBashIfSandboxed: false, filesystem: { denyWrite: folders } };
}

interface StartParams {
  cwd: string;
  prompt?: string;
  model?: string;
  permissionMode?: Options["permissionMode"];
  mcpServers?: Options["mcpServers"];
  /** Built-in tool allowlist; `[]` disables all built-in tools. Omitted = Claude Code defaults. */
  tools?: string[];
  env?: Record<string, string>;
  origin?: string;
  /** More folders the agent may work in besides `cwd` (the SDK's `additionalDirectories`, as `--add-dir`). */
  additionalDirectories?: string[];
  /** The SDK's `effort` option: low | medium | high | xhigh | max. */
  effort?: Options["effort"];
  /** With resume: continue from this transcript entry; later entries are left behind (conversation rewind). */
  resumeSessionAt?: string;
  attachments?: unknown;
  /** Agent profile: text appended to Claude Code's system prompt (`systemPrompt: { preset, append }`). */
  appendSystemPrompt?: string;
  /** Agent profile: tools that run without asking (the SDK's `allowedTools`). */
  allowedTools?: string[];
  /** Agent profile: tools removed from the session (the SDK's `disallowedTools`). */
  disallowedTools?: string[];
  /** Agent profile: "off" = no extended thinking; omitted = adaptive. */
  thinking?: "off";
  /** MCP servers this session is started without: never spawned (inline `settings.deniedMcpServers`; nothing is written to disk). */
  deniedMcpServers?: string[];
  /** Nothing under the session's folders can be written: Bash runs in the OS sandbox with writes there denied. */
  readOnly?: boolean;
  /** What the session is about (its project's issues, pull requests, sources, artifacts, worktrees): sent with the first message. */
  context?: string;
}

/** A live session with no activity for this long is closed (its CLI process exits); `send` resumes it. */
let idleCloseMs = Number(process.env.COCKPIT_SIDECAR_IDLE_MS ?? 10 * 60 * 1000);
/**
 * At most this many sessions keep a CLI process (measured: about 140 MB for `claude` itself plus every stdio
 * MCP server the user configured, 345 MB a session on the audit machine; docs/audit/memory.md). Opening one
 * more hibernates the session that has been idle longest: its process exits, `send` resumes it in place.
 * A session that is working, waiting for an answer, or running a background task is never hibernated, so
 * the cap is exceeded while more than that many are busy. 0 = no cap. Changed at run time with `limits`.
 */
let maxLive = Number(process.env.COCKPIT_SIDECAR_MAX_LIVE ?? 4);

/** A control request to a busy CLI gets this long before `inspect` reports the field as unavailable. */
const CONTROL_TIMEOUT_MS = Number(process.env.COCKPIT_SIDECAR_CONTROL_MS ?? 8000);

const PROBE_TIMEOUT_MS = 45_000;
/** Streamed text is sent on at most this often per block, so a fast response is not one event per token. */
const STREAM_FLUSH_MS = Number(process.env.COCKPIT_SIDECAR_STREAM_MS ?? 40);
/** How long the end of a turn waits for the context size before it is reported without it. */
const TURN_CONTEXT_TIMEOUT_MS = 2000;

const live = new Map<string, Live>();
/** The model list is only available from a running CLI: the last answer is kept for when none is live. */
let modelsCache: { models: ModelInfo[]; fetchedAt: string } | undefined;
const pending = new Map<string, Pending>();

/** Secrets pasted into each session's messages (secrets.ts), kept in memory only, across hibernation. */
const vaults = new Map<string, Vault>();

function vaultFor(sessionId: string): Vault {
  let vault = vaults.get(sessionId);
  if (!vault) vaults.set(sessionId, (vault = new Vault()));
  return vault;
}

/** A message with its secrets swapped for placeholders; the app is told which were found. */
function redactSecrets(sessionId: string, text: string): string {
  const { text: out, names } = redactMessage(text, vaultFor(sessionId));
  if (names.length > 0) emitLive(sessionId, { kind: "secrets_redacted", names });
  return out;
}

/** Before a tool runs: placeholders become the values. After: the values become placeholders again. */
function secretHooks(sessionId: string): Options["hooks"] {
  const before: HookCallback = async (input) => {
    const vault = vaults.get(sessionId);
    if (input.hook_event_name !== "PreToolUse" || !vault) return {};
    const { input: revealed, changed, missing } = reveal(input.tool_input, vault);
    if (missing.length > 0) {
      const list = missing.map((n) => `{{secret:${n}}}`).join(", ");
      return { hookSpecificOutput: { hookEventName: "PreToolUse", permissionDecision: "deny", permissionDecisionReason: `Agent Workspace does not hold ${list} (it may have restarted since the secret was pasted). Ask the user to paste it again.` } };
    }
    return changed ? { hookSpecificOutput: { hookEventName: "PreToolUse", updatedInput: revealed as Record<string, unknown> } } : {};
  };
  const after: HookCallback = async (input) => {
    const vault = vaults.get(sessionId);
    if (input.hook_event_name !== "PostToolUse" || !vault) return {};
    const { value, changed } = mask(input.tool_response, [vault]);
    return changed ? { hookSpecificOutput: { hookEventName: "PostToolUse", updatedToolOutput: value } } : {};
  };
  return { PreToolUse: [{ hooks: [before] }], PostToolUse: [{ hooks: [after] }] };
}

function write(line: Json): void {
  // Nothing the app shows or stores carries a pasted secret's value.
  process.stdout.write(maskLine(JSON.stringify(line), vaults.values()) + "\n");
}

function emit(type: string, sessionId: string, extra: Json = {}): void {
  write({ jsonrpc: "2.0", method: "event", params: { type, sessionId, ...extra } });
}

function log(message: string): void {
  process.stderr.write(`[sidecar] ${message}\n`);
}

/** An async iterable fed by `push`: the SDK's streaming-input mode, which keeps the session open across turns. */
function inputQueue(): { iterable: AsyncIterable<SDKUserMessage>; push: (m: SDKUserMessage) => void; end: () => void } {
  const buffered: SDKUserMessage[] = [];
  let wake: (() => void) | undefined;
  let ended = false;
  const iterable: AsyncIterable<SDKUserMessage> = {
    async *[Symbol.asyncIterator]() {
      for (;;) {
        while (buffered.length > 0) yield buffered.shift() as SDKUserMessage;
        if (ended) return;
        await new Promise<void>((resolve) => (wake = resolve));
        wake = undefined;
      }
    },
  };
  return {
    iterable,
    push: (m) => {
      buffered.push(m);
      wake?.();
    },
    end: () => {
      ended = true;
      wake?.();
    },
  };
}

function emitLive(sessionId: string, event: Json): void {
  emit("live", sessionId, { event });
}

/** The rest of the SDK's messages, untouched: `sdkType` is `type` or `type/subtype`. */
function emitSdk(sessionId: string, message: Json): void {
  const { session_id: _sessionId, ...payload } = message;
  const sdkType = typeof message.subtype === "string" ? `${message.type}/${message.subtype}` : String(message.type);
  emit("sdk", sessionId, { sdkType, payload });
}

function parseAttachments(value: unknown): Attachment[] {
  if (value === undefined || value === null) return [];
  if (!Array.isArray(value)) throw new Error("attachments must be an array");
  return value.map((item) => {
    const a = item as Partial<Attachment>;
    if (typeof a.mediaType !== "string" || typeof a.data !== "string" || a.data.length === 0) throw new Error("an attachment needs mediaType and base64 data");
    if (!a.mediaType.startsWith("image/") && a.mediaType !== "application/pdf") throw new Error(`cannot attach ${a.mediaType}: only images and PDFs`);
    return { mediaType: a.mediaType, data: a.data, ...(typeof a.name === "string" ? { name: a.name } : {}) };
  });
}

/**
 * The uuid is set here so it is known before the transcript echoes it: it is the id `rewindFiles`
 * takes, and the uuid of the prompt's record in the transcript file.
 */
function userMessage(text: string, attachments: Attachment[] = [], context?: string): SDKUserMessage & { uuid: string } {
  const blocks = attachments.map((a) =>
    a.mediaType === "application/pdf"
      ? { type: "document", source: { type: "base64", media_type: a.mediaType, data: a.data }, ...(a.name ? { title: a.name } : {}) }
      : { type: "image", source: { type: "base64", media_type: a.mediaType, data: a.data } },
  );
  // After the typed text, so the session is still named by what the user asked; the app shows it as a quiet "Context" step.
  const after = context ? [{ type: "text", text: `<system-reminder>\n${context}\n</system-reminder>` }] : [];
  const typed = text.length > 0 ? [{ type: "text", text }] : [];
  const content = blocks.length > 0 || after.length > 0 ? [...blocks, ...typed, ...after] : text;
  return { type: "user", uuid: randomUUID(), message: { role: "user", content }, parent_tool_use_id: null } as SDKUserMessage & { uuid: string };
}

/** Starts a turn with this message. Returns the message's uuid. */
function pushUser(session: Live, text: string, attachments: Attachment[]): string {
  const message = userMessage(text, attachments, session.context);
  session.context = undefined;
  startTurn(session);
  setState(session, "working");
  session.push(message);
  return message.uuid;
}

function emitQueue(session: Live): void {
  emitLive(session.sessionId, { kind: "queue_changed", items: queueItems(session), held: session.holdQueue });
}

/** Adds next-turn context (the Rust side's `next_turn` note) to what goes with the next message. */
function addContext(session: Live, context: unknown): void {
  if (typeof context !== "string" || context.trim().length === 0) return;
  session.context = session.context ? `${session.context}\n\n${context}` : context;
}

/** A turn ended: the oldest queued message becomes the next turn, unless the turn failed or was interrupted (held). */
function deliverQueued(session: Live, ok: boolean): void {
  const next = nextAfterTurn(session, ok);
  if (!next) {
    if (session.queue.length > 0) emitQueue(session);
    return;
  }
  const uuid = pushUser(session, next.text, next.attachments);
  emitQueue(session);
  emitLive(session.sessionId, { kind: "queue_delivered", id: next.id, uuid, text: next.text });
}

function setState(session: Live, state: SessionState): void {
  if (session.state === state) return;
  session.state = state;
  emit("state", session.sessionId, { state });
  if (session.idleTimer) clearTimeout(session.idleTimer);
  session.idleTimer = undefined;
  if (atRest(session)) {
    session.idleSince = Date.now();
    armIdleTimer(session);
  }
}

/** Nothing runs: idle, or a turn that failed. Background work is not rest. */
function atRest(session: Live): boolean {
  return session.state === "idle" || session.state === "failed";
}

/** The set of running tasks changed: the app is told, and a session resting on background work settles when it ends. */
function tasksChanged(session: Live): void {
  emitLive(session.sessionId, { kind: "tasks_running", tasks: runningTasks(session) });
  if (session.busy || session.state === "waiting" || session.state === "failed") return;
  setState(session, restingState(session));
  enforceCap();
}

function armIdleTimer(session: Live): void {
  if (session.idleTimer) clearTimeout(session.idleTimer);
  session.idleTimer = undefined;
  if (!atRest(session) || idleCloseMs <= 0) return;
  const wait = Math.max(0, session.idleSince + idleCloseMs - Date.now());
  session.idleTimer = setTimeout(() => hibernate(session.sessionId, "idle"), wait);
}

/** Closes an idle session's process (`closed` says so); its transcript stays and `send` resumes it. */
function hibernate(sessionId: string, reason: "idle" | "cap"): void {
  closeSession(sessionId, reason);
}

/** Hibernates idle sessions, longest idle first, until at most `maxLive` are live. `keep` is the one being opened. */
function enforceCap(keep?: string): void {
  const candidates = [...live.values()].map((s) => ({
    sessionId: s.sessionId,
    idleSince: s.idleSince,
    // Nothing running, nothing queued, no answer awaited, no background task that closing would kill.
    idle: atRest(s) && !s.busy && s.queue.length === 0 && runningTasks(s).length === 0 && s.sessionId !== keep,
  }));
  for (const sessionId of overCap(candidates, maxLive)) hibernate(sessionId, "cap");
}

/**
 * Closes a session's process. `closed` goes out first, with the state it was in, its queue, its running
 * tasks and its open questions, so the app records the stop (or the rest) before the session is gone.
 * Open questions are released without `request_cancelled`: their inbox items stay answerable and the
 * answer reaches the session when it is resumed.
 */
function closeSession(sessionId: string, reason: CloseReason): boolean {
  const session = live.get(sessionId);
  if (!session) return false;
  emit("closed", sessionId, closedEvent(session, reason, pendingOf(sessionId)));
  if (session.idleTimer) clearTimeout(session.idleTimer);
  live.delete(sessionId);
  session.stream.reset();
  releasePending(sessionId, "session closed");
  session.end();
  session.query.close();
  return true;
}

function pendingOf(sessionId: string): string[] {
  return [...pending].filter(([, p]) => p.sessionId === sessionId).map(([requestId]) => requestId);
}

/** Ends the SDK's wait on the session's open requests without withdrawing them from the user. */
function releasePending(sessionId: string, reason: string): void {
  for (const [requestId, p] of pending) {
    if (p.sessionId !== sessionId) continue;
    pending.delete(requestId);
    p.resolve({ behavior: "deny", message: reason });
  }
}

/** Permissions and AskUserQuestion both arrive here and stay pending until the Rust side sends `reply`. */
function canUseToolFor(sessionId: string): CanUseTool {
  return (toolName, input, options) =>
    // The app's own tools (publish an artifact, ask the user, notify) never need the user's permission.
    toolName.startsWith("mcp__cockpit__") ? Promise.resolve<PermissionResult>({ behavior: "allow", updatedInput: input }) :
    new Promise<PermissionResult>((resolve) => {
      const requestId = randomUUID();
      const session = live.get(sessionId);
      pending.set(requestId, { sessionId, toolName, input, suggestions: options.suggestions, resolve });
      options.signal.addEventListener("abort", () => {
        if (!pending.delete(requestId)) return;
        resolve({ behavior: "deny", message: "aborted" });
        emit("request_cancelled", sessionId, { requestId, reason: "aborted" });
      });
      if (session) setState(session, "waiting");
      if (toolName === "AskUserQuestion") {
        emit("question_asked", sessionId, { requestId, toolUseId: options.toolUseID, agentId: options.agentID ?? null, questions: input.questions ?? [] });
      } else {
        // `ExitPlanMode` is the plan asking for approval: its input is `{ plan, planFilePath }`.
        const plan = toolName === "ExitPlanMode";
        emit("permission_requested", sessionId, {
          requestId,
          requestKind: plan ? "plan" : "tool",
          plan: plan && typeof input.plan === "string" ? input.plan : null,
          planFilePath: plan && typeof input.planFilePath === "string" ? input.planFilePath : null,
          toolUseId: options.toolUseID,
          toolName,
          input,
          title: options.title ?? null,
          displayName: options.displayName ?? null,
          description: options.description ?? null,
          decisionReason: options.decisionReason ?? null,
          blockedPath: options.blockedPath ?? null,
          canAlwaysAllow: (options.suggestions?.length ?? 0) > 0 && !options.suppressAlwaysAllowRule,
          // The rules "always allow" would save, each with the settings file it would be written to.
          suggestions: options.suggestions ?? [],
          // Set when a subagent asks, not the main thread.
          agentId: options.agentID ?? null,
          mcpServer: options.mcpServer ?? null,
          matchedAskRule: options.matchedAskRule ?? null,
          defaultToNo: options.defaultToNo ?? false,
        });
      }
    });
}

function toPermissionResult(p: Pending, reply: Reply): PermissionResult {
  switch (reply.type) {
    case "allow": {
      const picked = reply.suggestions ? reply.suggestions.map((i) => p.suggestions?.[i]).filter((s): s is PermissionUpdate => s !== undefined) : undefined;
      const rules = reply.session ? sessionRules(p) : picked ? picked : reply.always && p.suggestions?.length ? p.suggestions : [];
      const mode = reply.mode ? SDK_MODE[reply.mode] : undefined;
      if (reply.mode && !mode) throw new Error(`unknown permission mode: ${reply.mode}`);
      const updates: PermissionUpdate[] = [...rules, ...(mode ? [{ type: "setMode", mode, destination: "session" } as PermissionUpdate] : [])];
      // The app saw the input masked: an edited input it sends back has placeholders, not values.
      const updated = reply.updated_input ? (reveal(reply.updated_input, vaultFor(p.sessionId)).input as Record<string, unknown>) : p.input;
      return { behavior: "allow", updatedInput: updated, ...(updates.length > 0 ? { updatedPermissions: updates } : {}) };
    }
    case "answers": {
      // AskUserQuestion: answers keyed by question text; multi-select labels are joined with ", ".
      const answers: Record<string, string> = {};
      for (const [question, value] of Object.entries(reply.answers)) {
        answers[question] = Array.isArray(value) ? value.join(", ") : String(value);
      }
      return { behavior: "allow", updatedInput: { ...p.input, answers } };
    }
    case "deny":
      return { behavior: "deny", message: reply.message ?? "Denied from Agent Cockpit", interrupt: reply.interrupt ?? false };
    case "cancel":
      return { behavior: "deny", message: "Dismissed from Agent Cockpit", interrupt: false };
    default:
      throw new Error(`unknown reply type: ${JSON.stringify(reply)}`);
  }
}

/** The Rust side's spelling of a permission mode (`cockpit_agents::types::PermissionMode`) → the SDK's. */
const SDK_MODE: Record<string, NonNullable<Options["permissionMode"]>> = {
  default: "default",
  accept_edits: "acceptEdits",
  plan: "plan",
  bypass_permissions: "bypassPermissions",
  dont_ask: "dontAsk",
  auto: "auto",
};

/**
 * "Allow all similar for this session": the rules Claude Code suggested for this request, kept in
 * the session only (`destination: "session"`, nothing written to a settings file). Without a
 * suggestion, a rule for the whole tool.
 */
function sessionRules(p: Pending): PermissionUpdate[] {
  const suggested = (p.suggestions ?? []).filter((s) => s.type === "addRules" || s.type === "addDirectories");
  if (suggested.length > 0) return suggested.map((s) => ({ ...s, destination: "session" }) as PermissionUpdate);
  return [{ type: "addRules", rules: [{ toolName: p.toolName }], behavior: "allow", destination: "session" }];
}

/** Opens a live streaming-input session. `resume` continues an existing transcript under the same id. */
function open(sessionId: string, params: StartParams, resume: boolean): Live {
  const existing = live.get(sessionId);
  if (existing) return existing;
  const input = inputQueue();
  const options: Options = {
    cwd: params.cwd,
    canUseTool: canUseToolFor(sessionId),
    hooks: secretHooks(sessionId),
    env: {
      ...process.env,
      ...(params.env ?? {}),
      COCKPIT_ORIGIN: params.origin ?? "app",
      COCKPIT_SESSION_ID: sessionId,
      CLAUDE_AGENT_SDK_CLIENT_APP: "agent-cockpit/0.1.0",
    },
    stderr: (data) => log(`claude[${sessionId.slice(0, 8)}] ${data.trimEnd()}`),
    ...(resume ? { resume: sessionId } : { sessionId }),
    ...(resume && params.resumeSessionAt ? { resumeSessionAt: params.resumeSessionAt } : {}),
    // Claude Code's own system prompt. Left out, the SDK sends none at all (measured with
    // `getContextUsage`: no "System prompt" category, against 3.1k tokens with the preset).
    systemPrompt: { type: "preset", preset: "claude_code", ...(params.appendSystemPrompt ? { append: params.appendSystemPrompt } : {}) },
    // The SDK's default when omitted, named so that it stays: user, project and local settings, CLAUDE.md, skills.
    settingSources: ["user", "project", "local"],
    // Text and thinking as they are written (`stream_event`, see stream.ts).
    includePartialMessages: true,
    thinking: params.thinking === "off" ? { type: "disabled" } : { type: "adaptive", display: "summarized" },
    // The whole subagent conversation, not only its tool calls.
    forwardSubagentText: true,
    agentProgressSummaries: true,
    // Background tasks survive an interrupt and are stopped one by one (`stop_task`).
    perTaskStopAffordance: true,
    // Files are backed up before each edit, so `rewind_files` can restore them to any earlier prompt.
    enableFileCheckpointing: true,
    ...(params.model ? { model: params.model } : {}),
    ...(params.permissionMode ? { permissionMode: params.permissionMode } : {}),
    ...(params.permissionMode === "bypassPermissions" ? { allowDangerouslySkipPermissions: true } : {}),
    ...(params.mcpServers ? { mcpServers: params.mcpServers } : {}),
    ...(params.tools ? { tools: params.tools } : {}),
    ...(params.additionalDirectories?.length ? { additionalDirectories: params.additionalDirectories } : {}),
    ...(params.effort ? { effort: params.effort } : {}),
    ...(params.allowedTools?.length ? { allowedTools: params.allowedTools } : {}),
    ...(params.disallowedTools?.length ? { disallowedTools: params.disallowedTools } : {}),
    ...(params.deniedMcpServers?.length ? { settings: { deniedMcpServers: params.deniedMcpServers.map((serverName) => ({ serverName })) } } : {}),
    ...(params.readOnly ? { sandbox: readOnlySandbox([params.cwd, ...(params.additionalDirectories ?? [])]) } : {}),
    ...(process.env.COCKPIT_CLAUDE_PATH ? { pathToClaudeCodeExecutable: process.env.COCKPIT_CLAUDE_PATH } : {}),
  };
  const q = query({ prompt: input.iterable, options });
  const session: Live = {
    sessionId,
    query: q,
    push: input.push,
    end: input.end,
    state: "idle",
    idleSince: Date.now(),
    stream: new StreamState((event) => emitLive(sessionId, event), STREAM_FLUSH_MS),
    busy: false,
    queue: [],
    holdQueue: false,
    tasks: new Map(),
    background: new Map(),
    turn: newTurnSignals(),
    ...(params.context ? { context: params.context } : {}),
  };
  live.set(sessionId, session);
  void pump(session);
  enforceCap(sessionId);
  return session;
}

async function pump(session: Live): Promise<void> {
  const { sessionId } = session;
  try {
    // One at a time: a turn's end waits a moment for the context size, and nothing may overtake it.
    for await (const message of session.query) await forward(session, message);
    if (live.get(sessionId) === session) {
      live.delete(sessionId);
      emit("state", sessionId, { state: "done" });
    }
  } catch (error) {
    // The Claude Code process died under a session nobody closed: the app records the stop from `closed`.
    if (live.get(sessionId) !== session) return;
    emit("closed", sessionId, closedEvent(session, "process_exit", pendingOf(sessionId), String((error as Error)?.message ?? error)));
    live.delete(sessionId);
    if (session.idleTimer) clearTimeout(session.idleTimer);
    session.stream.reset();
    releasePending(sessionId, "session failed");
  }
}

async function forward(session: Live, message: SDKMessage): Promise<void> {
  const { sessionId } = session;
  switch (message.type) {
    case "stream_event":
      session.stream.onEvent(message.event as unknown as Json, message.parent_tool_use_id);
      return;
    case "assistant":
    case "user": {
      const raw = message as unknown as Json;
      const uuid = typeof raw.uuid === "string" ? raw.uuid : null;
      const parent = message.parent_tool_use_id ?? null;
      if (message.type === "assistant") {
        emitUsage(sessionId, message.message as unknown as Json, Boolean(parent));
        if (!parent && message.message.model !== "<synthetic>") session.lastModel = message.message.model;
        session.stream.onFinalBlock(message.message.id, uuid, parent);
        // Why a response failed (authentication_failed, billing_error, rate_limit, overloaded, ...).
        noteSignal(session, raw);
        if (message.error) emitLive(sessionId, { kind: "assistant_error", error: message.error, message_id: message.message.id, text: contentText(message.message.content), parent_tool_use_id: parent });
        // What a slash command printed (`/context`, `/cost`): a synthetic message marked with its source.
        if (typeof raw.local_command_source === "string") emitLive(sessionId, { kind: "local_command_output", content: contentText(message.message.content), uuid });
      }
      // With `parentToolUseId` set the message belongs to a subagent: the Rust side keeps it out of
      // the main conversation and sends it on with its parent tool call.
      emit("message", sessionId, {
        role: message.type,
        uuid,
        parentToolUseId: parent,
        agentId: raw.agent_id ?? null,
        subagentType: raw.subagent_type ?? null,
        // The tool's structured output (an edit's patch, the todo list), which the content text flattens.
        toolUseResult: raw.tool_use_result ?? null,
        message: message.message as unknown as Json,
      });
      if (!parent && session.state !== "waiting") setState(session, "working");
      return;
    }
    case "result": {
      const ok = message.subtype === "success" && !message.is_error;
      const result = message as unknown as Json;
      session.stream.reset();
      session.busy = false;
      // How the turn ended and why, before the events that close it.
      emitLive(sessionId, {
        kind: "turn_result",
        ok,
        subtype: message.subtype,
        terminal_reason: result.terminal_reason ?? null,
        api_error_status: result.api_error_status ?? null,
        stop_reason: message.stop_reason ?? null,
        errors: result.errors ?? [],
        permission_denials: message.permission_denials ?? [],
        num_turns: message.num_turns ?? null,
        duration_ms: message.duration_ms ?? null,
        duration_api_ms: message.duration_api_ms ?? null,
        total_cost_usd: message.total_cost_usd ?? null,
        model_usage: message.modelUsage ?? null,
        fast_mode_state: result.fast_mode_state ?? null,
        local_command: result.local_command ?? null,
      });
      // State first, so `finished` is the last event of a turn. A failed turn stays failed until the next one;
      // a turn whose subagents or background tasks still run rests in `background`.
      // An interrupted turn is the user's stop, not a failure.
      setState(session, ok || session.turn.interrupted ? restingState(session) : "failed");
      // What fills the context window now and how big the window is, as `/context` counts them
      // (the `contextWindow` in the result's `modelUsage` is the model's maximum, not this session's
      // window). Answered from local numbers; skipped if Claude Code does not answer at once.
      const context = live.get(sessionId) === session ? (await settle(session.query.getContextUsage({ detail: "summary" }), TURN_CONTEXT_TIMEOUT_MS)).value : undefined;
      // Before `finished`, which stays the last event of a turn. `costUsd` is the session's total so far.
      emit("usage", sessionId, {
        kind: "turn",
        model: session.lastModel ?? null,
        usage: (message.usage ?? null) as Json | null,
        contextTokens: context?.totalTokens ?? null,
        contextWindow: context?.maxTokens ?? null,
        costUsd: message.total_cost_usd ?? null,
        durationMs: message.duration_ms ?? null,
        durationApiMs: message.duration_api_ms ?? null,
        numTurns: message.num_turns ?? null,
      });
      emit("finished", sessionId, {
        ok,
        result: message.subtype === "success" ? message.result : null,
        error: ok ? null : message.subtype === "success" ? message.result : (message.errors ?? []).join("; ") || message.subtype,
        // How it failed, from typed fields: the Rust side classifies the stop from this.
        failure: ok ? null : turnFailure(result, session),
        costUsd: message.total_cost_usd ?? null,
        numTurns: message.num_turns ?? null,
      });
      if (live.get(sessionId) === session) deliverQueued(session, ok);
      // After the turn's last event: a session that was busy when the cap was reached may be idle now.
      enforceCap();
      return;
    }
    case "system":
      if (message.subtype === "init") {
        session.init = {
          model: message.model,
          cwd: message.cwd,
          permissionMode: message.permissionMode,
          claudeCodeVersion: message.claude_code_version ?? null,
          effort: message.effort ?? null,
          tools: message.tools ?? [],
          mcpServers: message.mcp_servers ?? [],
          skills: message.skills ?? [],
          slashCommands: message.slash_commands ?? [],
          agents: message.agents ?? [],
          plugins: (message.plugins ?? []).map((p) => p.name),
          outputStyle: message.output_style ?? null,
          apiKeySource: message.apiKeySource ?? null,
          // Commands that only make sense in a terminal: left out of the app's slash menu.
          terminalSlashCommands: message.terminal_slash_commands ?? [],
          pluginErrors: message.plugin_errors ?? [],
        };
        emit("init", sessionId, session.init);
      } else if (message.subtype === "compact_boundary") {
        const meta = message.compact_metadata;
        emit("compacted", sessionId, { trigger: meta.trigger, preTokens: meta.pre_tokens, postTokens: meta.post_tokens ?? null, durationMs: meta.duration_ms ?? null });
      } else if (message.subtype === "session_state_changed") {
        // At rest: where the turn left it (failed stays failed until the next turn; background while tasks run).
        if (message.state === "idle") {
          if (session.state !== "failed") setState(session, restingState(session));
        } else setState(session, message.state === "running" ? "working" : "waiting");
      } else {
        const raw = message as unknown as Json;
        if (message.subtype === "status" && message.permissionMode && session.init) session.init.permissionMode = message.permissionMode;
        const changed = trackTask(session, raw);
        emitSdk(sessionId, raw);
        if (changed) tasksChanged(session);
      }
      return;
    default:
      // Everything else goes on as it is, including message types this SDK version does not declare.
      noteSignal(session, message as unknown as Json);
      emitSdk(sessionId, message as unknown as Json);
      return;
  }
}

/** The text of a message's content (a string, or the text blocks of an array). */
function contentText(content: unknown): string {
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  return content.map((block) => (block && typeof block === "object" && (block as Json).type === "text" ? String((block as Json).text ?? "") : "")).join("");
}

/** One assistant API response's token usage; `subagent` when it belongs to a Task/Agent tool call. */
function emitUsage(sessionId: string, message: Json, subagent: boolean): void {
  if (!message.usage) return;
  emit("usage", sessionId, { kind: "message", messageId: message.id ?? null, model: message.model ?? null, usage: message.usage as Json, subagent });
}

/** Resolves to `{ value }`, or to `{ error }` when the call fails or the CLI does not answer in time. */
async function settle<T>(call: Promise<T>, timeoutMs = CONTROL_TIMEOUT_MS): Promise<{ value?: T; error?: string }> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<{ error: string }>((resolve) => {
    timer = setTimeout(() => resolve({ error: `no answer from Claude Code within ${timeoutMs} ms` }), timeoutMs);
  });
  try {
    return await Promise.race([call.then((value) => ({ value })), timeout]);
  } catch (error) {
    return { error: String((error as Error)?.message ?? error) };
  } finally {
    if (timer) clearTimeout(timer);
  }
}

/**
 * The models Claude Code offers this account. The list comes from a running CLI (its `initialize`
 * answer): a live session when there is one, else the cached last answer, else a short-lived CLI
 * that is opened with no prompt (no model call is made) and closed again.
 */
async function listModels(params: Json): Promise<Json> {
  const preferred = typeof params.sessionId === "string" ? live.get(params.sessionId) : undefined;
  const session = preferred ?? live.values().next().value;
  if (session) {
    const answer = await settle(session.query.supportedModels());
    if (answer.value) {
      modelsCache = { models: answer.value, fetchedAt: new Date().toISOString() };
      return { models: answer.value, source: "live", fetchedAt: modelsCache.fetchedAt };
    }
  }
  if (modelsCache && params.refresh !== true) return { models: modelsCache.models, source: "cached", fetchedAt: modelsCache.fetchedAt };
  // One probe at a time: the UI asks again on every database change, and each probe is a whole Claude
  // Code process with the user's MCP servers. Unshared, 49 of them (2.9 GB) were running 90 s after
  // Settings was opened on a busy database (docs/audit/memory.md).
  return probes.run("models", () => probeModels(params));
}

async function probeModels(params: Json): Promise<Json> {
  const input = inputQueue();
  const probe = query({
    prompt: input.iterable,
    options: {
      cwd: typeof params.cwd === "string" ? params.cwd : process.cwd(),
      persistSession: false,
      // Not the user's work: cockpit's hooks record nothing for it (`COCKPIT_INTERNAL`, crates/cli).
      env: { ...process.env, COCKPIT_INTERNAL: "1" },
      stderr: (data) => log(`claude[models] ${data.trimEnd()}`),
      ...(process.env.COCKPIT_CLAUDE_PATH ? { pathToClaudeCodeExecutable: process.env.COCKPIT_CLAUDE_PATH } : {}),
    },
  });
  try {
    // A cold start of Claude Code: usually 1-2 s, much longer on a busy machine.
    const answer = await settle(probe.supportedModels(), PROBE_TIMEOUT_MS);
    if (!answer.value) throw new Error(`could not list models: ${answer.error}`);
    modelsCache = { models: answer.value, fetchedAt: new Date().toISOString() };
    return { models: answer.value, source: "probe", fetchedAt: modelsCache.fetchedAt };
  } finally {
    input.end();
    probe.close();
  }
}

/**
 * What only a running CLI knows about a session: its init info, MCP server status and the context
 * breakdown. `detail: "summary"` answers from the last response's usage and local estimates, so
 * reading it makes no API call. Each part is `{ value }` or `{ error }`.
 */
async function inspectLive(sessionId: string): Promise<Json> {
  const session = live.get(sessionId);
  if (!session) return { live: false };
  const [context, mcp] = await Promise.all([settle(session.query.getContextUsage({ detail: "summary" })), settle(session.query.mcpServerStatus())]);
  return {
    live: true,
    state: session.state,
    init: session.init ?? null,
    context: context.value ? { value: slimContext(context.value as unknown as Json) } : { error: context.error ?? "unavailable" },
    mcpServers: mcp.value
      ? { value: mcp.value.map((s) => ({ name: s.name, status: s.status, error: s.error ?? null, scope: s.scope ?? null, source: s.source ?? null, toolCount: s.tools ? s.tools.length : null })) }
      : { error: mcp.error ?? "unavailable" },
  };
}

/** Probes in flight, by what they ask: whoever asks the same thing meanwhile gets the same answer. */
const probes = singleFlight();

/**
 * A short-lived Claude Code process in `cwd` (no prompt, no model call, nothing saved) to ask one thing.
 * Asking the same thing of the same folder while a probe runs waits for that probe instead of starting another.
 */
function withProbe<T>(cwd: string, what: string, ask: (q: Query) => Promise<T>): Promise<T> {
  return probes.run(`${what}\n${cwd}`, () => runProbe(cwd, what, ask));
}

async function runProbe<T>(cwd: string, what: string, ask: (q: Query) => Promise<T>): Promise<T> {
  const input = inputQueue();
  const probe = query({
    prompt: input.iterable,
    options: {
      cwd,
      persistSession: false,
      systemPrompt: { type: "preset", preset: "claude_code" },
      env: { ...process.env, COCKPIT_INTERNAL: "1" },
      stderr: (data) => log(`claude[${what}] ${data.trimEnd()}`),
      ...(process.env.COCKPIT_CLAUDE_PATH ? { pathToClaudeCodeExecutable: process.env.COCKPIT_CLAUDE_PATH } : {}),
    },
  });
  try {
    const answer = await settle(ask(probe), PROBE_TIMEOUT_MS);
    if (answer.value === undefined) throw new Error(`could not read ${what}: ${answer.error}`);
    return answer.value;
  } finally {
    input.end();
    probe.close();
  }
}

/** The last `commands` answer per folder: commands, skills and agents depend on the project. */
const commandsCache = new Map<string, Json>();

/**
 * What the slash menu lists: every command and skill Claude Code accepts here (name, description,
 * argument hint), and the agents it can delegate to. From the live session when there is one, else
 * the cached answer for the folder, else a short-lived process.
 */
async function listCommands(params: Json): Promise<Json> {
  const session = typeof params.sessionId === "string" ? live.get(params.sessionId) : undefined;
  const cwd = typeof params.cwd === "string" ? params.cwd : session ? String(session.init?.cwd ?? process.cwd()) : process.cwd();
  const read = async (q: Query, terminalOnly: string[]) => {
    const [commands, agents] = await Promise.all([q.supportedCommands(), q.supportedAgents()]);
    return { commands: commands.filter((c) => !terminalOnly.includes(c.name)), agents };
  };
  if (session) {
    const answer = await settle(read(session.query, (session.init?.terminalSlashCommands as string[] | undefined) ?? []));
    if (answer.value) {
      const result = { ...answer.value, skills: (session.init?.skills as string[] | undefined) ?? [], source: "live" };
      commandsCache.set(cwd, result);
      return result;
    }
  }
  const cached = commandsCache.get(cwd);
  if (cached && params.refresh !== true) return { ...cached, source: "cached" };
  const result = { ...(await withProbe(cwd, "commands", (q) => read(q, []))), skills: [] as string[], source: "probe" };
  commandsCache.set(cwd, result);
  return result;
}

/** The context answer without its rendering grid. */
function slimContext(context: Json): Json {
  const { gridRows: _gridRows, ...rest } = context;
  return rest;
}

function requireString(params: Json, key: string): string {
  const value = params[key];
  if (typeof value !== "string" || value.length === 0) throw new Error(`missing string param "${key}"`);
  return value;
}

async function handle(method: string, params: Json): Promise<unknown> {
  switch (method) {
    case "ping":
      return { ok: true, pid: process.pid, live: live.size, pending: pending.size, maxLive, idleMs: idleCloseMs };
    case "limits": {
      // Sets what is given, answers what is in effect.
      if (typeof params.maxLive === "number" && params.maxLive >= 0) maxLive = Math.floor(params.maxLive);
      if (typeof params.idleMs === "number" && params.idleMs >= 0) {
        idleCloseMs = params.idleMs;
        for (const session of live.values()) armIdleTimer(session);
      }
      enforceCap();
      return { maxLive, idleMs: idleCloseMs, live: live.size };
    }
    case "is_live":
      return { live: live.has(requireString(params, "sessionId")) };
    case "live_sessions":
      // Every hosted session's state and running tasks: what an app that fell behind on events reads again.
      return { sessions: [...live.values()].map((s) => ({ sessionId: s.sessionId, state: s.state, tasks: runningTasks(s) })) };
    case "start": {
      const start = params as unknown as StartParams;
      requireString(params, "cwd");
      const sessionId = randomUUID();
      const attachments = parseAttachments(start.attachments);
      const session = open(sessionId, start, false);
      const uuid = start.prompt || attachments.length > 0 ? pushUser(session, redactSecrets(sessionId, start.prompt ?? ""), attachments) : null;
      return { sessionId, uuid };
    }
    case "resume": {
      const sessionId = requireString(params, "sessionId");
      requireString(params, "cwd");
      open(sessionId, params as unknown as StartParams, true);
      return { sessionId };
    }
    case "send": {
      const sessionId = requireString(params, "sessionId");
      const text = redactSecrets(sessionId, requireString(params, "text"));
      let session = live.get(sessionId);
      if (!session) {
        // Not live (never opened by this process, or closed when idle): resume it first.
        session = open(sessionId, { ...(params as unknown as StartParams), cwd: requireString(params, "cwd"), context: undefined }, true);
      }
      // What the app has to tell the agent goes with this message (or with the queued one, when it starts).
      addContext(session, params.context);
      const attachments = parseAttachments(params.attachments);
      // `queue: true` (the composer): a message sent while a turn runs waits for the turn to end.
      // Without it the message goes to Claude Code at once, which reads it at its next step.
      if (params.queue === true && session.busy) {
        const queued: Queued = { id: randomUUID(), text, attachments, queuedAt: new Date().toISOString() };
        session.queue.push(queued);
        emitQueue(session);
        return { ok: true, queued: true, queueId: queued.id, uuid: null };
      }
      return { ok: true, queued: false, queueId: null, uuid: pushUser(session, text, attachments) };
    }
    case "queue_list": {
      const session = live.get(requireString(params, "sessionId"));
      return { items: session ? queueItems(session) : [], held: session?.holdQueue ?? false };
    }
    case "queue_remove": {
      const session = live.get(requireString(params, "sessionId"));
      const index = session ? session.queue.findIndex((q) => q.id === requireString(params, "queueId")) : -1;
      if (!session || index < 0) return { removed: false };
      session.queue.splice(index, 1);
      emitQueue(session);
      return { removed: true };
    }
    case "queue_send_now": {
      // Hands a queued message to Claude Code now instead of at the end of the turn.
      const session = live.get(requireString(params, "sessionId"));
      const index = session ? session.queue.findIndex((q) => q.id === requireString(params, "queueId")) : -1;
      if (!session || index < 0) return { sent: false, uuid: null };
      const [next] = session.queue.splice(index, 1);
      const uuid = pushUser(session, next.text, next.attachments);
      emitQueue(session);
      emitLive(session.sessionId, { kind: "queue_delivered", id: next.id, uuid, text: next.text });
      return { sent: true, uuid };
    }
    case "commands":
      return listCommands(params);
    case "account": {
      const session = typeof params.sessionId === "string" ? live.get(params.sessionId) : undefined;
      const account = session ? (await settle(session.query.accountInfo())).value : undefined;
      return { account: account ?? (await withProbe(typeof params.cwd === "string" ? params.cwd : process.cwd(), "account", (q) => q.accountInfo())) };
    }
    case "mcp_status": {
      const session = live.get(requireString(params, "sessionId"));
      if (!session) return { live: false };
      return { live: true, servers: await session.query.mcpServerStatus() };
    }
    case "mcp_toggle": {
      // Stops or starts one server of an open session. The CLI remembers it for the session's folder.
      const session = live.get(requireString(params, "sessionId"));
      if (!session) return { live: false };
      const answer = await settle(session.query.toggleMcpServer(requireString(params, "name"), params.enabled === true));
      return answer.error ? { live: true, error: answer.error } : { live: true };
    }
    case "mcp_reconnect": {
      const session = live.get(requireString(params, "sessionId"));
      if (!session) return { live: false };
      const answer = await settle(session.query.reconnectMcpServer(requireString(params, "name")));
      return answer.error ? { live: true, error: answer.error } : { live: true };
    }
    case "plan_usage": {
      // The plan's 5-hour and weekly windows. The SDK marks this call experimental: any failure reads as unavailable.
      const session = live.get(requireString(params, "sessionId"));
      if (!session) return { live: false };
      const answer = await settle(session.query.usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET({ skipBehaviors: true }));
      return answer.value ? { live: true, usage: answer.value } : { live: true, error: answer.error ?? "unavailable" };
    }
    case "live_state": {
      // What a view that opens in the middle of a turn has missed.
      const session = live.get(requireString(params, "sessionId"));
      if (!session) return { live: false };
      return { live: true, busy: session.busy, streaming: session.stream.snapshot(), queue: queueItems(session), queueHeld: session.holdQueue, tasks: [...session.tasks.values()], permissionMode: session.init?.permissionMode ?? null };
    }
    case "stop_task": {
      const session = live.get(requireString(params, "sessionId"));
      if (!session) return { stopped: false };
      await session.query.stopTask(requireString(params, "taskId"));
      return { stopped: true };
    }
    case "task_output": {
      // The end of a background shell's or Monitor's output (its last 8 KiB), for a host to poll while it runs.
      // `getTaskOutput` is on the SDK's Query object (the `get_task_output` control request) but not in its typings yet.
      const session = live.get(requireString(params, "sessionId"));
      if (!session) return { live: false };
      const read = (session.query as unknown as { getTaskOutput(taskId: string): Promise<{ output: string; total_bytes: number; truncated: boolean }> }).getTaskOutput;
      if (typeof read !== "function") throw new Error("this Agent SDK cannot read a task's output");
      const answer = await read.call(session.query, requireString(params, "taskId"));
      return { live: true, output: answer.output, truncated: answer.truncated };
    }
    case "background_tasks": {
      // Moves a running foreground tool call (or all of them) to the background.
      const session = live.get(requireString(params, "sessionId"));
      if (!session) return { backgrounded: false };
      return { backgrounded: await session.query.backgroundTasks(typeof params.toolUseId === "string" ? params.toolUseId : undefined) };
    }
    case "rewind_preview":
    case "rewind_files": {
      // Restores every file the session changed since the prompt `messageId` (a user message's uuid)
      // to what it was when that prompt was sent. `rewind_preview` only reports what would change.
      const session = live.get(requireString(params, "sessionId"));
      if (!session) return { live: false };
      const result = await session.query.rewindFiles(requireString(params, "messageId"), { dryRun: method === "rewind_preview" });
      return { live: true, ...result };
    }
    case "rewind_conversation": {
      // The SDK has no call for this: the process is closed and the session resumed from an earlier
      // entry. What came after stays in the transcript file as a branch nothing continues.
      const sessionId = requireString(params, "sessionId");
      requireString(params, "cwd");
      requireString(params, "resumeSessionAt");
      const current = live.get(sessionId);
      if (current && (current.busy || current.state === "waiting")) throw new Error("the conversation can be rewound once this turn has ended");
      closeSession(sessionId, "rewind");
      open(sessionId, params as unknown as StartParams, true);
      return { sessionId };
    }
    case "models":
      return listModels(params);
    case "set_model": {
      // Applies to the next response of a live session, also in the middle of a turn. Not live: the caller stores it for the next reopen.
      const session = live.get(requireString(params, "sessionId"));
      if (!session) return { applied: false };
      await session.query.setModel(requireString(params, "model"));
      return { applied: true };
    }
    case "set_permission_mode": {
      const session = live.get(requireString(params, "sessionId"));
      if (!session) return { applied: false };
      const mode = requireString(params, "mode") as NonNullable<Options["permissionMode"]>;
      try {
        const answer = await session.query.setPermissionMode(mode);
        // The mode now in effect, which is not always the one asked for.
        return { applied: true, mode: answer?.mode ?? mode };
      } catch (error) {
        // Claude Code takes `bypassPermissions` only from a process launched with it allowed. At rest the
        // process is closed here: the next message reopens the session (same id) in the stored mode.
        if (mode !== "bypassPermissions") throw error;
        if (session.state === "working" || session.state === "waiting") throw new Error("Bypass can be turned on once this turn has ended");
        closeSession(session.sessionId, "bypass");
        return { applied: false };
      }
    }
    case "set_effort": {
      const session = live.get(requireString(params, "sessionId"));
      if (!session) return { applied: false };
      await session.query.applyFlagSettings({ effortLevel: requireString(params, "effort") as NonNullable<Options["effort"]> });
      return { applied: true };
    }
    case "inspect":
      return inspectLive(requireString(params, "sessionId"));
    case "fork": {
      const sessionId = requireString(params, "sessionId");
      const result = await forkSession(sessionId, {
        ...(typeof params.dir === "string" ? { dir: params.dir } : {}),
        ...(typeof params.upToMessageId === "string" ? { upToMessageId: params.upToMessageId } : {}),
        ...(typeof params.title === "string" ? { title: params.title } : {}),
      });
      return { sessionId: result.sessionId };
    }
    case "interrupt": {
      const session = live.get(requireString(params, "sessionId"));
      if (!session) return { interrupted: false };
      // What was queued stays queued: the interrupted turn's end does not start the next message.
      if (session.busy && session.queue.length > 0) session.holdQueue = true;
      if (session.busy) session.turn.interrupted = true;
      const answer = await session.query.interrupt();
      session.stream.reset();
      return { interrupted: true, stillQueued: answer?.still_queued ?? [] };
    }
    case "close":
      return { closed: closeSession(requireString(params, "sessionId"), "close") };
    case "list": {
      const sessions = await listSessions({
        ...(typeof params.dir === "string" ? { dir: params.dir } : {}),
        ...(typeof params.limit === "number" ? { limit: params.limit } : {}),
      });
      return { sessions, live: [...live.values()].map((s) => ({ sessionId: s.sessionId, state: s.state })) };
    }
    case "messages": {
      const messages = await getSessionMessages(requireString(params, "sessionId"), {
        ...(typeof params.dir === "string" ? { dir: params.dir } : {}),
        ...(typeof params.limit === "number" ? { limit: params.limit } : {}),
      });
      return { messages };
    }
    case "reply": {
      const requestId = requireString(params, "requestId");
      const p = pending.get(requestId);
      if (!p) throw new Error(`no pending request ${requestId}`);
      const result = toPermissionResult(p, params.reply as Reply);
      pending.delete(requestId);
      p.resolve(result);
      const session = live.get(p.sessionId);
      if (session && ![...pending.values()].some((other) => other.sessionId === p.sessionId)) setState(session, "working");
      return { ok: true };
    }
    case "shutdown":
      setTimeout(shutdown, 0);
      return { ok: true };
    default:
      throw Object.assign(new Error(`unknown method ${method}`), { code: -32601 });
  }
}

function shutdown(): void {
  for (const sessionId of [...live.keys()]) closeSession(sessionId, "shutdown");
  // Exit once the `closed` events are written: the app records the stops from them.
  process.stdout.write("", () => process.exit(0));
}

const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });
lines.on("line", (line) => {
  if (!line.trim()) return;
  let request: { id?: number | string; method?: string; params?: Json };
  try {
    request = JSON.parse(line);
  } catch {
    write({ jsonrpc: "2.0", id: null, error: { code: -32700, message: "parse error" } });
    return;
  }
  const { id, method, params } = request;
  handle(String(method), params ?? {}).then(
    (result) => id !== undefined && write({ jsonrpc: "2.0", id, result }),
    (error) => id !== undefined && write({ jsonrpc: "2.0", id, error: { code: (error as { code?: number }).code ?? -32000, message: String((error as Error)?.message ?? error) } }),
  );
});
// The parent closing stdin means the app is gone: never outlive it.
lines.on("close", shutdown);
process.on("SIGTERM", shutdown);
process.on("SIGINT", shutdown);
write({ jsonrpc: "2.0", method: "event", params: { type: "ready", sessionId: "", pid: process.pid } });
