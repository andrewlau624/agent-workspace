import { useApp } from "../App";
import { useStored } from "../lib/hooks";
import { routeHash, type Entry, type Route } from "../lib/model";
import { Icon, IconButton, Live, Menu, type IconName } from "./ui";

type Tab = Exclude<Route, { id: string }>["view"];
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
  const session = entry.sessions[0];
  return (
    <a className="recent-row" href={routeHash(entry.route)} aria-current={active ? "page" : undefined} title={entry.title}>
      {entry.state === "working" && <Live />}
      <span className="recent-title">{entry.title}</span>
      <Menu
        items={[
          entry.item && { label: "New session", icon: "plus", onSelect: () => app.startSession(entry.item!.id) },
          entry.item?.url && { label: "Open on GitHub", icon: "external", onSelect: () => window.open(entry.item!.url!, "_blank", "noreferrer") },
          !entry.item && session && { label: "Make it a project", icon: "layout", onSelect: () => app.promote(session) },
          !entry.item && session && { label: "Fork", icon: "fork", onSelect: () => app.fork(session) },
          { label: "Remove from recents", icon: "x", onSelect: () => app.hideRecent(entry) },
          { label: "Archive", icon: "archive", onSelect: () => app.archive(entry) },
        ]}
      />
    </a>
  );
}

export function Sidebar() {
  const app = useApp();
  const [more, setMore] = useStored("cockpit.more", false);
  const view = app.route.view;
  const current = view === "item" ? `#/item/${encodeURIComponent(app.route.id)}` : routeHash(app.route);
  const showMore = more || MORE.some(([v]) => v === view);
  const link = ([v, label, icon]: [Tab, string, IconName]) => (
    <a key={v} className="nav-row" href={`#/${v}`} aria-current={view === v ? "page" : undefined}>
      <Icon name={icon} />
      <span className="nav-label">{label}</span>
      {v === "inbox" && app.openInbox.length > 0 && <span className="nav-count">{app.openInbox.length}</span>}
    </a>
  );

  return (
    <aside className="sidebar">
      <div className="side-head">
        <IconButton icon="sidebar" label="Hide sidebar" onClick={app.toggleSidebar} />
      </div>
      <nav className="side-nav" aria-label="Main">
        <button type="button" className="nav-row" onClick={() => app.startSession()}>
          <Icon name="plus-circle" />
          <span className="nav-label">New</span>
        </button>
        <button type="button" className="nav-row" onClick={app.openPalette}>
          <Icon name="search" />
          <span className="nav-label">Search</span>
        </button>
        {MAIN.map(link)}
        <button type="button" className="nav-row" aria-expanded={showMore} onClick={() => setMore(!showMore)}>
          <Icon name="more" />
          <span className="nav-label">More</span>
        </button>
        {showMore && MORE.map(link)}
      </nav>
      <h2 className="label side-label">Recent</h2>
      <div className="side-recent">
        {app.recent.slice(0, RECENT).map((e) => (
          <Recent key={e.key} entry={e} active={routeHash(e.route) === current} />
        ))}
      </div>
    </aside>
  );
}
