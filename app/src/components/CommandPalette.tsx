import { useEffect, useMemo, useRef, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { baseName, entryOf, KIND_LABEL, recentFolders, type Route } from "../lib/model";
import { toggleTheme } from "../lib/theme";
import { BRAG_SHORTCUTS } from "../views/BragView";
import { INBOX_SHORTCUTS } from "../views/InboxView";
import { LEARNINGS_SHORTCUTS } from "../views/LearningsView";
import { CANVAS_SHORTCUTS } from "../views/project/Canvas";
import { SESSION_SHORTCUTS } from "../views/SessionView";
import { SKILLS_SHORTCUTS } from "../views/SkillsView";
import { WORKFLOWS_SHORTCUTS } from "../views/WorkflowsView";
import { WORK_SHORTCUTS } from "../views/WorkView";
import { Icon, type IconName } from "./ui";

interface Command {
  id: string;
  label: string;
  /** The key that does the same, or what kind of thing the row is. */
  hint?: string;
  /** A tooltip, e.g. a full path. */
  title?: string;
  icon: IconName;
  /** Absent on a row that only documents a shortcut. */
  run?: () => void;
  /** Stays open after running (the row changes what the palette lists). */
  stay?: boolean;
}

const TABS: [Route, string, IconName, string][] = [
  [{ view: "work" }, "Go to Work", "board", "g w"],
  [{ view: "inbox" }, "Go to Inbox", "inbox", "g i"],
  [{ view: "skills" }, "Go to Skills", "activity", "g s"],
  [{ view: "brag" }, "Go to Brag sheet", "award", "g b"],
  [{ view: "workflows" }, "Go to Workflows", "clock", "g f"],
  [{ view: "learnings" }, "Go to Learnings", "book", "g l"],
  [{ view: "archived" }, "Go to Archived", "archive", "g a"],
];
/** Every key the app answers to. This list is the only place they are written down. */
const SHORTCUTS: [string, { keys: string; label: string }[]][] = [
  ["Anywhere", [{ keys: "⌘K", label: "Search and commands" }, { keys: "⌘B", label: "Show or hide the sidebar" }, { keys: "c", label: "New session" }, ...TABS.map(([, label, , keys]) => ({ keys, label }))]],
  ["Work", WORK_SHORTCUTS],
  ["Session", SESSION_SHORTCUTS],
  ["Canvas", CANVAS_SHORTCUTS],
  ["Inbox", INBOX_SHORTCUTS],
  ["Skills", SKILLS_SHORTCUTS],
  ["Brag sheet", BRAG_SHORTCUTS],
  ["Workflows", WORKFLOWS_SHORTCUTS],
  ["Learnings", LEARNINGS_SHORTCUTS],
];
const MAX_RESULTS = 12;

export function CommandPalette({ onClose }: { onClose: () => void }) {
  const app = useApp();
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const [keys, setKeys] = useState(false);
  const listRef = useRef<HTMLUListElement>(null);

  const commands = useMemo<Command[]>(() => {
    if (keys) return SHORTCUTS.flatMap(([where, list]) => list.map((s) => ({ id: `${where}:${s.keys}:${s.label}`, label: `${where}: ${s.label}`, hint: s.keys, icon: "chevron-right" as const })));
    const open = entryOf(app.entries, app.route);
    const out: Command[] = [
      { id: "new", label: "New session…", hint: "c", icon: "plus", run: () => app.startSession() },
      ...recentFolders(app.sessions).map((path) => ({ id: `new:${path}`, label: `New session in ${baseName(path)}`, title: path, icon: "folder" as const, run: () => void app.startSessionIn(path) })),
      { id: "new-opencode", label: "New OpenCode session…", icon: "plus", run: () => app.startSession(undefined, "opencode") },
      ...TABS.map(([route, label, icon, hint]) => ({ id: label, label, hint, icon, run: () => app.go(route) })),
      ...(open
        ? [
            { id: "archive", label: `Archive ${open.title}`, icon: "archive" as const, run: () => app.archive(open) },
            { id: "unrecent", label: `Remove ${open.title} from recents`, icon: "x" as const, run: () => app.hideRecent(open) },
          ]
        : []),
      { id: "sync", label: "Sync GitHub", icon: "refresh", run: () => void api.githubSync().catch((e) => app.fail(String(e))) },
      { id: "theme", label: "Switch theme", icon: "theme", run: toggleTheme },
      { id: "sidebar", label: "Show or hide the sidebar", hint: "⌘B", icon: "sidebar", run: app.toggleSidebar },
      { id: "keys", label: "Keyboard shortcuts", icon: "help", stay: true, run: () => (setKeys(true), setQuery(""), setIndex(0)) },
    ];
    for (const i of app.openInbox) out.push({ id: `in:${i.id}`, label: i.title, hint: KIND_LABEL[i.kind], icon: "inbox", run: () => app.go({ view: "inbox" }) });
    for (const e of app.entries) out.push({ id: e.key, label: e.title, title: e.placeFull, icon: e.item ? "layout" : "chat", run: () => app.go(e.route) });
    return out;
  }, [app, keys]);

  const results = useMemo(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    const hits = commands.filter((c) => words.every((w) => `${c.label} ${c.hint ?? ""}`.toLowerCase().includes(w)));
    return keys ? hits : hits.slice(0, MAX_RESULTS);
  }, [commands, query, keys]);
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
      <div className="palette" role="dialog" aria-modal="true" aria-label="Search">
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
              else if (e.key === "Escape") (e.preventDefault(), keys ? setKeys(false) : onClose());
            }}
          />
        </div>
        <ul className="palette-list" role="listbox" ref={listRef}>
          {results.map((c, i) => (
            <li key={c.id} role="option" aria-selected={i === active} className="palette-item" title={c.title} onMouseMove={() => setIndex(i)} onMouseDown={(e) => (e.preventDefault(), choose(c))}>
              <Icon name={c.icon} size={14} />
              <span className="palette-label">{c.label}</span>
              {c.hint && <span className="palette-hint">{c.hint}</span>}
            </li>
          ))}
          {results.length === 0 && <li className="palette-none">No results</li>}
        </ul>
      </div>
    </div>
  );
}
