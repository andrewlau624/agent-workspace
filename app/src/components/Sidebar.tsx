import { useEffect, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { useQuery, useStored } from "../lib/hooks";
import { routeHash, sessionMark, sessionRoute, sessionTitle, worstMark, type Entry, type Prompts } from "../lib/model";
import type { LiveEvent, Session } from "../types";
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
  ["workflows", "Automations", "clock"],
  ["learnings", "Learnings", "book"],
  ["archived", "Archived", "archive"],
];
/** Sessions listed under one project before the rest is left to its dashboard. */
const PER_PROJECT = 6;
const LOOSE = 30;

/** What a running session is doing, said in two words, from its live events. `undefined`: this batch says nothing new. */
const TOOL_PHRASE: [RegExp, string][] = [
  [/^(Bash|BashOutput|KillShell)$/, "Running a command"],
  [/^(Read|NotebookRead)$/, "Reading"],
  [/^(Edit|MultiEdit|Write|NotebookEdit)$/, "Editing"],
  [/^(Grep|Glob|LS|ToolSearch)$/, "Searching"],
  [/^(WebFetch|WebSearch)$/, "Browsing"],
  [/^(Agent|Task)$/, "Running a subagent"],
  [/^TodoWrite$/, "Planning"],
];
function phraseOf(batch: LiveEvent[]): string | null | undefined {
  for (let i = batch.length - 1; i >= 0; i--) {
    const e = batch[i]!;
    if (e.kind === "turn_result") return null;
    if (e.kind === "status" && e.status === "compacting") return "Compacting";
    if (e.kind === "api_retry") return "Retrying";
    if (e.kind === "tool_progress" && e.description) return e.description;
    if (e.kind === "block_start") return e.block === "thinking" ? "Thinking" : e.block === "text" ? "Writing" : (TOOL_PHRASE.find(([test]) => test.test(e.tool_name ?? ""))?.[1] ?? "Working");
  }
  return undefined;
}
/** The live phrase of every running session, by id. Follows only the sessions that are running. */
function useLivePhrases(ids: string[]): Record<string, string> {
  const [phrases, setPhrases] = useState<Record<string, string>>({});
  const key = ids.join(" ");
  useEffect(() => {
    const offs = (key ? key.split(" ") : []).map((id) =>
      api.sessionLiveFollow(id, (batch) => {
        const phrase = phraseOf(batch);
        if (phrase === undefined) return;
        setPhrases((now) => {
          if ((now[id] ?? null) === phrase) return now;
          const next = { ...now };
          if (phrase) next[id] = phrase;
          else delete next[id];
          return next;
        });
      }),
    );
    return () => offs.forEach((off) => off());
  }, [key]);
  return phrases;
}

/** The one quiet phrase under a title: why it wants you, what it is doing, or that it finished. Nothing when there is nothing to say. */
function phraseFor(entry: Entry, live: Record<string, string>): string {
  if (entry.mark === "needs") return entry.waiting[0]?.title ?? "Waiting on you";
  if (entry.mark === "failed") return "Failed";
  if (entry.mark === "running") return entry.sessions.map((s) => live[s.id]).find(Boolean) ?? "Running";
  return entry.mark === "unseen" ? "Finished" : "";
}

/** One row: the state mark, the title, at most one quiet phrase. A project row heads its sessions and folds them. */
function Row({ entry, active, phrase, folded, onFold }: { entry: Entry; active: boolean; phrase: string; /** Project rows only. */ folded?: boolean; onFold?: () => void }) {
  const app = useApp();
  const [renaming, setRenaming] = useState(false);
  const [over, setOver] = useState(false);
  const { item } = entry;
  const session = item ? undefined : entry.sessions[0];
  const projects = session ? app.items.filter((i) => i.status === "open" && i.id !== session.work_item_id && app.entries.some((e) => e.item?.id === i.id && e.group !== "pickup")).slice(0, 5) : [];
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
      className={`recent-row ${item ? "recent-project" : ""}`}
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
              const dropped = app.entries.find((x) => x.key === e.dataTransfer.getData(DRAG)) ?? app.sessions.map((s) => ({ item: null, sessions: [s] })).find((x) => `session:${x.sessions[0]!.id}` === e.dataTransfer.getData(DRAG));
              if (dropped && !dropped.item && dropped.sessions[0]) app.moveSession(dropped.sessions[0], item.id);
            }
          : undefined
      }
    >
      {onFold ? (
        <button type="button" className="recent-fold" aria-label={folded ? `Show the sessions of ${entry.title}` : `Hide the sessions of ${entry.title}`} aria-expanded={!folded} onClick={(e) => (e.preventDefault(), e.stopPropagation(), onFold())}>
          <Icon name={folded ? "chevron-right" : "chevron-down"} size={12} />
        </button>
      ) : (
        <StateMark mark={entry.mark} space />
      )}
      <span className="recent-main">
        <span className="recent-title">{entry.title}</span>
        {phrase && <span className="recent-phrase">{phrase}</span>}
      </span>
      {onFold && <StateMark mark={entry.mark} />}
      <Menu
        items={[
          item && { label: "New chat", icon: "plus", onSelect: () => app.newChat(item.id) },
          { label: "Rename", icon: "edit", onSelect: () => setRenaming(true) },
          item?.url && { label: "Open on GitHub", icon: "external", onSelect: () => window.open(item.url!, "_blank", "noreferrer") },
          { label: "Archive", icon: "archive", onSelect: () => app.archive(entry) },
          session?.work_item_id && { label: "Move out of project", icon: "move", onSelect: () => app.moveSession(session, null) },
          ...projects.map((p, n) => ({ label: p.title, icon: "layout" as const, section: n === 0 ? "Move to" : undefined, onSelect: () => app.moveSession(session!, p.id) })),
        ]}
      />
    </a>
  );
}

