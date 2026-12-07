import { useState } from "react";
import { Empty, Icon } from "../../../components/ui";
import { baseName } from "../../../lib/model";
import type { FileChange, SessionChanges } from "../../../types";
import { Counts, Diff } from "../Work";

const STATUS: Partial<Record<FileChange["status"], string>> = { added: "new", deleted: "deleted", renamed: "renamed" };
/** What the session changed: a file list that opens to each file's diff. */
export function Changes({ changes }: { changes: SessionChanges | null }) {
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const toggle = (path: string) =>
    setOpen((prev) => {
      const next = new Set(prev);
      if (!next.delete(path)) next.add(path);
      return next;
    });
  if (!changes) return <Empty>No changes yet</Empty>;
  return (
    <div className="changes">
      <p className="changes-total" title={changes.base ? `Compared with ${changes.base}` : undefined}>
        {changes.files.length === 1 ? "1 file" : `${changes.files.length} files`}
        <Counts add={changes.insertions} del={changes.deletions} />
      </p>
      {changes.files.map((f) => {
        const shown = open.has(f.path);
        const dir = f.path.includes("/") ? f.path.slice(0, f.path.lastIndexOf("/")) : "";
        return (
          <section key={f.path} className="change" data-change>
            <button type="button" className="change-head" aria-expanded={shown} title={f.path} onClick={() => toggle(f.path)}>
              <Icon name={shown ? "chevron-down" : "chevron-right"} size={13} />
              <span className="change-name">{baseName(f.path)}</span>
              <span className="change-dir">{[STATUS[f.status], dir].filter(Boolean).join(" · ")}</span>
              <Counts add={f.insertions} del={f.deletions} />
            </button>
            {shown && (f.hunks.length > 0 ? <Diff hunks={f.hunks} /> : <p className="change-none">{f.binary ? "Binary file" : "No preview"}</p>)}
          </section>
        );
      })}
    </div>
  );
}
