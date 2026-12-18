// Pure view-model helpers: grouping, labels, time. No React, no backend calls.
import type { ChildSession } from "../agentsApi";
import { toolLabel } from "./tools";
import type { GithubEventKind, Harness, InboxItem, InboxKind, RowKey, RowTicket, RunStatus, Session, SessionState, SessionStop, SleepCause, StartedBy, StopCause, WorkItem, WorkflowRun, WorkflowTrigger, WorkRows } from "../types";

/** The rail: one item per destination, in order. ⌘1…⌘7 follow this order. */
export type RailItem = "home" | "work" | "automations" | "more";
export const RAIL: RailItem[] = ["home", "work", "automations"];

export type Route =
  /** Home with nothing selected: the composer. `folder` / `project` preset where the new session runs. */
  | { view: "home"; folder?: string; project?: string }
  /** Work: every project in its lane. */
  | { view: "work" | "skills" | "activity" | "learnings" | "done" }
  /** Agents: the profile library, on one profile when named. */
  | { view: "agents"; id?: string }
  /** Automations, on one of them when named. */
  | { view: "automations"; name?: string }
  /** Settings, on one section. `repo`: in Repositories, the repository to link (a remedy opened it). */
  | { view: "settings"; section?: string; repo?: string }
  | { view: "session"; id: string }
  /** A project and the tab that is open in it: "dashboard" (default), "wiki", "new", a session ("s:<id>") or a note ("a:<id>"). */
  | { view: "item"; id: string; tab?: string };

/** The rail item a route belongs to (Settings belongs to none: it sits at the bottom). A session opened from a project stays under Projects: the window decides that (App.tsx). */
export function railOf(r: Route): RailItem | "settings" {
  if (r.view === "session") return "home";
  if (r.view === "item") return "work";
  if (r.view === "agents") return "more";
  if (r.view === "skills" || r.view === "activity" || r.view === "learnings" || r.view === "done") return "more";
  return r.view;
}

