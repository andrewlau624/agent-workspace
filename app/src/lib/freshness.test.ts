import { expect, test } from "bun:test";
import { byFreshness, cycleLabel, type Freshness } from "./freshness";

test("the current cycle first, then newest activity; quiet rows fold under Older", () => {
  const rows: (Freshness & { id: string })[] = [
    { id: "pr-recent", phase: null, at: "2026-12-09T08:00:00Z", stale: false },
    { id: "past-cycle", phase: "past", at: "2026-12-08T00:00:00Z", stale: false },
    { id: "current-old", phase: "current", at: "2026-11-01T00:00:00Z", stale: false },
    { id: "current-new", phase: "current", at: "2026-12-09T09:00:00Z", stale: false },
    { id: "next", phase: "upcoming", at: "2026-12-01T00:00:00Z", stale: false },
    { id: "dead-pr", phase: null, at: "2026-08-01T00:00:00Z", stale: true },
    { id: "dead-ticket", phase: "past", at: "2026-09-01T00:00:00Z", stale: true },
  ];
  const { fresh, older } = byFreshness(rows, (r) => r);
  expect(fresh.map((r) => r.id)).toEqual(["current-new", "current-old", "next", "pr-recent", "past-cycle"]);
  expect(older.map((r) => r.id)).toEqual(["dead-ticket", "dead-pr"]);
});

test("a cycle reads as this cycle or by its number", () => {
  expect(cycleLabel({ number: 42 }, "current")).toBe("This cycle");
  expect(cycleLabel({ number: 41 }, "past")).toBe("Cycle 41");
  expect(cycleLabel(null, null)).toBeUndefined();
});
