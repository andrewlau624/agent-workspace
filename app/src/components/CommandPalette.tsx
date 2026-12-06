import { useEffect, useMemo, useRef, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { baseName, KIND_LABEL, recentFolders, STATE_LABEL, type Route } from "../lib/model";
import { Icon, type IconName } from "./ui";

interface Command {
  id: string;
  label: string;
  hint: string;
  icon: IconName;
  run: () => void;
}

const TABS: [Route, string, IconName, string][] = [
  [{ view: "work" }, "Go to Work", "list", "g w"],
  [{ view: "inbox" }, "Go to Inbox", "inbox", "g i"],
  [{ view: "skills" }, "Go to Skills", "activity", "g s"],
  [{ view: "brag" }, "Go to Brag sheet", "award", "g b"],
  [{ view: "workflows" }, "Go to Workflows", "clock", "g f"],
];
const MAX_RESULTS = 12;

export function CommandPalette({ onClose }: { onClose: () => void }) {
  const app = useApp();
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const listRef = useRef<HTMLUListElement>(null);

  const commands = useMemo<Command[]>(() => {
    const out: Command[] = [
      { id: "new", label: "New session…", hint: "c · open a folder", icon: "plus", run: () => app.startSession() },
      ...recentFolders(app.sessions).map((path) => ({ id: `new:${path}`, label: `New session in ${baseName(path)}`, hint: path, icon: "plus" as const, run: () => void app.startSessionIn(path) })),
      { id: "new-opencode", label: "New OpenCode session…", hint: "open a folder", icon: "plus", run: () => app.startSession(undefined, "opencode") },
      ...TABS.map(([route, label, icon, hint]) => ({ id: label, label, hint, icon, run: () => app.go(route) })),
      { id: "sync", label: "Sync GitHub now", hint: "", icon: "refresh", run: () => void api.githubSync().catch((e) => app.fail(String(e))) },
    ];
    for (const i of app.openInbox) out.push({ id: `in:${i.id}`, label: i.title, hint: KIND_LABEL[i.kind], icon: "inbox", run: () => app.go({ view: "inbox" }) });
    for (const e of app.entries) out.push({ id: e.key, label: e.title, hint: `${STATE_LABEL[e.state]} · ${e.sub}`, icon: e.item ? (e.item.kind === "pr" ? "pr" : "issue") : "chat", run: () => app.go(e.route) });
    return out;
  }, [app]);

  const results = useMemo(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    return commands.filter((c) => words.every((w) => `${c.label} ${c.hint}`.toLowerCase().includes(w))).slice(0, MAX_RESULTS);
  }, [commands, query]);
  const active = Math.min(index, Math.max(results.length - 1, 0));

  useEffect(() => {
    listRef.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [active]);

  const choose = (c: Command | undefined) => {
    if (!c) return;
    onClose();
    c.run();
  };

  return (
    <div className="scrim scrim-top" data-modal onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="palette" role="dialog" aria-modal="true" aria-label="Command palette">
        <div className="palette-input-row">
          <Icon name="search" />
          <input
            className="palette-input"
            autoFocus
            placeholder="Jump to a session, tab or action"
            aria-label="Search commands"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setIndex(0);
            }}
            onKeyDown={(e) => {
              if (e.key === "ArrowDown" || (e.ctrlKey && e.key === "n")) (e.preventDefault(), setIndex(Math.min(active + 1, results.length - 1)));
              else if (e.key === "ArrowUp" || (e.ctrlKey && e.key === "p")) (e.preventDefault(), setIndex(Math.max(active - 1, 0)));
              else if (e.key === "Enter") (e.preventDefault(), choose(results[active]));
              else if (e.key === "Escape") (e.preventDefault(), onClose());
            }}
          />
        </div>
        <ul className="palette-list" role="listbox" ref={listRef}>
          {results.map((c, i) => (
            <li key={c.id} role="option" aria-selected={i === active} className="palette-item" onMouseMove={() => setIndex(i)} onMouseDown={(e) => (e.preventDefault(), choose(c))}>
              <Icon name={c.icon} size={14} />
              <span className="palette-label">{c.label}</span>
              <span className="palette-hint">{c.hint}</span>
            </li>
          ))}
          {results.length === 0 && <li className="palette-none">Nothing matches “{query}”</li>}
        </ul>
      </div>
    </div>
  );
}
