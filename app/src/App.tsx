import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { api } from "./api";
import { CommandPalette } from "./components/CommandPalette";
import { PromoteDialog } from "./components/dialogs";
import { Sidebar } from "./components/Sidebar";
import { Icon, IconButton } from "./components/ui";
import { useQuery, useStored } from "./lib/hooks";
import { buildEntries, parseRoute, recentEntries, routeHash, sessionRoute, type Entry, type Prompts, type Route } from "./lib/model";
import type { Harness, InboxItem, Session, WorkItem } from "./types";
import { ArchivedView } from "./views/ArchivedView";
import { BragView } from "./views/BragView";
import { blocksSession, InboxView } from "./views/InboxView";
import { LearningsView } from "./views/LearningsView";
import { ProjectView } from "./views/project/ProjectView";
import { SessionView } from "./views/SessionView";
import { SkillsView } from "./views/SkillsView";
import { WorkflowsView } from "./views/WorkflowsView";
import { WorkView } from "./views/WorkView";

export interface AppState {
  route: Route;
  go: (route: Route) => void;
  fail: (message: string) => void;
  sessions: Session[];
  items: WorkItem[];
  openInbox: InboxItem[];
  entries: Entry[];
  /** `entries` without the rows the user removed from Recent. */
  recent: Entry[];
  /** Puts a project or a loose session away: off the board and out of Recent, restorable from Archived. */
  archive: (entry: Pick<Entry, "key" | "route" | "item"> & { sessions?: Session[] }) => void;
  /** Hides the row from Recent until it changes again. Archives nothing. */
  hideRecent: (entry: Entry) => void;
  /** First prompts of untitled sessions: what `sessionTitle` calls them. */
  prompts: Prompts;
  loaded: boolean;
  /** Opens the native folder picker and starts a session in the folder picked (a project's own worktree is used without asking). */
  startSession: (workItemId?: string, harness?: Harness) => void;
  /** Starts a session in a known folder and lands in it with the message box focused. */
  startSessionIn: (cwd: string, workItemId?: string, harness?: Harness, workspaceId?: string) => Promise<void>;
  /** The session whose message box should take focus when its view opens; read once. */
  takeComposerFocus: (sessionId: string) => boolean;
  /** Forks a session and opens the fork (as a tab of the same project when it has one). */
  fork: (session: Session) => void;
  promote: (session: Session) => void;
  openPalette: () => void;
  toggleSidebar: () => void;
}
const Ctx = createContext<AppState | null>(null);
export function useApp(): AppState {
  const v = useContext(Ctx);
  if (!v) throw new Error("useApp outside <App>");
  return v;
}

