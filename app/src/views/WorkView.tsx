import { useEffect, useRef, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Chip, Icon, Live, Menu, Page } from "../components/ui";
import { useAction, useKeys, useQuery } from "../lib/hooks";
import { GROUPS, KIND_LABEL, type Entry } from "../lib/model";
import type { Workspace } from "../types";

export const WORK_SHORTCUTS = [
  { keys: "j / k", label: "Next or previous card" },
  { keys: "↵", label: "Open the card" },
];

/** A card says what the work is, and at most where it lives and why it wants you. */
function Card({ entry, selected, worktree, onWorktreeChange }: { entry: Entry; selected: boolean; worktree: Workspace | undefined; onWorktreeChange: () => void }) {
  const app = useApp();
  const [act] = useAction(app.fail);
  const { item, sessions } = entry;
  const session = sessions[0];
  const waiting = entry.waiting[0];
  const settled = sessions.every((s) => s.state === "done" || s.state === "failed");
  return (
    <li className="card" role="option" aria-selected={selected} tabIndex={0} onClick={() => app.go(entry.route)} onKeyDown={(e) => e.key === "Enter" && e.target === e.currentTarget && app.go(entry.route)}>
      <span className="card-title">
        {entry.state === "working" && <Live />}
        {entry.title}
      </span>
      <span className="card-chips">
        {entry.place && (
          <Chip icon={item ? (item.kind === "pr" ? "pr" : item.kind === "issue" ? "issue" : "layout") : "folder"} title={entry.placeFull}>
            {entry.place}
            {item?.number ? ` #${item.number}` : ""}
          </Chip>
        )}
        {waiting ? <Chip tone="accent">{KIND_LABEL[waiting.kind]}</Chip> : entry.state === "failed" ? <Chip>Failed</Chip> : null}
      </span>
      <Menu
        items={[
          item && item.status === "open" && { label: "New session", icon: "plus", onSelect: () => app.startSession(item.id) },
          item?.url && { label: "Open on GitHub", icon: "external", onSelect: () => window.open(item.url!, "_blank", "noreferrer") },
          item && item.status === "open" && !worktree && { label: "Create worktree", icon: "fork", onSelect: () => act(async () => (await api.workItemCreateWorktree({ work_item_id: item.id, repo_path: item.repo ? null : (session?.cwd ?? null), branch: null }), onWorktreeChange())) },
          item && worktree && item.status !== "open" && settled && { label: "Remove worktree", icon: "trash", danger: true, title: worktree.path ?? undefined, onSelect: () => act(async () => (await api.workspaceRemove(worktree.id, false), onWorktreeChange())) },
          !item && session && { label: "Make it a project", icon: "layout", onSelect: () => app.promote(session) },
          !item && session && { label: "Fork", icon: "fork", onSelect: () => app.fork(session) },
          { label: "Archive", icon: "archive", onSelect: () => app.archive(entry) },
        ]}
      />
    </li>
  );
}

export function WorkView() {
  const app = useApp();
  const workspaces = useQuery(() => api.workspacesList(), []);
  const lanes = GROUPS.map((g) => ({ ...g, entries: app.entries.filter((e) => e.group === g.key) }));
  const order = lanes.flatMap((l) => l.entries);
  // Nothing is selected until the keyboard is used.
  const [selected, setSelected] = useState(-1);
  const move = (d: number) => setSelected((i) => Math.max(0, Math.min(order.length - 1, i + d)));
  useKeys({ j: () => move(1), k: () => move(-1), ArrowDown: () => move(1), ArrowUp: () => move(-1), Enter: order[selected] ? () => app.go(order[selected]!.route) : undefined });
  const board = useRef<HTMLDivElement>(null);
  useEffect(() => {
    board.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [selected]);

  return (
    <Page title="Work" wide>
      <div className="board" ref={board}>
        {lanes.map((lane) => (
          <section key={lane.key} className="lane" data-lane={lane.key} aria-label={lane.label}>
            <h2 className="lane-head">
              <span className="lane-pill">{lane.label}</span>
              <span className="lane-count">{app.loaded ? lane.entries.length : ""}</span>
            </h2>
            <ul className="list lane-cards" role="listbox" aria-label={lane.label}>
              {lane.entries.map((e) => (
                <Card key={e.key} entry={e} selected={order[selected] === e} worktree={e.item ? workspaces.data?.find((w) => w.work_item_id === e.item!.id && w.kind === "worktree") : undefined} onWorktreeChange={workspaces.reload} />
              ))}
            </ul>
            <button type="button" className="lane-new" onClick={() => app.startSession()}>
              <Icon name="plus" size={14} />
              New
            </button>
          </section>
        ))}
      </div>
    </Page>
  );
}
