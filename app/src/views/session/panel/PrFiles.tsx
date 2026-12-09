import { useState } from "react";
import { api } from "../../../api";
import { Empty, Icon, QueryError } from "../../../components/ui";
import { useQuery, useStored } from "../../../lib/hooks";
import { baseName } from "../../../lib/model";
import type { PrDetails } from "../../../rrw/types";
import type { FileChange, Topic } from "../../../types";
import { Counts, Diff } from "../Work";

/** The diff reads GitHub, no table: it is read again when the head or the base moves, not on every write. */
const NO_TOPICS: readonly Topic[] = [];
const STATUS: Partial<Record<FileChange["status"], string>> = { added: "new", deleted: "deleted", renamed: "renamed" };

/** A pull request's files as GitHub lists them, each opening to its diff (`gh pr diff`, asked once). "Viewed" is the
 *  app's own mark, kept per head commit: a push shows every file again, as GitHub does. */
export function PrFiles({ pr }: { pr: PrDetails }) {
  const diff = useQuery(() => api.prDiff(pr.repo, pr.number), [pr.repo, pr.number, pr.head_sha, pr.base_ref], `pr-diff:${pr.repo}:${pr.number}:${pr.head_sha}`, NO_TOPICS);
  const [viewed, setViewed] = useStored<string[]>(`cockpit.pr.viewed:${pr.repo}#${pr.number}@${pr.head_sha}`, []);
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const toggle = (path: string) =>
    setOpen((prev) => {
      const next = new Set(prev);
      if (!next.delete(path)) next.add(path);
      return next;
    });
  const mark = (path: string, on: boolean) => {
    setViewed((now) => (on ? [...now.filter((p) => p !== path), path] : now.filter((p) => p !== path)));
    if (on) setOpen((prev) => new Set([...prev].filter((p) => p !== path)));
  };
  if (pr.files.length === 0) return <Empty>No files changed</Empty>;
  const byPath = new Map((diff.data ?? []).map((f) => [f.path, f]));
  return (
    <div className="changes" aria-label="Files">
      <p className="changes-total">
        {pr.changed_files === 1 ? "1 file" : `${pr.changed_files} files`}
        <Counts add={pr.additions} del={pr.deletions} />
        <span>
          {viewed.filter((p) => pr.files.some((f) => f.path === p)).length} of {pr.files.length} viewed
        </span>
      </p>
      <QueryError error={diff.error} retry={diff.reload} />
      {pr.files.map((f) => {
        const seen = viewed.includes(f.path);
        const shown = open.has(f.path);
        const dir = f.path.includes("/") ? f.path.slice(0, f.path.lastIndexOf("/")) : "";
        const change = byPath.get(f.path);
        return (
          <section key={f.path} className="change" data-change data-viewed={seen || undefined}>
            <div className="prx-file-head">
              <button type="button" className="change-head" aria-expanded={shown} title={f.path} onClick={() => toggle(f.path)}>
                <Icon name={shown ? "chevron-down" : "chevron-right"} size="sm" />
                <span className="change-name">{baseName(f.path)}</span>
                <span className="change-dir">{[change && STATUS[change.status], dir].filter(Boolean).join(" · ")}</span>
                <Counts add={f.additions} del={f.deletions} />
              </button>
              <label className="prx-viewed">
                <input type="checkbox" checked={seen} onChange={(e) => mark(f.path, e.target.checked)} />
                Viewed
              </label>
            </div>
            {shown && (change ? change.hunks.length > 0 ? <Diff hunks={change.hunks} /> : <p className="change-none">{change.binary ? "Binary file" : "No preview"}</p> : <p className="change-none">{diff.data ? "Not in the diff" : "Reading the diff…"}</p>)}
          </section>
        );
      })}
    </div>
  );
}
