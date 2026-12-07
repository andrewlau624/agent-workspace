// Agent Cockpit sidecar: one process hosting the Claude Agent SDK for every app-driven session.
//
// Protocol: newline-delimited JSON-RPC 2.0 over stdio.
//   requests  (stdin):  start, send, resume, fork, interrupt, close, list, messages, reply, ping, shutdown,
//                       models, set_model, set_permission_mode, set_effort, inspect
//   responses (stdout): { jsonrpc, id, result } | { jsonrpc, id, error: { code, message } }
//   events    (stdout): { jsonrpc, method: "event", params: { type, sessionId, ... } }
//     type = message | state | permission_requested | question_asked | request_cancelled | finished
//            | init (what the session loaded) | usage (per assistant response and per turn) | compacted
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

type Json = Record<string, unknown>;
type SessionState = "working" | "waiting" | "idle" | "done" | "failed";

/** What the Rust side sends in `reply`. */
type Reply =
  | { type: "allow"; always?: boolean; session?: boolean; updated_input?: Json | null }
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

interface Live {
  sessionId: string;
  query: Query;
  push: (message: SDKUserMessage) => void;
  end: () => void;
  state: SessionState;
  idleTimer?: ReturnType<typeof setTimeout>;
  /** The SDK's `system:init` message, as sent in the `init` event; kept for `inspect`. */
  init?: Json;
  /** The model of the latest main-thread response. */
  lastModel?: string;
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
}

/** A live session with no activity for this long is closed (its CLI process exits); `send` resumes it. */
const IDLE_CLOSE_MS = Number(process.env.COCKPIT_SIDECAR_IDLE_MS ?? 10 * 60 * 1000);

/** A control request to a busy CLI gets this long before `inspect` reports the field as unavailable. */
const CONTROL_TIMEOUT_MS = Number(process.env.COCKPIT_SIDECAR_CONTROL_MS ?? 8000);

const PROBE_TIMEOUT_MS = 45_000;
/** How long the end of a turn waits for the context size before it is reported without it. */
const TURN_CONTEXT_TIMEOUT_MS = 2000;

const live = new Map<string, Live>();
/** The model list is only available from a running CLI: the last answer is kept for when none is live. */
let modelsCache: { models: ModelInfo[]; fetchedAt: string } | undefined;
const pending = new Map<string, Pending>();

function write(line: Json): void {
  process.stdout.write(JSON.stringify(line) + "\n");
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

function userMessage(text: string): SDKUserMessage {
  return { type: "user", message: { role: "user", content: text }, parent_tool_use_id: null };
}

function setState(session: Live, state: SessionState): void {
  if (session.state === state) return;
  session.state = state;
  emit("state", session.sessionId, { state });
  if (session.idleTimer) clearTimeout(session.idleTimer);
  session.idleTimer = undefined;
  if (state === "idle" && IDLE_CLOSE_MS > 0) {
    session.idleTimer = setTimeout(() => closeSession(session.sessionId), IDLE_CLOSE_MS);
  }
}

function closeSession(sessionId: string): boolean {
  const session = live.get(sessionId);
  if (!session) return false;
  if (session.idleTimer) clearTimeout(session.idleTimer);
  live.delete(sessionId);
  cancelPending(sessionId, "session closed");
  session.end();
  session.query.close();
  return true;
}

function cancelPending(sessionId: string, reason: string): void {
  for (const [requestId, p] of pending) {
    if (p.sessionId !== sessionId) continue;
    pending.delete(requestId);
    p.resolve({ behavior: "deny", message: reason });
    emit("request_cancelled", sessionId, { requestId, reason });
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
        emit("question_asked", sessionId, { requestId, toolUseId: options.toolUseID, questions: input.questions ?? [] });
      } else {
        emit("permission_requested", sessionId, {
          requestId,
          toolUseId: options.toolUseID,
          toolName,
          input,
          title: options.title ?? null,
          displayName: options.displayName ?? null,
          description: options.description ?? null,
          decisionReason: options.decisionReason ?? null,
          blockedPath: options.blockedPath ?? null,
          canAlwaysAllow: (options.suggestions?.length ?? 0) > 0 && !options.suppressAlwaysAllowRule,
        });
      }
    });
}

