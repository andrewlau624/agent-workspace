import { useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { useQuery } from "../lib/hooks";
import { GROUPS, relTime, routeHash, type Entry, type Route } from "../lib/model";
import { MOCK_MODE } from "../mock/flag";
import { Icon, Kbd, StateIcon, type IconName } from "./ui";

const NAV: { route: Route; label: string; icon: IconName; key: string }[] = [
  { route: { view: "work" }, label: "Work", icon: "list", key: "w" },
  { route: { view: "inbox" }, label: "Inbox", icon: "inbox", key: "i" },
  { route: { view: "skills" }, label: "Skills", icon: "activity", key: "s" },
  { route: { view: "brag" }, label: "Brag sheet", icon: "award", key: "b" },
  { route: { view: "workflows" }, label: "Workflows", icon: "clock", key: "f" },
];
const DONE_SHOWN = 5;

function Row({ entry, active }: { entry: Entry; active: boolean }) {
  return (
    <a className="side-row" href={routeHash(entry.route)} aria-current={active ? "page" : undefined}>
      <StateIcon state={entry.state} />
      <span className="side-row-text">
        <span className="side-row-title">{entry.title}</span>
        <span className="side-row-sub">{entry.sub}</span>
      </span>
      {entry.openInbox > 0 ? <span className="badge badge-attn" aria-label={`${entry.openInbox} waiting for you`}>{entry.openInbox}</span> : <span className="side-row-time">{relTime(entry.updated_at).replace(" ago", "")}</span>}
    </a>
  );
}

export function Sidebar() {
  const app = useApp();
  const info = useQuery(() => api.appInfo(), []);
  const [allDone, setAllDone] = useState(false);
  const current = routeHash(app.route);
  const inboxCount = app.openInbox.length;

  return (
    <aside className="sidebar">
      <div className="side-top">
        <span className="wordmark">Agent Cockpit</span>
        <button type="button" className="palette-btn" onClick={app.openPalette} aria-label="Open command palette">
          <Icon name="search" size={13} />
          <Kbd>⌘K</Kbd>
        </button>
      </div>

      <nav className="side-nav" aria-label="Tabs">
        {NAV.map((n) => (
          <a key={n.label} className="nav-row" href={routeHash(n.route)} aria-current={app.route.view === n.route.view ? "page" : undefined}>
            <Icon name={n.icon} />
            <span className="nav-label">{n.label}</span>
            <span className="nav-key">
              <Kbd>g</Kbd>
              <Kbd>{n.key}</Kbd>
            </span>
            {n.route.view === "inbox" && inboxCount > 0 && <span className="badge badge-attn" aria-label={`${inboxCount} open`}>{inboxCount}</span>}
          </a>
        ))}
      </nav>

      <div className="side-groups">
        {GROUPS.map((g) => {
          const all = app.entries.filter((e) => e.group === g.key);
          const rows = g.key === "done" && !allDone ? all.slice(0, DONE_SHOWN) : all;
          return (
            <section key={g.key} className="side-group" aria-label={g.label}>
              <h2 className="side-group-head">
                <span>{g.label}</span>
                <span className="side-group-count">{all.length}</span>
              </h2>
              {rows.map((e) => (
                <Row key={e.key} entry={e} active={routeHash(e.route) === current} />
              ))}
              {all.length === 0 && <p className="side-none">{app.loaded ? "Nothing here" : "Loading…"}</p>}
              {g.key === "done" && all.length > DONE_SHOWN && (
                <button type="button" className="side-more" onClick={() => setAllDone(!allDone)}>
                  {allDone ? "Show fewer" : `Show all ${all.length}`}
                </button>
              )}
            </section>
          );
        })}
      </div>

      <footer className="side-foot" title={info.data?.db_path}>
        <span className={`dot ${MOCK_MODE === "all" ? "dot-attn" : "dot-ok"}`} />
        <span className="side-foot-text">{MOCK_MODE === "all" ? "Mock data, no backend" : (info.data?.db_path ?? "Connecting…")}</span>
      </footer>
    </aside>
  );
}
