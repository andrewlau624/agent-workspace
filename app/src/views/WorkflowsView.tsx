import "../styles/library.css";
import { useEffect, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Button, Empty, Icon, Menu, Page, type IconName } from "../components/ui";
import { useKeys, useListNav, useQuery } from "../lib/hooks";
import { baseName, duration, relTime, RUN_LABEL, RUN_TONE, triggerText } from "../lib/model";
import type { RunStatus, WorkflowEntry, WorkflowRun } from "../types";

export const WORKFLOWS_SHORTCUTS: { keys: string; label: string }[] = [
  { keys: "j / k", label: "Select a workflow" },
  { keys: "↵", label: "Open or close the selected workflow" },
  { keys: "r", label: "Run the selected workflow now" },
];

const RUNS = 10;
const RUN_ICON: Record<RunStatus, IconName> = { running: "play", succeeded: "check-circle", failed: "x-circle" };
const REASON: Record<WorkflowRun["reason"]["type"], string> = { scheduled: "on schedule", github: "GitHub event", manual: "by hand" };

const RunIcon = ({ run }: { run: WorkflowRun | null }) =>
  run ? (
    <span className={`row-icon tone-${RUN_TONE[run.status]}`} title={RUN_LABEL[run.status]}>
      <Icon name={RUN_ICON[run.status]} size={14} />
    </span>
  ) : (
    <span className="row-icon" title="Never ran">
      <Icon name="circle" size={14} />
    </span>
  );

/** What a run row says: why it failed, else the last line it printed. */
function runLine(r: WorkflowRun): string {
  const last = r.output_tail.trim().split("\n").pop() ?? "";
  return r.error ?? (last || (r.status === "running" ? "Running…" : "No output"));
}

/** The one quiet line of a workflow: when it runs, and when it last did (or failed). */
function summary(e: WorkflowEntry): string {
  const w = e.workflow!;
  const parts = [triggerText(w.trigger).replace(" · ", " ")];
  if (!w.enabled) parts.push("paused");
  if (e.state?.running_run_id) parts.push("running");
  else if (e.last_run) parts.push(`${e.last_run.status === "failed" ? "failed" : "ran"} ${relTime(e.last_run.started_at)}`);
  return parts.join(" · ");
}

function RunRow({ run }: { run: WorkflowRun }) {
  const app = useApp();
  const [open, setOpen] = useState(false);
  const out = [run.error, run.output_tail.trim()].filter(Boolean).join("\n\n");
  const sessionId = run.session_id;
  return (
    <li>
      <div className="row run-row" aria-expanded={open} onClick={() => setOpen(!open)}>
        <RunIcon run={run} />
        <span className="row-main">
          <span className="row-title">{runLine(run)}</span>
          <span className="row-meta">{[relTime(run.started_at), duration(run.started_at, run.finished_at), REASON[run.reason.type]].join(" · ")}</span>
        </span>
        <span className="row-end">
          <Menu items={[sessionId ? { label: "Open session", icon: "chat", onSelect: () => app.go({ view: "session", id: sessionId }) } : null]} />
        </span>
      </div>
      {open && out && <pre className="code run-out">{out}</pre>}
    </li>
  );
}

function Detail({ entry, onRun }: { entry: WorkflowEntry; onRun: (name: string) => void }) {
  const name = entry.workflow?.name;
  const runs = useQuery(() => (name ? api.workflowRuns(name) : Promise.resolve([])), [name]);
  const [shown, setShown] = useState(RUNS);
  if (!name) return <div className="lib-detail">{entry.error && <p className="lib-text tone-danger">{entry.error}</p>}</div>;
  return (
    <div className="lib-detail">
      <Button icon="play" busy={!!entry.state?.running_run_id} aria-label={`Run ${name} now`} onClick={() => onRun(name)}>
        Run now
      </Button>
      {runs.error && <p className="inline-error">{runs.error}</p>}
      {runs.data?.length === 0 ? <Empty>Has not run yet</Empty> : <ul className="list">{runs.data?.slice(0, shown).map((r) => <RunRow key={r.id} run={r} />)}</ul>}
      {(runs.data?.length ?? 0) > shown && (
        <Button variant="ghost" onClick={() => setShown(shown + 20)}>
          Show more
        </Button>
      )}
    </div>
  );
}

export function WorkflowsView() {
  const app = useApp();
  const workflows = useQuery(() => api.workflowsList(), []);
  const list = workflows.data ?? [];
  const [open, setOpen] = useState<string | null>(null);
  const toggle = (path: string) => setOpen((o) => (o === path ? null : path));
  const [selected, setSelected] = useListNav(list.length, (i) => toggle(list[i]!.path), true, -1);
  const current = list[selected];
  const currentName = current?.workflow?.name;
  useEffect(() => document.querySelector(".workflow-row[aria-selected='true']")?.scrollIntoView({ block: "nearest" }), [selected]);

  // A run can take minutes, so nothing waits on it: the run row shows up as running at once.
  const runNow = (name: string) => void api.workflowRun(name).catch((e: unknown) => app.fail(e instanceof Error ? e.message : String(e)));
  // Reads the files again; one that does not parse says why on its row.
  const validate = () => void api.workflowsValidate().then(workflows.reload, (e: unknown) => app.fail(e instanceof Error ? e.message : String(e)));
  useKeys({ r: currentName && !current.state?.running_run_id ? () => runNow(currentName) : undefined });

  return (
    <Page title="Workflows" actions={<Menu items={[{ label: "Validate files", icon: "refresh", onSelect: validate }]} />}>
      {workflows.error && <p className="inline-error">{workflows.error}</p>}
      {workflows.data && list.length === 0 && <Empty>No workflows yet</Empty>}
      <ul className="list">
        {list.map((e, i) => {
          const w = e.workflow;
          return (
            <li key={e.path}>
              <div className="row workflow-row" aria-selected={i === selected} aria-expanded={open === e.path} onClick={() => (setSelected(i), toggle(e.path))}>
                {w ? (
                  <RunIcon run={e.last_run} />
                ) : (
                  <span className="row-icon tone-danger">
                    <Icon name="alert" size={14} />
                  </span>
                )}
                <span className="row-main">
                  <span className="row-title" title={e.path}>
                    {w?.name ?? baseName(e.path)}
                  </span>
                  {w ? (
                    <span className="row-meta">{summary(e)}</span>
                  ) : (
                    <span className="row-meta tone-danger" title={e.error ?? undefined}>
                      {e.error}
                    </span>
                  )}
                </span>
                {w && (
                  <span className="row-end">
                    <Menu items={[{ label: "Run now", icon: "play", disabled: !!e.state?.running_run_id, onSelect: () => runNow(w.name) }]} />
                  </span>
                )}
              </div>
              {open === e.path && <Detail entry={e} onRun={runNow} />}
            </li>
          );
        })}
      </ul>
    </Page>
  );
}
