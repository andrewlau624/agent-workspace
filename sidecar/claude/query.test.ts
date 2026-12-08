import { expect, test } from "bun:test";
import type { SDKMessage, SDKUserMessage } from "@anthropic-ai/claude-agent-sdk";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { userMessage } from "./options.ts";
import { FAKE_REPLY, fakeQueryApi, projectSlug, selectQuery } from "./query.ts";

type Json = Record<string, unknown>;

const lines = (path: string): Json[] => readFileSync(path, "utf8").trim().split("\n").map((l) => JSON.parse(l) as Json);

function setup() {
  const dir = mkdtempSync(join(tmpdir(), "fake-query-"));
  const config = { logPath: join(dir, "log.jsonl"), projectsRoot: join(dir, "projects"), inherited: { PATH: "/bin", HOME: "/home/x" } };
  return { config, api: fakeQueryApi(config) };
}

/** A prompt iterable that yields `messages` and then ends. */
async function* promptOf(...messages: SDKUserMessage[]): AsyncGenerator<SDKUserMessage> {
  yield* messages;
}

test("one message: open and message are logged, a scripted turn ends in success, the transcript can be reopened", async () => {
  const { config, api } = setup();
  const sent = userMessage("hello");
  const q = api.query({
    prompt: promptOf(sent),
    options: { cwd: "/w/my repo", sessionId: "s-1", model: "m1", canUseTool: async () => ({ behavior: "allow" }), env: { PATH: "/bin", HOME: "/other", COCKPIT_SESSION_ID: "s-1" } },
  });
  const got: SDKMessage[] = [];
  for await (const m of q) got.push(m);

  expect(got.map((m) => [m.type, "subtype" in m ? m.subtype : null])).toEqual([
    ["system", "init"],
    ["assistant", null],
    ["result", "success"],
  ]);
  const result = got[2] as Json;
  expect([result.is_error, result.num_turns, result.total_cost_usd, result.result]).toEqual([false, 1, 0, FAKE_REPLY]);
  expect((got[0] as Json).session_id).toBe("s-1");

  const log = lines(config.logPath);
  expect(log).toEqual([
    { event: "open", sessionId: "s-1", resume: false, options: { cwd: "/w/my repo", sessionId: "s-1", model: "m1", env: { HOME: "/other", COCKPIT_SESSION_ID: "s-1" } } },
    { event: "message", sessionId: "s-1", message: JSON.parse(JSON.stringify(sent)) },
  ]);

  const transcript = join(config.projectsRoot, "-w-my-repo", "s-1.jsonl");
  expect(projectSlug("/w/my repo")).toBe("-w-my-repo");
  const [user, assistant] = lines(transcript);
  expect(user).toMatchObject({ type: "user", uuid: sent.uuid, parentUuid: null, sessionId: "s-1", cwd: "/w/my repo", message: { role: "user", content: "hello" } });
  expect(assistant).toMatchObject({ type: "assistant", parentUuid: sent.uuid, sessionId: "s-1", message: { role: "assistant", content: [{ type: "text", text: FAKE_REPLY }] } });
});

test("a resumed session appends to its transcript; fork copies it under a new id", async () => {
  const { config, api } = setup();
  for await (const _ of api.query({ prompt: promptOf(userMessage("one")), options: { cwd: "/w", sessionId: "s-2" } }));
  for await (const _ of api.query({ prompt: promptOf(userMessage("two")), options: { cwd: "/w", resume: "s-2" } }));
  const transcript = join(config.projectsRoot, "-w", "s-2.jsonl");
  const records = lines(transcript);
  expect(records.map((r) => r.type)).toEqual(["user", "assistant", "user", "assistant"]);
  expect(records[2]!.parentUuid).toBe(records[1]!.uuid);
  expect(lines(config.logPath)[2]).toMatchObject({ event: "open", sessionId: "s-2", resume: true, options: { resume: "s-2" } });

  const { sessionId: to } = await api.forkSession("s-2", { upToMessageId: records[1]!.uuid as string });
  const copy = lines(join(config.projectsRoot, "-w", `${to}.jsonl`));
  expect(copy.map((r) => [r.type, r.sessionId, r.uuid])).toEqual(records.slice(0, 2).map((r) => [r.type, to, r.uuid]));
  expect(lines(config.logPath).at(-1)).toEqual({ event: "fork", from: "s-2", to });
  await expect(api.forkSession("missing")).rejects.toThrow("no transcript");
});

test("close ends a session waiting for input; unsupported calls reject", async () => {
  const { api } = setup();
  const never: AsyncIterable<SDKUserMessage> = { [Symbol.asyncIterator]: () => ({ next: () => new Promise(() => {}) }) };
  const q = api.query({ prompt: never, options: { cwd: "/w", sessionId: "s-3" } });
  const done = (async () => {
    for await (const _ of q);
    return "ended";
  })();
  await expect(q.getContextUsage()).rejects.toThrow("not supported by the fake query");
  await q.setModel("m2");
  await q.setPermissionMode("plan");
  expect(await q.interrupt()).toBeUndefined();
  q.close();
  expect(await done).toBe("ended");
});

test("selection: unset is the SDK, fake needs its log and projects folder, anything else fails", () => {
  expect(() => selectQuery({})).not.toThrow();
  expect(() => selectQuery({ COCKPIT_SIDECAR_QUERY: "real" })).toThrow('COCKPIT_SIDECAR_QUERY must be "fake" or unset');
  expect(() => selectQuery({ COCKPIT_SIDECAR_QUERY: "fake", COCKPIT_CLAUDE_PROJECTS: "/p" })).toThrow("needs COCKPIT_SIDECAR_FAKE_LOG");
  expect(() => selectQuery({ COCKPIT_SIDECAR_QUERY: "fake", COCKPIT_SIDECAR_FAKE_LOG: "/l" })).toThrow("needs COCKPIT_CLAUDE_PROJECTS");
});
