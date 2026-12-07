import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { useApp, type AppState } from "../../App";
import { api } from "../../api";
import { Glyph, sessionGlyph, type RowGlyph } from "../../components/glyphs";
import { prefetchSession } from "../../components/shell/Kept";
import { Button, Dialog, Empty, Icon, IconButton, InlineEdit, Menu, QueryError, type IconName } from "../../components/ui";
import { humanError } from "../../lib/errors";
import { useAction, useQuery, useStored, useViewCommands } from "../../lib/hooks";
import { baseName, isScratch, sessionTitle } from "../../lib/model";
import type { Session, Workspace } from "../../types";
import { Note } from "../session/Artifacts";
import { Canvas } from "./Canvas";
import { Dashboard } from "./Dashboard";
import { HomeStart } from "../home/Start";
import { Wiki } from "./Wiki";
import { PullRequest } from "../session/panel/PullRequest";
import { isGhost } from "../../lib/starting";

export const PROJECT_SHORTCUTS = [
  { keys: "⌘T", label: "New session in the project" },
  { keys: "⌘W", label: "Back to Home" },
];

/** A folder a project's chats and terminals can run in: a worktree, or a folder its chats already use. */
export interface Place {
  label: string;
  path: string;
  workspaceId?: string;
}
/** Worktrees first, then the folders the project's chats run in, most recent first. No scratch folders. */
export function projectPlaces(workspaces: Workspace[], sessions: Session[]): Place[] {
  const places: Place[] = [];
  const add = (path: string | null, label: string | null, workspaceId?: string) => {
    if (path && !isScratch(path) && !places.some((p) => p.path === path)) places.push({ path, label: label ?? baseName(path), workspaceId });
  };
  for (const w of workspaces) add(w.path, w.repo ? `${baseName(w.repo)}${w.branch ? ` · ${w.branch}` : ""}` : null, w.id);
  for (const s of sessions) add(s.cwd, null, s.workspace_id ?? undefined);
  return places;
}

// The right side of the tab strip, where the session on screen puts its tags, chips, "…" and panel toggle (SessionView).
let slot: HTMLElement | null = null;
const slotListeners = new Set<() => void>();
const setSlot = (el: HTMLElement | null) => {
  if (slot === el) return;
  slot = el;
  slotListeners.forEach((l) => l());
};
/** The tab strip's session slot, or null outside a project. */
export const useTabstripSlot = () =>
  useSyncExternalStore(
    (l) => (slotListeners.add(l), () => void slotListeners.delete(l)),
    () => slot,
  );
/** Asks the project on screen to rename a session's tab in place (from the session's "…"). */
export const renameTab = (key: string) => window.dispatchEvent(new CustomEvent("cockpit:rename-tab", { detail: key }));

/** Removes every worktree of a project. One with uncommitted work is kept, and says so with the way to remove it anyway. */
export async function removeWorktrees(app: Pick<AppState, "notify" | "fail">, itemId: string, after: () => void, force = false): Promise<void> {
  const done = await api.workItemCleanup(itemId, force);
  after();
  const kept = done.kept[0];
  if (kept) app.notify(humanError(kept.reason), { label: "Remove anyway", run: () => void removeWorktrees(app, itemId, after, true).catch((e) => app.fail(humanError(e))) });
}

/**
 * A project: a strip of tabs over the whole main column. Dashboard, Canvas and Wiki are always there; every session and
 * note that is opened becomes a tab of its own, and "+" starts a new session in the project. Tabs are remembered per project.
 * A session tab is drawn by the window (components/shell/Kept.tsx), so it is still there when you come back to it.
 */
