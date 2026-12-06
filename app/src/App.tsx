import { createContext, lazy, Suspense, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { api } from "./api";
import { CommandPalette } from "./components/CommandPalette";
import { PromoteDialog } from "./components/dialogs";
import { Sidebar } from "./components/Sidebar";
import { Icon } from "./components/ui";
import { useQuery } from "./lib/hooks";
import { buildEntries, parseRoute, routeHash, type Entry, type Route } from "./lib/model";
import type { Harness, InboxItem, LearnProposal, Session, WorkItem } from "./types";
import { BragView } from "./views/BragView";
import { InboxView } from "./views/InboxView";
import { SkillsView } from "./views/SkillsView";
import { WorkflowsView } from "./views/WorkflowsView";
import { WorkView } from "./views/WorkView";

// The session view pulls in xterm and the virtualizer; it loads when a session is first opened.
const SessionView = lazy(() => import("./views/SessionView"));

export interface AppState {
  route: Route;
  go: (route: Route) => void;
  fail: (message: string) => void;
  sessions: Session[];
  items: WorkItem[];
  openInbox: InboxItem[];
  proposals: LearnProposal[];
  entries: Entry[];
  loaded: boolean;
  /** Opens the native folder picker and starts a session in the folder picked (a work item's own worktree is used without asking). */
  startSession: (workItemId?: string, harness?: Harness) => void;
  /** Starts a session in a known folder and lands in it with the message box focused. */
  startSessionIn: (cwd: string, workItemId?: string, harness?: Harness, workspaceId?: string) => Promise<void>;
  /** The session whose message box should take focus when its view opens; read once. */
  takeComposerFocus: (sessionId: string) => boolean;
  promote: (session: Session) => void;
  openPalette: () => void;
}
const Ctx = createContext<AppState | null>(null);
export function useApp(): AppState {
  const v = useContext(Ctx);
  if (!v) throw new Error("useApp outside <App>");
  return v;
}

const GO_KEYS: Record<string, Route> = { w: { view: "work" }, i: { view: "inbox" }, s: { view: "skills" }, b: { view: "brag" }, f: { view: "workflows" } };
const EMPTY: never[] = [];

export function App() {
  const [route, setRoute] = useState<Route>(() => parseRoute(location.hash));
  const [error, setError] = useState<string | null>(null);
  const [palette, setPalette] = useState(false);
  const [promoting, setPromoting] = useState<Session | null>(null);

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
        go({ view: "session", id: session.id });
      } catch (e) {
        fail(e instanceof Error ? e.message : String(e));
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
        fail(e instanceof Error ? e.message : String(e));
      }
    },
    [startSessionIn, fail],
  );
  // Dev self-test hook (src/dev/selftest.ts): the same handler the picker feeds, minus the native dialog.
  useEffect(() => {
    if (import.meta.env.DEV) (window as unknown as { cockpitStartSessionIn?: typeof startSessionIn }).cockpitStartSessionIn = startSessionIn;
  }, [startSessionIn]);

  const sessions = useQuery(() => api.sessionsList(), []);
  const inbox = useQuery(() => api.inboxList("open"), []);
  const items = useQuery(() => api.workItemsList(), []);
  const proposals = useQuery(() => api.learnProposals(), []);

  const loadError = sessions.error ?? inbox.error ?? items.error ?? proposals.error;
  const entries = useMemo(() => buildEntries(sessions.data ?? EMPTY, items.data ?? EMPTY, inbox.data ?? EMPTY), [sessions.data, items.data, inbox.data]);

  // Global keys: ⌘K palette, "g" then a letter to switch tab, "c" for a new session.
  const gAt = useRef(0);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPalette((p) => !p);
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
  }, [go, startSession]);

  const state: AppState = {
    route,
    go,
    fail,
    sessions: sessions.data ?? EMPTY,
    items: items.data ?? EMPTY,
    openInbox: inbox.data ?? EMPTY,
    proposals: proposals.data ?? EMPTY,
    entries,
    loaded: sessions.data !== undefined && items.data !== undefined && inbox.data !== undefined,
    startSession: (workItemId, harness) => void startSession(workItemId, harness),
    startSessionIn,
    takeComposerFocus: (sessionId) => focusComposer.current === sessionId && ((focusComposer.current = null), true),
    promote: setPromoting,
    openPalette: () => setPalette(true),
  };

  const shown = error ?? loadError;
  return (
    <Ctx.Provider value={state}>
      <div className="app">
        <Sidebar />
        <main className="main">
          {shown && (
            <div className="banner" role="alert">
              <Icon name="alert" size={14} />
              <span className="banner-text">{shown}</span>
              {error && (
                <button type="button" className="icon-btn" aria-label="Dismiss error" onClick={() => setError(null)}>
                  <Icon name="x" size={14} />
                </button>
              )}
            </div>
          )}
          {route.view === "work" && <WorkView />}
          {route.view === "inbox" && <InboxView />}
          {route.view === "skills" && <SkillsView />}
          {route.view === "brag" && <BragView />}
          {route.view === "workflows" && <WorkflowsView />}
          {(route.view === "session" || route.view === "item") && (
            <Suspense fallback={<div className="view" aria-busy="true" />}>
              <SessionView key={routeHash(route)} route={route} />
            </Suspense>
          )}
        </main>
      </div>
      {palette && <CommandPalette onClose={() => setPalette(false)} />}
      {promoting && <PromoteDialog session={promoting} onClose={() => setPromoting(null)} />}
    </Ctx.Provider>
  );
}
