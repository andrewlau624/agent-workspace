import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { moveLocalDefaults } from "./lib/modes";
import { api } from "./api";
import { CommandPalette, viewCommand } from "./components/CommandPalette";
import { Rail, useRailRoute } from "./components/shell/Rail";
import { AREAS } from "./components/shell/registry";
import { TitleBar } from "./components/shell/TitleBar";
import { MOCK_MODE } from "./mock/flag";
import { Toasts, useToasts, type Toaster } from "./components/Toasts";
import { isTyping, useQuery, useStored } from "./lib/hooks";
import { atWork, buildEntries, parseRoute, RAIL, railOf, routeHash, sessionRoute, sessionTitle, WEEK, type Entry, type Prompts, type RailItem, type Route } from "./lib/model";
import type { AttentionItem, FolderChoice, Harness, InboxItem, PermissionMode, ProjectPatch, Session, WorkIntent, WorkItem } from "./types";
import type { Attachment } from "./liveTypes";
import { blocksSession } from "./components/AnswerCard";
import { useHeld } from "./lib/held";
import { optimistic } from "./lib/cache";
import { sidecarNotReady } from "./lib/errors";
import { shownSubject, subjectKey, subjectRoute, unseenAt } from "./lib/remedy";
import { needsYouPlaces, stepPlace, type NeedsYouStep } from "./lib/needsYou";
import { GHOST, isGhost, seed } from "./lib/starting";
import { KeptSessions } from "./components/shell/Kept";
import { tokenPx } from "./lib/tokens";
import { placesKey, prsBySession, PR_PLACE_TOPICS } from "./lib/sessionPrs";

export interface StartOptions {
  prompt: string;
  /** null or absent: no folder named; with `folder` "auto" (the default) a project's session then starts where the project works. */
  cwd?: string | null;
  /** "scratch": "No folder" was picked on purpose (a scratch folder, also in a project). */
  folder?: FolderChoice;
  workItemId?: string;
  workspaceId?: string;
  harness?: Harness;
  model?: string | null;
  permissionMode?: PermissionMode | null;
  /** Start from an agent profile (`Profile.id`). */
  profileId?: string | null;
  /** Images and PDFs sent with the first message (Claude Code only). */
  attachments?: Attachment[];
  /** Connectors left out of this session only. */
  connectorsOff?: string[];
}

export interface AppState extends Toaster {
  route: Route;
  go: (route: Route) => void;
  sessions: Session[];
  items: WorkItem[];
  openInbox: InboxItem[];
  /** The "needs attention" feed (`attentionList`): every kind of news, what needs the user first. */
  attention: AttentionItem[];
  /** What of it needs the user (`needs_you`) from a chat (`from_chat`), less answers still held behind Undo: Home's "Needs you" and the rail dot. */
  needsYou: AttentionItem[];
  entries: Entry[];
  /** What "Recent" lists: everything that is not finished. */
  recent: Entry[];
  /** First prompts of untitled sessions: what `sessionTitle` calls them. */
  prompts: Prompts;
  loaded: boolean;
  /** Puts a project or a loose session away (a running one is stopped first). Undo brings it back. */
  archive: (entry: Pick<Entry, "key" | "route" | "item"> & { sessions?: Session[] }) => void;
  /** Opens Home's message box for a session that does not exist yet (in that project, when one is named); the session is created by its first message. */
  newChat: (workItemId?: string) => void;
  /** The native folder picker, then the same message box for that folder. */
  openFolder: () => void;
  /** Starts the session with its first message. Rejects when it cannot start; the caller keeps the draft. */
  start: (options: StartOptions) => Promise<Session>;
  /** "New project": the list pane asks for its name in place; Enter creates it and opens its overview. */
  newProject: () => void;
  namingProject: boolean;
  createProject: (title: string | null) => void;
  /** Moves a session into a project, or out of any (null). Undo puts it back. */
  moveSession: (session: Session, workItemId: string | null) => void;
  /** "Start" on a ticket, or "address this" on a pull request (`itemId` may be the PR inside a project): the intent's
   *  prompt goes to the session on the PR's branch, else a new one with its worktree; lands on the session. */
  startWork: (itemId: string, intent?: WorkIntent | null) => Promise<void>;
  openPalette: (mode?: "keys") => void;
  /** Opens the place of what needs the user: the feed's first (`top`), or the one after or before the place on screen. */
  goNeedsYou: (step: NeedsYouStep) => void;
  /** Shows or hides the list pane (the rail stays). */
  toggleSidebar: () => void;
  paneOpen: boolean;
  /** The rail item the window is under. A session opened from Projects stays under Projects. */
  rail: RailItem | "settings";
  /** Each of these shows its result at once and takes it back, with a toast, if the backend refuses. */
  renameSession: (session: Session, title: string) => void;
  updateProject: (item: WorkItem, patch: ProjectPatch) => void;
  /** A session's pull requests (`session_pull_requests`), its own folder's first: what its row is marked with. */
  sessionPrs: (sessionId: string) => readonly WorkItem[];
  /** The session's branch when git says it is not its repo's default branch; null otherwise. */
  sessionFeatureBranch: (sessionId: string) => string | null;
  /** `placesKey` of the listed sessions: what a read of sessions' pull requests reloads on, besides `PR_PLACE_TOPICS`. */
  placesKey: string;
  deleteProject: (item: WorkItem) => void;
  /** A loose chat becomes a project of the same name, with the chat in it. */
  promote: (session: Session) => void;
}
const Ctx = createContext<AppState | null>(null);
export function useApp(): AppState {
  const v = useContext(Ctx);
  if (!v) throw new Error("useApp outside <App>");
  return v;
}

