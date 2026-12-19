import { expect, test } from "bun:test";
import type { ChildSession } from "../agentsApi";
import type { Session, WorkItem, WorkRows } from "../types";
import { archiveNote, chatsShown, buildEntries, fromAutomation, listedInChats, groupWhere, keptWorktree, originLine, originOf, prGroups, sleeping, touchedBy, touchedElsewhere, runningCallLine, homeSplit, sessionNote } from "./model";

test("a kept worktree is a started child whose removal was refused; a failed start or a removed one is not", () => {
  const child = { id: "c1", state: "started", workspace_id: "w1", worktree_removed: false, error: "worktree has uncommitted changes" } as ChildSession;
  expect(keptWorktree(child)).toBe(true);
  expect(keptWorktree({ ...child, worktree_removed: true })).toBe(false);
  expect(keptWorktree({ ...child, error: null })).toBe(false);
  expect(keptWorktree({ ...child, state: "failed" })).toBe(false);
  expect(keptWorktree({ ...child, workspace_id: null })).toBe(false);
});

test("Home's Running and Finished lists leave out an automation's run", () => {
  const run = { id: "r", state: "working", started_by: "automation", origin: "workflow", changed_since_seen: false } as Session;
  const own = { id: "m", state: "working", started_by: "user", origin: "app", changed_since_seen: false } as Session;
  const done = { ...run, id: "d", state: "idle", changed_since_seen: true } as Session;
  const split = homeSplit([run, own, done], new Set(), new Set());
  expect(split.running.map((s) => s.id)).toEqual(["m"]);
  expect(split.unseen).toEqual([]);
});
test("a call line names the call a turn waits on and how long; a row's note is its stop or sleep, never the call", () => {
  const now = Date.parse("2026-12-08T10:12:30Z");
  const call = { tool_use_id: "t1", tool: "Bash", summary: "gh run watch 12345678 --exit-status --interval 30", started_at: "2026-12-08T10:00:00Z" };
  const s = { state: "working", running_call: call, background_tasks: [], stop: null } as unknown as Session;
  expect(runningCallLine(s, now)).toBe("Bash · 13m · gh run watch 12345678 --exit-st…");
  expect(runningCallLine({ ...s, running_call: { ...call, summary: "cargo test", started_at: "2026-12-08T10:12:00Z" } }, now)).toBe("Bash · 30s · cargo test");
  expect(sessionNote(s)).toBeNull();
  expect(sessionNote({ ...s, stop: { cause: "turn_failed", detail: null, stopped_at: "2026-12-08T09:00:00Z", retry_at: null, acknowledged_at: null } })).toBe("The turn failed");
  expect(runningCallLine({ ...s, running_call: null }, now)).toBeNull();
});

test("a chat's two pull requests and its ticket are one row; an unrelated pull request is its own", () => {
  const at = "2026-12-08T10:00:00Z";
  const chat = { id: "chat", state: "idle", title: "Agent speed up", origin: "terminal", cwd: "/Users/me/.cockpit/scratch/chat", repo: null, work_item_id: null, updated_at: at, stop: null, background_tasks: [], running_call: null } as unknown as Session;
  const pr = (id: string, repo: string, number: number, needs = false) => ({ id, source: "github", kind: "pr", title: `PR ${id}`, repo, number, status: "open", parent_id: null, needs_attention: needs, changed_since_seen: false, updated_at: at }) as unknown as WorkItem;
  const items = [pr("server7164", "acme/server", 7164), pr("site1091", "acme/site", 1091, true), pr("docs5", "acme/docs", 5)];
  const home = (id: string, row: string) => ({ work_item_id: id, home: { kind: row === id ? "item" : "session", id: row } as const, rule: row === id ? ("itself" as const) : ("session_link" as const), also_touched: [] as string[] });
  const rows: WorkRows = {
    homes: [home("server7164", "chat"), { ...home("site1091", "chat"), also_touched: ["other"] }, home("docs5", "docs5")],
    tickets: [{ row: { kind: "session", id: "chat" }, identifier: "ENG-12", url: "https://linear.app/acme/issue/ENG-12", title: "Speed", state: null }],
  };
  const entries = buildEntries([chat], items, [], {}, rows);
  expect(entries.map((e) => e.key).sort()).toEqual(["item:docs5", "session:chat"]);
  const row = entries.find((e) => e.key === "session:chat")!;
  expect(row.parts.map((p) => [p.item.id, p.alsoTouched])).toEqual([["server7164", []], ["site1091", ["other"]]]);
  expect(row.tickets.map((t) => t.identifier)).toEqual(["ENG-12"]);
  expect(row.mark).toBe("needs");

  // Home's "Pull requests": the chat's row with its two (the one that needs the user first), then the loose one waits in "To pick up".
  expect(prGroups(entries).map((g) => [g.entry.key, g.prs.map((p) => p.item.id)])).toEqual([["session:chat", ["site1091", "server7164"]]]);
  // The row names its refs and ticket first; the other chat is a chip of its own, and that chat sees where the PR lives.
  expect(groupWhere(row, row.parts)).toBe("server #7164, site #1091 · ENG-12");
  expect(touchedBy(row.parts, [chat], {})).toEqual(["chat other"]);
  expect(touchedElsewhere(entries, "other").map(({ part, home }) => [part.item.id, home.key])).toEqual([["site1091", "session:chat"]]);
  expect(touchedElsewhere(entries, "chat")).toEqual([]);
  // Without the grouping (not loaded yet) every pull request is its own card, as before.
  expect(buildEntries([chat], items, [], {}).map((e) => e.key).sort()).toEqual(["item:docs5", "item:server7164", "item:site1091", "session:chat"]);
});

