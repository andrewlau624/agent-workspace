// The sidebar: New, Search, Home, Work, Automations, More, then every active project by name (the open one lists its
// open sessions), the most recent chats, and Settings at the bottom. Collapsed (⌘B) it is the same entries as icons.
// It holds no lanes, no Needs-you list and no counts: the dot on Home says something waits for you; Work has the lanes.
import { useEffect, useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { useQuery, useStored } from "../../lib/hooks";
import { atWork, listedInChats, ORIGIN_LABEL, originOf, ORIGINS, routeHash, type ChatOrigin, type RailItem, type Route } from "../../lib/model";
import { useUpdate } from "../../lib/update";
import { useUsage } from "../../lib/usage";
import { Icon, IconButton, InlineEdit, Menu, type IconName } from "../ui";
import { SessionRow, useLivePhrases } from "./HomePane";
import { PaneEmpty } from "./ListPane";
import { ProjectRow } from "./ProjectsPane";

export const RAIL_META: Record<RailItem, { label: string; icon: IconName }> = {
  home: { label: "Home", icon: "home" },
  work: { label: "Work", icon: "layout" },
  automations: { label: "Automations", icon: "repeat" },
  more: { label: "More", icon: "more" },
};
const MORE: [Route["view"], string, IconName][] = [
  ["agents", "Agents", "bot"],
  ["skills", "Skills", "activity"],
  ["learnings", "Learnings", "book"],
  ["activity", "Activity", "award"],
  ["done", "Archive", "archive"],
];
const CHATS = 5;

/** Where ⌘1…⌘3 lead. */
export function useRailRoute(): (item: RailItem) => Route {
  return (item) => (item === "more" ? { view: "skills" } : { view: item });
}

/** The week's usage as a small ring. Drawn only once a live session has reported it. */
function UsageRing({ ratio }: { ratio: number }) {
  const r = 7;
  const len = 2 * Math.PI * r;
  return (
    <svg className="usage-ring size-lg" viewBox="0 0 20 20" aria-hidden="true">
      <circle className="usage-track" cx="10" cy="10" r={r} />
      <circle className="usage-used" cx="10" cy="10" r={r} strokeDasharray={`${Math.max(0.02, ratio) * len} ${len}`} />
    </svg>
  );
}

export function Rail() {
  const update = useUpdate();
  const app = useApp();
  const at = app.rail;
  const open = app.paneOpen;
  const current = routeHash(app.route);
  const learnings = useQuery(() => api.learnList(), [], "learnings");
  const usage = useUsage();
  const week = usage?.week ?? usage?.session ?? null;
  const [allChats, setAllChats] = useState(false);
  const [, setLast] = useStored<string>("cockpit.more.last", "skills");
  useEffect(() => {
    if (MORE.some(([v]) => v === app.route.view)) setLast(app.route.view);
  }, [app.route.view, setLast]);

  const projects = app.recent.filter((e) => e.item && e.group !== "pickup");
  // Chats by what started them: the menu offers the origins the chats have (and the one chosen, so it can be undone).
  // A choice stored before automations left the list ("automation") is no longer one of the origins: it reads as All.
  const [stored, setOrigin] = useStored<ChatOrigin | "all">("cockpit.chats.origin", "all");
  const origin = stored === "all" || ORIGINS.includes(stored) ? stored : "all";
  const blocked = new Set(app.openInbox.flatMap((i) => (i.session_id ? [i.session_id] : [])));
  const asking = new Set(app.needsYou.flatMap((i) => (i.subject.kind === "session" ? [i.subject.id] : [])));
  // The chats you started or were handed; an automation's run is reached from the Automations page and search, and listed here only while it needs you.
  const allChatEntries = app.recent.filter((e) => !e.item && listedInChats(e.sessions[0]!, blocked.has(e.sessions[0]!.id) || asking.has(e.sessions[0]!.id)));
  const origins = ORIGINS.filter((o) => o === origin || allChatEntries.some((e) => originOf(e.sessions[0]!) === o));
  const chats = origin === "all" ? allChatEntries : allChatEntries.filter((e) => originOf(e.sessions[0]!) === origin);
  const live = useLivePhrases(open ? app.sessions.filter(atWork).map((s) => s.id) : []);
  const waiting = (learnings.data?.waiting.length ?? 0) > 0;

  const entry = (key: string, label: string, icon: IconName, props: { href?: string; onClick?: () => void; active?: boolean; dot?: "needs" | "unread" }) => {
    const inner = (
      <>
        <Icon name={icon} size="lg" />
        {open && <span className="side-label">{label}</span>}
        {props.dot && <span className="rail-dot" data-dot={props.dot} />}
      </>
    );
    const shared = { className: "rail-btn", "aria-label": label, title: open ? undefined : label, "data-rail": key };
    return props.href ? (
      <a key={key} {...shared} href={props.href} aria-current={props.active ? "page" : undefined}>
        {inner}
      </a>
    ) : (
      <button key={key} type="button" {...shared} onClick={props.onClick}>
        {inner}
      </button>
    );
  };

  return (
    <nav className="rail" aria-label="Main" data-open={open || undefined}>
      <div className="rail-group">
        {entry("new", "New", "plus", { onClick: () => app.newChat() })}
        {entry("search", "Search", "search", { onClick: () => app.openPalette() })}
        {entry("home", "Home", "home", { href: "#/home", active: at === "home" && app.route.view === "home", dot: app.needsYou.some((i) => i.severity === "blocking") ? "needs" : app.needsYou.length > 0 ? "unread" : undefined })}
        {entry("work", "Work", "layout", { href: "#/work", active: app.route.view === "work" })}
        {entry("automations", "Automations", "repeat", { href: "#/automations", active: at === "automations" })}
        <Menu
          align="start"
          label="More"
          items={MORE.map(([view, label, icon]) => ({ label, icon, checked: app.route.view === view, onSelect: () => app.go({ view } as Route) }))}
          trigger={
            <span className="rail-btn" data-rail="more" aria-current={at === "more" ? "page" : undefined} title={open ? undefined : "More"}>
              <Icon name="more" size="lg" />
              {open && <span className="side-label">More</span>}
              {waiting && <span className="rail-dot" data-dot="unread" />}
            </span>
          }
        />
      </div>
      {open && (
        <div className="side-lists">
          <div className="side-head">
            <span className="side-title">Projects</span>
            <IconButton icon="plus" label="New project" onClick={app.newProject} />
          </div>
          {app.namingProject && (
            <span className="pane-row pane-edit" data-new-project>
              <InlineEdit value="" label="Project name" placeholder="Project name" editing onSave={app.createProject} onCancel={() => app.createProject(null)} />
            </span>
          )}
          {projects.map((e) => (
            <ProjectRow key={e.key} entry={e} current={current} live={live} blocked={blocked} />
          ))}
          {allChatEntries.length > 0 && (
            <>
              <div className="side-head">
                <span className="side-title">{origin === "all" ? "Chats" : `Chats · ${ORIGIN_LABEL[origin]}`}</span>
                <Menu
                  label="Show chats from"
                  icon="sliders"
                  items={[{ label: "All", checked: origin === "all", onSelect: () => setOrigin("all") }, ...origins.map((o, i) => ({ label: ORIGIN_LABEL[o], checked: origin === o, section: i === 0 ? "Started by" : undefined, onSelect: () => setOrigin(o) }))]}
                />
              </div>
              {origin !== "all" && chats.length === 0 && <PaneEmpty>No chats from {ORIGIN_LABEL[origin]}</PaneEmpty>}
              {(allChats ? chats : chats.slice(0, CHATS)).map((e) => (
                <SessionRow key={e.key} session={e.sessions[0]!} child={false} current={current} blocked={blocked.has(e.sessions[0]!.id)} />
              ))}
              {chats.length > CHATS && !allChats && (
                <button type="button" className="pane-row side-all" onClick={() => setAllChats(true)}>
                  All chats
                </button>
              )}
            </>
          )}
        </div>
      )}
      <div className="rail-group rail-foot">
        {entry("settings", "Settings", "settings", { href: update.offered ? "#/settings/about" : "#/settings", active: at === "settings", dot: update.offered ? "unread" : undefined })}
        {week !== null && (
          <a className="rail-btn" href="#/settings/usage" aria-label={`Usage this week: ${Math.round(week * 100)}%`} title={`Usage this week: ${Math.round(week * 100)}%`} data-rail="usage" data-warn={week >= 0.8 || undefined}>
            <UsageRing ratio={week} />
            {open && <span className="side-label">Usage</span>}
          </a>
        )}
      </div>
    </nav>
  );
}