const FIXED = [
  ["dashboard", "Overview", "layout"],
  ["canvas", "Canvas", "canvas"],
  ["wiki", "Wiki", "book"],
] as const;
export function ProjectView({ itemId, tab }: { itemId: string; tab: string }) {
  const app = useApp();
  const item = app.items.find((i) => i.id === itemId);
  const [open, setOpen] = useStored<string[]>(`cockpit.tabs.${itemId}`, []);
  const [act] = useAction(app.fail);
  const [deleting, setDeleting] = useState(false);
  const closed = useRef<string[]>([]);
  const [renaming, setRenaming] = useState<string | null>(null);
  useEffect(() => {
    const on = (e: Event) => setRenaming((e as CustomEvent<string>).detail);
    window.addEventListener("cockpit:rename-tab", on);
    return () => window.removeEventListener("cockpit:rename-tab", on);
  }, []);
  const dragged = useRef<string | null>(null);
  const sessions = useMemo(() => app.sessions.filter((s) => s.work_item_id === itemId), [app.sessions, itemId]);
  const artifacts = useQuery(() => api.artifactsList({ work_item_id: itemId }), [itemId], `artifacts:${itemId}`);
  const workspaces = useQuery(() => (isGhost(itemId) ? Promise.resolve([]) : api.workspacesList(itemId)), [itemId], `workspaces:${itemId}`);
  const go = (next: string) => app.go({ view: "item", id: itemId, tab: next === "overview" ? "dashboard" : next });
  const closable = tab.startsWith("s:") || tab.startsWith("a:") || tab.startsWith("p:");

  // Whatever comes on screen becomes an open tab, however it was reached.
  useEffect(() => {
    if (closable && !isGhost(tab.slice(2))) setOpen((now) => (now.includes(tab) ? now : [...now, tab]));
  }, [tab, closable, setOpen]);

  // A stored tab whose session or note is gone (archived, moved, deleted) is forgotten; if it was on screen, the dashboard is.
  const known = app.loaded && artifacts.data ? new Set([...sessions.map((x) => `s:${x.id}`), ...artifacts.data.map((x) => `a:${x.id}`), ...app.items.filter((x) => x.kind === "pr").map((x) => `p:${x.id}`)]) : null;
  const [settled, setSettled] = useState(false);
  useEffect(() => {
    // A session started a moment ago is not listed until the next reload: give the current tab that long.
    const timer = setTimeout(() => setSettled(true), 2500);
    return () => (clearTimeout(timer), setSettled(false));
  }, [tab]);
  const stale = known !== null && open.some((k) => !known.has(k) && (k !== tab || settled));
  useEffect(() => {
    if (!stale || !known) return;
    setOpen((now) => now.filter((k) => known.has(k) || (k === tab && !settled)));
    if (closable && !known.has(tab) && settled) go("dashboard");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [stale, settled]);

  const blocked = new Set(app.openInbox.map((i) => i.session_id));
  const prItem = tab.startsWith("p:") ? app.items.find((x) => x.id === tab.slice(2)) : undefined;
  const describe = (key: string): { title: string; icon: IconName; glyph?: RowGlyph; session?: Session } | null => {
    const id = key.slice(2);
    if (key.startsWith("s:")) {
      const s = sessions.find((x) => x.id === id);
      return s ? { title: sessionTitle(s, app.prompts), icon: "chat", glyph: sessionGlyph(s, blocked.has(s.id), app.items), session: s } : key === tab ? { title: "New chat", icon: "chat" } : null;
    }
    if (key.startsWith("p:")) {
      // A pull request no session owns (a ticket's, or someone else's to review) opens as a tab of its own.
      const pr = app.items.find((x) => x.id === id);
      return pr ? { title: pr.repo && pr.number ? `${pr.repo.split("/").pop()} #${pr.number}` : pr.title, icon: "pr" } : null;
    }
    const a = artifacts.data?.find((x) => x.id === id);
    return a ? { title: a.title, icon: "file" } : !artifacts.data || key === tab ? { title: "", icon: "file" } : null;
  };
  const tabs = (open.includes(tab) || !closable ? open : [...open, tab]).flatMap((key) => {
    const d = describe(key);
    return d ? [{ key, ...d }] : [];
  });
  const close = (key: string) => {
    const at = tabs.findIndex((t) => t.key === key);
    closed.current.push(key);
    setOpen((now) => now.filter((k) => k !== key));
    if (key === tab) go(tabs[at + 1]?.key ?? tabs[at - 1]?.key ?? "dashboard");
  };
  // The Wiki tab exists only once the project has a wiki; until then "Generate wiki" is in the header menu.
  const wiki = useQuery(() => (isGhost(itemId) ? Promise.resolve(null) : api.wikiStatus(itemId)), [itemId], `wiki:status:${itemId}`);
  const hasWiki = !!wiki.data && wiki.data.status !== "empty";
  const fixed = FIXED.filter(([key]) => key !== "wiki" || hasWiki || tab === "wiki");
  const generateWiki = () => {
    go("wiki");
    void api.wikiGenerate({ work_item_id: itemId }).then(() => wiki.reload(), app.fail);
  };
  const all = [...fixed.map(([key]) => key), ...tabs.map((t) => t.key)];

  // ⌘W, ⌘⇧T and ⌘1–⌘9 arrive as commands: from the menu bar or the keyboard (App.tsx), or from the palette.
  // On a session tab, ⌘W first closes that session's panel (SessionView), then the tab.
  useViewCommands({
    "close-tab": closable ? () => !(tab.startsWith("s:") && document.querySelector(".kept[data-kept=shown] [data-panel]")) && close(tab) : () => (tab === "dashboard" ? app.go({ view: "work" }) : go("dashboard")),
    "reopen-tab": () => closed.current.length > 0 && go(closed.current.pop()!),
    ...Object.fromEntries(all.slice(0, 9).map((key, n) => [`tab-${n + 1}`, () => go(key)])),
  });

  if (!item) return tab.startsWith("s:") ? null : <div className="page">{app.loaded && <Empty>This project no longer exists</Empty>}</div>;

  const worktree = workspaces.data?.find((w) => w.kind === "worktree");
  const cleanup = worktree && item.status !== "open" ? () => act(() => removeWorktrees(app, item.id, workspaces.reload)) : undefined;
  const archive = () => app.archive({ key: `item:${item.id}`, route: { view: "item", id: item.id }, item, sessions });
  const reorder = (onto: string) => {
    const from = dragged.current;
    dragged.current = null;
    if (!from || from === onto) return;
    setOpen((now) => {
      const next = now.filter((k) => k !== from);
      next.splice(next.indexOf(onto), 0, from);
      return next;
    });
  };
  const view = tab === "dashboard" || tab === "overview" ? "dashboard" : tab;

  return (
    <div className="project" data-project-view={tab.startsWith("a:") ? "note" : tab.startsWith("s:") ? "session" : view}>
      <div className="tabstrip" role="tablist" aria-label={item.title}>
        <span className="tabstrip-name" title={item.title}>
          {item.title}
        </span>
        {fixed.map(([key, label, icon]) => (
          <button key={key} type="button" role="tab" aria-selected={view === key} className="tab tab-fixed" data-tab={key} onClick={() => go(key)}>
            <Icon name={icon} size={14} />
            {label}
          </button>
        ))}
        {tabs.map((t) => (
          <span
            key={t.key}
            role="tab"
            tabIndex={0}
            aria-selected={tab === t.key}
            className="tab"
            data-tab={t.key}
            title={t.title}
            draggable
            onDragStart={() => (dragged.current = t.key)}
            onDragOver={(e) => dragged.current && e.preventDefault()}
            onDrop={() => reorder(t.key)}
            onClick={() => go(t.key)}
            onDoubleClick={() => t.key.startsWith("s:") && setRenaming(t.key)}
            onKeyDown={(e) => e.key === "Enter" && e.target === e.currentTarget && go(t.key)}
            onAuxClick={(e) => e.button === 1 && close(t.key)}
            onPointerEnter={() => t.key.startsWith("s:") && prefetchSession(t.key.slice(2))}
          >
            {t.glyph && t.glyph.kind !== "idle" ? <Glyph {...t.glyph} /> : <Icon name={t.icon} size={14} />}
            {renaming === t.key && t.session ? (
              <InlineEdit className="tab-title" label="Rename" value={t.title} editing onSave={(next) => (setRenaming(null), app.renameSession(t.session!, next))} onCancel={() => setRenaming(null)} />
            ) : (
              <span className="tab-title">{t.title}</span>
            )}
            <button type="button" className="tab-close" aria-label={`Close ${t.title}`} onClick={(e) => (e.stopPropagation(), close(t.key))}>
              <Icon name="x" size={12} />
            </button>
          </span>
        ))}
        {tab === "new" && (
          <span role="tab" aria-selected className="tab tab-fixed" data-tab="new">
            <Icon name="chat" size={14} />
            New session
          </span>
        )}
        <IconButton icon="plus" label="New session" onClick={() => app.newChat(item.id)} />
        <span className="tabstrip-session" ref={setSlot} />
        <span className="tabstrip-end">

          <Menu
            items={[
              item.url && { label: "Open on GitHub", icon: "external", onSelect: () => window.open(item.url!, "_blank", "noreferrer") },
              !hasWiki && { label: "Generate wiki", icon: "book", onSelect: generateWiki },
              cleanup && { label: "Remove worktrees", icon: "trash", onSelect: cleanup },
              { label: "Archive", icon: "archive", onSelect: archive },
              { label: "Delete project", icon: "trash", danger: true, onSelect: () => setDeleting(true) },
            ]}
          />
        </span>
      </div>
      <div className="project-body">
        {isGhost(item.id) || tab.startsWith("s:") ? null : tab === "canvas" ? (
          <Canvas item={item} onOpen={go} />
        ) : tab === "wiki" ? (
          <Wiki item={item} />
        ) : tab === "new" ? (
          <div className="start">
            <div className="start-col">
              <HomeStart project={item.id} embedded focus />
            </div>
          </div>
        ) : tab.startsWith("p:") ? (
          <div className="page">
            <div className="page-inner">{prItem && <PullRequest pr={prItem} projectId={item.id} sessionId={null} changes={null} />}</div>
          </div>
        ) : tab.startsWith("a:") ? (
          <div className="page">
            <div className="article">
              <Note
                key={tab}
                id={tab.slice(2)}
                onDelete={() => {
                  const key = tab;
                  close(key);
                  app.later("Note deleted", () => api.artifactDelete(key.slice(2)), () => go(key));
                }}
              />
            </div>
          </div>
        ) : (
          <Dashboard item={item} sessions={sessions} artifacts={artifacts.data ?? []} onOpen={go} onCleanup={cleanup} onDelete={() => setDeleting(true)}>
            <QueryError error={artifacts.error ?? workspaces.error} retry={() => (artifacts.reload(), workspaces.reload())} />
            <div className="project-composer" data-project-composer>
              <HomeStart project={item.id} embedded />
            </div>
          </Dashboard>
        )}
      </div>
      {deleting && (
        <Dialog
          title={`Delete ${item.title}?`}
          onClose={() => setDeleting(false)}
          footer={
            <>
              <Button onClick={() => setDeleting(false)}>Cancel</Button>
              <Button variant="danger" data-autofocus onClick={() => (setDeleting(false), app.deleteProject(item))}>
                Delete
              </Button>
            </>
          }
        >
          Its notes and canvas are deleted. Its chats stay.
        </Dialog>
      )}
    </div>
  );
}
