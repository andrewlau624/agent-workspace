import { useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { useQuery, useStored } from "../lib/hooks";
import { routeHash, type Entry, type Route } from "../lib/model";
import { Icon, IconButton, InlineEdit, Menu, StateMark, type IconName } from "./ui";

export const DRAG = "application/x-cockpit-entry";

type Tab = "work" | "inbox" | "skills" | "brag" | "workflows" | "learnings" | "archived" | "settings";
const MAIN: [Tab, string, IconName][] = [
  ["work", "Work", "board"],
  ["inbox", "Inbox", "inbox"],
];
const MORE: [Tab, string, IconName][] = [
  ["skills", "Skills", "activity"],
  ["brag", "Brag sheet", "award"],
  ["workflows", "Workflows", "clock"],
  ["learnings", "Learnings", "book"],
  ["archived", "Archived", "archive"],
];
const RECENT = 30;

function Recent({ entry, active }: { entry: Entry; active: boolean }) {
  const app = useApp();
  const [renaming, setRenaming] = useState(false);
  const [over, setOver] = useState(false);
  const { item } = entry;
  const session = item ? undefined : entry.sessions[0];
  const projects = session ? app.items.filter((i) => i.status === "open" && app.entries.some((e) => e.item?.id === i.id && e.group !== "pickup")).slice(0, 5) : [];
  const rename = (title: string) => {
    setRenaming(false);
    if (!title.trim() || title === entry.title) return;
    void (item ? api.projectUpdate(item.id, { title: title.trim() }) : api.sessionRename(session!.id, title.trim())).catch(app.fail);
  };
  if (renaming)
    return (
      <span className="recent-row recent-edit">
        <InlineEdit value={entry.title} label="Name" editing onSave={rename} onCancel={() => setRenaming(false)} />
      </span>
    );
  return (
    <a
      className="recent-row"
      href={routeHash(entry.route)}
      aria-current={active ? "page" : undefined}
      title={entry.title}
      data-over={over || undefined}
      draggable
      onDragStart={(e) => (e.dataTransfer.setData(DRAG, entry.key), (e.dataTransfer.effectAllowed = "move"))}
      // A chat dropped on a project moves into it.
      onDragOver={item ? (e) => e.dataTransfer.types.includes(DRAG) && (e.preventDefault(), setOver(true)) : undefined}
      onDragLeave={item ? () => setOver(false) : undefined}
      onDrop={
        item
          ? (e) => {
              e.preventDefault();
              setOver(false);
              const dropped = app.entries.find((x) => x.key === e.dataTransfer.getData(DRAG));
              if (dropped && !dropped.item && dropped.sessions[0]) app.moveSession(dropped.sessions[0], item.id);
            }
          : undefined
      }
    >
      <StateMark mark={entry.mark} />
      <span className="recent-title">{entry.title}</span>
      <Menu
        items={[
          item && { label: "New chat", icon: "plus", onSelect: () => app.newChat(item.id) },
          { label: "Rename", icon: "edit", onSelect: () => setRenaming(true) },
          item?.url && { label: "Open on GitHub", icon: "external", onSelect: () => window.open(item.url!, "_blank", "noreferrer") },
          { label: "Archive", icon: "archive", onSelect: () => app.archive(entry) },
          ...projects.map((p, n) => ({ label: p.title, icon: "layout" as const, section: n === 0 ? "Move to" : undefined, onSelect: () => app.moveSession(session!, p.id) })),
        ]}
      />
    </a>
  );
}

export function Sidebar() {
  const app = useApp();
  const [more, setMore] = useStored("cockpit.more", false);
  const learnings = useQuery(() => api.learnList(), []);
  const view = app.route.view;
  const current = view === "item" ? `#/item/${encodeURIComponent(app.route.id)}` : routeHash(app.route as Route);
  const waitingLearnings = learnings.data?.waiting.length ?? 0;
  const count = (v: Tab) => (v === "inbox" ? app.openInbox.length : v === "learnings" ? waitingLearnings : 0);
  const link = ([v, label, icon]: [Tab, string, IconName]) => (
    <a key={v} className="nav-row" href={`#/${v}`} aria-current={view === v ? "page" : undefined}>
      <Icon name={icon} />
      <span className="nav-label">{label}</span>
      {count(v) > 0 && <span className={`nav-count ${v === "inbox" ? "" : "nav-count-quiet"}`}>{count(v)}</span>}
    </a>
  );
  // Closed, "More" still shows the page you are on and anything in it that waits for you.
  const shownMore = MORE.filter(([v]) => more || v === view || count(v) > 0);

  return (
    <aside className="sidebar">
      <div className="side-head">
        <IconButton icon="sidebar" label="Hide sidebar" onClick={app.toggleSidebar} />
      </div>
      <nav className="side-nav" aria-label="Main">
        <Menu
          align="start"
          label="New"
          trigger={
            <>
              <Icon name="plus-circle" />
              <span className="nav-label">New</span>
            </>
          }
          items={[
            { label: "Quick chat", icon: "chat", onSelect: () => app.newChat() },
            { label: "Open folder", icon: "folder", onSelect: app.openFolder },
            { label: "New project", icon: "layout", onSelect: app.newProject },
          ]}
        />
        <button type="button" className="nav-row" onClick={() => app.openPalette()}>
          <Icon name="search" />
          <span className="nav-label">Search</span>
        </button>
        {MAIN.map(link)}
        {shownMore.map(link)}
        <button type="button" className="nav-row" aria-expanded={more} onClick={() => setMore(!more)}>
          <Icon name={more ? "chevron-down" : "more"} />
          <span className="nav-label">{more ? "Less" : "More"}</span>
        </button>
      </nav>
      <h2 className="label side-label">Recent</h2>
      <div className="side-recent">
        {app.namingProject && (
          <span className="recent-row recent-edit">
            <InlineEdit value="" label="Project name" placeholder="Project name" editing onSave={app.createProject} onCancel={() => app.createProject(null)} />
          </span>
        )}
        {app.recent.slice(0, RECENT).map((e) => (
          <Recent key={e.key} entry={e} active={routeHash(e.route) === current} />
        ))}
      </div>
      <div className="side-foot">
        <a className="nav-row" href="#/settings" aria-current={view === "settings" ? "page" : undefined}>
          <Icon name="settings" />
          <span className="nav-label">Settings</span>
        </a>
      </div>
    </aside>
  );
}
