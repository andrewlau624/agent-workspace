import { useEffect, useRef, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Button, Empty, Icon, Kbd, Segmented, StateChip, ViewHead, type IconName } from "../components/ui";
import { useAction, useListNav, useQuery } from "../lib/hooks";
import { HARNESS_LABEL, relTime, type Entry } from "../lib/model";
import type { SyncReport } from "../types";

type Filter = "all" | "github" | "sessions";

function kindOf(e: Entry): { icon: IconName; label: string } {
  if (!e.item) return { icon: "chat", label: "Session" };
  if (e.item.kind === "pr") return { icon: "pr", label: "Pull request" };
  if (e.item.kind === "issue") return { icon: "issue", label: "Issue" };
  return { icon: "file", label: "Manual item" };
}

const syncText = (r: SyncReport) =>
  r.repos === 0 ? "no repos to sync: add [github] repos to config.toml" : `synced ${r.repos} ${r.repos === 1 ? "repo" : "repos"}: ${r.work_items} items, ${r.new_events} new events`;

export function WorkView() {
  const app = useApp();
  const [filter, setFilter] = useState<Filter>("all");
  const [synced, setSynced] = useState<string | null>(null);
  const [run, syncing] = useAction(app.fail);
  const [act, acting] = useAction(app.fail);
  const workspaces = useQuery(() => api.workspacesList(), []);
  const worktreeOf = (itemId: string) => workspaces.data?.find((w) => w.work_item_id === itemId && w.kind === "worktree");

  const rows = app.entries.filter((e) => (filter === "all" ? true : filter === "github" ? e.item?.source === "github" : !e.item));
  const [selected, setSelected] = useListNav(rows.length, (i) => app.go(rows[i]!.route));
  const body = useRef<HTMLTableSectionElement>(null);
  useEffect(() => {
    body.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [selected]);

  const github = app.entries.filter((e) => e.item?.source === "github").length;
  const plain = app.entries.filter((e) => !e.item).length;

  return (
    <div className="view">
      <ViewHead
        title="Work"
        meta={
          <>
            <span>
              {app.entries.length} items: {github} from GitHub, {plain} plain sessions, {app.entries.length - github - plain} manual
            </span>
            {synced && <span>· {synced}</span>}
          </>
        }
        actions={
          <>
            <Button icon="refresh" busy={syncing} onClick={() => run(async () => setSynced(syncText(await api.githubSync())))}>
              Sync GitHub
            </Button>
            <Button variant="primary" icon="plus" kbd="c" onClick={() => app.startSession()}>
              New session
            </Button>
          </>
        }
      />
      <div className="toolbar">
        <Segmented
          label="Filter"
          value={filter}
          onChange={setFilter}
          options={[
            { value: "all", label: `All ${app.entries.length}` },
            { value: "github", label: `GitHub ${github}` },
            { value: "sessions", label: `Sessions ${plain}` },
          ]}
        />
        <span className="toolbar-hint">
          <Kbd>j</Kbd>
          <Kbd>k</Kbd> move · <Kbd>↵</Kbd> open
        </span>
      </div>

      <div className="panel table-wrap">
        {rows.length === 0 ? (
          <Empty title={app.loaded ? "No work here yet" : "Loading…"} hint={app.loaded ? "Start a session in any folder, or link a repo to pull its issues and pull requests." : undefined} />
        ) : (
          <table className="table">
            <thead>
              <tr>
                <th className="col-state">State</th>
                <th>Title</th>
                <th className="col-kind">Type</th>
                <th className="col-agent">Agent</th>
                <th className="col-time num">Updated</th>
                <th className="col-act">
                  <span className="sr-only">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody ref={body}>
              {rows.map((e, i) => {
                const kind = kindOf(e);
                const session = e.sessions[0];
                const worktree = e.item ? worktreeOf(e.item.id) : undefined;
                return (
                  <tr key={e.key} aria-selected={i === selected} onClick={() => (setSelected(i), app.go(e.route))}>
                    <td className="col-state">
                      <StateChip state={e.state} />
                    </td>
                    <td className="col-title">
                      <span className="cell-title">{e.title}</span>
                      <span className="cell-sub">
                        {e.sub}
                        {e.item && e.sessions.length > 0 && ` · ${e.sessions.length} ${e.sessions.length === 1 ? "session" : "sessions"}`}
                        {worktree?.branch && <span className="mono"> · {worktree.branch}</span>}
                        {e.openInbox > 0 && <span className="cell-attn"> · {e.openInbox} waiting for you</span>}
                      </span>
                    </td>
                    <td className="col-kind">
                      <span className="cell-kind">
                        <Icon name={kind.icon} size={14} />
                        {kind.label}
                      </span>
                    </td>
                    <td className="col-agent">{session ? HARNESS_LABEL[session.harness] : "—"}</td>
                    <td className="col-time num">{relTime(e.updated_at)}</td>
                    <td className="col-act" onClick={(ev) => ev.stopPropagation()}>
                      {!e.item && session && (
                        <Button variant="ghost" icon="promote" onClick={() => app.promote(session)}>
                          Promote
                        </Button>
                      )}
                      {e.item && e.item.status === "open" && !worktree && workspaces.data && (
                        <Button
                          variant="ghost"
                          icon="plus"
                          busy={acting}
                          title="Create a git worktree for this item"
                          onClick={() => act(async () => (await api.workItemCreateWorktree({ work_item_id: e.item!.id, repo_path: e.item!.repo ? null : (session?.cwd ?? null), branch: null }), workspaces.reload()))}
                        >
                          Worktree
                        </Button>
                      )}
                      {worktree && e.item && e.item.status !== "open" && e.sessions.every((s) => s.state === "done" || s.state === "failed") && (
                        <Button variant="ghost" icon="x" busy={acting} title={`Remove the worktree at ${worktree.path ?? ""} (refused if it has uncommitted work)`} onClick={() => act(async () => (await api.workspaceRemove(worktree.id, false), workspaces.reload()))}>
                          Remove worktree
                        </Button>
                      )}
                      {e.item && e.sessions.length === 0 && e.item.status === "open" && (
                        <Button variant="ghost" icon="play" onClick={() => app.startSession(e.item!.id)}>
                          Start
                        </Button>
                      )}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        )}
      </div>
    </div>
  );
}
