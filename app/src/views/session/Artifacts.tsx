import { useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Markdown } from "../../components/Markdown";
import { NoteEditor } from "../../components/NoteEditor";
import { Empty, IconButton, Menu, QueryError } from "../../components/ui";
import { useAction, useQuery } from "../../lib/hooks";
import type { ArtifactContent, Session } from "../../types";

/** A mermaid artifact is rendered through the same path as a fenced diagram inside markdown. */
const asMarkdown = (a: ArtifactContent) => (a.artifact.kind === "mermaid" ? "```mermaid\n" + a.content.trimEnd() + "\n```" : a.content);

/**
 * One note, read and edited in the same place: its title, Edit, and a "…" with Copy and Delete. Used by the side panel
 * (`bare`: the tab above already names it) and by a project's note tab. `onDelete`: the owner takes it away and offers Undo.
 */
export function Note({ id, bare, onDelete }: { id: string; bare?: boolean; onDelete?: () => void }) {
  const app = useApp();
  const body = useQuery(() => api.artifactRead(id), [id]);
  const [editing, setEditing] = useState(false);
  const [act, busy] = useAction(app.fail);
  if (body.error) return <QueryError error={body.error} retry={body.reload} />;
  const data = body.data && body.data.artifact.id === id ? body.data : null;
  if (!data) return null;
  if (editing)
    return (
      <NoteEditor
        title={data.artifact.title}
        markdown={data.content}
        busy={busy}
        onCancel={() => setEditing(false)}
        onSave={(title, markdown) =>
          act(async () => {
            await api.artifactUpdate(id, { title, markdown });
            body.reload();
            setEditing(false);
          })
        }
      />
    );
  return (
    <>
      <div className={`note-head ${bare ? "note-head-bare" : ""}`}>
        {!bare && <h1 className="note-title">{data.artifact.title}</h1>}
        <span className="note-actions">
          {data.artifact.kind === "markdown" && <IconButton icon="edit" label="Edit" onClick={() => setEditing(true)} />}
          <Menu
            items={[
              { label: "Copy", icon: "copy", onSelect: () => void navigator.clipboard.writeText(data.content).then(() => app.notify("Copied"), app.fail) },
              onDelete && { label: "Delete", icon: "trash", danger: true, onSelect: onDelete },
            ]}
          />
        </span>
      </div>
      <Markdown className="artifact" source={asMarkdown(data)} />
    </>
  );
}

/** The session's notes, in the side panel: one tab each. */
export function Artifacts({ session, onClose }: { session: Session; onClose?: () => void }) {
  const app = useApp();
  const list = useQuery(() => api.artifactsList({ session_id: session.id, work_item_id: session.work_item_id ?? undefined }), [session.id, session.work_item_id]);
  const [picked, setPicked] = useState<string | null>(null);
  const [deleted, setDeleted] = useState<string[]>([]);
  const artifacts = (list.data ?? []).filter((a) => !deleted.includes(a.id));
  const current = artifacts.find((a) => a.id === picked) ?? artifacts[0];
  const remove = (id: string) => {
    const back = () => setDeleted((now) => now.filter((x) => x !== id));
    setDeleted((now) => [...now, id]);
    app.later("Note deleted", () => api.artifactDelete(id).then(list.reload), back);
  };
  return (
    <>
      <div className="side-panel-head" role="tablist" aria-label="Notes">
        {artifacts.map((a) => (
          <button key={a.id} type="button" role="tab" aria-selected={a.id === current?.id} className="tab tab-fixed" onClick={() => setPicked(a.id)}>
            <span className="tab-title">{a.title}</span>
          </button>
        ))}
        {onClose && (
          <span className="tabstrip-end">
            <IconButton icon="x" label="Close" onClick={onClose} />
          </span>
        )}
      </div>
      <div className="side-panel-body">
        <QueryError error={list.error} retry={list.reload} />
        {current ? <Note key={current.id} id={current.id} bare onDelete={() => remove(current.id)} /> : list.data && <Empty>No notes yet</Empty>}
      </div>
    </>
  );
}