function toPermissionResult(p: Pending, reply: Reply): PermissionResult {
  switch (reply.type) {
    case "allow":
      return {
        behavior: "allow",
        updatedInput: reply.updated_input ?? p.input,
        ...(reply.session
          ? { updatedPermissions: sessionRules(p) }
          : reply.always && p.suggestions?.length
            ? { updatedPermissions: p.suggestions }
            : {}),
      };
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
    env: {
      ...process.env,
      ...(params.env ?? {}),
      COCKPIT_ORIGIN: params.origin ?? "app",
      COCKPIT_SESSION_ID: sessionId,
      CLAUDE_AGENT_SDK_CLIENT_APP: "agent-cockpit/0.1.0",
    },
    stderr: (data) => log(`claude[${sessionId.slice(0, 8)}] ${data.trimEnd()}`),
    ...(resume ? { resume: sessionId } : { sessionId }),
    ...(params.model ? { model: params.model } : {}),
    ...(params.permissionMode ? { permissionMode: params.permissionMode } : {}),
    ...(params.permissionMode === "bypassPermissions" ? { allowDangerouslySkipPermissions: true } : {}),
    ...(params.mcpServers ? { mcpServers: params.mcpServers } : {}),
    ...(params.tools ? { tools: params.tools } : {}),
    ...(params.additionalDirectories?.length ? { additionalDirectories: params.additionalDirectories } : {}),
    ...(params.effort ? { effort: params.effort } : {}),
    ...(process.env.COCKPIT_CLAUDE_PATH ? { pathToClaudeCodeExecutable: process.env.COCKPIT_CLAUDE_PATH } : {}),
  };
  const q = query({ prompt: input.iterable, options });
  const session: Live = { sessionId, query: q, push: input.push, end: input.end, state: "idle" };
  live.set(sessionId, session);
  void pump(session);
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
    const wasLive = live.get(sessionId) === session;
    live.delete(sessionId);
    cancelPending(sessionId, "session failed");
    if (wasLive) {
      emit("finished", sessionId, { ok: false, result: null, error: String((error as Error)?.message ?? error) });
      emit("state", sessionId, { state: "failed" });
    }
  }
}

async function forward(session: Live, message: SDKMessage): Promise<void> {
  const { sessionId } = session;
  switch (message.type) {
    case "assistant":
    case "user":
      if (message.type === "assistant") {
        emitUsage(sessionId, message.message as unknown as Json, Boolean(message.parent_tool_use_id));
        if (!message.parent_tool_use_id && message.message.model !== "<synthetic>") session.lastModel = message.message.model;
      }
      if (message.parent_tool_use_id) return; // subagent chatter stays out of the main transcript view
      emit("message", sessionId, { role: message.type, uuid: (message as { uuid?: string }).uuid ?? null, message: message.message as unknown as Json });
      if (session.state !== "waiting") setState(session, "working");
      return;
    case "result": {
      const ok = message.subtype === "success" && !message.is_error;
      // State first, so `finished` is the last event of a turn.
      setState(session, "idle");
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
        costUsd: message.total_cost_usd ?? null,
        numTurns: message.num_turns ?? null,
      });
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
        };
        emit("init", sessionId, session.init);
      } else if (message.subtype === "compact_boundary") {
        const meta = message.compact_metadata;
        emit("compacted", sessionId, { trigger: meta.trigger, preTokens: meta.pre_tokens, postTokens: meta.post_tokens ?? null, durationMs: meta.duration_ms ?? null });
      } else if (message.subtype === "session_state_changed") {
        const map = { idle: "idle", running: "working", requires_action: "waiting" } as const;
        setState(session, map[message.state]);
      }
      return;
    default:
      return; // stream events, status, hook progress...: not needed by the app
  }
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
  const input = inputQueue();
  const probe = query({
    prompt: input.iterable,
    options: {
      cwd: typeof params.cwd === "string" ? params.cwd : process.cwd(),
      persistSession: false,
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
      return { ok: true, pid: process.pid, live: live.size, pending: pending.size };
    case "is_live":
      return { live: live.has(requireString(params, "sessionId")) };
    case "start": {
      const start = params as unknown as StartParams;
      requireString(params, "cwd");
      const sessionId = randomUUID();
      const session = open(sessionId, start, false);
      if (start.prompt) {
        setState(session, "working");
        session.push(userMessage(start.prompt));
      }
      return { sessionId };
    }
    case "resume": {
      const sessionId = requireString(params, "sessionId");
      requireString(params, "cwd");
      open(sessionId, params as unknown as StartParams, true);
      return { sessionId };
    }
    case "send": {
      const sessionId = requireString(params, "sessionId");
      const text = requireString(params, "text");
      let session = live.get(sessionId);
      if (!session) {
        // Not live (never opened by this process, or closed when idle): resume it first.
        session = open(sessionId, { ...(params as unknown as StartParams), cwd: requireString(params, "cwd") }, true);
      }
      setState(session, "working");
      session.push(userMessage(text));
      return { ok: true };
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
      const answer = await session.query.setPermissionMode(mode);
      // The mode now in effect, which is not always the one asked for.
      return { applied: true, mode: answer?.mode ?? mode };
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
      await session.query.interrupt();
      return { interrupted: true };
    }
    case "close":
      return { closed: closeSession(requireString(params, "sessionId")) };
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
  for (const sessionId of [...live.keys()]) closeSession(sessionId);
  process.exit(0);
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
