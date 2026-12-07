import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { defaults } from "./lib/modes";
import { api } from "./api";
import { CommandPalette, viewCommand } from "./components/CommandPalette";
import { Sidebar } from "./components/Sidebar";
import { MOCK_MODE } from "./mock/flag";
import { Toasts, useToasts, type Toaster } from "./components/Toasts";
import { IconButton } from "./components/ui";
import { isTyping, useQuery, useStored } from "./lib/hooks";
import { buildEntries, parseRoute, routeHash, sessionRoute, WEEK, type Entry, type Prompts, type Route } from "./lib/model";
import type { Harness, InboxItem, PermissionMode, Session, WorkItem } from "./types";
import { ArchivedView } from "./views/ArchivedView";
import { BragView } from "./views/BragView";
import { blocksSession } from "./components/AnswerCard";
import { useHeld } from "./lib/held";
import { InboxView } from "./views/InboxView";
import { LearningsView } from "./views/LearningsView";
import { ProjectView } from "./views/project/ProjectView";
import { DraftView } from "./views/session/Draft";
import { SessionView } from "./views/SessionView";
import { SettingsView } from "./views/SettingsView";
import { SkillsView } from "./views/SkillsView";
import { WorkflowsView } from "./views/WorkflowsView";
import { WorkView } from "./views/WorkView";

export interface StartOptions {
  prompt: string;
  /** null or absent: no folder (a quick chat). */
  cwd?: string | null;
  workItemId?: string;
  workspaceId?: string;
  harness?: Harness;
  model?: string | null;
  permissionMode?: PermissionMode | null;
}

export interface AppState extends Toaster {
  route: Route;
  go: (route: Route) => void;
  sessions: Session[];
  items: WorkItem[];
  openInbox: InboxItem[];
  entries: Entry[];
  /** What "Recent" lists: everything that is not finished. */
  recent: Entry[];
  /** First prompts of untitled sessions: what `sessionTitle` calls them. */
  prompts: Prompts;
  loaded: boolean;
  /** Puts a project or a loose session away (a running one is stopped first). Undo brings it back. */
  archive: (entry: Pick<Entry, "key" | "route" | "item"> & { sessions?: Session[] }) => void;
  /** Opens the message box of a chat that does not exist yet; the session is created by its first message. In a project it is that project's "new" tab. */
  newChat: (workItemId?: string) => void;
  /** The native folder picker, then the same message box for that folder. */
  openFolder: () => void;
  /** Starts the session with its first message. Rejects when it cannot start; the caller keeps the draft. */
  start: (options: StartOptions) => Promise<Session>;
  /** "Branch from here": a copy of the session, opened beside it. Never the way to continue. */
  branch: (session: Session) => void;
  /** "New project": the sidebar asks for its name in place; Enter creates it and opens its dashboard. */
  newProject: () => void;
  namingProject: boolean;
  createProject: (title: string | null) => void;
  /** Moves a session into a project, or out of any (null). Undo puts it back. */
  moveSession: (session: Session, workItemId: string | null) => void;
  /** "Start" on a ticket: its worktree, its session and the first message in one go; lands on the session. */
  startWork: (item: WorkItem) => Promise<void>;
  openPalette: (mode?: "keys") => void;
  toggleSidebar: () => void;
}
const Ctx = createContext<AppState | null>(null);
export function useApp(): AppState {
  const v = useContext(Ctx);
  if (!v) throw new Error("useApp outside <App>");
  return v;
}

const GO_KEYS: Record<string, Route> = { w: { view: "work" }, i: { view: "inbox" }, s: { view: "skills" }, b: { view: "brag" }, f: { view: "workflows" }, l: { view: "learnings" }, a: { view: "archived" }, ",": { view: "settings" } };
const EMPTY: never[] = [];
const NO_PROMPTS: Prompts = {};
const NARROW = 900; // below this the sidebar gets out of the way on its own