test("a session sleeps only while idle with a sleep record; a failed or done one keeps saying so, and its row says it sleeps", () => {
  const s = { state: "idle", sleep: { cause: "idle", since: "2026-12-08T09:00:00Z" }, running_call: null, background_tasks: [], stop: null } as unknown as Session;
  expect(sleeping(s)).toBe(true);
  expect(sessionNote(s)).toBe("Sleeping");
  expect(sleeping({ ...s, sleep: null })).toBe(false);
  expect(sessionNote({ ...s, sleep: null })).toBeNull();
  expect(sleeping({ ...s, state: "failed" })).toBe(false);
  expect(sleeping({ ...s, state: "done" })).toBe(false);
  expect(sleeping({ ...s, state: "working" })).toBe(false);
});

test("an automation's run is a chat the sidebar leaves out, by what started it or by how it is recorded; a child or a fork stays", () => {
  const s = (started_by: Session["started_by"], origin: Session["origin"] = "app") => ({ started_by, origin }) as Session;
  expect(fromAutomation(s("automation", "workflow"))).toBe(true);
  expect(fromAutomation(s("automation"))).toBe(true);
  expect(fromAutomation(s(null, "workflow"))).toBe(true);
  for (const by of ["user", "project", "cli", "child", "fork", "terminal", null] as const) expect(fromAutomation(s(by, by === "terminal" ? "terminal" : "app"))).toBe(false);
});

test("an automation's run is listed in the sidebar's Chats only while it needs you; your own chats always are", () => {
  const run = { started_by: "automation", origin: "workflow", state: "idle" } as Session;
  expect(listedInChats(run, false)).toBe(false);
  expect(listedInChats({ ...run, state: "done" }, false)).toBe(false);
  expect(listedInChats({ ...run, state: "waiting" }, false)).toBe(true);
  expect(listedInChats(run, true)).toBe(true);
  expect(listedInChats({ started_by: "user", origin: "app", state: "idle" } as Session, false)).toBe(true);
});

test("a session's origin: what started it, unknown when the app did not keep it, and the parent's title for a child or fork", () => {
  const s = (started_by: Session["started_by"]) => ({ started_by }) as Session;
  expect(originOf(s(null))).toBe("unknown");
  expect(originOf(s("automation"))).toBe("automation");
  expect(originLine(s("user"), null)).toBe("Started by you");
  expect(originLine(s(null), null)).toBe("Unknown origin");
  expect(originLine(s("child"), "Fix retry queue")).toBe("Child of Fix retry queue");
  expect(originLine(s("child"), null)).toBe("Started by another session");
  expect(originLine(s("fork"), "Fix retry queue")).toBe("Forked from Fix retry queue");
  expect(originLine(s("terminal"), "ignored")).toBe("From a terminal");
});

test("the Archive view says why a rule archived a chat, and nothing for the user's own archive", () => {
  const archived = (by: "user" | "rule", reason: "merged_untouched" | "finished_stale" | null, at = "2026-12-15T00:00:00Z") =>
    ({ id: "s1", updated_at: "2026-12-07T00:00:00Z", archive: { at, by, reason } }) as unknown as Session;
  const pr = (number: number, upstream_state: WorkItem["upstream_state"]) => ({ number, upstream_state }) as WorkItem;
  expect(archiveNote(archived("user", null), [])).toBeNull();
  expect(archiveNote({ ...archived("user", null), archive: null }, [])).toBeNull();
  expect(archiveNote(archived("rule", "merged_untouched"), [pr(11, "closed"), pr(12, "merged")])).toBe("Auto-archived: PR #12 merged, you never messaged it");
  expect(archiveNote(archived("rule", "merged_untouched"), [])).toBe("Auto-archived: its PR merged, you never messaged it");
  expect(archiveNote(archived("rule", "finished_stale"), [])).toBe("Auto-archived: idle 8 days");
  expect(archiveNote(archived("rule", "finished_stale", "2026-12-08T00:00:00Z"), [])).toBe("Auto-archived: idle 1 day");
  // The row's `updated_at` moved on after the archive (a restore and a new archive, a sync): no negative or zero days.
  expect(archiveNote(archived("rule", "finished_stale", "2026-12-06T00:00:00Z"), [])).toBe("Auto-archived: it went quiet");
  expect(() => archiveNote(archived("rule", null), [])).toThrow("without a reason");
});

test("the sidebar lists the newest chats and always the ones with news, past the cap", () => {
  const chats = ["a", "b", "c", "d", "old-new", "old-quiet"];
  expect(chatsShown(chats, 3, (c) => c === "old-new")).toEqual(["a", "b", "c", "old-new"]);
  expect(chatsShown(chats, 3, () => false)).toEqual(["a", "b", "c"]);
});
