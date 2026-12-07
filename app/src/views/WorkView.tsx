import { useEffect, useRef, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { DRAG } from "../components/Sidebar";
import { Button, Chip, Icon, Menu, Page, StateMark } from "../components/ui";
import { useAction, useKeys, useQuery } from "../lib/hooks";
import { ago, GROUPS, WEEK, type Entry } from "../lib/model";
import type { Workspace } from "../types";
import { CatchUp } from "./CatchUp";
import { DraftView } from "./session/Draft";

export const WORK_SHORTCUTS = [
  { keys: "j / k", label: "Next or previous card" },
  { keys: "h / l", label: "Previous or next column" },
  { keys: "↵", label: "Open the card" },
  { keys: "e", label: "Archive the card (with Undo)" },
];



/** A card says what the work is, and at most where it lives or why it wants you. */
function Card({ entry, selected, worktree, onWorktreeChange }: { entry: Entry; selected: boolean; worktree: Workspace | undefined; onWorktreeChange: () => void }) {
  const app = useApp();
  const [act, busy] = useAction(app.fail);
  const { item, sessions } = entry;
  const ask = entry.waiting[0];
  const settled = sessions.every((s) => s.state !== "working" && s.state !== "waiting");
  return (
    <li
      className="card"
      role="option"
      aria-selected={selected}
      tabIndex={0}
      draggable
      onDragStart={(e) => (e.dataTransfer.setData(DRAG, entry.key), (e.dataTransfer.effectAllowed = "move"))}
      onDragOver={item ? (e) => e.dataTransfer.types.includes(DRAG) && e.preventDefault() : undefined}
      onDrop={
        item
          ? (e) => {
              const dropped = app.entries.find((x) => x.key === e.dataTransfer.getData(DRAG));
              if (dropped && !dropped.item && dropped.sessions[0]) (e.preventDefault(), e.stopPropagation(), app.moveSession(dropped.sessions[0], item.id));
            }
          : undefined
      }
      onClick={() => app.go(entry.route)}
      onKeyDown={(e) => e.key === "Enter" && e.target === e.currentTarget && app.go(entry.route)}
    >
      <span className="card-title">
        <StateMark mark={entry.mark} />
        {entry.title}
      </span>
      <span className="card-chips">
        {ask ? (
          <Chip tone="accent">{ask.title}</Chip>
        ) : entry.mark === "failed" ? (
          <Chip tone="danger">Failed</Chip>
        ) : (
          entry.place && (
            <Chip icon={item ? (item.kind === "pr" ? "pr" : item.kind === "issue" ? "issue" : "layout") : "folder"} title={entry.placeFull}>
              {entry.place}
              {item?.number ? ` #${item.number}` : ""}
            </Chip>
          )
        )}
        {entry.group === "pickup" ? (
          <Button
            variant="primary"
            busy={busy}
            onClick={(e) => {
              e.stopPropagation();
              act(() => app.startWork(item!));
            }}
          >
            Start
          </Button>
        ) : (
          <span className="card-time">{ago(entry.updated_at)}</span>
        )}
      </span>
      <Menu
        items={[
          item && item.status === "open" && entry.group !== "pickup" && { label: "New chat", icon: "plus", onSelect: () => app.newChat(item.id) },
          item?.url && { label: "Open on GitHub", icon: "external", onSelect: () => window.open(item.url!, "_blank", "noreferrer") },
          item && worktree && item.status !== "open" && settled && { label: "Remove worktree", icon: "trash", danger: true, title: worktree.path ?? undefined, onSelect: () => act(async () => (await api.workspaceRemove(worktree.id, false), onWorktreeChange())) },
          { label: "Archive", icon: "archive", onSelect: () => app.archive(entry) },
        ]}
      />
    </li>
  );
}

/** Finished work: one quiet line under the board that opens in place. After a week an entry is only in Archived. */
function DoneThisWeek({ entries }: { entries: Entry[] }) {
  const app = useApp();
  const [open, setOpen] = useState(false);
  const [over, setOver] = useState(false);
  const drop = (e: React.DragEvent) => {
    e.preventDefault();
    setOver(false);
    const entry = app.entries.find((x) => x.key === e.dataTransfer.getData(DRAG));
    if (entry) app.archive(entry);
  };
  return (
    <section className="done" data-over={over || undefined} onDragOver={(e) => e.dataTransfer.types.includes(DRAG) && (e.preventDefault(), setOver(true))} onDragLeave={() => setOver(false)} onDrop={drop}>
      <button type="button" className="done-line" aria-expanded={open} disabled={entries.length === 0} onClick={() => setOpen(!open)}>
        <Icon name={open ? "chevron-down" : "chevron-right"} size={13} />
        Done this week
        {entries.length > 0 && <span className="lane-count">{entries.length}</span>}
      </button>
      {open && (
        <ul className="list">
          {entries.map((e) => (
            <li key={e.key} className="row" onClick={() => app.go(e.route)}>
              <span className="row-icon">
                <Icon name={e.item?.kind === "pr" ? "pr" : "check"} size={14} />
              </span>
              <span className="row-main">
                <span className="row-title">{e.title}</span>
              </span>
              <span className="row-end">
                {e.item?.status === "merged" ? "Merged" : e.item?.status === "closed" ? "Closed" : "Done"} · {ago(e.updated_at)}
              </span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

export function NewMenu() {
  const app = useApp();
  return (
    <Menu
      label="New"
      trigger={
        <>
          <Icon name="plus" size={14} />
          New
        </>
      }
      items={[
        { label: "Quick chat", icon: "chat", onSelect: () => app.newChat() },
        { label: "Open folder", icon: "folder", onSelect: app.openFolder },
        { label: "New project", icon: "layout", onSelect: app.newProject },
      ]}
    />
  );
}

export function WorkView() {
  const app = useApp();
  const workspaces = useQuery(() => api.workspacesList(), []);
  const lanes = GROUPS.map((g) => ({ ...g, entries: app.entries.filter((e) => e.group === g.key) })).filter((l) => l.key !== "pickup" || l.entries.length > 0);
  // Longest waiting first where the user is the one holding things up.
  lanes.find((l) => l.key === "needs")?.entries.sort((a, b) => (a.waiting[0]?.created_at ?? a.updated_at).localeCompare(b.waiting[0]?.created_at ?? b.updated_at));
  const done = app.entries.filter((e) => e.done && Date.now() - Date.parse(e.updated_at) < WEEK);
  // Nothing is selected until the keyboard is used.
  const [at, setAt] = useState<[number, number] | null>(null);
  const card = at ? lanes[at[0]]?.entries[Math.min(at[1], (lanes[at[0]]?.entries.length ?? 1) - 1)] : undefined;
  const down = (d: number) => setAt((now) => (now ? [now[0], Math.max(0, Math.min((lanes[now[0]]?.entries.length ?? 1) - 1, now[1] + d))] : [Math.max(0, lanes.findIndex((l) => l.entries.length)), 0]));
  const across = (d: number) =>
    setAt((now) => {
      if (!now) return [Math.max(0, lanes.findIndex((l) => l.entries.length)), 0];
      for (let i = now[0] + d; i >= 0 && i < lanes.length; i += d) if (lanes[i]!.entries.length) return [i, Math.min(now[1], lanes[i]!.entries.length - 1)];
      return now;
    });
  useKeys({ j: () => down(1), k: () => down(-1), ArrowDown: () => down(1), ArrowUp: () => down(-1), h: () => across(-1), l: () => across(1), ArrowLeft: () => across(-1), ArrowRight: () => across(1), Enter: card ? () => app.go(card.route) : undefined, e: card ? () => app.archive(card) : undefined });
  const board = useRef<HTMLDivElement>(null);
  useEffect(() => {
    board.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [at]);

  // Nothing yet: the first screen is the message box, not four empty columns.
  if (app.loaded && app.entries.length === 0) return <DraftView folder={null} />;

  return (
    <Page title="Work" wide actions={<NewMenu />}>
      <CatchUp />
      <div className="board" ref={board} style={{ ["--lanes" as string]: lanes.length }}>
        {lanes.map((lane) => (
          <section key={lane.key} className="lane" data-lane={lane.key} aria-label={lane.label}>
            <h2 className="lane-head">
              <span className="lane-pill">{lane.label}</span>
              <span className="lane-count">{app.loaded && lane.entries.length > 0 ? lane.entries.length : ""}</span>
            </h2>
            <ul className="list lane-cards" role="listbox" aria-label={lane.label}>
              {lane.entries.map((e) => (
                <Card key={e.key} entry={e} selected={card === e} worktree={e.item ? workspaces.data?.find((w) => w.work_item_id === e.item!.id && w.kind === "worktree") : undefined} onWorktreeChange={workspaces.reload} />
              ))}
            </ul>
          </section>
        ))}
      </div>
      <DoneThisWeek entries={done} />
    </Page>
  );
}
