// Pure view-model helpers: grouping, labels, time. No React, no backend calls.
import type { Harness, InboxItem, InboxKind, RunStatus, Session, SessionState, WorkItem, WorkflowTrigger } from "../types";

export type Route =
  | { view: "work" | "inbox" | "skills" | "brag" | "workflows" }
  | { view: "session"; id: string }
  | { view: "item"; id: string };

export function parseRoute(hash: string): Route {
  const [, view, id] = hash.replace(/^#/, "").split("/");
  if ((view === "session" || view === "item") && id) return { view, id: decodeURIComponent(id) };
  if (view === "inbox" || view === "skills" || view === "brag" || view === "workflows") return { view };
  return { view: "work" };
}
export const routeHash = (r: Route) => ("id" in r ? `#/${r.view}/${encodeURIComponent(r.id)}` : `#/${r.view}`);

export type Group = "needs" | "running" | "idle" | "done";
export const GROUPS: { key: Group; label: string }[] = [
  { key: "needs", label: "Needs you" },
  { key: "running", label: "Running" },
  { key: "idle", label: "Idle" },
  { key: "done", label: "Done" },
];

export type Tone = "attn" | "ok" | "neutral" | "danger";
export const STATE_LABEL: Record<SessionState, string> = { waiting: "Needs you", working: "Running", idle: "Idle", done: "Done", failed: "Failed" };
export const STATE_TONE: Record<SessionState, Tone> = { waiting: "attn", working: "ok", idle: "neutral", done: "neutral", failed: "danger" };
export const HARNESS_LABEL: Record<Harness, string> = { claude_code: "Claude Code", opencode: "OpenCode" };
export const KIND_LABEL: Record<InboxKind, string> = { question: "Question", permission: "Permission", decision: "Decision", learning: "Learning", notice: "Notice", digest: "Digest" };
export const RUN_TONE: Record<RunStatus, Tone> = { running: "ok", succeeded: "neutral", failed: "danger" };
export const RUN_LABEL: Record<RunStatus, string> = { running: "Running", succeeded: "Succeeded", failed: "Failed" };

/** One row of the work list: a work item (with its sessions) or a session that belongs to none. */
export interface Entry {
  key: string;
  route: Route;
  title: string;
  sub: string;
  state: SessionState;
  group: Group;
  updated_at: string;
  item: WorkItem | null;
  sessions: Session[];
  openInbox: number;
}

const URGENCY: SessionState[] = ["waiting", "working", "failed", "idle", "done"];
const groupOf = (state: SessionState, hasInbox: boolean): Group => (hasInbox || state === "waiting" ? "needs" : state === "working" ? "running" : state === "idle" ? "idle" : "done");

export const sessionTitle = (s: Session) => s.title ?? (s.cwd ? `Session in ${baseName(s.cwd)}` : `Session ${s.id.slice(0, 8)}`);
export const baseName = (path: string) => path.replace(/\/+$/, "").split("/").pop() || path;
export const sessionPlace = (s: Session) => (s.repo ? (s.branch ? `${s.repo} · ${s.branch}` : s.repo) : s.cwd ? s.cwd : "no folder");

/** Sessions and work items together, session-first: a work item is optional context. */
export function buildEntries(sessions: Session[], items: WorkItem[], openInbox: InboxItem[]): Entry[] {
  const inboxBySession = new Map<string, number>();
  const inboxByItem = new Map<string, number>();
  for (const i of openInbox) {
    if (i.session_id) inboxBySession.set(i.session_id, (inboxBySession.get(i.session_id) ?? 0) + 1);
    else if (i.work_item_id) inboxByItem.set(i.work_item_id, (inboxByItem.get(i.work_item_id) ?? 0) + 1);
  }
  const known = new Set(items.map((i) => i.id));
  const entries: Entry[] = [];
  for (const item of items) {
    const own = sessions.filter((s) => s.work_item_id === item.id);
    const closed = item.status !== "open";
    const state: SessionState = own.length ? URGENCY.find((u) => own.some((s) => s.state === u))! : closed ? "done" : "idle";
    const pending = own.reduce((n, s) => n + (inboxBySession.get(s.id) ?? 0), inboxByItem.get(item.id) ?? 0);
    const live = state === "waiting" || state === "working";
    entries.push({
      key: `item:${item.id}`,
      route: { view: "item", id: item.id },
      title: item.title,
      sub: item.repo ? `${item.repo}${item.number ? ` #${item.number}` : ""}` : "manual item",
      state: closed && !live ? "done" : state,
      group: closed && !live && !pending ? "done" : groupOf(state, pending > 0),
      updated_at: own.reduce((t, s) => (s.updated_at > t ? s.updated_at : t), item.updated_at),
      item,
      sessions: own,
      openInbox: pending,
    });
  }
  for (const s of sessions) {
    if (s.work_item_id && known.has(s.work_item_id)) continue;
    const pending = inboxBySession.get(s.id) ?? 0;
    entries.push({ key: `session:${s.id}`, route: { view: "session", id: s.id }, title: sessionTitle(s), sub: sessionPlace(s), state: s.state, group: groupOf(s.state, pending > 0), updated_at: s.updated_at, item: null, sessions: [s], openInbox: pending });
  }
  return entries.sort((a, b) => b.updated_at.localeCompare(a.updated_at));
}

export function relTime(iso: string | null, now = Date.now()): string {
  if (!iso) return "never";
  const s = Math.round((now - Date.parse(iso)) / 1000);
  const future = s < 0;
  const a = Math.abs(s);
  const text = a < 45 ? "now" : a < 3600 ? `${Math.round(a / 60)}m` : a < 86_400 ? `${Math.round(a / 3600)}h` : `${Math.round(a / 86_400)}d`;
  if (text === "now") return future ? "in a moment" : "just now";
  return future ? `in ${text}` : `${text} ago`;
}
export const clock = (iso: string) => new Date(iso).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
export const pct = (rate: number) => `${Math.round(rate * 100)}%`;

const seconds = (s: number) => (s % 86_400 === 0 ? `${s / 86_400}d` : s % 3600 === 0 ? `${s / 3600}h` : s % 60 === 0 ? `${s / 60}m` : `${s}s`);
const daysText = (days: string[]) => {
  const set = days.join(",");
  return set === "mon,tue,wed,thu,fri,sat,sun" ? "daily" : set === "mon,tue,wed,thu,fri" ? "weekdays" : set === "sat,sun" ? "weekends" : days.join(", ");
};
export function triggerText(t: WorkflowTrigger): string {
  switch (t.type) {
    case "every":
      return `every ${seconds(t.seconds)}`;
    case "at":
      return `${String(t.hour).padStart(2, "0")}:${String(t.minute).padStart(2, "0")} · ${daysText(t.days)}`;
    case "github":
      return `on ${t.kind}${t.repos.length ? ` · ${t.repos.join(", ")}` : ""}`;
    case "manual":
      return "manual";
  }
}

export function duration(startIso: string, endIso: string | null): string {
  if (!endIso) return "running";
  const s = Math.max(0, Math.round((Date.parse(endIso) - Date.parse(startIso)) / 1000));
  return s < 60 ? `${s}s` : `${Math.round(s / 60)}m`;
}

const RECENT_FOLDERS = 5;
/** Folders the last app-started sessions ran in, most recent first (`sessions` arrives newest first). */
export function recentFolders(sessions: Session[]): string[] {
  const seen = new Set<string>();
  for (const s of sessions) if (s.origin === "app" && s.cwd && seen.size < RECENT_FOLDERS) seen.add(s.cwd);
  return [...seen];
}
