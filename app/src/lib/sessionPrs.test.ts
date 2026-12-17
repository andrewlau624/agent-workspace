import { describe, expect, test } from "bun:test";
import type { Session, WorkItem } from "../types";
import { placesKey, prChip, prsBySession, prsTone, PR_PLACE_TOPICS, sessionLinks } from "./sessionPrs";
import { reads } from "./topics";

const pr = (id: string, over: Partial<WorkItem> = {}): WorkItem => ({ id, kind: "pr", upstream_state: "open", review_decision: null, needs_attention: false, number: Number(id.slice(2)), title: id, repo: "o/app", ...over }) as WorkItem;
const open = pr("pr7149");
const needsYou = { ...pr("pr7153"), needs_attention: true } as WorkItem;
const merged = { ...pr("pr7000"), upstream_state: "merged" } as WorkItem;
const closed = { ...pr("pr6999"), upstream_state: "closed" } as WorkItem;

describe("prChip", () => {
  test("no pull request, no chip", () => expect(prChip([])).toBeNull());
  test("one pull request is its own chip", () => expect(prChip([open])).toEqual({ kind: "one", pr: open }));
  test("several are one chip with their count, toned by the one that wants the user most", () => {
    expect(prChip([open, needsYou])).toEqual({ kind: "many", prs: [open, needsYou], tone: "attention" });
  });
});

describe("prsTone", () => {
  test("one keeps its own tone", () => {
    expect(prsTone([merged])).toBe("merged");
    expect(prsTone([closed])).toBe("failed");
  });
  test("an open one outranks a closed or merged one; one that needs the user outranks all", () => {
    expect(prsTone([merged, closed, open])).toBe("open");
    expect(prsTone([merged, closed])).toBe("failed");
    expect(prsTone([open, merged, needsYou])).toBe("attention");
  });
  test("none: no tone", () => expect(prsTone([])).toBeUndefined());
});

describe("prsBySession", () => {
  test("ids become the app's items, in the backend's order; an id the app does not list is left out", () => {
    const map = prsBySession([{ session_id: "s", pull_request_ids: ["pr7153", "gone", "pr7149"] }, { session_id: "t", pull_request_ids: [] }], [open, needsYou]);
    expect(map.get("s")).toEqual([needsYou, open]);
    expect(map.get("t")).toEqual([]);
  });
});

describe("sessionLinks", () => {
  const ticket = { session_id: "s", identifier: "ENG-1", url: "https://linear.app/acme/issue/ENG-1", title: "Fix", state: "In Progress" };
  test("pull requests first as their canonical URL, then tickets by identifier and state", () => {
    expect(sessionLinks([open, merged], [ticket])).toEqual([
      { key: "pr7149", url: "https://github.com/o/app/pull/7149", label: null, note: null },
      { key: "pr7000", url: "https://github.com/o/app/pull/7000", label: null, note: "Merged" },
      { key: ticket.url, url: ticket.url, label: "ENG-1", note: "In Progress" },
    ]);
  });
  test("a pull request without a repository fails loudly", () => expect(() => sessionLinks([{ ...open, repo: null } as WorkItem], [])).toThrow());
});

describe("what sessions' pull requests reload on", () => {
  const session = (id: string, over: Partial<Session> = {}): Session =>
    ({ id, harness: "claude_code", origin: "app", state: "idle", cwd: `/r/${id}`, repo: null, branch: "feat/x", title: null, model: null, transcript_path: null, work_item_id: null, workspace_id: null, summary: null, started_at: "", updated_at: "2026-01-01T00:00:00Z", ended_at: null, changed_since_seen: false, ...over }) as Session;
  const listed = [session("a"), session("b")];

  test("a working chat's writes to sessions are not a reason to read them again", () => {
    // A turn moves its state and time, and the list's order with them: the places are the same.
    const working = [session("b", { state: "working", updated_at: "2026-01-01T00:00:05Z", changed_since_seen: true }), session("a")];
    expect(placesKey(working)).toBe(placesKey(listed));
    expect(reads(PR_PLACE_TOPICS, ["sessions"])).toBe(false);
    expect(reads(PR_PLACE_TOPICS, ["sessions", "session_stats", "tool_timings"])).toBe(false);
  });

  test("what decides them does", () => {
    for (const over of [{ cwd: "/r/elsewhere" }, { branch: "feat/y" }, { work_item_id: "p1" }, { workspace_id: "ws" }, { parent_session_id: "a" }]) {
      expect(placesKey([listed[0]!, session("b", over)])).not.toBe(placesKey(listed));
    }
    expect(placesKey([...listed, session("c")])).not.toBe(placesKey(listed));
    for (const table of ["work_items", "workspaces", "project_resources", "session_pr_links", "session_tickets", "github_repos"]) {
      expect(reads(PR_PLACE_TOPICS, [table])).toBe(true);
    }
  });
});