const GO_KEYS: Record<string, Route> = { h: { view: "home" }, w: { view: "work" }, s: { view: "skills" }, a: { view: "activity" }, f: { view: "automations" }, l: { view: "learnings" }, d: { view: "done" }, ",": { view: "settings" } };
const EMPTY: never[] = [];
/** How often the feed is read again while a session's turn waits on a call (the backend's `HeldCallSource` dates it). */
const HELD_FEED_EVERY_MS = 30_000;
const NO_PROMPTS: Prompts = {};
const NARROW = 900; // below this the list pane gets out of the way on its own

export function App() {
  const [route, setRoute] = useState<Route>(() => parseRoute(location.hash));
  const [palette, setPalette] = useState<false | "search" | "keys">(false);
  const [sideOpen, setSideOpen] = useStored("cockpit.sidebar", true);
  const [narrow, setNarrow] = useState(() => window.innerWidth < NARROW);
  // In a narrow window the sidebar is out of the way; asked for, it lies over the page until the next move.
  const [peek, setPeek] = useState(false);
  const [toasts, toaster, dismissToast] = useToasts();
  const { fail, notify } = toaster;

  // Defaults an earlier version kept in this window move to the backend, which applies them to every start.
  useEffect(() => void moveLocalDefaults().catch(fail), [fail]);
  useEffect(() => {
    const onHash = () => (setRoute(parseRoute(location.hash)), setPeek(false));
    const onResize = () => setNarrow(window.innerWidth < NARROW);
    window.addEventListener("hashchange", onHash);
    window.addEventListener("resize", onResize);
    return () => (window.removeEventListener("hashchange", onHash), window.removeEventListener("resize", onResize));
  }, []);
  const go = useCallback((r: Route) => {
    location.hash = routeHash(r);
  }, []);
  /** A stand-in id gives way to the real one: same place in history, and only if the window is still on it. */
  const swap = useCallback((ghost: string, to: Route) => {
    if (!location.hash.includes(encodeURIComponent(ghost))) return;
    history.replaceState(null, "", routeHash(to));
    setRoute(to);
  }, []);

  const start = useCallback(
    (o: StartOptions) => {
      // The window is on the session before the backend has made it: a stand-in row and page, swapped for the real ones.
      const ghost = `${GHOST}${Date.now().toString(36)}`;
      const now = new Date().toISOString();
      const row: Session = { id: ghost, harness: o.harness ?? "claude_code", origin: "app", state: "working", cwd: o.cwd ?? null, repo: null, branch: null, title: null, model: o.model ?? null, transcript_path: null, work_item_id: o.workItemId ?? null, workspace_id: o.workspaceId ?? null, summary: null, started_at: now, updated_at: now, ended_at: null, changed_since_seen: false, stop: null, background_tasks: [], running_call: null, started_by: "user", sleep: null, user_sent_at: null, archive: null, parent_session_id: null, restored_at: null };
      const from = location.hash;
      seed(ghost, o.prompt);
      go(sessionRoute(row));
      const work = api.sessionStart({ harness: row.harness, cwd: row.cwd, prompt: o.prompt, model: o.model ?? null, permission_mode: o.permissionMode ?? null, work_item_id: row.work_item_id, workspace_id: row.workspace_id, folder: o.folder ?? "auto", profile_id: o.profileId ?? null, ...(o.connectorsOff?.length ? { connectors_off: o.connectorsOff } : {}), ...(o.attachments?.length ? { attachments: o.attachments } : {}) });
      void optimistic<Prompts, Session>("prompts", (p) => ({ ...p, [ghost]: o.prompt }), work).catch(() => {});
      return optimistic<Session[], Session>("sessions", (list) => [row, ...list], work, (session) => (list) => [session, ...list.filter((s) => s.id !== session.id)]).then(
        (session) => {
          seed(session.id, o.prompt);
          swap(ghost, sessionRoute(session));
          return session;
        },
        (e) => {
          // Back where the message was typed, with the reason; the caller puts the message back in the box.
          if (location.hash === routeHash(sessionRoute(row))) (history.replaceState(null, "", from), setRoute(parseRoute(from)));
          fail(sidecarNotReady(e) ? "The agent is still getting ready" : e);
          throw e;
        },
      );
    },
    [go, fail, swap],
  );
  const newChat = useCallback(
    (workItemId?: string) => {
      // In a project it is a new tab of that project; anywhere else it is Home's message box.
      const atHome = !workItemId && location.hash === routeHash({ view: "home" });
      go(workItemId ? { view: "item", id: workItemId, tab: "new" } : { view: "home" });
      // Already on Home nothing mounts: bring the message box back into view and put the cursor in it.
      if (atHome) {
        const box = document.querySelector<HTMLElement>(".composer-input");
        box?.scrollIntoView({ block: "start" });
        box?.focus();
      }
    },
    [go],
  );
  const openFolder = useCallback(() => void api.pickFolder().then((folder) => folder && go({ view: "home", folder }), fail), [go, fail]);
  const [namingProject, setNaming] = useState(false);
  const newProject = useCallback(() => {
    // The name is asked for in the sidebar's project list, so the sidebar opens.
    setSideOpen(true);
    setTimeout(() => (setPeek(true), setNaming(true)), 0);
  }, [setSideOpen]);
  const createProject = useCallback(
    (title: string | null) => {
      setNaming(false);
      setPeek(false);
      const name = title?.trim();
      if (!name) return;
      // The project is listed and open before the backend has made it; the real one takes its place.
      const ghost = `${GHOST}${Date.now().toString(36)}`;
      const now = new Date().toISOString();
      const row: WorkItem = { id: ghost, source: "manual", kind: null, title: name, url: null, repo: null, number: null, status: "open", created_at: now, updated_at: now, description: "", pinned_at: null, upstream_state: null, role: null, author: null, body: null, head_ref: null, head_sha: null, base_ref: null, review_decision: null, unresolved_threads: null, checks_failed: 0, is_draft: false, mergeable: null, merge_state: null, seen_at: now, parent_id: null, needs_attention: false, changed_since_seen: false, activity_at: now, stale: false };
      const from = location.hash;
      go({ view: "item", id: ghost });
      optimistic<WorkItem[], WorkItem>("items", (list) => [row, ...list], api.projectCreate({ title: name }), (item) => (list) => [item, ...list.filter((i) => i.id !== item.id)]).then(
        (item) => swap(ghost, { view: "item", id: item.id }),
        (e) => {
          if (location.hash === routeHash({ view: "item", id: ghost })) (history.replaceState(null, "", from), setRoute(parseRoute(from)));
          fail(e);
        },
      );
    },
    [go, fail, swap],
  );
  const moveSession = useCallback(
    (session: Session, workItemId: string | null) => {
      if (session.work_item_id === workItemId) return;
      const from = session.work_item_id;
      const move = (to: string | null) => optimistic<Session[], unknown>("sessions", (list) => list.map((s) => (s.id === session.id ? { ...s, work_item_id: to } : s)), api.sessionSetProject(session.id, to));
      const moved = move(workItemId);
      moved.catch(fail);
      notify("Moved", { label: "Undo", run: () => void moved.then(() => move(from)).catch(fail) });
    },
    [fail, notify],
  );
  const renameSession = useCallback(
    (session: Session, title: string) => {
      const next = title.trim();
      if (!next || next === session.title) return;
      optimistic<Session[], unknown>("sessions", (list) => list.map((s) => (s.id === session.id ? { ...s, title: next } : s)), api.sessionRename(session.id, next)).catch(fail);
    },
    [fail],
  );
  const updateProject = useCallback(
    (item: WorkItem, patch: ProjectPatch) => {
      const shown = (i: WorkItem): WorkItem => ({ ...i, ...(patch.title !== undefined ? { title: patch.title } : {}), ...(patch.description !== undefined ? { description: patch.description } : {}), ...(patch.done !== undefined ? { status: patch.done ? "done" : "open" } : {}) }) as WorkItem;
      optimistic<WorkItem[], unknown>("items", (list) => list.map((i) => (i.id === item.id ? shown(i) : i)), api.projectUpdate(item.id, patch)).catch(fail);
    },
    [fail],
  );
  const deleteProject = useCallback(
    (item: WorkItem) => {
      const here = parseRoute(location.hash);
      if (here.view === "item" && here.id === item.id) go({ view: "work" });
      const gone = api.projectDelete(item.id);
      // Its chats stay: they are loose again.
      void optimistic<Session[], unknown>("sessions", (list) => list.map((s) => (s.work_item_id === item.id ? { ...s, work_item_id: null } : s)), gone).catch(() => {});
      optimistic<WorkItem[], unknown>("items", (list) => list.filter((i) => i.id !== item.id), gone).catch(fail);
    },
    [go, fail],
  );
  const promptsRef = useRef<Prompts>(NO_PROMPTS);
  const promote = useCallback(
    (session: Session) => {
      const name = sessionTitle(session, promptsRef.current).slice(0, 80);
      // The backend makes the project and gives it the session's folder (or keeps its worktree).
      const made = api.sessionPromote({ session_id: session.id, title: name });
      const now = new Date().toISOString();
      const ghost = `${GHOST}${Date.now().toString(36)}`;
      const row = { id: ghost, source: "manual", kind: null, title: name, url: null, repo: null, number: null, status: "open", created_at: now, updated_at: now, description: "", pinned_at: null, parent_id: null, checks_failed: 0, needs_attention: false, changed_since_seen: false } as WorkItem;
      void optimistic<Session[], WorkItem>("sessions", (list) => list.map((s) => (s.id === session.id ? { ...s, work_item_id: ghost } : s)), made, (item) => (list) => list.map((s) => (s.id === session.id ? { ...s, work_item_id: item.id } : s))).catch(() => {});
      optimistic<WorkItem[], WorkItem>("items", (list) => [row, ...list], made, (item) => (list) => [item, ...list.filter((i) => i.id !== item.id)]).then((item) => notify("Made a project", { label: "Open", run: () => go({ view: "item", id: item.id }) }), fail);
    },
    [go, fail, notify],
  );
  const startWork = useCallback(
    async (itemId: string, intent?: WorkIntent | null) => {
      // The backend's launcher starts it with your defaults (Settings), like every other session.
      const started = await api.workItemStart(itemId, intent);
      go({ view: "session", id: started.session_id });
    },
    [go],
  );
  // Dev self-test hook (src/dev/selftest.ts): what the folder picker and the message box feed, minus the native dialog.
  useEffect(() => {
    if (import.meta.env.DEV) (window as unknown as { cockpit?: unknown }).cockpit = { start, go, fail, app: () => stateRef.current };
  }, [start, go, fail]);
  const stateRef = useRef<AppState | null>(null);

  const sessions = useQuery(() => api.sessionsList(), [], "sessions", ["sessions", "work_items"]);
  const inbox = useQuery(() => api.inboxList("open"), [], "inbox", ["inbox_items"]);
  const items = useQuery(() => api.workItemsList(), [], "items", ["work_items", "github_events", "pr_checks"]);
  const prompts = useQuery(() => api.sessionPrompts(), [], "prompts", ["sessions"]);
  const attention = useQuery(() => api.attentionList(), [], "attention");
  // A session held on a long command becomes news with time, not with a write: read the feed again while any turn waits on a call.
  const holding = (sessions.data ?? EMPTY).some((s: Session) => s.running_call);
  const reloadAttention = attention.reload;
  useEffect(() => {
    if (!holding) return;
    const t = setInterval(reloadAttention, HELD_FEED_EVERY_MS);
    return () => clearInterval(t);
  }, [holding, reloadAttention]);

  // Every listed session's pull requests in one call: rows of sessions are marked with them. A ghost (a session still
  // being started) has no row in the backend yet and would fail the whole call.
  // Read again when the sessions' places or the tables behind them change, not on every write a working chat makes.
  const listed = useMemo(() => (sessions.data ?? EMPTY).filter((s: Session) => !isGhost(s.id)), [sessions.data]);
  const sessionIds = listed.map((s: Session) => s.id).join(" ");
  const places = useMemo(() => placesKey(listed), [listed]);
  const prLists = useQuery(() => api.sessionsPullRequests(sessionIds ? sessionIds.split(" ") : []), [places], "sessions-prs", PR_PLACE_TOPICS);
  const prsOf = useMemo(() => prsBySession(prLists.data ?? EMPTY, items.data ?? EMPTY), [prLists.data, items.data]);
  const featureBranchOf = useMemo(() => new Map((prLists.data ?? EMPTY).map((l) => [l.session_id, l.feature_branch])), [prLists.data]);
  // A failed read keeps what was shown; the backend logs it (`ops::logged`) and the next change reads again.
  const loadError = sessions.error ?? inbox.error ?? items.error ?? prompts.error ?? attention.error;
  const reloadAll = () => (sessions.reload(), inbox.reload(), items.reload(), prompts.reload(), attention.reload());
  // Only a session blocked on the user waits for them: that is the inbox, its count, and "Needs you".
  const held = useHeld();
  const waiting = useMemo(() => (inbox.data ?? EMPTY).filter((i) => blocksSession(i) && !held.has(i.id)).sort((a, b) => a.created_at.localeCompare(b.created_at)), [inbox.data, held]);
  const needsYou = useMemo(() => (attention.data ?? EMPTY).filter((i) => i.needs_you && i.from_chat && !(i.inbox_item_id && held.has(i.inbox_item_id))), [attention.data, held]);
  // Each pull request's and issue's one home row: a chat's PRs and tickets fold into the chat's row, a project's into the project's.
  const workRows = useQuery(() => api.workRows(), [places], "work-rows", PR_PLACE_TOPICS);
  const entries = useMemo(() => buildEntries(sessions.data ?? EMPTY, items.data ?? EMPTY, waiting, prompts.data ?? NO_PROMPTS, workRows.data), [sessions.data, items.data, waiting, prompts.data, workRows.data]);
  const recent = useMemo(() => entries.filter((e) => !e.done), [entries]);
  const goNeedsYou = useCallback(
    (step: NeedsYouStep) => {
      const place = stepPlace(needsYouPlaces(needsYou), shownSubject(parseRoute(location.hash)), step);
      if (!place) {
        notify("Nothing needs you");
        return;
      }
      go(subjectRoute(place, (id) => sessions.data?.find((s) => s.id === id)?.work_item_id ?? null) ?? { view: "home" });
    },
    [needsYou, sessions.data, go, notify],
  );
  promptsRef.current = prompts.data ?? NO_PROMPTS;
  const rail: RailItem | "settings" = railOf(route);

  const archive = useCallback(
    (entry: Parameters<AppState["archive"]>[0]) => {
      const [kind, id] = entry.item ? (["item", entry.item.id] as const) : (["session", entry.sessions![0]!.id] as const);
      const running = (entry.sessions ?? []).filter(atWork);
      // The row leaves and the window moves on at once; the backend follows. A run that had already stopped is not a reason to keep it out of the archive.
      const shown = parseRoute(location.hash);
      if (location.hash.startsWith(routeHash(entry.route)) || (shown.view === "session" && (entry.sessions ?? []).some((x) => x.id === shown.id))) go(kind === "item" ? { view: "work" } : { view: "home" });
      const put = Promise.all(running.map((s) => api.sessionInterrupt(s.id).catch(fail))).then(() => api.archiveSet(kind, id, true));
      if (kind === "item") void optimistic<WorkItem[], unknown>("items", (list) => list.filter((i) => i.id !== id), put).catch(() => {});
      optimistic<Session[], unknown>("sessions", (list) => list.filter((s) => (kind === "item" ? s.work_item_id !== id : s.id !== id)), put).catch(fail);
      notify("Archived", { label: "Undo", run: () => void put.then(() => api.archiveSet(kind, id, false)).catch(fail) });
    },
    [go, fail, notify],
  );

  // Finished work stays listed for seven days, then leaves for Done on its own.
  const swept = useRef(new Set<string>());
  useEffect(() => {
    for (const e of entries) {
      if (!e.done || !e.item || swept.current.has(e.key) || Date.now() - Date.parse(e.updated_at) < WEEK) continue;
      swept.current.add(e.key);
      void api.archiveSet("item", e.item.id, true).catch(fail);
    }
  }, [entries, fail]);

  const toggleSidebar = useCallback(() => (narrow ? setPeek((p) => !p) : setSideOpen((open) => !open)), [narrow, setSideOpen]);
  const railTo = useRailRoute();
  // The list pane's width is the user's: dragged between --pane-min and --pane-max (tokens.css), and remembered.
  const [PANE_MIN, PANE_MAX, PANE_START] = useMemo(() => [tokenPx("--pane-min"), tokenPx("--pane-max"), tokenPx("--pane-w")], []);
  const [paneW, setPaneW] = useStored("cockpit.pane.w", PANE_START);
  const paneDrag = useRef<{ x: number; width: number } | null>(null);
  const clampPane = (w: number) => Math.round(Math.min(PANE_MAX, Math.max(PANE_MIN, w)));

  // Looking at a place is what makes its news seen: the session on screen, a project's overview (or one of its pull requests),
  // an automation, a settings section, Home for app-wide news, while the window has the user. Never "some tab of the project
  // is open": a session tab of a project is that session's place, not the project's.
  const [focused, setFocused] = useState(() => document.hasFocus());
  useEffect(() => {
    const on = () => setFocused(document.hasFocus());
    window.addEventListener("focus", on);
    window.addEventListener("blur", on);
    return () => (window.removeEventListener("focus", on), window.removeEventListener("blur", on));
  }, []);
  const shownSession = route.view === "session" ? route.id : route.view === "item" && route.tab?.startsWith("s:") ? route.tab.slice(2) : null;
  const here = useMemo(() => shownSubject(route), [route]);
  const hereKey = here ? subjectKey(here) : null;
  const stale =
    !!here &&
    (unseenAt(attention.data ?? EMPTY, here).length > 0 ||
      (here.kind === "session" && !!sessions.data?.find((s) => s.id === here.id)?.changed_since_seen) ||
      (here.kind === "project" && !!items.data?.find((i) => i.id === here.id && (i.changed_since_seen || i.needs_attention))));
  const hereRef = useRef(here);
  hereRef.current = here;
  useEffect(() => {
    const subject = hereRef.current;
    if (!focused || !stale || !subject || ((subject.kind === "session" || subject.kind === "project") && isGhost(subject.id))) return;
    void api.attentionMarkSeen(subject).catch(fail);
  }, [focused, stale, hereKey, fail]);

  // One list of commands, reached from the menu bar (the `menu` event of src-tauri/src/menu.rs) and from the keyboard.
  // Whichever of the two hears a keystroke first runs it; the other is ignored.
  const ran = useRef({ id: "", at: 0 });
  const command = useCallback(
    (id: string) => {
      const now = performance.now();
      if (ran.current.id === id && now - ran.current.at < 120) return;
      ran.current = { id, at: now };
      if (id === "search") return setPalette((p) => (p ? false : "search"));
      // A dialog owns the window until it is answered.
      if (document.querySelector("[data-modal]")) return;
      const current = parseRoute(location.hash);
      const here = current.view === "item" ? current.id : current.view === "session" ? (sessions.data?.find((x) => x.id === current.id)?.work_item_id ?? undefined) : undefined;
      const run: Record<string, (() => void) | undefined> = {
        "new-chat": () => newChat(),
        "new-session": () => newChat(here),
        "new-project": newProject,
        "open-folder": openFolder,
        settings: () => go({ view: "settings" }),
        "toggle-sidebar": toggleSidebar,
        "needs-you": () => goNeedsYou("top"),
        "needs-you-next": () => goNeedsYou("next"),
        "needs-you-previous": () => goNeedsYou("previous"),
        back: () => history.back(),
        forward: () => history.forward(),
        // ⌘⇧T was "reopen the closed tab": with no tabs it steps back to what was open before.
        "reopen-tab": () => history.back(),
        // ⌘1…⌘7: the rail, top to bottom.
        ...Object.fromEntries(RAIL.map((item, n) => [`tab-${n + 1}`, () => go(railTo(item))])),
      };
      // ⌘W: the view closes what it has open (the panel, then the session); anywhere else it leads Home.
      if (id === "close-tab" && current.view !== "session" && current.view !== "item") return go({ view: "home" });
      // In a project, ⌘W, ⌘⇧T and ⌘1…⌘9 belong to its tabs.
      if (current.view === "item" && /^(tab-\d|close-tab|reopen-tab)$/.test(id)) return viewCommand(id);
      // Anything else belongs to the view on screen (close-tab, terminals).
      (run[id] ?? (() => viewCommand(id)))();
    },
    [go, newChat, newProject, openFolder, toggleSidebar, goNeedsYou, sessions.data, railTo],
  );
  const commandRef = useRef(command);
  commandRef.current = command;
  useEffect(() => {
    if (MOCK_MODE === "all") return;
    let off: (() => void) | undefined;
    let gone = false;
    void import("@tauri-apps/api/event").then(({ listen }) => listen<string>("menu", (e) => commandRef.current(e.payload))).then((un) => (gone ? un() : (off = un)), fail);
    return () => ((gone = true), off?.());
  }, [fail]);

  // Global keys. Chords work everywhere; "g" then a letter only where nobody is typing and no message box is on screen.
  const gAt = useRef(0);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // One of ⌘ / Ctrl, not both: ⌃⌘F is the system's full screen, not Find.
      const mod = e.metaKey !== e.ctrlKey;
      const key = e.key.toLowerCase();
      // ⌥⌘↓ / ⌥⌘↑: the next or previous place that needs the user.
      if (mod && e.altKey && !e.shiftKey && (e.key === "ArrowDown" || e.key === "ArrowUp")) return (e.preventDefault(), command(e.key === "ArrowDown" ? "needs-you-next" : "needs-you-previous"));
      if (mod && !e.altKey) {
        const chord: Record<string, string | undefined> = {
          k: "search",
          f: e.shiftKey ? undefined : "search",
          b: "toggle-sidebar",
          i: e.shiftKey ? "needs-you" : undefined,
          n: e.shiftKey ? "new-project" : "new-chat",
          t: e.shiftKey ? "reopen-tab" : "new-session",
          o: e.shiftKey ? undefined : "open-folder",
          w: e.shiftKey ? undefined : "close-tab",
          ",": "settings",
          "[": "back",
          "]": "forward",
        };
        const id = chord[key] ?? (/^[1-9]$/.test(e.key) ? `tab-${e.key}` : undefined);
        if (id) (e.preventDefault(), command(id));
        return;
      }
      if (e.altKey || isTyping(e.target) || document.querySelector("[data-modal], [data-composer]:not([inert] *)")) return;
      if (e.key === "?") return (e.preventDefault(), setPalette("keys"));
      if (e.key === "g") return void (gAt.current = Date.now());
      const target = GO_KEYS[e.key];
      if (target && Date.now() - gAt.current < 900) {
        e.preventDefault();
        e.stopImmediatePropagation();
        gAt.current = 0;
        go(target);
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [go, command]);

  const state: AppState = {
    ...toaster,
    route,
    go,
    sessions: sessions.data ?? EMPTY,
    items: items.data ?? EMPTY,
    openInbox: waiting,
    attention: attention.data ?? EMPTY,
    needsYou,
    entries,
    recent,
    archive,
    prompts: prompts.data ?? NO_PROMPTS,
    loaded: sessions.data !== undefined && items.data !== undefined && inbox.data !== undefined,
    newChat,
    openFolder,
    start,
    newProject,
    namingProject,
    createProject,
    moveSession,
    startWork,
    openPalette: (mode) => setPalette(mode ?? "search"),
    goNeedsYou,
    toggleSidebar,
    paneOpen: narrow ? peek : sideOpen,
    rail,
    renameSession,
    sessionPrs: (id) => prsOf.get(id) ?? EMPTY,
    sessionFeatureBranch: (id) => featureBranchOf.get(id) ?? null,
    placesKey: places,
    updateProject,
    deleteProject,
    promote,
  };

  stateRef.current = state;
  // An old address (a board link, a project's session tab) is rewritten to where it now lands.
  useEffect(() => {
    const canonical = routeHash(route);
    if (location.hash && location.hash !== canonical) history.replaceState(null, "", canonical);
  }, [route]);

  const side = narrow ? peek : sideOpen;
  const area = AREAS[rail];
  return (
    <Ctx.Provider value={state}>
      <div className="app" data-side={side ? "open" : "closed"} data-narrow={narrow || undefined} style={{ "--pane-w": `${clampPane(paneW)}px` } as React.CSSProperties}>
        <TitleBar />
        <Rail />
        <div className="stage">
          {area.Pane && <area.Pane />}
          {area.Pane && !narrow && (
            <div
              className="pane-grip"
              role="separator"
              aria-orientation="vertical"
              aria-label="Resize the list"
              aria-valuenow={clampPane(paneW)}
              aria-valuemin={PANE_MIN}
              aria-valuemax={PANE_MAX}
              tabIndex={0}
              onPointerDown={(e) => ((paneDrag.current = { x: e.clientX, width: clampPane(paneW) }), e.currentTarget.setPointerCapture(e.pointerId))}
              onPointerMove={(e) => paneDrag.current && setPaneW(clampPane(paneDrag.current.width + e.clientX - paneDrag.current.x))}
              onPointerUp={() => (paneDrag.current = null)}
              onKeyDown={(e) => {
                if (e.key === "ArrowLeft" || e.key === "ArrowRight") (e.preventDefault(), setPaneW(clampPane(clampPane(paneW) + (e.key === "ArrowRight" ? 1 : -1) * tokenPx("--space-4"))));
              }}
            />
          )}
          {narrow && peek && <div className="side-scrim" onClick={() => setPeek(false)} />}
          <main className="main" data-tabs={route.view === "item" || undefined}>
            {loadError && !state.loaded ? (
              <div className="page">
                <p className="load-error" role="alert">
                  Could not load your work
                  <button type="button" className="link" onClick={reloadAll}>
                    Retry
                  </button>
                </p>
              </div>
            ) : (
              <area.Main route={route} />
            )}
            <KeptSessions shown={shownSession} />
          </main>
        </div>
      </div>
      <Toasts toasts={toasts} onDismiss={dismissToast} />
      {palette && <CommandPalette mode={palette} onClose={() => setPalette(false)} />}
    </Ctx.Provider>
  );
}