const PLAIN = new Set(["work", "agents", "skills", "activity", "learnings", "done"]);
/** Old addresses still land somewhere sensible: the board is Home, a project's session tab is that session. */
const RENAMED: Record<string, string> = { workflows: "automations", archived: "done", wiki: "work", projects: "work", reviews: "home", brag: "activity" };
export function parseRoute(hash: string): Route {
  const [, first, raw, tab] = hash.replace(/^#/, "").split("/");
  const view = first ? (RENAMED[first] ?? first) : first;
  const id = raw ? decodeURIComponent(raw) : undefined;
  const sub = tab ? decodeURIComponent(tab) : undefined;
  if (view === "session" && id) return { view, id };
  if (view === "item" && id) {
    return { view, id, tab: sub === "dashboard" || sub === "overview" ? undefined : sub };
  }
  // The inbox is Home's "Needs you" now.
  if (view === "inbox") return { view: "home" };
  if (view === "agents") return id ? { view, id } : { view };
  if (view === "automations") return { view, name: id };
  if (view === "settings") return sub ? { view, section: id, repo: sub } : { view, section: id };
  if (view === "new") return { view: "home", folder: id };
  if (view === "home") return { view, folder: first === "home" && raw === "folder" ? sub : undefined, project: raw === "project" ? sub : undefined };
  if (view && PLAIN.has(view)) return { view } as Route;
  return { view: "home" };
}
const enc = encodeURIComponent;
export function routeHash(r: Route): string {
  if (r.view === "item") return `#/item/${enc(r.id)}${r.tab ? `/${enc(r.tab)}` : ""}`;
  if (r.view === "session") return `#/session/${enc(r.id)}`;
  if (r.view === "agents") return r.id ? `#/agents/${enc(r.id)}` : "#/agents";
  if (r.view === "automations") return r.name ? `#/automations/${enc(r.name)}` : "#/automations";
  if (r.view === "settings") return r.section ? `#/settings/${enc(r.section)}${r.repo ? `/${enc(r.repo)}` : ""}` : "#/settings";
  if (r.view === "home") return r.folder ? `#/home/folder/${enc(r.folder)}` : r.project ? `#/home/project/${enc(r.project)}` : "#/home";
  return `#/${r.view}`;
}

/** Where an entry stands: nobody started it (Home's "To pick up"), it wants you, it runs, or it is ready for the next message. */
export type Group = "pickup" | "needs" | "running" | "ready";

/**
 * The state of a session or project, the same in the list pane, the breadcrumb and the project overview.
 * needs: blocked on the user. failed: the last turn failed (also the user's move). running: an agent is working.
 * unseen: something changed since the user last opened it (a turn finished, an artifact arrived; on a project also
 * a comment, a check result, a merge). ready: nothing to say.
 * One mark per row. When several apply, the first in MARK_ORDER wins: running hides unseen until the run stops.
 */
export type Mark = "needs" | "failed" | "running" | "unseen" | "ready";
export const MARK_LABEL: Record<Mark, string> = { needs: "Needs you", failed: "Failed", running: "Running", unseen: "New since you last looked", ready: "Ready" };
const MARK_ORDER: Mark[] = ["needs", "failed", "running", "unseen", "ready"];
/** "The process exited" (`done`) is not shown: a session that is not running, blocked or failed is ready for the next message. */
export function sessionMark(s: Session, blocked: boolean): Mark {
  if (blocked || s.state === "waiting") return "needs";
  if (s.state === "failed") return "failed";
  if (atWork(s)) return "running";
  return s.changed_since_seen ? "unseen" : "ready";
}
/** An agent is at work in it: a turn runs, or the turn ended and the subagents or background tasks it started still run. Never finished. */
/** The one rule for "an agent is at work": a turn running, or (`background`) the subagents and background tasks it started after the turn ended. Every view asks this, never `state === "working"`. */
const stateAtWork = (state: SessionState | null) => state === "working" || state === "background";
export const atWork = (s: Session) => stateAtWork(s.state);
/** A turn is running (the agent is answering a message). Narrower than `atWork`: a `background` session's turn is over. */
export const inTurn = (s: Session) => s.state === "working";
/** A child session that was started and whose agent is at work, by the same rule as `atWork`. */
export const childAtWork = (k: ChildSession) => k.state === "started" && stateAtWork(k.session_state);
/** Home's "Running" and "Finished, unseen" lists: a session at work is running, never unseen. Sessions blocked on the user are in neither; unseen ones `flagged` elsewhere are left out. */
export function homeSplit(sessions: readonly Session[], blocked: ReadonlySet<string>, flagged: ReadonlySet<string>): { running: Session[]; unseen: Session[] } {
  return {
    running: sessions.filter((s) => atWork(s) && !blocked.has(s.id)),
    unseen: sessions.filter((s) => s.changed_since_seen && !atWork(s) && !blocked.has(s.id) && !flagged.has(s.id)),
  };
}
/** Automation runs that join Home's "Running": the ones in progress, except a run whose session is already listed there (said once, as the session). A `waiting` run is not here: it waits on an inbox item, which the attention feed lists. */
export const runningRuns = (runs: readonly WorkflowRun[], running: readonly Session[]): WorkflowRun[] =>
  runs.filter((r) => r.status === "running" && !running.some((s) => s.id === r.session_id));
/** Where a run opens: its session when it has one, else its automation. */
export const runRoute = (r: WorkflowRun): Route => (r.session_id ? { view: "session", id: r.session_id } : { view: "automations", name: r.workflow });

export const STOP_LABEL: Record<StopCause, string> = { user_interrupt: "Stopped", turn_failed: "The turn failed", rate_limited: "Rate limited", process_lost: "The agent process ended", app_stopped: "Stopped when the app quit" };
/** The stop to tell the user about: one the session made on its own (not the user's interrupt) that its agent has not been told about yet. */
export const openStop = (s: Session): SessionStop | null => (s.stop && s.stop.cause !== "user_interrupt" && !s.stop.acknowledged_at ? s.stop : null);
const clockOf = (iso: string) => new Date(iso).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
/** "Rate limited · retries 15:00": the cause in words and, while one is pending, when the app resumes it. */
export const stopLine = (stop: SessionStop) => [STOP_LABEL[stop.cause], stop.retry_at && `retries ${clockOf(stop.retry_at)}`].filter(Boolean).join(" · ");
/** "Retrying at 15:00", or null when no retry is pending. */
export const retryLine = (stop: SessionStop) => (stop.retry_at ? `Retrying at ${clockOf(stop.retry_at)}` : null);
/** "Running in background: make ci-local (12m)", with "and 2 more" when several run; null when nothing does. */
export function backgroundLine(s: Session, now = Date.now()): string | null {
  if (s.state !== "background") return null;
  const [first, ...rest] = [...s.background_tasks].sort((a, b) => a.started_at.localeCompare(b.started_at));
  if (!first) return "Background work";
  const since = ago(first.started_at, now);
  return `Running in background: ${first.description || first.task_type || "a task"}${since === "now" ? "" : ` (${since})`}${rest.length ? ` and ${rest.length} more` : ""}`;
}
/** "Bash · 12m · gh run watch 123": the call the session's turn waits on and for how long (before the command, so a narrow row keeps it); null when none does. */
export function runningCallLine(s: Session, now = Date.now()): string | null {
  const call = s.running_call;
  if (!call) return null;
  const secs = Math.max(0, Math.round((now - Date.parse(call.started_at)) / 1000));
  const summary = call.summary.length > CALL_SUMMARY_CHARS ? `${call.summary.slice(0, CALL_SUMMARY_CHARS - 1)}…` : call.summary;
  return [toolLabel(call.tool), secs < 60 ? `${secs}s` : ago(call.started_at, now), summary].filter(Boolean).join(" · ");
}
/** A running call's summary is cut to this: Home's row end does not shrink. */
const CALL_SUMMARY_CHARS = 32;
/** The app closed its process to save memory and it reopens when the user sends. Only an idle session reads so: a failed or done one keeps saying that. */
export const sleeping = (s: Session) => s.sleep != null && s.state === "idle";
/** The one quiet line a session's row says about it when nothing live does: the call its turn waits on, what still runs in the background, how it stopped, or that it sleeps. */
export const sessionNote = (s: Session, now = Date.now()): string | null => {
  const stop = openStop(s);
  return runningCallLine(s, now) ?? backgroundLine(s, now) ?? (stop ? stopLine(stop) : null) ?? (sleeping(s) ? "Sleeping" : null);
};

/** Why it sleeps, for a tooltip. */
export const SLEEP_CAUSE_LABEL: Record<SleepCause, string> = { idle: "Closed after resting past the idle-close setting", cap: "Closed because more sessions were live than the cap allows" };

/** A session's origin as a filter sees it: what started it, or `unknown` for a session recorded before the app kept that. */
export type Origin = StartedBy | "unknown";
export const originOf = (s: Session): Origin => s.started_by ?? "unknown";
/** An automation's run: the sidebar does not list it (the Automations page and search do). `origin` is how a workflow's session is recorded; `started_by` is what a user reads. */
export const fromAutomation = (s: Session) => s.started_by === "automation" || s.origin === "workflow";
/** Whether the sidebar's Chats lists a chat: all but an automation's run, which is listed only while it needs you (waiting, or an open item or Needs-you entry of its own). */
export const listedInChats = (s: Session, needsYou: boolean) => needsYou || s.state === "waiting" || !fromAutomation(s);
/** The origins the sidebar's Chats filter offers: those of chats the sidebar lists, so not an automation. */
export type ChatOrigin = Exclude<Origin, "automation">;
/** The filter menu's names, in its order. */
export const ORIGIN_LABEL: Record<ChatOrigin, string> = { user: "You", project: "Projects", child: "Children", fork: "Forks", terminal: "Terminal", cli: "CLI", unknown: "Unknown" };
export const ORIGINS = Object.keys(ORIGIN_LABEL) as ChatOrigin[];
/** "Started by you": where a session came from, in the header. */
export const ORIGIN_LINE: Record<Origin, string> = { user: "Started by you", project: "From a project", cli: "From the CLI", child: "Started by another session", fork: "Forked", automation: "From an automation", terminal: "From a terminal", unknown: "Unknown origin" };
/** The header's origin line; a child or fork names the session it came from (`parent`: its title) when that is known. */
export function originLine(s: Session, parent: string | null): string {
  if (parent && s.started_by === "child") return `Child of ${parent}`;
  if (parent && s.started_by === "fork") return `Forked from ${parent}`;
  return ORIGIN_LINE[originOf(s)];
}

export const worstMark = (marks: Mark[]): Mark => MARK_ORDER.find((m) => marks.includes(m)) ?? "ready";

export type Tone = "accent" | "run" | "ok" | "neutral" | "danger";
export const HARNESS_LABEL: Record<Harness, string> = { claude_code: "Claude", opencode: "OpenCode", codex: "Codex" };
/** The product name, where the short label would be unclear. */
export const HARNESS_NAME: Record<Harness, string> = { claude_code: "Claude Code", opencode: "OpenCode", codex: "Codex" };
export const KIND_LABEL: Record<InboxKind, string> = { question: "Question", permission: "Permission", decision: "Decision", learning: "Learning", notice: "Waiting", digest: "Digest" };
export const RUN_TONE: Record<RunStatus, Tone> = { running: "run", waiting: "accent", succeeded: "ok", failed: "danger", skipped: "neutral" };
export const RUN_LABEL: Record<RunStatus, string> = { running: "Running", waiting: "Waiting for you", succeeded: "Succeeded", failed: "Failed", skipped: "Did not start" };

/** One piece of work: a project (a work item with its sessions) or a session that belongs to none. */
export interface Entry {
  key: string;
  route: Route;
  title: string;
  /** Folder or repo name only; the full path is `placeFull`, for a tooltip. */
  place: string;
  placeFull: string;
  mark: Mark;
  /** The lane it sits in; null when it is finished (see `done`). */
  group: Group | null;
  /** Finished: a merged or closed ticket, or a project the user marked done. Listed under "Done this week" for 7 days. */
  done: boolean;
  updated_at: string;
  item: WorkItem | null;
  sessions: Session[];
  /** Open inbox items of the entry, oldest first. */
  waiting: InboxItem[];
  /** The pull requests and issues whose home is this row (`work_rows`), its own item first; each with the other chats that touched it. */
  parts: RowPart[];
  /** The Linear tickets the row's project or chat holds. */
  tickets: RowTicket[];
}

/** A pull request or issue shown in its home row, and the chats with another home that also acted on it. */
export interface RowPart {
  item: WorkItem;
  alsoTouched: string[];
}

/** How `buildEntries` keys a row. */
export const rowKey = (k: RowKey) => `${k.kind}:${k.id}`;

export const baseName = (path: string) => path.replace(/\/+$/, "").split("/").pop() || path;
/** First prompts of sessions that have no title, by session id (`api.sessionPrompts`). */
export type Prompts = Record<string, string>;
/** A session is called by its title, else by the first thing it was asked. Never by a path, an id or "workflow: x". */
export function sessionTitle(s: Session, prompts: Prompts): string {
  const title = s.title && !/^workflow:/i.test(s.title) ? s.title : null;
  return title ?? prompts[s.id] ?? "New chat";
}
/** The folder or repo a session runs in, by name only. A quick chat (a scratch folder) has none. */
export const isScratch = (cwd: string | null) => !cwd || /\/scratch\/[^/]+\/?$/.test(cwd);
export const sessionPlace = (s: Session) => (s.repo ? baseName(s.repo) : s.cwd && !isScratch(s.cwd) ? baseName(s.cwd) : "");

/** Where a session opens: always in the conversation column, whether it belongs to a project or not. */
/** A session in a project is a tab of that project; a loose one stands on its own. */
export const sessionRoute = (s: Pick<Session, "id" | "work_item_id">): Route => (s.work_item_id ? { view: "item", id: s.work_item_id, tab: `s:${s.id}` } : { view: "session", id: s.id });


/** What a pull request's glyph says: its colour is its state. */
export type PrTone = "open" | "attention" | "failed" | "merged" | "draft";
export function prTone(pr: WorkItem): PrTone {
  if (pr.upstream_state === "merged") return "merged";
  if (pr.upstream_state === "closed") return "failed";
  if (pr.review_decision === "changes_requested" || pr.review_decision === "review_required" || pr.needs_attention) return "attention";
  return "open";
}

const groupOfMark = (m: Mark): Group => (m === "needs" || m === "failed" ? "needs" : m === "running" ? "running" : "ready");
export const DAY = 86_400_000;
export const WEEK = 7 * DAY;

/** Why the chat tidy archived a session (`session.archive`), for the Archive view; null when the user archived it. `prs`: the session's pull requests. */
export function archiveNote(s: Session, prs: readonly WorkItem[]): string | null {
  const archive = s.archive;
  if (!archive || archive.by === "user") return null;
  if (archive.reason === "merged_untouched") {
    const merged = prs.find((pr) => pr.upstream_state === "merged");
    return `Auto-archived: ${merged?.number ? `PR #${merged.number}` : "its PR"} merged, you never messaged it`;
  }
  if (archive.reason === "finished_stale") {
    // Counted to the archive time. The chat's `updated_at` moves on after it (a restore, a sync), and then it no longer says how long it sat idle.
    const idle = Date.parse(archive.at) - Date.parse(s.updated_at);
    if (idle < DAY) return "Auto-archived: it went quiet";
    const days = Math.floor(idle / DAY);
    return `Auto-archived: idle ${days} ${days === 1 ? "day" : "days"}`;
  }
  throw new Error(`session ${s.id} was archived by a rule without a reason`);
}

/** Sessions and work items together, session-first: a work item is optional context. */
export function buildEntries(sessions: Session[], items: WorkItem[], openInbox: InboxItem[], prompts: Prompts, rows?: WorkRows): Entry[] {
  const bySession = new Map<string, InboxItem[]>();
  const byItem = new Map<string, InboxItem[]>();
  for (const i of openInbox) {
    const [map, key] = i.session_id ? [bySession, i.session_id] : [byItem, i.work_item_id];
    if (key) map.set(key, [...(map.get(key) ?? []), i]);
  }
  const known = new Set(items.map((i) => i.id));
  const entries: Entry[] = [];
  for (const item of items) {
    // An issue or pull request attached to a project shows inside that project, not as a card of its own (with `rows`,
    // folded into it below like every item whose home is another row).
    if (item.parent_id && !rows) continue;
    const own = sessions.filter((s) => s.work_item_id === item.id);
    const waiting = [...(byItem.get(item.id) ?? []), ...own.flatMap((s) => bySession.get(s.id) ?? [])];
    const marks = own.map((s) => sessionMark(s, bySession.has(s.id)));
    // A project carries the dot of its own news and of any of its sessions.
    const mark = waiting.length || item.needs_attention ? "needs" : worstMark([...marks, item.changed_since_seen ? "unseen" : "ready"]);
    const live = mark === "needs" || mark === "running";
    const done = item.status !== "open" && !live;
    const first = own.find((s) => s.cwd && !isScratch(s.cwd));
    entries.push({
      key: `item:${item.id}`,
      route: { view: "item", id: item.id },
      title: item.title,
      place: item.repo ? baseName(item.repo) : first ? sessionPlace(first) : "",
      placeFull: item.repo ?? first?.cwd ?? "",
      mark: done && mark !== "unseen" ? "ready" : mark,
      // A synced ticket nobody has started waits in "To pick up".
      group: done ? null : item.source === "github" && own.length === 0 && !waiting.length ? "pickup" : groupOfMark(mark),
      done,
      updated_at: own.reduce((t, s) => (s.updated_at > t ? s.updated_at : t), item.updated_at),
      item,
      sessions: own,
      waiting,
      parts: item.source === "github" ? [{ item, alsoTouched: [] }] : [],
      tickets: [],
    });
  }
  for (const s of sessions) {
    if (s.work_item_id && known.has(s.work_item_id)) continue;
    // A finished session nobody ever wrote to (a probe the backend ran) is not the user's work.
    if (s.state === "done" && !s.title && !prompts[s.id]) continue;
    const waiting = bySession.get(s.id) ?? [];
    const mark = sessionMark(s, waiting.length > 0);
    entries.push({ key: `session:${s.id}`, route: { view: "session", id: s.id }, title: sessionTitle(s, prompts), place: sessionPlace(s), placeFull: isScratch(s.cwd) ? "" : (s.cwd ?? s.repo ?? ""), mark, group: groupOfMark(mark), done: false, updated_at: s.updated_at, item: null, sessions: [s], waiting, parts: [], tickets: [] });
  }
  return (rows ? foldRows(entries, rows) : entries).sort((a, b) => b.updated_at.localeCompare(a.updated_at));
}

/** One row per home: every pull request or issue whose home (`work_rows`) is another row that is listed moves into that
 * row's parts (its own entry goes); one whose home is not listed keeps its own. Each row gets its tickets. */
function foldRows(entries: Entry[], rows: WorkRows): Entry[] {
  const byKey = new Map(entries.map((e) => [e.key, e]));
  const homeOf = new Map(rows.homes.map((h) => [h.work_item_id, h]));
  const gone = new Set<string>();
  for (const e of entries) {
    const home = e.item ? homeOf.get(e.item.id) : undefined;
    if (!e.item || !home) continue;
    e.parts = e.parts.map((p) => ({ ...p, alsoTouched: home.also_touched }));
    const to = byKey.get(rowKey(home.home));
    if (!to || to === e) {
      // Attached to a project that is not listed (archived): still not a card of its own.
      if (e.item.parent_id && !to) gone.add(e.key);
      continue;
    }
    to.parts.push(...e.parts);
    to.waiting = [...to.waiting, ...e.waiting];
    if (e.mark === "needs" && to.mark !== "needs") (to.mark = "needs"), (to.group = "needs");
    if (e.updated_at > to.updated_at) to.updated_at = e.updated_at;
    gone.add(e.key);
  }
  for (const t of rows.tickets) byKey.get(rowKey(t.row))?.tickets.push(t);
  return entries.filter((e) => !gone.has(e.key));
}

/** Home's "Pull requests": one row per home row that holds open pull requests (not the cards waiting to be picked up),
 * each with its open ones, the one that wants the user most first; the rows that want the user first. */
export function prGroups(entries: Entry[]): { entry: Entry; prs: RowPart[] }[] {
  const urgent = (a: WorkItem, b: WorkItem) => Number(b.needs_attention) - Number(a.needs_attention) || b.activity_at.localeCompare(a.activity_at);
  return entries
    .filter((e) => !e.done && e.group !== "pickup")
    .map((entry) => ({ entry, prs: entry.parts.filter((p) => p.item.kind === "pr" && p.item.status === "open").sort((a, b) => urgent(a.item, b.item)) }))
    .filter((g) => g.prs.length > 0)
    .sort((a, b) => urgent(a.prs[0]!.item, b.prs[0]!.item));
}

/** A row's pull requests and issues ("server #7164, site #1091") and its tickets ("ENG-12"): what it holds, refs first. */
export function groupWhere(entry: Entry, parts: RowPart[]): string {
  const refs = parts.map(({ item }) => (item.repo && item.number ? `${baseName(item.repo)} #${item.number}` : item.title)).join(", ");
  return [refs, ...entry.tickets.map((t) => t.identifier ?? t.title)].filter(Boolean).join(" · ");
}

/** The other chats that also touched a row's parts, by title, first to act first: what its "also touched" chip names. */
export function touchedBy(parts: RowPart[], sessions: Session[], prompts: Prompts): string[] {
  const ids = [...new Set(parts.flatMap((p) => p.alsoTouched))];
  return ids.map((id) => {
    const s = sessions.find((x) => x.id === id);
    return s ? sessionTitle(s, prompts) : `chat ${id.slice(0, 8)}`;
  });
}

/** The pull requests and issues a chat acted on whose home is another row, each with that row (`work_rows`' also_touched). */
export function touchedElsewhere(entries: Entry[], sessionId: string): { part: RowPart; home: Entry }[] {
  return entries.flatMap((home) => home.parts.filter((p) => p.alsoTouched.includes(sessionId)).map((part) => ({ part, home })));
}

/** The entry a route shows, if any: a project page, or a session on its own. */
export const entryOf = (entries: Entry[], route: Route) => entries.find((e) => (route.view === "item" ? e.key === `item:${route.id}` : route.view === "session" && e.key === `session:${route.id}`));

/** "12m", "3h", "2d": how long ago, as short as it can be said. */
export function ago(iso: string | null, now = Date.now()): string {
  if (!iso) return "";
  const a = Math.abs(Math.round((now - Date.parse(iso)) / 1000));
  return a < 60 ? "now" : a < 3600 ? `${Math.round(a / 60)}m` : a < 86_400 ? `${Math.round(a / 3600)}h` : `${Math.round(a / 86_400)}d`;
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
export const pct = (rate: number) => `${Math.round(rate * 100)}%`;

const seconds = (s: number) => (s % 86_400 === 0 ? `${s / 86_400}d` : s % 3600 === 0 ? `${s / 3600}h` : s % 60 === 0 ? `${s / 60}m` : `${s}s`);
const daysText = (days: string[]) => {
  const set = days.join(",");
  return set === "mon,tue,wed,thu,fri,sat,sun" ? "daily" : set === "mon,tue,wed,thu,fri" ? "weekdays" : set === "sat,sun" ? "weekends" : days.join(", ");
};
const ON_GITHUB: Record<GithubEventKind, string> = { pr_review_comment: "on a review comment", issue_comment: "on an issue comment", pr_review: "on a review", bot_review: "on a bot review", ci_completed: "when CI finishes", ci_failed: "when CI fails", review_requested: "when a review is requested", merged: "when a pull request merges", closed: "when an issue or pull request closes", reopened: "when an issue or pull request reopens", pr_opened: "when I open a pull request", issue_assigned: "when an issue is assigned to me", label_added: "on a label" };
export function triggerText(t: WorkflowTrigger): string {
  switch (t.type) {
    case "every":
      return `every ${seconds(t.seconds)}`;
    case "at":
      return `${String(t.hour).padStart(2, "0")}:${String(t.minute).padStart(2, "0")} · ${daysText(t.days)}`;
    case "github":
      return `${t.kinds.map((k) => (k === "label_added" && t.label ? `on the label "${t.label}"` : ON_GITHUB[k])).join(", ")}${t.repos.length ? ` in ${t.repos.join(", ")}` : ""}`;
    case "manual":
      return "manual";
    case "connector":
      return t.scheduled ? `${t.connector} every ${seconds(t.every_seconds)}: ${t.what}` : `${t.connector} on demand: ${t.what}`;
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

/** A model's plain name for chips and menus: the model itself ("Opus 5.5"), never "Default (recommended)". */
export function modelName(m: { value: string; display_name: string; description?: string; resolved_model?: string | null }): string {
  const bare = m.display_name.replace(/\s*\((recommended|default)\)\s*$/i, "").trim();
  if (m.value !== "default" && bare.toLowerCase() !== "default") return bare;
  const fromDescription = m.description?.split("·")[0]?.trim();
  if (fromDescription && /\d/.test(fromDescription)) return fromDescription;
  const r = m.resolved_model?.match(/claude-([a-z]+)-(\d+)(?:-(\d+))?/i);
  if (r) return `${r[1]![0]!.toUpperCase()}${r[1]!.slice(1)} ${r[2]}${r[3] && r[3].length < 3 ? `.${r[3]}` : ""}`;
  return bare || "Default";
}

/** A started child whose worktree removal was refused (uncommitted work): `error` says why until the user decides. */
export const keptWorktree = (k: ChildSession): boolean => k.state === "started" && k.workspace_id !== null && !k.worktree_removed && k.error !== null;
