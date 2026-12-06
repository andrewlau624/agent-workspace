import { useEffect, useRef, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Button, Empty, Icon, Kbd, MockTag, Segmented, StateChip, ViewHead, type IconName } from "../components/ui";
import { useAction, useListNav } from "../lib/hooks";
import { HARNESS_LABEL, relTime, type Entry } from "../lib/model";

type Filter = "all" | "github" | "sessions";

function kindOf(e: Entry): { icon: IconName; label: string } {
  if (!e.item) return { icon: "chat", label: "Session" };
  if (e.item.kind === "pr") return { icon: "pr", label: "Pull request" };
  if (e.item.kind === "issue") return { icon: "issue", label: "Issue" };
  return { icon: "file", label: "Manual item" };
}

export function WorkView() {
  const app = useApp();
  const [filter, setFilter] = useState<Filter>("all");
  const [synced, setSynced] = useState<string | null>(null);
  const [run, syncing] = useAction(app.fail);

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
            {synced && <span>· synced {relTime(synced)}</span>}
          </>
        }
        actions={
          <>
            <MockTag of="workItemsList" />
            <Button icon="refresh" busy={syncing} onClick={() => run(async () => setSynced((await api.githubSync()).synced_at))}>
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
