// Pure view-model helpers: grouping, labels, time. No React, no backend calls.
import type { GithubEventKind, Harness, InboxItem, InboxKind, RunStatus, Session, SessionState, WorkItem, WorkflowTrigger } from "../types";

export type Route =
  | { view: "work" | "inbox" | "skills" | "brag" | "workflows" | "learnings" | "archived" }
  | { view: "session"; id: string }
  /** A project page. `tab`: "dashboard" (default), "canvas", "s:<session id>" or "a:<artifact id>". */
  | { view: "item"; id: string; tab?: string };

export function parseRoute(hash: string): Route {
  const [, view, id, tab] = hash.replace(/^#/, "").split("/");
  if (view === "session" && id) return { view, id: decodeURIComponent(id) };
  if (view === "item" && id) return { view, id: decodeURIComponent(id), tab: tab ? decodeURIComponent(tab) : undefined };
  if (view === "inbox" || view === "skills" || view === "brag" || view === "workflows" || view === "learnings" || view === "archived") return { view };
  return { view: "work" };
}
export const routeHash = (r: Route) =>
  r.view === "item" ? `#/item/${encodeURIComponent(r.id)}${r.tab && r.tab !== "dashboard" ? `/${encodeURIComponent(r.tab)}` : ""}` : "id" in r ? `#/${r.view}/${encodeURIComponent(r.id)}` : `#/${r.view}`;

export type Group = "needs" | "running" | "idle" | "done";
export const GROUPS: { key: Group; label: string }[] = [
  { key: "needs", label: "Needs you" },
  { key: "running", label: "Running" },
  { key: "idle", label: "Idle" },
  { key: "done", label: "Done" },
];

export type Tone = "accent" | "run" | "ok" | "neutral" | "danger";
export const STATE_LABEL: Record<SessionState, string> = { waiting: "Needs you", working: "Running", idle: "Idle", done: "Done", failed: "Failed" };
export const STATE_TONE: Record<SessionState, Tone> = { waiting: "accent", working: "run", idle: "neutral", done: "ok", failed: "danger" };
export const HARNESS_LABEL: Record<Harness, string> = { claude_code: "Claude", opencode: "OpenCode" };
export const KIND_LABEL: Record<InboxKind, string> = { question: "Question", permission: "Permission", decision: "Decision", learning: "Learning", notice: "Notice", digest: "Digest" };
export const RUN_TONE: Record<RunStatus, Tone> = { running: "run", succeeded: "ok", failed: "danger" };
export const RUN_LABEL: Record<RunStatus, string> = { running: "Running", succeeded: "Succeeded", failed: "Failed" };

/** One piece of work: a project (a work item with its sessions) or a session that belongs to none. */
export interface Entry {
  key: string;
  route: Route;
  title: string;
  /** Folder or repo name only; the full path is `placeFull`, for a tooltip. */
  place: string;
  placeFull: string;
  state: SessionState;
  group: Group;
  updated_at: string;
  item: WorkItem | null;
  sessions: Session[];
  /** Open inbox items of the entry, oldest first. */
  waiting: InboxItem[];
}

const URGENCY: SessionState[] = ["waiting", "working", "failed", "idle", "done"];
const groupOf = (state: SessionState, hasInbox: boolean): Group => (hasInbox || state === "waiting" ? "needs" : state === "working" ? "running" : state === "idle" ? "idle" : "done");

export const baseName = (path: string) => path.replace(/\/+$/, "").split("/").pop() || path;
/** First prompts of sessions that have no title, by session id (`api.sessionPrompts`). */
export type Prompts = Record<string, string>;
/** A session is called by its title, else by the first thing it was asked. Never by a path, an id or "workflow: x". */
export function sessionTitle(s: Session, prompts: Prompts): string {
  const title = s.title && !/^workflow:/i.test(s.title) ? s.title : null;
  return title ?? prompts[s.id] ?? "New session";
}
/** The folder or repo a session runs in, by name only. */
export const sessionPlace = (s: Session) => (s.repo ? baseName(s.repo) : s.cwd ? baseName(s.cwd) : "");

/** Where a session opens: as a tab of its project, or on its own. */
export const sessionRoute = (s: Session): Route => (s.work_item_id ? { view: "item", id: s.work_item_id, tab: `s:${s.id}` } : { view: "session", id: s.id });

/** Sessions and work items together, session-first: a work item is optional context. */
export function buildEntries(sessions: Session[], items: WorkItem[], openInbox: InboxItem[], prompts: Prompts): Entry[] {
  const bySession = new Map<string, InboxItem[]>();
  const byItem = new Map<string, InboxItem[]>();
  for (const i of openInbox) {
    const [map, key] = i.session_id ? [bySession, i.session_id] : [byItem, i.work_item_id];
    if (key) map.set(key, [...(map.get(key) ?? []), i]);
  }
  const known = new Set(items.map((i) => i.id));
  const entries: Entry[] = [];
  for (const item of items) {
    const own = sessions.filter((s) => s.work_item_id === item.id);
    const closed = item.status !== "open";
    const state: SessionState = own.length ? URGENCY.find((u) => own.some((s) => s.state === u))! : closed ? "done" : "idle";
    const waiting = [...(byItem.get(item.id) ?? []), ...own.flatMap((s) => bySession.get(s.id) ?? [])];
    const live = state === "waiting" || state === "working";
    const first = own.find((s) => s.cwd);
    entries.push({
      key: `item:${item.id}`,
      route: { view: "item", id: item.id },
      title: item.title,
      place: item.repo ? baseName(item.repo) : first ? sessionPlace(first) : "",
      placeFull: item.repo ?? first?.cwd ?? "",
      state: closed && !live ? "done" : state,
      group: closed && !live && !waiting.length ? "done" : groupOf(state, waiting.length > 0),
      updated_at: own.reduce((t, s) => (s.updated_at > t ? s.updated_at : t), item.updated_at),
      item,
      sessions: own,
      waiting,
    });
  }
  for (const s of sessions) {
    if (s.work_item_id && known.has(s.work_item_id)) continue;
    const waiting = bySession.get(s.id) ?? [];
    entries.push({ key: `session:${s.id}`, route: { view: "session", id: s.id }, title: sessionTitle(s, prompts), place: sessionPlace(s), placeFull: s.cwd ?? s.repo ?? "", state: s.state, group: groupOf(s.state, waiting.length > 0), updated_at: s.updated_at, item: null, sessions: [s], waiting });
  }
  return entries.sort((a, b) => b.updated_at.localeCompare(a.updated_at));
}

/** The entry a route shows, if any: a project page, or a session on its own. */
export const entryOf = (entries: Entry[], route: Route) => entries.find((e) => (route.view === "item" ? e.key === `item:${route.id}` : route.view === "session" && e.key === `session:${route.id}`));
/** "Recent" leaves out a row the user removed, until it changes again. `hidden`: entry key → when it was removed. */
export const recentEntries = (entries: Entry[], hidden: Record<string, string>) => entries.filter((e) => !(hidden[e.key] && Date.parse(e.updated_at) <= Date.parse(hidden[e.key]!)));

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
const ON_GITHUB: Record<GithubEventKind, string> = { pr_review_comment: "on a review comment", issue_comment: "on an issue comment", pr_review: "on a review", bot_review: "on a bot review", ci_completed: "when CI finishes", ci_failed: "when CI fails", review_requested: "when a review is requested" };
export function triggerText(t: WorkflowTrigger): string {
  switch (t.type) {
    case "every":
      return `every ${seconds(t.seconds)}`;
    case "at":
      return `${String(t.hour).padStart(2, "0")}:${String(t.minute).padStart(2, "0")} · ${daysText(t.days)}`;
    case "github":
      return `${ON_GITHUB[t.kind]}${t.repos.length ? ` in ${t.repos.join(", ")}` : ""}`;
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
