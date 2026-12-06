import { useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Button, Card, Chip, Empty, Kbd, Pager, usePaged, ViewHead } from "../components/ui";
import { useAction, useKeys, useListNav, useQuery } from "../lib/hooks";
import { baseName, clock, duration, HARNESS_LABEL, relTime, RUN_LABEL, RUN_TONE, triggerText } from "../lib/model";
import type { WorkflowEntry, WorkflowRun } from "../types";

const PER_PAGE = 6;

const RunChip = ({ run }: { run: WorkflowRun | null }) => (run ? <Chip tone={RUN_TONE[run.status]}>{RUN_LABEL[run.status]}</Chip> : <span className="cell-muted">never ran</span>);

const REASON: Record<WorkflowRun["reason"]["type"], string> = { scheduled: "on schedule", github: "GitHub event", manual: "run by hand" };

/** What a run row says: why it failed, else the last line it printed. */
function runLine(r: WorkflowRun): string {
  const last = r.output_tail.trim().split("\n").pop() ?? "";
  return r.error ?? (last || (r.status === "running" ? "Running…" : "No output"));
}

function nextRun(e: WorkflowEntry): string {
  const w = e.workflow;
  if (!w || !w.enabled) return "—";
  if (w.trigger.type === "github") return "on event";
  if (w.trigger.type === "manual") return "by hand";
  return e.state?.next_run ? relTime(e.state.next_run) : "at the next tick";
}

export function WorkflowsView() {
  const app = useApp();
  const workflows = useQuery(() => api.workflowsList(), []);
  const list = workflows.data ?? [];
  const pagedList = usePaged(list, PER_PAGE);
  const [selected, setSelected] = useListNav(pagedList.rows.length);
  const current = pagedList.rows[selected];
  const name = current?.workflow?.name;
  const runs = useQuery(() => (name ? api.workflowRuns(name) : Promise.resolve([])), [name]);
  const pagedRuns = usePaged(runs.data ?? [], PER_PAGE);
  const [act, validating] = useAction(app.fail);
  const [checked, setChecked] = useState<string | null>(null);
  const valid = list.filter((e) => e.workflow);
  const isRunning = (e: WorkflowEntry | undefined) => !!e?.state?.running_run_id;

  // A run can take minutes, so nothing waits on it: the run row shows up as running at once.
  const runNow = (workflow: string) => void api.workflowRun(workflow).catch((e: unknown) => app.fail(e instanceof Error ? e.message : String(e)));
  const validate = () =>
    act(async () => {
      const files = await api.workflowsValidate();
      const bad = files.filter((f) => f.error).length;
      setChecked(bad ? `${bad} of ${files.length} files invalid` : `${files.length} files valid`);
      workflows.reload();
    });
  useKeys({ r: name && !isRunning(current) ? () => runNow(name) : undefined });

  return (
    <div className="view">
      <ViewHead
        title="Workflows"
        meta={
          <span>
            {valid.length} workflows, {valid.filter((e) => e.workflow!.enabled).length} enabled · runs only while this Mac is awake
            {checked && ` · ${checked}`}
          </span>
        }
        actions={
          <>
            <Button icon="refresh" busy={validating} onClick={validate}>
              Validate files
            </Button>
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
                {pagedList.rows.map((e, i) => {
                  const w = e.workflow;
                  return (
                    <tr key={e.path} aria-selected={i === selected} onClick={() => setSelected(i)}>
                      <td>
                        <span className="cell-title mono">{w?.name ?? baseName(e.path)}</span>
                        <span className="cell-sub">
                          {w ? (w.step.type === "agent" ? HARNESS_LABEL[w.agent] : "Shell command") : "Not loaded"}
                          {w && !w.enabled && " · paused"}
                        </span>
                      </td>
                      <td className="mono cell-muted">{w ? triggerText(w.trigger) : "—"}</td>
                      <td className="num">{nextRun(e)}</td>
                      <td>{w ? <RunChip run={e.last_run} /> : <Chip tone="danger">Invalid</Chip>}</td>
                      <td className="col-act" onClick={(ev) => ev.stopPropagation()}>
                        {w && (
                          <Button variant="ghost" icon="play" busy={isRunning(e)} aria-label={`Run ${w.name} now`} onClick={() => runNow(w.name)}>
                            Run
                          </Button>
                        )}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
        </Card>

        <Card fixed title={current ? <>Run history · <span className="mono">{name ?? baseName(current.path)}</span></> : "Run history"} footer={<Pager p={pagedRuns} noun="runs" />}>
          {current?.error ? (
            <Empty title="This file is not a valid workflow" hint={current.error} />
          ) : runs.error ? (
            <p className="inline-error">{runs.error}</p>
          ) : runs.data && runs.data.length === 0 ? (
            <Empty title="This workflow has not run yet" />
          ) : (
            <ul className="rows rows-plain">
              {pagedRuns.rows.map((r) => (
                <li key={r.id} className="row row-static">
                  <span className="row-text">
                    <span className="row-title">{runLine(r)}</span>
                    <span className="row-sub">
                      {relTime(r.started_at)} at {clock(r.started_at)} · {duration(r.started_at, r.finished_at)} · {REASON[r.reason.type]}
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
