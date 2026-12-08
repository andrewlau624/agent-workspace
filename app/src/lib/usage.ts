// The plan's usage windows, as last reported by a live session. The rail's ring and Settings → Usage read this;
// the open session feeds it (views/SessionView.tsx), so nothing is woken up just to draw a ring.
import { useSyncExternalStore } from "react";
import type { UsageWindow } from "../agentsApi";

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

/** Takes the windows `api.sessionPlanUsage` answered (kept app-wide by the backend) and keeps the two the ring shows. */
export function reportUsage(windows: UsageWindow[]) {
  const share = (kind: UsageWindow["kind"]) => {
    const used = windows.find((w) => w.kind === kind)?.used_percent;
    return used == null ? null : Math.max(0, Math.min(1, used / 100));
  };
  const next: PlanUsage = { session: share("five_hour"), week: share("seven_day"), at: Date.now() };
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
