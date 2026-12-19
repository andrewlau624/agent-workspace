import { useEffect, useMemo, useRef, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { useFocusTrap } from "../lib/hooks";
import { openTarget } from "../lib/nav";
import type { SearchHit } from "../types";
import { atWork, baseName, entryOf, RAIL, recentFolders, sessionRoute, sessionTitle, type Route } from "../lib/model";
import { RAIL_META } from "./shell/Rail";
import { currentTheme, toggleTheme } from "../lib/theme";
import { BRAG_SHORTCUTS } from "../views/BragView";
import { LEARNINGS_SHORTCUTS } from "../views/LearningsView";
import { PROJECT_SHORTCUTS } from "../views/project/ProjectView";
import { SESSION_SHORTCUTS } from "../views/SessionView";
import { SKILLS_SHORTCUTS } from "../views/SkillsView";
import { WORKFLOWS_SHORTCUTS } from "../views/WorkflowsView";
import { Icon, type IconName } from "./ui";

interface Command {
  id: string;
  label: string;
  /** The key that does the same, or what kind of thing the row is. */
  hint?: string;
  /** A tooltip, e.g. a full path. */
  title?: string;
  icon: IconName;
  /** Search results: the words around the match. */
  snippet?: string;
  /** A heading drawn above the first row of each group. */
  group?: string;
  /** Absent on a row that only documents a shortcut. */
  run?: () => void;
  /** Stays open after running (the row changes what the palette lists). */
  stay?: boolean;
}

/** A search hit's group: a pull request is a work item that is not a project, so it is told apart by its row's kind. */
type HitGroup = SearchHit["kind"] | "pr";
const HIT_GROUPS: [HitGroup, string, IconName][] = [
  ["project", "Projects", "layout"],
  ["pr", "Pull requests", "pr"],
  ["session", "Chats", "chat"],
  ["artifact", "Notes", "file"],
  ["resource", "Resources", "link"],
];
const TABS: [Route, string, IconName, string][] = [
  [{ view: "home" }, "Go to Home", "home", "g h"],
  [{ view: "work" }, "Go to Work", "layout", "g w"],
  [{ view: "agents" }, "Go to Agents", "bot", ""],
  [{ view: "automations" }, "Go to Automations", "repeat", "g f"],
  [{ view: "skills" }, "Go to Skills", "activity", "g s"],
  [{ view: "learnings" }, "Go to Learnings", "book", "g l"],
  [{ view: "activity" }, "Go to Activity", "award", "g a"],
  [{ view: "done" }, "Go to Archive", "archive", "g d"],
  [{ view: "settings" }, "Go to Settings", "settings", "g ,"],
];
/** Every key the app answers to. This list is the only place they are written down. */
const SHORTCUTS: [string, { keys: string; label: string }[]][] = [
  [
    "Anywhere",
    [
      { keys: "⌘K / ⌘F", label: "Search and commands" },
      { keys: "⌘N", label: "New chat" },
      { keys: "⌘⇧N", label: "New project" },
      { keys: "⌘O", label: "New chat in a folder" },
      { keys: "⌘T", label: "New chat in the project on screen" },
      { keys: "⌘W", label: "Close what is open, back to Home" },
      { keys: "⌘[ / ⌘]", label: "Back, forward" },
      { keys: "⌘B", label: "Show or hide the list" },
      { keys: "⌘⇧I", label: "Go to what needs you" },
      { keys: "⌥⌘↓ / ⌥⌘↑", label: "Next, previous place that needs you" },
      ...RAIL.map((item, n) => ({ keys: `⌘${n + 1}`, label: RAIL_META[item].label })),
      { keys: "↑ / ↓", label: "Move through the list (with the list focused)" },
      { keys: "⌘,", label: "Settings" },
      { keys: "?", label: "Keyboard shortcuts" },
      ...TABS.filter(([, , , keys]) => keys).map(([, label, , keys]) => ({ keys, label })),
    ],
  ],
  ["Project", PROJECT_SHORTCUTS],
  ["Session", SESSION_SHORTCUTS],
  ["Skills", SKILLS_SHORTCUTS],
  ["Activity", BRAG_SHORTCUTS],
  ["Automations", WORKFLOWS_SHORTCUTS],
  ["Learnings", LEARNINGS_SHORTCUTS],
];
const MAX_RESULTS = 40;
/** A command a view carries out itself (close the tab, show terminals): the palette only asks. */
export const viewCommand = (name: string) => window.dispatchEvent(new CustomEvent("cockpit:command", { detail: name }));

export function CommandPalette({ mode, onClose }: { mode: "search" | "keys"; onClose: () => void }) {
  const app = useApp();
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const [keys, setKeys] = useState(mode === "keys");
  const listRef = useRef<HTMLUListElement>(null);
  const root = useRef<HTMLDivElement>(null);
  useFocusTrap(root);

  const typed = query.trim().length > 0;
  // What was typed is looked up in everything the app keeps: titles, first messages, notes, resources.
  const [hits, setHits] = useState<SearchHit[] | null>(null);
  useEffect(() => {
    const q = query.trim();
    if (keys || q.length < 2) return setHits(null);
    let live = true;
    const timer = setTimeout(() => void api.search(q).then((found) => live && setHits(found), () => live && setHits(null)), 120);
    return () => ((live = false), clearTimeout(timer));
  }, [query, keys]);
  const commands = useMemo<Command[]>(() => {
    if (keys) return SHORTCUTS.flatMap(([where, list]) => list.map((s, n) => ({ id: `${where}:${s.keys}:${s.label}`, label: s.label, hint: s.keys, icon: "chevron-right" as const, group: n === 0 ? where : undefined })));
    const open = entryOf(app.entries, app.route);
    const sessionId = app.route.view === "session" ? app.route.id : undefined;
    const session = app.sessions.find((s) => s.id === sessionId);
    const projectId = app.route.view === "item" ? app.route.id : session?.work_item_id;
    const project = projectId ? app.items.find((i) => i.id === projectId) : undefined;
    const here: Command[] = [
      session && atWork(session) && { id: "stop", label: "Stop the run", hint: "⌘.", icon: "stop" as const, run: () => void api.sessionInterrupt(session.id).catch(app.fail) },
      session && { id: "panel", label: "Show or hide the panel", icon: "panel" as const, run: () => viewCommand("panel") },
      session && { id: "terminals", label: "Show or hide terminals", hint: "⌘J", icon: "terminal" as const, run: () => viewCommand("terminals") },
      session && { id: "notes", label: "Show or hide notes", icon: "file" as const, run: () => viewCommand("artifacts") },
      session && { id: "inspector", label: "Show or hide the inspector", icon: "gauge" as const, run: () => viewCommand("inspector") },
      project && { id: "new-here", label: `New chat in ${project.title}`, hint: "⌘T", icon: "plus" as const, run: () => app.newChat(project.id) },
      project && { id: "overview", label: `Open the overview of ${project.title}`, icon: "layout" as const, run: () => app.go({ view: "item", id: project.id }) },
      session && { id: "archive", label: `Archive ${sessionTitle(session, app.prompts)}`, icon: "archive" as const, run: () => app.archive({ key: `session:${session.id}`, route: sessionRoute(session), item: null, sessions: [session] }) },
      open?.item && { id: "archive-project", label: `Archive ${open.title}`, icon: "archive" as const, run: () => app.archive(open) },
    ].filter(Boolean) as Command[];
    const general: Command[] = [
      { id: "new", label: "New chat", hint: "⌘N", icon: "chat", run: () => app.newChat() },
      { id: "open", label: "New chat in a folder…", hint: "⌘O", icon: "folder", run: app.openFolder },
      { id: "new-project", label: "New project", hint: "⌘⇧N", icon: "layout", run: app.newProject },
      { id: "needs-you", label: "Go to what needs you", hint: "⌘⇧I", icon: "bell", run: () => app.goNeedsYou("top") },
      { id: "needs-you-next", label: "Next place that needs you", hint: "⌥⌘↓", icon: "arrow-down", run: () => app.goNeedsYou("next") },
      { id: "needs-you-previous", label: "Previous place that needs you", hint: "⌥⌘↑", icon: "arrow-up", run: () => app.goNeedsYou("previous") },
      ...here,
      { id: "keys", label: "Keyboard shortcuts", hint: "?", icon: "help", stay: true, run: () => (setKeys(true), setQuery(""), setIndex(0)) },
      // No "g h" legends on these rows: sequences are listed under Keyboard shortcuts only.
      ...TABS.map(([route, label, icon]) => ({ id: label, label, icon, run: () => app.go(route) })),
      { id: "theme", label: currentTheme() === "dark" ? "Switch to light" : "Switch to dark", icon: "theme", run: toggleTheme },
      { id: "sidebar", label: "Show or hide the list", hint: "⌘B", icon: "sidebar", run: app.toggleSidebar },
    ];
    if (!typed) return general;
    // Once something is typed, your work comes first and commands after.
    const work: Command[] = [];
    for (const i of app.openInbox) work.push({ id: `in:${i.id}`, label: i.title, hint: "Needs you", icon: "inbox", run: () => { const s = app.sessions.find((x) => x.id === i.session_id); app.go(s ? sessionRoute(s) : { view: "home" }); } });
    for (const e of app.entries) work.push({ id: e.key, label: e.title, hint: e.item ? "Project" : e.place, title: e.placeFull, icon: e.item ? "layout" : "chat", run: () => app.go(e.route) });
    for (const s of app.sessions) if (s.work_item_id) work.push({ id: `s:${s.id}`, label: sessionTitle(s, app.prompts), hint: app.items.find((i) => i.id === s.work_item_id)?.title, icon: "chat", run: () => app.go(sessionRoute(s)) });
    const folders: Command[] = recentFolders(app.sessions).map((path) => ({ id: `new:${path}`, label: `New chat in ${baseName(path)}`, title: path, icon: "folder" as const, run: () => app.go({ view: "home", folder: path }) }));
    return [...work, ...general, ...folders];
  }, [app, keys, typed]);

  const results = useMemo(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    const local = commands.filter((c) => words.every((w) => `${c.label} ${c.hint ?? ""} ${c.title ?? ""}`.toLowerCase().includes(w)));
    if (keys) return local;
    if (!hits) return local.slice(0, MAX_RESULTS);
    // Grouped by what they are; what needs you and the commands follow.
    const found: Command[] = [];
    for (const [kind, heading, icon] of HIT_GROUPS) {
      const of = hits.filter((h) => (h.kind === "project" && app.items.find((i) => i.id === h.id)?.kind === "pr" ? "pr" : h.kind) === kind).slice(0, 6);
      of.forEach((h, n) => found.push({ id: `hit:${h.kind}:${h.id}`, label: h.title, snippet: h.snippet?.replace(/[#*`>]+/g, "").replace(/\s+/g, " ").trim() || undefined, hint: h.archived ? "Archived" : undefined, icon, group: n === 0 ? heading : undefined, run: () => openTarget(app, h.target) }));
    }
    const rest = local.filter((c) => !/^(session:|item:|s:)/.test(c.id) || found.length === 0).slice(0, 8);
    // What needs you leads the rest under its own heading; the commands follow under theirs.
    if (found.length) {
      const first = (own: (c: Command) => boolean, group: string) => {
        const at = rest.findIndex(own);
        if (at >= 0) rest[at] = { ...rest[at]!, group };
      };
      first((c) => c.id.startsWith("in:"), "Needs you");
      first((c) => !c.id.startsWith("in:"), "Commands");
    }
    return [...found, ...rest];
  }, [commands, query, keys, hits, app]);
  const active = Math.min(index, Math.max(results.length - 1, 0));

  useEffect(() => {
    listRef.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [active]);

  const choose = (c: Command | undefined) => {
    if (!c?.run) return;
    if (!c.stay) onClose();
    c.run();
  };

  return (
    <div className="scrim scrim-top" data-modal onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="palette" role="dialog" aria-modal="true" aria-label="Search" ref={root}>
        <div className="palette-input-row">
          <Icon name="search" />
          <input
            className="palette-input"
            autoFocus
            placeholder={keys ? "Keyboard shortcuts" : "Search"}
            aria-label="Search"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setIndex(0);
            }}
            onKeyDown={(e) => {
              if (e.key === "ArrowDown" || (e.ctrlKey && e.key === "n")) (e.preventDefault(), setIndex(Math.min(active + 1, results.length - 1)));
              else if (e.key === "ArrowUp" || (e.ctrlKey && e.key === "p")) (e.preventDefault(), setIndex(Math.max(active - 1, 0)));
              else if (e.key === "Enter") (e.preventDefault(), choose(results[active]));
              else if (e.key === "Escape") (e.preventDefault(), e.stopPropagation(), keys && mode !== "keys" ? setKeys(false) : onClose());
            }}
          />
        </div>
        <ul className="palette-list" role="listbox" ref={listRef}>
          {results.flatMap((c, i) => [
            c.group && (
              <li key={`g:${c.id}`} role="presentation" className="palette-group">
                {c.group}
              </li>
            ),
            <li key={c.id} role={keys ? "presentation" : "option"} aria-selected={i === active && !keys} className="palette-item" data-static={keys || undefined} title={c.title} onMouseMove={() => setIndex(i)} onMouseDown={(e) => (e.preventDefault(), choose(c))}>
              {!keys && <Icon name={c.icon} />}
              <span className="palette-label">{c.label}</span>
              {c.snippet && <span className="palette-snippet">{c.snippet}</span>}
              {c.hint && <span className="palette-hint">{c.hint}</span>}
            </li>,
          ])}
          {results.length === 0 && <li className="palette-none">No results</li>}
        </ul>
      </div>
    </div>
  );
}