/** A session of a project as a row of its own: the same shape the board gives a loose chat. */
function sessionEntry(s: Session, parent: Entry, prompts: Prompts): Entry {
  const waiting = parent.waiting.filter((i) => i.session_id === s.id);
  const mark = sessionMark(s, waiting.length > 0);
  return { key: `session:${s.id}`, route: sessionRoute(s), title: sessionTitle(s, prompts), place: "", placeFull: "", mark, group: null, done: false, updated_at: s.updated_at, item: null, sessions: [s], waiting };
}

export function Sidebar() {
  const app = useApp();
  const [more, setMore] = useStored("cockpit.more", false);
  const learnings = useQuery(() => api.learnList(), []);
  const view = app.route.view;
  const current = routeHash(app.route);
  const [folded, setFolded] = useStored<string[]>("cockpit.side.folded", []);
  const fold = (key: string) => setFolded((now) => (now.includes(key) ? now.filter((k) => k !== key) : [...now, key]));
  const live = useLivePhrases(app.sessions.filter((s) => s.state === "working").map((s) => s.id));

  // Needs you first: every session blocked on the user (a project with nothing but news from GitHub stands for itself).
  // Then each project with its sessions under it, then the chats that belong to none. A row is listed once.
  const projects = app.recent.filter((e) => e.item);
  const rows = new Map(projects.map((p) => [p.key, p.sessions.map((s) => sessionEntry(s, p, app.prompts)).sort((a, b) => b.updated_at.localeCompare(a.updated_at))]));
  const loose = app.recent.filter((e) => !e.item);
  const needs = [...projects.flatMap((p) => { const own = rows.get(p.key)!.filter((r) => r.mark === "needs"); return own.length || p.mark !== "needs" ? own : [p]; }), ...loose.filter((e) => e.mark === "needs")];
  const asked = new Set(needs.map((e) => e.key));
  const row = (e: Entry, extra?: { folded: boolean; onFold: () => void }) => <Row key={e.key} entry={e} active={routeHash(e.route) === current} phrase={extra && !extra.folded ? "" : phraseFor(e, live)} {...extra} />;
  const chats = loose.filter((e) => !asked.has(e.key)).slice(0, LOOSE);
  // Something in the page waits for the user: the accent dot, never a number.
  const waits = (v: Tab) => (v === "inbox" ? app.openInbox.length > 0 : v === "learnings" && (learnings.data?.waiting.length ?? 0) > 0);
  const link = ([v, label, icon]: [Tab, string, IconName]) => (
    <a key={v} className="nav-row" href={`#/${v}`} aria-current={view === v ? "page" : undefined}>
      <Icon name={icon} />
      <span className="nav-label">{label}</span>
      {waits(v) && <StateMark mark="needs" />}
    </a>
  );
  // Closed, "More" still shows the page you are on and anything in it that waits for you.
  const shownMore = MORE.filter(([v]) => more || v === view || waits(v));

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
      <div className="side-recent">
        {needs.length > 0 && (
          <section className="side-group" aria-label="Needs you">
            <h2 className="label side-label">Needs you</h2>
            {needs.map((e) => row(e))}
          </section>
        )}
        {(projects.length > 0 || app.namingProject) && (
          <section className="side-group" aria-label="Projects">
            <h2 className="label side-label">Projects</h2>
            {app.namingProject && (
              <span className="recent-row recent-edit">
                <InlineEdit value="" label="Project name" placeholder="Project name" editing onSave={app.createProject} onCancel={() => app.createProject(null)} />
              </span>
            )}
            {projects.map((p) => {
              const own = rows.get(p.key)!.filter((r) => !asked.has(r.key));
              const closed = folded.includes(p.key);
              const shown = own.slice(0, PER_PROJECT);
              // What is listed under "Needs you" is not said again here: the project keeps the mark of what is left.
              const rest = own.length < rows.get(p.key)!.length ? worstMark([...own.map((r) => r.mark), p.item!.changed_since_seen ? "unseen" : "ready"]) : p.mark;
              return (
                <div key={p.key} className="side-group">
                  {/* Open, a project leaves a mark to the session that carries it; it keeps the mark of its own news. */}
                  {row({ ...p, mark: asked.has(p.key) || (!closed && shown.some((r) => r.mark === rest)) ? "ready" : rest }, own.length > 0 ? { folded: closed, onFold: () => fold(p.key) } : undefined)}
                  {!closed && shown.map((e) => row(e))}
                </div>
              );
            })}
          </section>
        )}
        {chats.length > 0 && (
          <section className="side-group" aria-label="Chats">
            <button type="button" className="label side-label side-fold" aria-expanded={!folded.includes("chats")} onClick={() => fold("chats")}>
              Chats
              <Icon name={folded.includes("chats") ? "chevron-right" : "chevron-down"} size={11} />
            </button>
            {!folded.includes("chats") && chats.map((e) => row(e))}
          </section>
        )}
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
