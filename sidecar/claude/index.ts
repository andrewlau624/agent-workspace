// Agent Cockpit sidecar: one process hosting the Claude Agent SDK for every app-driven session.
//
// Protocol: newline-delimited JSON-RPC 2.0 over stdio.
//   requests  (stdin):  start, send, resume, fork, interrupt, close, list, messages, reply, ping, shutdown
//   responses (stdout): { jsonrpc, id, result } | { jsonrpc, id, error: { code, message } }
//   events    (stdout): { jsonrpc, method: "event", params: { type, sessionId, ... } }
//     type = message | state | permission_requested | question_asked | request_cancelled | finished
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
  | { type: "allow"; always?: boolean; updated_input?: Json | null }
  | { type: "deny"; message?: string | null; interrupt?: boolean }
  | { type: "answers"; answers: Record<string, string | string[]> }
  | { type: "cancel" };

interface Pending {
  sessionId: string;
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
}

/** A live session with no activity for this long is closed (its CLI process exits); `send` resumes it. */
const IDLE_CLOSE_MS = Number(process.env.COCKPIT_SIDECAR_IDLE_MS ?? 10 * 60 * 1000);

const live = new Map<string, Live>();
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
    new Promise<PermissionResult>((resolve) => {
      const requestId = randomUUID();
      const session = live.get(sessionId);
      pending.set(requestId, { sessionId, input, suggestions: options.suggestions, resolve });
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
        ...(reply.always && p.suggestions?.length ? { updatedPermissions: p.suggestions } : {}),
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
    for await (const message of session.query) forward(session, message);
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

function forward(session: Live, message: SDKMessage): void {
  const { sessionId } = session;
  switch (message.type) {
    case "assistant":
    case "user":
      if (message.parent_tool_use_id) return; // subagent chatter stays out of the main transcript view
      emit("message", sessionId, { role: message.type, uuid: (message as { uuid?: string }).uuid ?? null, message: message.message as unknown as Json });
      if (session.state !== "waiting") setState(session, "working");
      return;
    case "result": {
      const ok = message.subtype === "success" && !message.is_error;
      // State first, so `finished` is the last event of a turn.
      setState(session, "idle");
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
        emit("init", sessionId, { model: message.model, cwd: message.cwd, permissionMode: message.permissionMode, claudeCodeVersion: message.claude_code_version ?? null });
      } else if (message.subtype === "session_state_changed") {
        const map = { idle: "idle", running: "working", requires_action: "waiting" } as const;
        setState(session, map[message.state]);
      }
      return;
    default:
      return; // stream events, status, hook progress...: not needed by the app
  }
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
