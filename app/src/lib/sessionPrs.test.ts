import { describe, expect, test } from "bun:test";
import type { WorkItem } from "../types";
import { prChip, prsBySession, prsTone, shownPr } from "./sessionPrs";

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

describe("shownPr", () => {
  test("the one asked for, else the first", () => {
    expect(shownPr([open, needsYou], "pr7153")).toBe(needsYou);
    expect(shownPr([open, needsYou], null)).toBe(open);
    expect(shownPr([open, needsYou], "gone")).toBe(open);
    expect(shownPr([], null)).toBeUndefined();
  });
});
