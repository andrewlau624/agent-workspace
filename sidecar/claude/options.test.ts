import { expect, test } from "bun:test";
import type { CanUseTool } from "@anthropic-ai/claude-agent-sdk";
import { parseAttachments, readOnlySandbox, sessionOptions, userMessage, type SessionHost, type StartParams } from "./options.ts";

const canUseTool: CanUseTool = async () => ({ behavior: "deny", message: "test" });
const host = (env: Record<string, string | undefined> = {}): SessionHost => ({ canUseTool, hooks: {}, stderr: () => {}, env });

test("context goes after the typed text as a system-reminder, attachments first", () => {
  const [image] = parseAttachments([{ mediaType: "image/png", data: "aGk=" }]);
  const m = userMessage("fix it", [image!], "issue #4");
  expect(m.message.content).toEqual([
    { type: "image", source: { type: "base64", media_type: "image/png", data: "aGk=" } },
    { type: "text", text: "fix it" },
    { type: "text", text: "<system-reminder>\nissue #4\n</system-reminder>" },
  ]);
  expect(typeof m.uuid).toBe("string");
});

test("a plain message is a string; context alone still makes blocks", () => {
  expect(userMessage("hello").message.content).toBe("hello");
  expect(userMessage("", [], "ctx").message.content).toEqual([{ type: "text", text: "<system-reminder>\nctx\n</system-reminder>" }]);
});

test("attachments: PDFs become documents with their name as title; other types and bad shapes are refused", () => {
  const attachments = parseAttachments([{ mediaType: "application/pdf", data: "JVBE", name: "spec.pdf" }]);
  expect(attachments).toEqual([{ mediaType: "application/pdf", data: "JVBE", name: "spec.pdf" }]);
  expect(userMessage("read", attachments).message.content).toEqual([
    { type: "document", source: { type: "base64", media_type: "application/pdf", data: "JVBE" }, title: "spec.pdf" },
    { type: "text", text: "read" },
  ]);
  expect(parseAttachments(undefined)).toEqual([]);
  expect(() => parseAttachments({})).toThrow("attachments must be an array");
  expect(() => parseAttachments([{ mediaType: "text/plain", data: "eA==" }])).toThrow("only images and PDFs");
  expect(() => parseAttachments([{ mediaType: "image/png", data: "" }])).toThrow("mediaType and base64 data");
});

test("a read-only session sandboxes cwd and every additional folder", () => {
  const options = sessionOptions("s1", { cwd: "/w", additionalDirectories: ["/a", "/b"], readOnly: true }, false, host());
  expect(options.sandbox).toEqual(readOnlySandbox(["/w", "/a", "/b"]));
  expect(options.sandbox?.filesystem?.denyWrite).toEqual(["/w", "/a", "/b"]);
  expect(options.additionalDirectories).toEqual(["/a", "/b"]);
  expect(sessionOptions("s1", { cwd: "/w" }, false, host()).sandbox).toBeUndefined();
});

test("denied MCP servers go into inline settings", () => {
  expect(sessionOptions("s1", { cwd: "/w", deniedMcpServers: ["github", "slack"] }, false, host()).settings).toEqual({
    deniedMcpServers: [{ serverName: "github" }, { serverName: "slack" }],
  });
  expect(sessionOptions("s1", { cwd: "/w", deniedMcpServers: [] }, false, host()).settings).toBeUndefined();
});

test("profile subagents go to the SDK's agents option, at start and at resume; none means the option is left out", () => {
  const agents = { scout: { description: "Find code", prompt: "Search.", model: "haiku", tools: ["Read", "Grep"] } };
  expect(sessionOptions("s1", { cwd: "/w", agents }, false, host()).agents).toEqual(agents);
  expect(sessionOptions("s1", { cwd: "/w", agents }, true, host()).agents).toEqual(agents);
  expect(sessionOptions("s1", { cwd: "/w", agents: {} }, false, host()).agents).toBeUndefined();
  expect(sessionOptions("s1", { cwd: "/w" }, false, host()).agents).toBeUndefined();
});

test("bypassPermissions also allows skipping permissions; other modes do not", () => {
  const bypass = sessionOptions("s1", { cwd: "/w", permissionMode: "bypassPermissions" }, false, host());
  expect([bypass.permissionMode, bypass.allowDangerouslySkipPermissions]).toEqual(["bypassPermissions", true]);
  const plan = sessionOptions("s1", { cwd: "/w", permissionMode: "plan" }, false, host());
  expect([plan.permissionMode, plan.allowDangerouslySkipPermissions]).toEqual(["plan", undefined]);
});

test("env: the sidecar's, then the session's, then the cockpit keys; COCKPIT_CLAUDE_PATH picks the executable", () => {
  const params: StartParams = { cwd: "/w", env: { A: "session", B: "b" }, origin: "automation" };
  const options = sessionOptions("s1", params, false, host({ A: "sidecar", PATH: "/bin", COCKPIT_SESSION_ID: "stale", COCKPIT_CLAUDE_PATH: "/opt/claude" }));
  expect(options.env).toEqual({
    A: "session",
    B: "b",
    PATH: "/bin",
    COCKPIT_CLAUDE_PATH: "/opt/claude",
    COCKPIT_ORIGIN: "automation",
    COCKPIT_SESSION_ID: "s1",
    CLAUDE_AGENT_SDK_CLIENT_APP: "agent-cockpit/0.1.0",
  });
  expect(options.pathToClaudeCodeExecutable).toBe("/opt/claude");
  expect(sessionOptions("s1", { cwd: "/w" }, false, host()).env?.COCKPIT_ORIGIN).toBe("app");
  expect(sessionOptions("s1", { cwd: "/w" }, false, host()).pathToClaudeCodeExecutable).toBeUndefined();
});

test("a new session names its id; a resumed one resumes it, at resumeSessionAt when given", () => {
  const fresh = sessionOptions("s1", { cwd: "/w", resumeSessionAt: "u9" }, false, host());
  expect([fresh.sessionId, fresh.resume, fresh.resumeSessionAt]).toEqual(["s1", undefined, undefined]);
  const resumed = sessionOptions("s1", { cwd: "/w", resumeSessionAt: "u9" }, true, host());
  expect([resumed.sessionId, resumed.resume, resumed.resumeSessionAt]).toEqual([undefined, "s1", "u9"]);
});

test("the fixed options and the agent profile", () => {
  const options = sessionOptions("s1", { cwd: "/w", appendSystemPrompt: "be brief", thinking: "off", allowedTools: ["Read"], disallowedTools: [], tools: [] }, false, host());
  expect(options.systemPrompt).toEqual({ type: "preset", preset: "claude_code", append: "be brief" });
  expect(options.thinking).toEqual({ type: "disabled" });
  expect(options.allowedTools).toEqual(["Read"]);
  expect(options.disallowedTools).toBeUndefined();
  expect(options.tools).toEqual([]);
  expect(options.settingSources).toEqual(["user", "project", "local"]);
  expect([options.includePartialMessages, options.forwardSubagentText, options.agentProgressSummaries, options.perTaskStopAffordance, options.enableFileCheckpointing]).toEqual([true, true, true, true, true]);
  expect(options.canUseTool).toBe(canUseTool);
});
