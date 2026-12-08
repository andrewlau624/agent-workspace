// What a session is opened with: the Rust side's `start` params mapped onto the SDK's `Options`,
// and the user messages sent into it. Pure: process state (env, callbacks) comes in as arguments.
import type { CanUseTool, Options, SDKUserMessage } from "@anthropic-ai/claude-agent-sdk";
import { randomUUID } from "node:crypto";

/** An image or PDF sent along with a message. */
export interface Attachment {
  mediaType: string;
  /** Base64, without a `data:` prefix. */
  data: string;
  name?: string;
}

export interface StartParams {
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
  /** The app's agent profiles as subagents the Agent tool can pick (the SDK's `agents`), keyed by subagent name. Built in Rust (`profiles::subagents`). */
  agents?: Options["agents"];
  /** What the session is about (its project's issues, pull requests, sources, artifacts, worktrees): sent with the first message. */
  context?: string;
}

/** What the sidecar process supplies to a session's options: its callbacks and its environment. */
export interface SessionHost {
  canUseTool: CanUseTool;
  hooks: Options["hooks"];
  stderr: (data: string) => void;
  /** The sidecar's own environment (`process.env`), which the session inherits. */
  env: Record<string, string | undefined>;
}

/** A read-only session: every Bash command runs in the OS sandbox, which cannot be switched off from inside, and cannot write to the session's folders. */
export function readOnlySandbox(folders: string[]): NonNullable<Options["sandbox"]> {
  return { enabled: true, failIfUnavailable: true, allowUnsandboxedCommands: false, autoAllowBashIfSandboxed: false, filesystem: { denyWrite: folders } };
}

/** The SDK options a live streaming-input session is opened with. `resume` continues an existing transcript under the same id. */
export function sessionOptions(sessionId: string, params: StartParams, resume: boolean, host: SessionHost): Options {
  return {
    cwd: params.cwd,
    canUseTool: host.canUseTool,
    hooks: host.hooks,
    env: {
      ...host.env,
      ...(params.env ?? {}),
      COCKPIT_ORIGIN: params.origin ?? "app",
      COCKPIT_SESSION_ID: sessionId,
      CLAUDE_AGENT_SDK_CLIENT_APP: "agent-cockpit/0.1.0",
    },
    stderr: host.stderr,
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
    ...(params.agents && Object.keys(params.agents).length ? { agents: params.agents } : {}),
    ...(host.env.COCKPIT_CLAUDE_PATH ? { pathToClaudeCodeExecutable: host.env.COCKPIT_CLAUDE_PATH } : {}),
  };
}

export function parseAttachments(value: unknown): Attachment[] {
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
export function userMessage(text: string, attachments: Attachment[] = [], context?: string): SDKUserMessage & { uuid: string } {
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
