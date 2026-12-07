import { useEffect, useMemo, useRef, useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Empty, Icon, IconButton, Menu, QueryError, StateMark, type IconName } from "../../components/ui";
import { useAction, useQuery, useStored, useViewCommands } from "../../lib/hooks";
import { baseName, isScratch, sessionMark, sessionTitle, type Mark } from "../../lib/model";
import type { Session, WorkItem, Workspace } from "../../types";
import { Note } from "../session/Artifacts";
import { DraftView } from "../session/Draft";
import { SessionView } from "../SessionView";
import { Canvas } from "./Canvas";
import { Dashboard } from "./Dashboard";

export const PROJECT_SHORTCUTS = [
  { keys: "⌘1 – ⌘9", label: "Go to that tab" },
  { keys: "⌘W", label: "Close the tab" },
  { keys: "⌘⇧T", label: "Reopen the tab closed last" },
  { keys: "⌘N", label: "New chat in the project" },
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

/** The project's "new" tab: the message box, in the project's folder without asking; a quiet chooser only when there are several. */
function ProjectDraft({ item, places }: { item: WorkItem; places: Place[] }) {
  const [picked, setPicked] = useStored<string | null>(`cockpit.place.${item.id}`, null);
  const place = places.find((p) => p.path === picked) ?? places[0];
  return (
    <DraftView
      key={place?.path ?? ""}
      folder={place?.path ?? null}
      workItemId={item.id}
      workspaceId={place?.workspaceId}
      tools={
        places.length > 1 && (
          <Menu
            align="start"
            label="Where it runs"
            trigger={
              <span className="composer-chip" title={place?.path}>
                {place?.label}
                <Icon name="chevron-down" size={12} />
              </span>
            }
            items={places.map((p) => ({ label: p.label, title: p.path, checked: p === place, onSelect: () => setPicked(p.path) }))}
          />
        )
      }
    />
  );
}

/** A project is a page of tabs: Dashboard, Canvas, then every session or note the user has opened. */
export function ProjectView({ itemId, tab }: { itemId: string; tab: string }) {
  const app = useApp();
  const item = app.items.find((i) => i.id === itemId);
  const [open, setOpen] = useStored<string[]>(`cockpit.tabs.${itemId}`, []);
  const [act] = useAction(app.fail);
  const closed = useRef<string[]>([]);
  const dragged = useRef<string | null>(null);
  const sessions = useMemo(() => app.sessions.filter((s) => s.work_item_id === itemId), [app.sessions, itemId]);
  const artifacts = useQuery(() => api.artifactsList({ work_item_id: itemId }), [itemId]);
  const workspaces = useQuery(() => api.workspacesList(itemId), [itemId]);
  const places = useMemo(() => projectPlaces(workspaces.data ?? [], sessions), [workspaces.data, sessions]);
  const go = (next: string) => app.go({ view: "item", id: itemId, tab: next });
  const closable = tab.startsWith("s:") || tab.startsWith("a:");

  // Whatever comes on screen becomes an open tab, however it was reached.
  useEffect(() => {
    if (closable) setOpen((now) => (now.includes(tab) ? now : [...now, tab]));
  }, [tab, closable, setOpen]);

  // A stored tab whose session or note is gone (archived, moved, deleted) is forgotten; if it was on screen, the dashboard is.
  const known = app.loaded && artifacts.data ? new Set([...sessions.map((x) => `s:${x.id}`), ...artifacts.data.map((x) => `a:${x.id}`)]) : null;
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
  const describe = (key: string): { title: string; icon: IconName; mark?: Mark } | null => {
    const id = key.slice(2);
    if (key.startsWith("s:")) {
      const s = sessions.find((x) => x.id === id);
      return s ? { title: sessionTitle(s, app.prompts), icon: "chat", mark: sessionMark(s, blocked.has(s.id)) } : key === tab ? { title: "New chat", icon: "chat" } : null;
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
  const all = ["dashboard", "canvas", ...tabs.map((t) => t.key)];

  useViewCommands({ "close-tab": closable ? () => close(tab) : undefined });
  const keyState = useRef({ all, tab, closable, close, go });
  keyState.current = { all, tab, closable, close, go };
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey) || e.altKey) return;
      const k = keyState.current;
      const key = e.key.toLowerCase();
      if (key === "w" && k.closable) (e.preventDefault(), k.close(k.tab));
      else if (key === "t" && e.shiftKey && closed.current.length) (e.preventDefault(), k.go(closed.current.pop()!));
      else if (/^[1-9]$/.test(e.key) && k.all[Number(e.key) - 1]) (e.preventDefault(), k.go(k.all[Number(e.key) - 1]!));
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  if (!item) {
    // A session whose project is not listed still opens, on its own.
    if (tab.startsWith("s:")) return <SessionView sessionId={tab.slice(2)} />;
    return <div className="page">{app.loaded && <Empty>This project no longer exists</Empty>}</div>;
  }

  const worktree = workspaces.data?.find((w) => w.kind === "worktree");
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

  return (
    <div className="project">
      <div className="tabstrip" role="tablist" aria-label={item.title}>
        {(
          [
            ["dashboard", "Dashboard", "layout"],
            ["canvas", "Canvas", "canvas"],
          ] as const
        ).map(([key, label, icon]) => (
          <button key={key} type="button" role="tab" aria-selected={tab === key} className="tab tab-fixed" onClick={() => go(key)}>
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
            title={t.title}
            draggable
            onDragStart={() => (dragged.current = t.key)}
            onDragOver={(e) => dragged.current && e.preventDefault()}
            onDrop={() => reorder(t.key)}
            onClick={() => go(t.key)}
            onKeyDown={(e) => e.key === "Enter" && go(t.key)}
            onAuxClick={(e) => e.button === 1 && close(t.key)}
          >
            {t.mark && t.mark !== "ready" ? <StateMark mark={t.mark} /> : <Icon name={t.icon} size={14} />}
            <span className="tab-title">{t.title}</span>
            <button type="button" className="tab-close" aria-label={`Close ${t.title}`} onClick={(e) => (e.stopPropagation(), close(t.key))}>
              <Icon name="x" size={12} />
            </button>
          </span>
        ))}
        {tab === "new" && (
          <span role="tab" aria-selected className="tab tab-fixed">
            <Icon name="chat" size={14} />
            New chat
          </span>
        )}
        <IconButton icon="plus" label="New chat" onClick={() => app.newChat(item.id)} />
        <span className="tabstrip-end">
          <Menu
            items={[
              item.url && { label: "Open on GitHub", icon: "external", onSelect: () => window.open(item.url!, "_blank", "noreferrer") },
              worktree && item.status !== "open" && { label: "Remove worktree", icon: "trash", danger: true, title: worktree.path ?? undefined, onSelect: () => act(async () => (await api.workspaceRemove(worktree.id, false), workspaces.reload())) },
              { label: "Archive", icon: "archive", onSelect: () => app.archive({ key: `item:${item.id}`, route: { view: "item", id: item.id }, item, sessions }) },
            ]}
          />
        </span>
      </div>
      <div className="project-body">
        {tab === "canvas" ? (
          <Canvas item={item} onOpen={go} />
        ) : tab === "new" ? (
          <ProjectDraft item={item} places={places} />
        ) : tab.startsWith("s:") ? (
          <SessionView key={tab} sessionId={tab.slice(2)} places={places} />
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
          <Dashboard item={item} sessions={sessions} artifacts={artifacts.data ?? []} onOpen={go}>
            <QueryError error={artifacts.error ?? workspaces.error} retry={() => (artifacts.reload(), workspaces.reload())} />
          </Dashboard>
        )}
      </div>
    </div>
  );
}
