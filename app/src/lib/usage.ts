// The plan's usage windows, as last reported by a live session. The rail's ring and Settings → Usage read this;
// the open session feeds it (views/SessionView.tsx), so nothing is woken up just to draw a ring.
import { useSyncExternalStore } from "react";

export interface PlanUsage {
  /** 0…1 of the five-hour window, when known. */
  session: number | null;
  /** 0…1 of the seven-day window, when known. */
  week: number | null;
  at: number;
}
const KEY = "cockpit.usage";
const listeners = new Set<() => void>();
let current: PlanUsage | null = (() => {
  try {
    return JSON.parse(localStorage.getItem(KEY) ?? "null") as PlanUsage | null;
  } catch {
    return null;
  }
})();

const ratio = (v: unknown): number | null => {
  const u = (v as { utilization?: unknown } | null)?.utilization;
  if (typeof u !== "number" || !Number.isFinite(u)) return null;
  // The SDK reports either a fraction or a percentage.
  return Math.max(0, Math.min(1, u > 1 ? u / 100 : u));
};
/** Takes whatever `api.sessionPlanUsage` answered (its shape is experimental) and keeps what it understands. */
export function reportUsage(raw: unknown) {
  const r = raw as { five_hour?: unknown; seven_day?: unknown } | null;
  const next: PlanUsage = { session: ratio(r?.five_hour), week: ratio(r?.seven_day), at: Date.now() };
  if (next.session === null && next.week === null) return;
  current = next;
  try {
    localStorage.setItem(KEY, JSON.stringify(next));
  } catch {
    /* private mode: not remembered */
  }
  listeners.forEach((l) => l());
}
export const usageAge = () => (current ? Date.now() - current.at : Infinity);
export function useUsage(): PlanUsage | null {
  return useSyncExternalStore(
    (l) => (listeners.add(l), () => listeners.delete(l)),
    () => current,
  );
}
