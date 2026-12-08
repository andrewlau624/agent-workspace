// The SDK's `query` and `forkSession` as live sessions use them, or a scripted stand-in that calls no model.
//
// COCKPIT_SIDECAR_QUERY unset or empty: the real SDK functions.
// COCKPIT_SIDECAR_QUERY=fake: every session answers each message with one scripted turn (`system`/`init`,
//   an `assistant` "fake reply", a `success` result), and
//   - appends what it was asked to COCKPIT_SIDECAR_FAKE_LOG, one JSON line each:
//       { event: "open", sessionId, resume, options }   options without functions; env only where it differs from the sidecar's, plus COCKPIT_*
//       { event: "message", sessionId, message }         the SDKUserMessage as it came in
//       { event: "fork", from, to }
//   - writes a transcript the Rust side can reopen, at COCKPIT_CLAUDE_PROJECTS/<slug of cwd>/<sessionId>.jsonl
//     (crates/agents/src/claude/transcript.rs: `project_slug`, `find_transcript`, `session_cwd`).
// Any other value fails at load.
import {
  query as sdkQuery,
  forkSession as sdkForkSession,
  type ForkSessionOptions,
  type ForkSessionResult,
  type Options,
  type PermissionMode,
  type Query,
  type SDKAssistantMessage,
  type SDKMessage,
  type SDKResultSuccess,
  type SDKSystemMessage,
  type SDKUserMessage,
} from "@anthropic-ai/claude-agent-sdk";
import { randomUUID } from "node:crypto";
import { appendFileSync, existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

type Json = Record<string, unknown>;
type QueryFn = typeof sdkQuery;
type ForkFn = typeof sdkForkSession;

export interface QueryApi {
  query: QueryFn;
  forkSession: ForkFn;
}

export interface FakeConfig {
  /** COCKPIT_SIDECAR_FAKE_LOG: where the open/message/fork lines go. */
  logPath: string;
  /** COCKPIT_CLAUDE_PROJECTS: the folder of project folders transcripts are written to. */
  projectsRoot: string;
  /** The sidecar's environment: session env keys with the same value are left out of the log. */
  inherited: Record<string, string | undefined>;
}

export const FAKE_REPLY = "fake reply";
const FAKE_MODEL = "fake-model";
const FAKE_VERSION = "0.0.0-fake";

/** The `Query` methods the fake does not implement: they reject, so `settle(...)` callers see an error, not a crash. */
const UNSUPPORTED = [
  "setMcpPermissionModeOverride",
  "setMaxThinkingTokens",
  "applyFlagSettings",
  "updateSettings",
  "initializationResult",
  "reinitialize",
  "supportedCommands",
  "supportedModels",
  "supportedAgents",
  "mcpServerStatus",
  "getContextUsage",
  "usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET",
  "readFile",
  "reloadPlugins",
  "reloadSkills",
  "reloadOutputStyles",
  "accountInfo",
  "rewindFiles",
  "seedReadState",
  "reconnectMcpServer",
  "toggleMcpServer",
  "readMcpResource",
  "setMcpServers",
  "streamInput",
  "stopTask",
  "backgroundTasks",
  "getTaskOutput",
] as const;

/** Picks the real SDK or the fake from COCKPIT_SIDECAR_QUERY; throws on any other value or a missing fake setting. */
export function selectQuery(env: Record<string, string | undefined>): QueryApi {
  const mode = env.COCKPIT_SIDECAR_QUERY;
  if (!mode) return { query: sdkQuery, forkSession: sdkForkSession };
  if (mode !== "fake") throw new Error(`COCKPIT_SIDECAR_QUERY must be "fake" or unset, not ${JSON.stringify(mode)}`);
  return fakeQueryApi({ logPath: required(env, "COCKPIT_SIDECAR_FAKE_LOG"), projectsRoot: required(env, "COCKPIT_CLAUDE_PROJECTS"), inherited: env });
}

const selected = selectQuery(process.env);
export const query: QueryFn = selected.query;
export const forkSession: ForkFn = selected.forkSession;

export function fakeQueryApi(config: FakeConfig): QueryApi {
  return {
    query: (params) => fakeQuery(config, params.prompt, params.options),
    forkSession: async (sessionId, options) => fakeFork(config, sessionId, options),
  };
}

/** Same as `project_slug` in crates/agents/src/claude/transcript.rs. */
export function projectSlug(dir: string): string {
  return dir.replace(/[^A-Za-z0-9]/g, "-");
}

function required(env: Record<string, string | undefined>, key: string): string {
  const value = env[key];
  if (!value) throw new Error(`COCKPIT_SIDECAR_QUERY=fake needs ${key}`);
  return value;
}

function appendJsonLine(path: string, line: Json): void {
  mkdirSync(dirname(path), { recursive: true });
  appendFileSync(path, `${JSON.stringify(line)}\n`);
}

function readRecords(path: string): Json[] {
  return readFileSync(path, "utf8")
    .split("\n")
    .filter((line) => line.trim().length > 0)
    .map((line) => JSON.parse(line) as Json);
}

/** `value` without function-valued fields (callbacks such as canUseTool, stderr, hook functions). */
function withoutFunctions(value: unknown): unknown {
  if (Array.isArray(value)) return value.filter((item) => typeof item !== "function").map(withoutFunctions);
  if (value === null || typeof value !== "object") return value;
  return Object.fromEntries(Object.entries(value).filter(([, v]) => typeof v !== "function").map(([k, v]) => [k, withoutFunctions(v)]));
}

/** The options as logged: no functions, and env only where the session's differs from the sidecar's, plus every COCKPIT_* key. */
function loggedOptions(options: Options, inherited: Record<string, string | undefined>): unknown {
  const env = options.env ? Object.fromEntries(Object.entries(options.env).filter(([k, v]) => k.startsWith("COCKPIT_") || inherited[k] !== v)) : undefined;
  return withoutFunctions({ ...options, ...(env ? { env } : {}) });
}

function fakeQuery(config: FakeConfig, prompt: string | AsyncIterable<SDKUserMessage>, options: Options | undefined): Query {
  if (typeof prompt === "string") throw new Error("the fake query takes a streaming prompt only");
  if (!options) throw new Error("the fake query needs options");
  const messages: AsyncIterable<SDKUserMessage> = prompt;
  const sessionId: string | undefined = options.resume ?? options.sessionId;
  if (!sessionId) throw new Error("the fake query needs options.sessionId or options.resume");
  const cwd: string | undefined = options.cwd;
  if (!cwd) throw new Error("the fake query needs options.cwd");
  const session: { id: string; cwd: string } = { id: sessionId, cwd };
  appendJsonLine(config.logPath, { event: "open", sessionId, resume: options.resume !== undefined, options: loggedOptions(options, config.inherited) });

  const transcript = join(config.projectsRoot, projectSlug(cwd), `${sessionId}.jsonl`);
  let model = options.model ?? FAKE_MODEL;
  let permissionMode: PermissionMode = options.permissionMode ?? "default";
  let lastUuid: string | null = existsSync(transcript) ? ((readRecords(transcript).reverse().find((r) => typeof r.uuid === "string")?.uuid as string | undefined) ?? null) : null;
  let close = () => {};
  const closed = new Promise<"closed">((resolve) => (close = () => resolve("closed")));

  async function* turns(): AsyncGenerator<SDKMessage, void> {
    const input = messages[Symbol.asyncIterator]();
    for (;;) {
      const next = await Promise.race([input.next(), closed]);
      if (next === "closed" || next.done) return;
      const message = next.value;
      appendJsonLine(config.logPath, { event: "message", sessionId: session.id, message });
      const userUuid = message.uuid ?? randomUUID();
      const replyUuid = randomUUID();
      const messageId = `msg_fake_${replyUuid.slice(0, 8)}`;
      const timestamp = new Date().toISOString();
      const record = { sessionId: session.id, cwd: session.cwd, timestamp, isSidechain: false, userType: "external" };
      appendJsonLine(transcript, { ...record, type: "user", uuid: userUuid, parentUuid: lastUuid, message: message.message });
      appendJsonLine(transcript, {
        ...record,
        type: "assistant",
        uuid: replyUuid,
        parentUuid: userUuid,
        message: { id: messageId, type: "message", role: "assistant", model, content: [{ type: "text", text: FAKE_REPLY }], stop_reason: "end_turn" },
      });
      lastUuid = replyUuid;
      yield initMessage(session.id, session.cwd, model, permissionMode);
      yield assistantMessage(session.id, replyUuid, messageId, model);
      yield successResult(session.id);
    }
  }

  const generator = turns();
  const unsupported = Object.fromEntries(UNSUPPORTED.map((name) => [name, () => Promise.reject(new Error("not supported by the fake query"))]));
  return Object.assign(generator, unsupported, {
    interrupt: async () => undefined,
    setModel: async (next?: string) => {
      model = next ?? options.model ?? FAKE_MODEL;
    },
    setPermissionMode: async (mode: PermissionMode) => {
      permissionMode = mode;
      return undefined;
    },
    close: () => close(),
  }) as unknown as Query;
}

function initMessage(sessionId: string, cwd: string, model: string, permissionMode: PermissionMode): SDKSystemMessage {
  return {
    type: "system",
    subtype: "init",
    apiKeySource: "none",
    claude_code_version: FAKE_VERSION,
    cwd,
    tools: [],
    mcp_servers: [],
    model,
    permissionMode,
    slash_commands: [],
    output_style: "default",
    skills: [],
    plugins: [],
    uuid: randomUUID(),
    session_id: sessionId,
  } as SDKSystemMessage;
}

function assistantMessage(sessionId: string, uuid: string, messageId: string, model: string): SDKAssistantMessage {
  return {
    type: "assistant",
    uuid,
    session_id: sessionId,
    parent_tool_use_id: null,
    message: {
      id: messageId,
      type: "message",
      role: "assistant",
      model,
      content: [{ type: "text", text: FAKE_REPLY, citations: null }],
      stop_reason: "end_turn",
      stop_sequence: null,
      usage: zeroUsage(),
    },
  } as unknown as SDKAssistantMessage;
}

function successResult(sessionId: string): SDKResultSuccess {
  return {
    type: "result",
    subtype: "success",
    duration_ms: 0,
    duration_api_ms: 0,
    is_error: false,
    num_turns: 1,
    result: FAKE_REPLY,
    stop_reason: "end_turn",
    total_cost_usd: 0,
    usage: zeroUsage(),
    modelUsage: {},
    permission_denials: [],
    uuid: randomUUID(),
    session_id: sessionId,
  } as unknown as SDKResultSuccess;
}

function zeroUsage(): Json {
  return { input_tokens: 0, output_tokens: 0, cache_creation_input_tokens: 0, cache_read_input_tokens: 0 };
}

async function fakeFork(config: FakeConfig, sessionId: string, options?: ForkSessionOptions): Promise<ForkSessionResult> {
  const source = options?.dir ? join(config.projectsRoot, projectSlug(options.dir), `${sessionId}.jsonl`) : findTranscript(config.projectsRoot, sessionId);
  if (!source || !existsSync(source)) throw new Error(`no transcript for session ${sessionId}`);
  const to = randomUUID();
  let records = readRecords(source);
  if (options?.upToMessageId) {
    const at = records.findIndex((r) => r.uuid === options.upToMessageId);
    if (at < 0) throw new Error(`no message ${options.upToMessageId} in session ${sessionId}`);
    records = records.slice(0, at + 1);
  }
  const copied = records.map((r) => ("sessionId" in r ? { ...r, sessionId: to } : r));
  if (options?.title) copied.push({ type: "custom-title", customTitle: options.title, sessionId: to });
  writeFileSync(join(dirname(source), `${to}.jsonl`), copied.map((r) => `${JSON.stringify(r)}\n`).join(""));
  appendJsonLine(config.logPath, { event: "fork", from: sessionId, to });
  return { sessionId: to };
}

/** Same as `find_transcript` in crates/agents/src/claude/transcript.rs: the session's file in any project folder. */
function findTranscript(root: string, sessionId: string): string | undefined {
  if (!existsSync(root)) return undefined;
  return readdirSync(root, { withFileTypes: true })
    .filter((entry) => entry.isDirectory())
    .map((entry) => join(root, entry.name, `${sessionId}.jsonl`))
    .find((candidate) => existsSync(candidate));
}