export function App() {
  const [route, setRoute] = useState<Route>(() => parseRoute(location.hash));
  const [palette, setPalette] = useState<false | "search" | "keys">(false);
  const [sideOpen, setSideOpen] = useStored("cockpit.sidebar", true);
  const [narrow, setNarrow] = useState(() => window.innerWidth < NARROW);
  // In a narrow window the sidebar is out of the way; asked for, it lies over the page until the next move.
  const [peek, setPeek] = useState(false);
  const [toasts, toaster, dismissToast] = useToasts();
  const { fail, notify } = toaster;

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

  const start = useCallback(
    async (o: StartOptions) => {
      const session = await api.sessionStart({ harness: o.harness ?? "claude_code", cwd: o.cwd ?? null, prompt: o.prompt, model: o.model ?? defaults.model(), permission_mode: o.permissionMode ?? defaults.mode(), work_item_id: o.workItemId ?? null, workspace_id: o.workspaceId ?? null });
      go(sessionRoute(session));
      return session;
    },
    [go],
  );
  const newChat = useCallback((workItemId?: string) => go(workItemId ? { view: "item", id: workItemId, tab: "new" } : { view: "new" }), [go]);
  const openFolder = useCallback(() => void api.pickFolder().then((folder) => folder && go({ view: "new", folder }), fail), [go, fail]);
  const [namingProject, setNaming] = useState(false);
  const newProject = useCallback(() => (setSideOpen(true), setPeek(true), setNaming(true)), [setSideOpen]);
  const createProject = useCallback(
    (title: string | null) => {
      setNaming(false);
      setPeek(false);
      if (title?.trim()) void api.projectCreate({ title: title.trim() }).then((item) => go({ view: "item", id: item.id }), fail);
    },
    [go, fail],
  );
  const moveSession = useCallback(
    (session: Session, workItemId: string | null) => {
      if (session.work_item_id === workItemId) return;
      const from = session.work_item_id;
      void api.sessionSetProject(session.id, workItemId).then(() => {
        if (location.hash.includes(encodeURIComponent(session.id))) go(sessionRoute({ ...session, work_item_id: workItemId }));
        notify("Moved", { label: "Undo", run: () => void api.sessionSetProject(session.id, from).catch(fail) });
      }, fail);
    },
    [go, fail, notify],
  );
  const startWork = useCallback(
    async (item: WorkItem) => {
      const started = await api.workItemStart(item.id);
      // "Start" picks the place and the prompt; the mode is still yours (Settings).
      const mode = defaults.mode();
      if (mode) void api.sessionSetPermissionMode(started.session_id, mode).catch(fail);
      go({ view: "item", id: started.work_item.id, tab: `s:${started.session_id}` });
    },
    [go],
  );
  const branch = useCallback((session: Session) => void api.sessionFork(session.id).then((copy) => go(sessionRoute(copy)), fail), [go, fail]);
  // Dev self-test hook (src/dev/selftest.ts): what the folder picker and the message box feed, minus the native dialog.
  useEffect(() => {
    if (import.meta.env.DEV) (window as unknown as { cockpit?: unknown }).cockpit = { start, go, fail };
  }, [start, go, fail]);

  const sessions = useQuery(() => api.sessionsList(), []);
  const inbox = useQuery(() => api.inboxList("open"), []);
  const items = useQuery(() => api.workItemsList(), []);
  const prompts = useQuery(() => api.sessionPrompts(), []);

  const loadError = sessions.error ?? inbox.error ?? items.error ?? prompts.error;
  const reloadAll = () => (sessions.reload(), inbox.reload(), items.reload(), prompts.reload());
  // Only a session blocked on the user waits for them: that is the inbox, its count, and "Needs you".
  const held = useHeld();
  const waiting = useMemo(() => (inbox.data ?? EMPTY).filter((i) => blocksSession(i) && !held.has(i.id)).sort((a, b) => a.created_at.localeCompare(b.created_at)), [inbox.data, held]);
  const entries = useMemo(() => buildEntries(sessions.data ?? EMPTY, items.data ?? EMPTY, waiting, prompts.data ?? NO_PROMPTS), [sessions.data, items.data, waiting, prompts.data]);
  const recent = useMemo(() => entries.filter((e) => !e.done), [entries]);

  const archive = useCallback(
    (entry: Parameters<AppState["archive"]>[0]) => {
      const [kind, id] = entry.item ? (["item", entry.item.id] as const) : (["session", entry.sessions![0]!.id] as const);
      const running = (entry.sessions ?? []).filter((s) => s.state === "working");
      // A run that had already stopped is not a reason to keep it out of the archive.
      void Promise.all(running.map((s) => api.sessionInterrupt(s.id).catch(fail)))
        .then(() => api.archiveSet(kind, id, true))
        .then(() => {
          // The page of something archived is gone; the lists reload on the database change.
          if (location.hash.startsWith(routeHash(entry.route))) go({ view: "work" });
          notify("Archived", { label: "Undo", run: () => void api.archiveSet(kind, id, false).catch(fail) });
        }, fail);
    },
    [go, fail, notify],
  );

  // Finished work stays under "Done this week" for seven days, then leaves for the archive on its own.
  const swept = useRef(new Set<string>());
  useEffect(() => {
    for (const e of entries) {
      if (!e.done || !e.item || swept.current.has(e.key) || Date.now() - Date.parse(e.updated_at) < WEEK) continue;
      swept.current.add(e.key);
      void api.archiveSet("item", e.item.id, true).catch(fail);
    }
  }, [entries, fail]);

  const toggleSidebar = useCallback(() => (narrow ? setPeek((p) => !p) : setSideOpen((open) => !open)), [narrow, setSideOpen]);

  // Looking at something is what clears its dot: the session on screen, and the project whose page is open, while the window has the user.
  const [focused, setFocused] = useState(() => document.hasFocus());
  useEffect(() => {
    const on = () => setFocused(document.hasFocus());
    window.addEventListener("focus", on);
    window.addEventListener("blur", on);
    return () => (window.removeEventListener("focus", on), window.removeEventListener("blur", on));
  }, []);
  const shownSession = route.view === "session" ? route.id : route.view === "item" && route.tab?.startsWith("s:") ? route.tab.slice(2) : null;
  const shownItem = route.view === "item" ? route.id : null;
  const sessionUnseen = !!shownSession && !!sessions.data?.find((s) => s.id === shownSession)?.changed_since_seen;
  const itemUnseen = !!shownItem && !!items.data?.find((i) => i.id === shownItem)?.changed_since_seen;
  useEffect(() => {
    if (focused && sessionUnseen && shownSession) void api.sessionMarkSeen(shownSession).catch(fail);
  }, [focused, sessionUnseen, shownSession, fail]);
  useEffect(() => {
    if (focused && itemUnseen && shownItem) void api.projectMarkSeen(shownItem).catch(fail);
  }, [focused, itemUnseen, shownItem, fail]);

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
      const run: Record<string, (() => void) | undefined> = {
        "new-chat": () => newChat(),
        "new-session": () => newChat(route.view === "item" ? route.id : undefined),
        "new-project": newProject,
        "open-folder": openFolder,
        settings: () => go({ view: "settings" }),
        "toggle-sidebar": toggleSidebar,
        back: () => history.back(),
        forward: () => history.forward(),
      };
      // Anything else belongs to the view on screen (close-tab, reopen-tab, tab-3).
      (run[id] ?? (() => viewCommand(id)))();
    },
    [go, newChat, newProject, openFolder, route, toggleSidebar],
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
      if (mod && !e.altKey) {
        const chord: Record<string, string | undefined> = {
          k: "search",
          f: e.shiftKey ? undefined : "search",
          b: "toggle-sidebar",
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
      if (e.altKey || isTyping(e.target) || document.querySelector("[data-modal], [data-composer]")) return;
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
    entries,
    recent,
    archive,
    prompts: prompts.data ?? NO_PROMPTS,
    loaded: sessions.data !== undefined && items.data !== undefined && inbox.data !== undefined,
    newChat,
    openFolder,
    start,
    branch,
    newProject,
    namingProject,
    createProject,
    moveSession,
    startWork,
    openPalette: (mode) => setPalette(mode ?? "search"),
    toggleSidebar,
  };

  // A session that belongs to a project is one of the project's tabs.
  const routed = route.view === "session" ? state.sessions.find((s) => s.id === route.id) : undefined;
  const inProject = routed?.work_item_id && state.items.some((i) => i.id === routed.work_item_id) ? routed.work_item_id : null;
  useEffect(() => {
    if (inProject && routed) history.replaceState(null, "", routeHash(sessionRoute(routed)));
  }, [inProject, routed]);

  const side = narrow ? peek : sideOpen;
  return (
    <Ctx.Provider value={state}>
      <div className="app" data-side={side ? "open" : "closed"} data-narrow={narrow || undefined}>
        <Sidebar />
        <main className="main">
          {!side && (
            <span className="side-open">
              <IconButton icon="sidebar" label="Show sidebar" onClick={toggleSidebar} />
            </span>
          )}
          {narrow && peek && <div className="side-scrim" onClick={() => setPeek(false)} />}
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
            <>
              {route.view === "work" && <WorkView />}
              {route.view === "inbox" && <InboxView focus={route.item} />}
              {route.view === "skills" && <SkillsView />}
              {route.view === "brag" && <BragView />}
              {route.view === "workflows" && <WorkflowsView />}
              {route.view === "learnings" && <LearningsView />}
              {route.view === "archived" && <ArchivedView />}
              {route.view === "settings" && <SettingsView />}
              {route.view === "new" && <DraftView key={route.folder ?? ""} folder={route.folder ?? null} />}
              {route.view === "item" && <ProjectView key={route.id} itemId={route.id} tab={route.tab ?? "dashboard"} />}
              {route.view === "session" && (inProject ? <ProjectView key={inProject} itemId={inProject} tab={`s:${route.id}`} /> : <SessionView key={route.id} sessionId={route.id} />)}
            </>
          )}
        </main>
      </div>
      <Toasts toasts={toasts} onDismiss={dismissToast} />
      {palette && <CommandPalette mode={palette} onClose={() => setPalette(false)} />}
    </Ctx.Provider>
  );
}
