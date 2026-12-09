import { api } from "../../api";
import { AddressAction } from "../../components/AddressAction";
import { Markdown } from "../../components/Markdown";
import { Empty, Icon, IconButton, QueryError } from "../../components/ui";
import { useQuery } from "../../lib/hooks";
import { startIntent } from "../../lib/intent";
import { ago } from "../../lib/model";
import type { WorkItem } from "../../types";

const STATE: Record<string, string> = { open: "Issue Open", closed: "Issue Closed" };

/** A GitHub issue of the project: what it asks (its body) and what was said on it (`github_events`), with the way out
 *  to GitHub and the way to start on it. An issue has no diff, checks or reviews, so it never asks `pr_details`. */
export function Issue({ issue }: { issue: WorkItem }) {
  const holder = issue.parent_id ?? issue.id;
  const activity = useQuery(() => api.projectActivity(holder, 100), [holder, issue.updated_at], undefined, ["work_items", "github_events"]);
  const said = (activity.data ?? []).filter((a) => a.work_item_id === issue.id && a.kind === "comment" && a.body.trim());
  const state = issue.upstream_state ?? "open";
  return (
    <div className="prx" data-issue-tab>
      <p className="prx-line" data-tone={state === "open" ? undefined : "merged"}>
        <Icon name="issue" />
        <span className="prx-state">{STATE[state] ?? state}</span>
        {issue.repo && issue.number !== null && (
          <span className="prx-repo">
            {issue.repo} #{issue.number}
          </span>
        )}
        {issue.url && <IconButton icon="external" label="Open on GitHub" onClick={() => window.open(issue.url!, "_blank", "noreferrer")} />}
      </p>
      <h3 className="prx-title">{issue.title}</h3>
      <p className="prx-meta">
        {issue.author && <span>{issue.author}</span>}
        <span>{ago(issue.created_at)}</span>
        {state === "open" && <AddressAction itemId={issue.id} intent={startIntent(issue.role)} label="Start" />}
      </p>
      {issue.body?.trim() ? <Markdown className="prx-body" source={issue.body} /> : <p className="set-note">No description</p>}
      <QueryError error={activity.error} retry={activity.reload} />
      {said.length > 0 && (
        <ul className="prx-list" aria-label="Comments">
          {said.map((a) => (
            <li key={a.id} className="prx-say">
              <p className="prx-who">
                <span className="prx-author">{a.author ?? "Someone"}</span>
                <span className="prx-when">{ago(a.occurred_at)}</span>
              </p>
              <Markdown className="prx-body" source={a.body} />
            </li>
          ))}
        </ul>
      )}
      {activity.data && said.length === 0 && <Empty>No comments yet</Empty>}
    </div>
  );
}
