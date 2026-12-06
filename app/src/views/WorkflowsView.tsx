import { useApp } from "../App";
import { api } from "../api";
import { Button, Card, Chip, Empty, Kbd, MockTag, Pager, usePaged, ViewHead } from "../components/ui";
import { useAction, useKeys, useListNav, useQuery } from "../lib/hooks";
import { clock, duration, HARNESS_LABEL, relTime, RUN_LABEL, RUN_TONE, triggerText } from "../lib/model";
import type { WorkflowRun } from "../types";

const PER_PAGE = 6;

const RunChip = ({ run }: { run: WorkflowRun | null }) => (run ? <Chip tone={RUN_TONE[run.status]}>{RUN_LABEL[run.status]}</Chip> : <span className="cell-muted">never ran</span>);

export function WorkflowsView() {
  const app = useApp();
  const workflows = useQuery(() => api.workflowsList(), []);
  const list = workflows.data ?? [];
  const pagedList = usePaged(list, PER_PAGE);
  const [selected, setSelected] = useListNav(pagedList.rows.length);
  const current = pagedList.rows[selected];
  const runs = useQuery(() => (current ? api.workflowRuns(current.name) : Promise.resolve([])), [current?.name]);
  const pagedRuns = usePaged(runs.data ?? [], PER_PAGE);
  const [run, busy] = useAction(app.fail);
  const runNow = (name: string) => run(() => api.workflowRun(name));
  useKeys({ r: current && !busy ? () => runNow(current.name) : undefined });

  return (
    <div className="view">
      <ViewHead
        title="Workflows"
        meta={
          <span>
            {list.length} workflows, {list.filter((w) => w.enabled).length} enabled · runs only while this Mac is awake
          </span>
        }
        actions={
          <>
            <MockTag of="workflowsList" />
            <span className="toolbar-hint">
              <Kbd>j</Kbd>
              <Kbd>k</Kbd> select · <Kbd>r</Kbd> run now
            </span>
          </>
        }
      />
      {workflows.error && <p className="inline-error">{workflows.error}</p>}
      <div className="card-row card-row-3-2">
        <Card fixed title="Schedule" footer={<Pager p={pagedList} noun="workflows" />}>
          {workflows.data && list.length === 0 ? (
            <Empty title="No workflows yet" hint="Add a YAML file under ~/.cockpit/workflows to schedule one." />
          ) : (
            <table className="table table-compact">
              <thead>
                <tr>
                  <th>Workflow</th>
                  <th>Trigger</th>
                  <th className="num">Next run</th>
                  <th>Last run</th>
                  <th>
                    <span className="sr-only">Run</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {pagedList.rows.map((w, i) => (
                  <tr key={w.name} aria-selected={i === selected} onClick={() => setSelected(i)}>
                    <td>
                      <span className="cell-title mono">{w.name}</span>
                      <span className="cell-sub">
                        {HARNESS_LABEL[w.agent]}
                        {!w.enabled && " · paused"}
                      </span>
                    </td>
                    <td className="mono cell-muted">{triggerText(w.trigger)}</td>
                    <td className="num">{!w.enabled ? "—" : w.next_run ? relTime(w.next_run) : "on event"}</td>
                    <td>
                      <RunChip run={w.last_run} />
                    </td>
                    <td className="col-act" onClick={(e) => e.stopPropagation()}>
                      <Button variant="ghost" icon="play" busy={busy} aria-label={`Run ${w.name} now`} onClick={() => runNow(w.name)}>
                        Run
                      </Button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </Card>

        <Card fixed title={current ? <>Run history · <span className="mono">{current.name}</span></> : "Run history"} footer={<Pager p={pagedRuns} noun="runs" />}>
          {runs.data && runs.data.length === 0 ? (
            <Empty title="This workflow has not run yet" />
          ) : (
            <ul className="rows rows-plain">
              {pagedRuns.rows.map((r) => (
                <li key={r.id} className="row row-static">
                  <span className="row-text">
                    <span className="row-title">{r.summary}</span>
                    <span className="row-sub">
                      {relTime(r.started_at)} at {clock(r.started_at)} · {duration(r.started_at, r.ended_at)}
                      {r.session_id && (
                        <>
                          {" · "}
                          <a className="link" href={`#/session/${encodeURIComponent(r.session_id)}`}>
                            open session
                          </a>
                        </>
                      )}
                    </span>
                  </span>
                  <RunChip run={r} />
                </li>
              ))}
            </ul>
          )}
        </Card>
      </div>
    </div>
  );
}
