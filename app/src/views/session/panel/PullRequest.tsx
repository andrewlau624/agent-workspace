import { api } from "../../../api";
import { Glyph } from "../../../components/glyphs";
import { Markdown } from "../../../components/Markdown";
import { Empty, Icon } from "../../../components/ui";
import { useQuery } from "../../../lib/hooks";
import { ago, baseName, prTone } from "../../../lib/model";
import type { SessionChanges, WorkItem } from "../../../types";
import { Counts } from "../Work";

const REVIEW: Record<string, string> = { approved: "Approved", changes_requested: "Changes requested", review_required: "Review required" };
const TALK = new Set(["review_comment", "review", "bot_review", "comment"]);
const STATE: Record<string, string> = { open: "PR Open", merged: "PR Merged", closed: "PR Closed" };

/** The pull request on the session's branch: its state, what it changes, its checks, what reviewers said. */
export function PullRequest({ pr, projectId, changes }: { pr: WorkItem; projectId: string; changes: SessionChanges | null }) {
  const checks = useQuery(() => api.workItemChecks(projectId), [projectId, pr.updated_at]);
  const activity = useQuery(() => api.projectActivity(projectId, 100), [projectId, pr.updated_at]);
  const runs = (checks.data ?? []).filter((c) => c.work_item_id === pr.id);
  const said = (activity.data ?? []).filter((a) => a.work_item_id === pr.id && TALK.has(a.kind) && a.body.trim());
  const state = pr.upstream_state ?? "open";
  const tone = prTone(pr);
  return (
    <div className="prx" data-pr-tab>
      <p className="prx-line" data-tone={tone}>
        <Glyph kind="pr" tone={tone} />
        <span className="prx-state">{STATE[state]}</span>
        {pr.repo && pr.number !== null && (
          <span className="prx-repo">
            {pr.url ? (
              <a href={pr.url} target="_blank" rel="noreferrer">
                {pr.repo} #{pr.number}
              </a>
            ) : (
              `${pr.repo} #${pr.number}`
            )}
          </span>
        )}
      </p>
      <h3 className="prx-title">{pr.title}</h3>
      <p className="prx-meta">
        {pr.author && <span>{pr.author}</span>}
        {pr.base_ref && pr.head_ref && (
          <span className="prx-refs">
            <span className="tag">{pr.base_ref}</span>
            <Icon name="arrow-left" size={14} />
            <span className="tag">{pr.head_ref}</span>
          </span>
        )}
        {changes && (
          <span className="prx-size">
            {changes.files.length === 1 ? "1 file changed" : `${changes.files.length} files changed`}
            <Counts add={changes.insertions} del={changes.deletions} />
          </span>
        )}
        {pr.review_decision && REVIEW[pr.review_decision] && <span>{REVIEW[pr.review_decision]}</span>}
      </p>
      {runs.length > 0 && (
        <ul className="prx-list prx-checks" aria-label="Checks">
          {runs.map((c) => (
            <li key={c.name} className="prx-check" data-state={c.failed ? "failed" : c.status !== "completed" ? "running" : "ok"}>
              <Glyph kind={c.failed ? "step-failed" : c.status !== "completed" ? "step-running" : "step-done"} size={14} />
              {c.url ? (
                <a className="prx-name" href={c.url} target="_blank" rel="noreferrer">
                  {c.name}
                </a>
              ) : (
                <span className="prx-name">{c.name}</span>
              )}
            </li>
          ))}
        </ul>
      )}
      {said.length > 0 && (
        <ul className="prx-list" aria-label="Review">
          {said.map((a) => (
            <li key={a.id} className="prx-say" data-open={a.needs_attention || undefined}>
              <p className="prx-who">
                <span className="prx-author">{a.author ?? "Reviewer"}</span>
                {a.path && (
                  <span className="prx-where" title={a.path}>
                    {baseName(a.path)}
                    {a.line ? `:${a.line}` : ""}
                  </span>
                )}
                <span className="prx-when">{ago(a.occurred_at)}</span>
              </p>
              <Markdown className="prx-body" source={a.body} />
            </li>
          ))}
        </ul>
      )}
      {checks.data && activity.data && runs.length === 0 && said.length === 0 && <Empty>No checks or reviews yet</Empty>}
    </div>
  );
}
