// The sidebar's list: projects, each with its state glyph, then loose chats. A project is made, renamed, finished,
// archived and deleted here; the one that is open lists its sessions. Lanes by state are the Work board's, not this list's.
import { useState } from "react";
import { useApp } from "../../App";
import { routeHash, sessionRoute, type Entry } from "../../lib/model";
import { isGhost } from "../../lib/starting";
import { Glyph, markGlyph } from "../glyphs";
import { Button, Dialog, InlineEdit, Menu } from "../ui";
import { DRAG, nest, SessionRow } from "./HomePane";
import { PaneRow } from "./ListPane";


export function ProjectRow({ entry, current, live, blocked }: { entry: Entry; current: string; live: Record<string, string>; blocked: ReadonlySet<string> }) {
  const app = useApp();
  const item = entry.item!;
  const [renaming, setRenaming] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [over, setOver] = useState(false);
  const href = routeHash(entry.route);
  const open = current === href || current.startsWith(`${href}/`);
  if (renaming)
    return (
      <span className="pane-row pane-edit">
        <InlineEdit value={entry.title} label="Name" editing onSave={(next) => (setRenaming(false), next.trim() && next !== entry.title && app.updateProject(item, { title: next.trim() }))} onCancel={() => setRenaming(false)} />
      </span>
    );
  return (
    <div
      className="pane-drop"
      data-over={over || undefined}
      // A session dropped on a project moves into it.
      onDragOver={(e) => e.dataTransfer.types.includes(DRAG) && (e.preventDefault(), setOver(true))}
      onDragLeave={() => setOver(false)}
      onDrop={(e) => {
        e.preventDefault();
        setOver(false);
        const dropped = app.sessions.find((s) => `session:${s.id}` === e.dataTransfer.getData(DRAG));
        if (dropped) app.moveSession(dropped, item.id);
      }}
    >
      <PaneRow
        row={`project:${item.id}`}
        href={href}
        active={current === href || current.startsWith(`${href}/`)}
        glyph={<Glyph kind={entry.done ? "step-done" : markGlyph(entry.mark)} />}
        title={entry.title}
        unread={entry.mark === "unseen"}
        menu={
          isGhost(item.id) ? undefined : (
            <Menu
              items={[
                { label: "New session", icon: "plus", onSelect: () => app.newChat(item.id) },
                { label: "Rename", icon: "edit", onSelect: () => setRenaming(true) },
                item.source === "manual" && { label: entry.done ? "Reopen" : "Mark done", icon: "check", onSelect: () => app.updateProject(item, { done: !entry.done }) },
                item.url && { label: "Open on GitHub", icon: "external", onSelect: () => window.open(item.url!, "_blank", "noreferrer") },
                { label: "Archive", icon: "archive", onSelect: () => app.archive(entry) },
                item.source === "manual" && { label: "Delete…", icon: "trash", danger: true, onSelect: () => setDeleting(true) },
              ]}
            />
          )
        }
      />
      {open && nest([...entry.sessions].filter((x) => x.state !== "done" || routeHash(sessionRoute(x)) === current).sort((a, b) => b.updated_at.localeCompare(a.updated_at))).map(({ session }) => <SessionRow key={session.id} session={session} child current={current} blocked={blocked.has(session.id)} phrase={session.state === "working" ? live[session.id] : undefined} />)}
      {deleting && (
        <Dialog
          title={`Delete ${item.title}?`}
          onClose={() => setDeleting(false)}
          footer={
            <>
              <Button onClick={() => setDeleting(false)}>Cancel</Button>
              <Button variant="danger" data-autofocus onClick={() => (setDeleting(false), app.deleteProject(item))}>
                Delete
              </Button>
            </>
          }
        >
          Its notes and canvas are deleted. Its chats stay.
        </Dialog>
      )}
    </div>
  );
}

