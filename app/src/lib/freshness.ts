// Home's "To pick up" order: what is in the current cycle and what moved recently first; what went quiet
// for a month (the backend's `stale`, cockpit_ops STALE_AFTER_DAYS) folded under "Older". Per row, so it
// works the same on grouped rows.
import type { CyclePhase } from "../sourcesApi";

/** What the order reads of one row. `at` is RFC 3339 (its last activity); null when the service gave none. */
export interface Freshness {
  phase: CyclePhase | null;
  at: string | null;
  stale: boolean;
}

/** The current cycle, then the next ones, then rows in no cycle (pull requests, issues, tickets with none), then past cycles. */
export function cycleRank(phase: CyclePhase | null): number {
  switch (phase) {
    case "current":
      return 0;
    case "upcoming":
      return 1;
    case null:
      return 2;
    case "past":
      return 3;
  }
}

/** Splits rows into the ones to list (ordered by cycle, then newest activity first) and the stale ones (newest first). */
export function byFreshness<T>(rows: T[], of: (row: T) => Freshness): { fresh: T[]; older: T[] } {
  const newest = (a: T, b: T) => (of(b).at ?? "").localeCompare(of(a).at ?? "");
  const fresh = rows.filter((r) => !of(r).stale).sort((a, b) => cycleRank(of(a).phase) - cycleRank(of(b).phase) || newest(a, b));
  const older = rows.filter((r) => of(r).stale).sort(newest);
  return { fresh, older };
}

/** The quiet cycle mark: "This cycle" for the current one, else "Cycle N". */
export function cycleLabel(cycle: { number: number } | null, phase: CyclePhase | null): string | undefined {
  if (!cycle) return undefined;
  return phase === "current" ? "This cycle" : `Cycle ${cycle.number}`;
}
