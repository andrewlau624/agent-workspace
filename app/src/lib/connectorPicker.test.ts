import { describe, expect, test } from "bun:test";
import type { ResolvedConnector, ResolvedConnectors, SessionConnector } from "../connectorControlsApi";
import { preflightLines, profileRows, resolvedRows, sessionProblems, sessionRows, totalText, withOff, withOnly } from "./connectorPicker";

const item = (name: string, over: Partial<ResolvedConnector> = {}): ResolvedConnector => ({ name, catalog_id: null, kind: "remote", on: true, off_by: null, health: "connected", per_session_mb: null, estimated: false, ...over });
const resolved = (items: ResolvedConnector[]): ResolvedConnectors => ({ items, local_mb_per_session: 0 });

describe("resolvedRows", () => {
  const list = resolved([
    item("github", { kind: "cli" }),
    item("cockpit", { kind: "local", per_session_mb: 40 }),
    item("claude.ai Linear", { off_by: "project", on: false }),
    item("playwright", { kind: "local", per_session_mb: 90, estimated: true, off_by: "global", on: false }),
    item("context7", { kind: "local", per_session_mb: 88, health: "failed" }),
  ]);

  test("a project picker switches its own level, shows a pause as locked, and never lists the cockpit's own connector", () => {
    const rows = resolvedRows(list, "project");
    expect(rows.map((r) => [r.name, r.on, r.switchable, r.note])).toEqual([
      ["github", true, false, "Through the gh command"],
      ["claude.ai Linear", false, true, null],
      ["playwright", false, false, "Paused everywhere"],
      ["context7", true, true, null],
    ]);
    expect(rows.find((r) => r.name === "context7")?.problem).toBe("Not working");
    expect(rows.some((r) => r.signIn || r.reconnect)).toBe(false);
  });

  test("a connector that needs sign-in offers Sign in at every level", () => {
    const rows = resolvedRows(resolved([item("sentry", { health: "needs_auth" })]), "global");
    expect(rows.map((r) => [r.problem, r.signIn, r.reconnect])).toEqual([["Needs sign-in", true, false]]);
  });

  test("the composer (session level) cannot switch on what the project switched off", () => {
    const linear = resolvedRows(list, "session").find((r) => r.name === "claude.ai Linear");
    expect([linear?.switchable, linear?.note]).toEqual([false, "Off for this project"]);
  });

  test("a level asked about a narrower one is a bug, said at once", () => {
    expect(() => resolvedRows(resolved([item("x", { off_by: "session", on: false })]), "project")).toThrow();
  });

  test("the total counts the local connectors that are on, and says about when one is an estimate", () => {
    expect(totalText(resolvedRows(list, "project"))).toBe("1 local connector starts with each session: 88 MB");
    const on = resolved([item("a", { kind: "local", per_session_mb: 90, estimated: true }), item("b", { kind: "local", per_session_mb: 93 })]);
    expect(totalText(resolvedRows(on, "global"))).toBe("2 local connectors start with each session: about 183 MB");
    expect(totalText([])).toBe("");
  });
});

describe("an agent's only-these list", () => {
  const list = resolved([item("github", { kind: "cli" }), item("linear"), item("sentry"), item("playwright", { off_by: "global", on: false })]);

  test("rows outside the list are off; a pause stays locked", () => {
    expect(profileRows(list, ["linear"]).map((r) => [r.name, r.on, r.switchable])).toEqual([
      ["github", true, false],
      ["linear", true, true],
      ["sentry", false, true],
      ["playwright", false, false],
    ]);
  });

  test("switching one off from all of them lists the other switchable ones; switching on adds it back", () => {
    const rows = profileRows(list, null);
    expect(withOnly(null, rows, "sentry", false)).toEqual(["linear"]);
    expect(withOnly(["linear"], rows, "sentry", true)).toEqual(["linear", "sentry"]);
    expect(withOnly(null, rows, "sentry", true)).toBeNull();
  });
});

test("withOff adds once and removes", () => {
  expect(withOff(["a"], "b", false)).toEqual(["a", "b"]);
  expect(withOff(["a", "b"], "b", false)).toEqual(["a", "b"]);
  expect(withOff(["a", "b"], "a", true)).toEqual(["b"]);
});

describe("a session's connectors", () => {
  const live = (name: string, over: Partial<SessionConnector> = {}): SessionConnector => ({ name, kind: "remote", state: "available", calls: 0, last_tool: null, last_used_at: null, rss_mb: null, ...over });
  const list = [live("cockpit", { state: "failed" }), live("claude.ai Linear", { state: "failed" }), live("context7", { kind: "local", state: "used", calls: 3, last_tool: "query_docs", rss_mb: 87.6 }), live("sentry", { state: "needs_auth" }), live("playwright", { kind: "local", state: "off" })];

  test("rows say use, offer Reconnect only for a failed one and Sign in for one signed out, and count only what runs", () => {
    const rows = sessionRows(list);
    expect(rows.map((r) => [r.name, r.on, r.reconnect, r.signIn, r.note])).toEqual([
      ["claude.ai Linear", true, true, false, "Not used yet"],
      ["context7", true, false, false, "Used 3 times · last: query docs"],
      ["sentry", true, false, true, "Not used yet"],
      ["playwright", false, false, false, null],
    ]);
    expect(totalText(rows, true)).toBe("1 local connector running: 88 MB now");
  });

  test("the header's notice lists what failed or needs sign-in, never the cockpit's own", () => {
    expect(sessionProblems(list).map((c) => c.name)).toEqual(["claude.ai Linear", "sentry"]);
  });
});

test("preflight lines name what is not ready and the command that fixes it", () => {
  expect(
    preflightLines({
      ready: false,
      items: [
        { need: "github", name: "github", state: "ready", fix: null },
        { need: "linear", name: "claude.ai Linear", state: "needs_auth", fix: { kind: "login", command: "claude mcp login claude.ai Linear" } },
        { need: "sentry", name: null, state: "missing", fix: { kind: "add", command: null } },
      ],
    }),
  ).toEqual([
    { text: "Linear needs sign-in", command: "claude mcp login claude.ai Linear" },
    { text: "Sentry is not added", command: null },
  ]);
});