const GO_KEYS: Record<string, Route> = { w: { view: "work" }, i: { view: "inbox" }, s: { view: "skills" }, b: { view: "brag" }, f: { view: "workflows" }, l: { view: "learnings" }, a: { view: "archived" } };
const NOT_HIDDEN: Record<string, string> = {};
const EMPTY: never[] = [];
const NO_PROMPTS: Prompts = {};
const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function App() {
  const [route, setRoute] = useState<Route>(() => parseRoute(location.hash));
  const [error, setError] = useState<string | null>(null);
  const [palette, setPalette] = useState(false);
  const [promoting, setPromoting] = useState<Session | null>(null);
  const [sideOpen, setSideOpen] = useStored("cockpit.sidebar", true);

  useEffect(() => {
    const onHash = () => setRoute(parseRoute(location.hash));
    window.addEventListener("hashchange", onHash);
    return () => window.removeEventListener("hashchange", onHash);
  }, []);
  const go = useCallback((r: Route) => {
    location.hash = routeHash(r);
  }, []);
  const fail = useCallback((m: string) => setError(m), []);

  const focusComposer = useRef<string | null>(null);
  const startSessionIn = useCallback(
    async (cwd: string, workItemId?: string, harness: Harness = "claude_code", workspaceId?: string) => {
      try {
        const session = await api.sessionStart({ harness, cwd, prompt: "", model: null, permission_mode: null, work_item_id: workItemId ?? null, workspace_id: workspaceId ?? null });
        focusComposer.current = session.id;
        go(sessionRoute(session));
      } catch (e) {
        fail(message(e));
      }
    },
    [go, fail],
  );
  const startSession = useCallback(
    async (workItemId?: string, harness?: Harness) => {
      try {
        const own = workItemId ? (await api.workspacesList(workItemId)).find((w) => w.path) : undefined;
        const cwd = own?.path ?? (await api.pickFolder());
        if (cwd) await startSessionIn(cwd, workItemId, harness, own?.id);
      } catch (e) {
        fail(message(e));
      }
    },
    [startSessionIn, fail],
  );
  const fork = useCallback((session: Session) => void api.sessionFork(session.id).then((forked) => go(sessionRoute(forked)), (e) => fail(message(e))), [go, fail]);
  // Dev self-test hook (src/dev/selftest.ts): the same handler the picker feeds, minus the native dialog.
  useEffect(() => {
    if (import.meta.env.DEV) (window as unknown as { cockpitStartSessionIn?: typeof startSessionIn }).cockpitStartSessionIn = startSessionIn;
  }, [startSessionIn]);

  const sessions = useQuery(() => api.sessionsList(), []);
  const inbox = useQuery(() => api.inboxList("open"), []);
  const items = useQuery(() => api.workItemsList(), []);
  const prompts = useQuery(() => api.sessionPrompts(), []);
  const hidden = useQuery(() => api.recentsHidden(), []);

  const loadError = sessions.error ?? inbox.error ?? items.error ?? prompts.error;
  // Only a session blocked on the user waits for them: that is the inbox, its count, and "Needs you".
  const waiting = useMemo(() => (inbox.data ?? EMPTY).filter(blocksSession), [inbox.data]);
  const entries = useMemo(() => buildEntries(sessions.data ?? EMPTY, items.data ?? EMPTY, waiting, prompts.data ?? NO_PROMPTS), [sessions.data, items.data, waiting, prompts.data]);

  const recent = useMemo(() => recentEntries(entries, hidden.data ?? NOT_HIDDEN), [entries, hidden.data]);
  const archive = useCallback(
    (entry: Parameters<AppState["archive"]>[0]) => {
      const [kind, id] = entry.item ? (["item", entry.item.id] as const) : (["session", entry.sessions![0]!.id] as const);
      void api.archiveSet(kind, id, true).then(
        () => {
          // The page of something archived is gone; the lists reload on the database change.
          if (location.hash.startsWith(routeHash(entry.route))) go({ view: "work" });
        },
        (e) => fail(message(e)),
      );
    },
    [go, fail],
  );
  const hideRecent = useCallback((entry: Entry) => void api.recentHide(entry.key).then(hidden.reload, (e) => fail(message(e))), [hidden.reload, fail]);

  // Global keys: ⌘K palette, ⌘B sidebar, "g" then a letter to switch screen, "c" for a new session.
  const gAt = useRef(0);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPalette((p) => !p);
        return;
      }
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "b") {
        e.preventDefault();
        setSideOpen(!sideOpen);
        return;
      }
      const t = e.target as HTMLElement;
      if (e.metaKey || e.ctrlKey || e.altKey || t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName) || document.querySelector("[data-modal]")) return;
      if (e.key === "g") {
        gAt.current = Date.now();
        return;
      }
      const target = GO_KEYS[e.key];
      if (target && Date.now() - gAt.current < 900) {
        e.preventDefault();
        e.stopImmediatePropagation();
        gAt.current = 0;
        go(target);
      } else if (e.key === "c") {
        e.preventDefault();
        void startSession();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [go, startSession, sideOpen, setSideOpen]);

  const state: AppState = {
    route,
    go,
    fail,
    sessions: sessions.data ?? EMPTY,
    items: items.data ?? EMPTY,
    openInbox: waiting,
    entries,
    recent,
    archive,
    hideRecent,
    prompts: prompts.data ?? NO_PROMPTS,
    loaded: sessions.data !== undefined && items.data !== undefined && inbox.data !== undefined,
    startSession: (workItemId, harness) => void startSession(workItemId, harness),
    startSessionIn,
    takeComposerFocus: (sessionId) => focusComposer.current === sessionId && ((focusComposer.current = null), true),
    fork,
    promote: setPromoting,
    openPalette: () => setPalette(true),
    toggleSidebar: () => setSideOpen(!sideOpen),
  };

  // A session that belongs to a project is one of the project's tabs.
  const routed = route.view === "session" ? state.sessions.find((s) => s.id === route.id) : undefined;
  const inProject = routed?.work_item_id && state.items.some((i) => i.id === routed.work_item_id) ? routed.work_item_id : null;
  useEffect(() => {
    if (inProject && routed) history.replaceState(null, "", routeHash(sessionRoute(routed)));
  }, [inProject, routed]);

  const shown = error ?? loadError;
  return (
    <Ctx.Provider value={state}>
      <div className="app" data-side={sideOpen ? "open" : "closed"}>
        <Sidebar />
        <main className="main">
          {!sideOpen && (
            <span className="side-open">
              <IconButton icon="sidebar" label="Show sidebar" onClick={() => setSideOpen(true)} />
            </span>
          )}
          {shown && (
            <div className="banner" role="alert">
              <Icon name="alert" size={14} />
              <span className="banner-text">{shown}</span>
              {error && <IconButton icon="x" label="Dismiss" size={14} onClick={() => setError(null)} />}
            </div>
          )}
          {route.view === "work" && <WorkView />}
          {route.view === "inbox" && <InboxView />}
          {route.view === "skills" && <SkillsView />}
          {route.view === "brag" && <BragView />}
          {route.view === "workflows" && <WorkflowsView />}
          {route.view === "learnings" && <LearningsView />}
          {route.view === "archived" && <ArchivedView />}
          {route.view === "item" && <ProjectView key={route.id} itemId={route.id} tab={route.tab ?? "dashboard"} />}
          {route.view === "session" && (inProject ? <ProjectView key={inProject} itemId={inProject} tab={`s:${route.id}`} /> : <SessionView key={route.id} sessionId={route.id} />)}
        </main>
      </div>
      {palette && <CommandPalette onClose={() => setPalette(false)} />}
      {promoting && <PromoteDialog session={promoting} onClose={() => setPromoting(null)} />}
    </Ctx.Provider>
  );
}
