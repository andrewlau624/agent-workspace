// The Recording tab of the session panel: the run's player on the left (a screenshot per step) and its
// step list on the right, with the controls that start, stop and remove a run. Progress arrives through
// `onRecordingProgress`; the list reloads when it ends.
import { useEffect, useMemo, useState } from "react";
import { useApp } from "../../../App";
import { api } from "../../../api";
import { Glyph, type GlyphKind } from "../../../components/glyphs";
import { Button, Dialog, Empty, Icon, IconButton, Menu, QueryError } from "../../../components/ui";
import { useAction, useQuery } from "../../../lib/hooks";
import { ago, duration } from "../../../lib/model";
import type { Recording as Run, RecordingProgress, RecordingStep } from "../../../rrw/types";
import type { PanelContext } from "./registry";

const STATE: Record<Run["status"], string> = { running: "Running", passed: "Passed", failed: "Failed", stopped: "Stopped", error: "Error" };
const DONE = new Set<RecordingStep["status"]>(["passed", "failed"]);
const glyph = (s: RecordingStep["status"]): GlyphKind => (s === "passed" ? "step-done" : s === "failed" ? "step-failed" : s === "running" ? "step-running" : "step-pending");

export function Recording({ ctx }: { ctx: PanelContext }) {
  const app = useApp();
  const sessionId = ctx.session.id;
  const projectId = ctx.session.work_item_id;
  const runs = useQuery(() => api.recordingsList({ sessionId, limit: 20 }), [sessionId], `recordings:${sessionId}`);
  const active = useQuery(() => api.verifyActive(), [sessionId], `recording-active:${sessionId}`);
  const [picked, setPicked] = useState<string | null>(null);
  const [progress, setProgress] = useState<RecordingProgress | null>(null);
  const [starting, setStarting] = useState(false);
  const [pickingRun, setPickingRun] = useState<string | null>(null);
  const list = runs.data ?? [];
  const run = list.find((r) => r.id === picked) ?? list[0];
  const live = progress && progress.session_id === sessionId ? progress : null;
  /** This session's run in progress; a run elsewhere is `busyElsewhere` (one at a time, app-wide). */
  const running = list.find((r) => r.status === "running" && (!active.data || r.id === active.data))?.id ?? null;
  const busyElsewhere = !!active.data && !list.some((r) => r.id === active.data);
  const elsewhere = busyElsewhere && <p className="set-note" data-rec-busy>Another session is recording. One run at a time: start this one when it ends.</p>;
  const [liveSteps, setLiveSteps] = useState<Record<number, RecordingStep>>({});

  useEffect(() => {
    const off = api.onRecordingProgress((p) => {
      if (p.session_id !== sessionId) return;
      setProgress((was) => {
        // The plan arrives with the first "testing" move: read the run again to get its steps.
        if (was?.phase !== p.phase || was?.total !== p.total) runs.reload();
        return p;
      });
      if (p.step) setLiveSteps((now) => ({ ...now, [p.step!.index]: p.step! }));
      if (p.phase === "finished") {
        setProgress(null);
        setLiveSteps({});
        runs.reload();
        active.reload();
      }
    });
    return off;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sessionId]);

  if (runs.error) return <div className="panel-body"><QueryError error={runs.error} retry={runs.reload} /></div>;
  if (!runs.data) return <div className="panel-body"><Empty>Loading recordings…</Empty></div>;
  if (!run) {
    return (
      <div className="panel-body" data-recording>
        <Empty>No recording yet</Empty>
        <div className="rec-empty">
          <Button icon="play" disabled={busyElsewhere} onClick={() => setStarting(true)}>
            Record a test run
          </Button>
          <p className="set-note">A run opens the app, follows a plan, and keeps a screenshot of each step. It costs a model call.</p>
          {elsewhere}
        </div>
        {starting && <StartDialog onClose={() => setStarting(false)} onStarted={() => (setStarting(false), runs.reload(), active.reload())} ctx={ctx} />}
      </div>
    );
  }
  return (
    <div className="panel-body rec" data-recording>
      <header className="rec-head">
        <span className="rec-state" data-status={live?.status ?? run?.status}>
          <Glyph kind="recording" />
          {live?.label ?? (run ? STATE[run.status] : "Running")}
        </span>
        <span className="rec-actions">
          {running ? (
            <Button variant="danger" icon="stop" onClick={() => void api.verifyStop(running).then(() => (active.reload(), runs.reload()), app.fail)}>
              Stop
            </Button>
          ) : (
            <Button icon="play" disabled={busyElsewhere} onClick={() => setStarting(true)}>
              Record
            </Button>
          )}
          {run && !running && (
            <Menu
              label="Recording actions"
              items={[
                { label: "Delete this recording", icon: "trash", danger: true, onSelect: () => setPickingRun(run.id) },
              ]}
            />
          )}
        </span>
      </header>
      {list.length > 1 && (
        <select className="input rec-pick" aria-label="Recording" value={run?.id ?? ""} onChange={(e) => setPicked(e.target.value)}>
          {list.map((r) => (
            <option key={r.id} value={r.id}>
              {STATE[r.status]} · {r.title} · {ago(r.started_at)}
            </option>
          ))}
        </select>
      )}
      {elsewhere}
      {run && <Run key={run.id} run={run} live={run.id === running ? live : null} liveSteps={run.id === running ? liveSteps : NONE} />}
      {starting && <StartDialog onClose={() => setStarting(false)} onStarted={() => (setStarting(false), runs.reload(), active.reload())} ctx={ctx} />}
      {pickingRun === run?.id && run && (
        <Dialog title="Delete this recording?" onClose={() => setPickingRun(null)} footer={<><Button onClick={() => setPickingRun(null)}>Keep it</Button><Button variant="danger" onClick={() => void api.recordingDelete(run.id).then(() => (setPickingRun(null), setPicked(null), runs.reload()), app.fail)}>Delete</Button></>}>
          <p>{run.title}: its steps and screenshots are removed{projectId ? " from the project" : ""}.</p>
        </Dialog>
      )}
    </div>
  );
}

const NONE: Record<number, RecordingStep> = {};

function Run({ run, live, liveSteps }: { run: Run; live: RecordingProgress | null; liveSteps: Record<number, RecordingStep> }) {
  const [step, setStep] = useState<number | null>(null);
  const steps = useMemo(() => run.steps.map((s) => liveSteps[s.index] ?? s), [run.steps, liveSteps]);
  const current = steps.find((s) => s.index === step) ?? steps.find((s) => s.status === "failed") ?? steps.find((s) => s.status === "running") ?? steps[steps.length - 1];
  const done = steps.filter((s) => DONE.has(s.status)).length;
  const at = current ? steps.indexOf(current) : -1;
  return (
    <>
      <p className="rec-meta">
        <span>{run.title}</span>
        <span>{done}/{steps.length} steps</span>
        <span>{run.finished_at ? duration(run.started_at, run.finished_at) : "running"}</span>
        {run.cost_usd > 0 && <span className="set-note">${run.cost_usd.toFixed(2)}</span>}
      </p>
      <div className="rec-body">
        <div className="rec-shot">
          {current ? <StepShot recordingId={run.id} step={current} /> : <Empty>{live?.label ?? "No screenshot yet"}</Empty>}
          {current && steps.length > 1 && (
            <div className="rec-scrub">
              <IconButton icon="chevron-left" label="Previous step" size={14} disabled={at <= 0} onClick={() => setStep(steps[at - 1]!.index)} />
              <span className="rec-segments" role="tablist" aria-label="Steps">
                {steps.map((s) => (
                  <button key={s.index} type="button" role="tab" className="rec-segment" data-status={s.status} aria-selected={s === current} aria-label={`Step ${s.index}: ${s.title}`} title={s.title} onClick={() => setStep(s.index)} />
                ))}
              </span>
              <IconButton icon="chevron-right" label="Next step" size={14} disabled={at >= steps.length - 1} onClick={() => setStep(steps[at + 1]!.index)} />
              <span className="rec-step-time">{at + 1}/{steps.length}</span>
            </div>
          )}
        </div>
        <ol className="rec-steps">
          {steps.map((s) => (
            <li key={s.index}>
              <button type="button" className="rec-step" data-status={s.status} aria-current={s === current ? "step" : undefined} onClick={() => setStep(s.index)}>
                <Glyph kind={glyph(s.status)} />
                <span className="rec-step-title">{s.title}</span>
                {s.duration_ms != null && <span className="rec-step-time">{(s.duration_ms / 1000).toFixed(1)}s</span>}
              </button>
              {(current === s || s.status === "failed") && (s.note || s.instruction) && <p className="rec-step-note">{s.note ?? s.instruction}</p>}
            </li>
          ))}
        </ol>
      </div>
      {run.summary && <p className="rec-summary">{run.summary}</p>}
      {run.error && <p className="load-error">{run.error}</p>}
    </>
  );
}

function StepShot({ recordingId, step }: { recordingId: string; step: RecordingStep }) {
  const shot = useQuery(() => (step.image ? api.recordingStepImage(recordingId, step.index) : Promise.resolve(null)), [recordingId, step.index, step.image], `rec-shot:${recordingId}:${step.index}:${step.image ?? ""}`);
  useEffect(() => () => void (shot.data && URL.revokeObjectURL(shot.data)), [shot.data]);
  if (!step.image) return <Empty>No screenshot for this step</Empty>;
  if (shot.error) return <Empty>{shot.error}</Empty>;
  return shot.data ? <img src={shot.data} alt={step.title} /> : <Empty>Loading…</Empty>;
}

/** Starting a run: the plan (or a focus for one derived from the diff), and the command and URL if the project has none. */
function StartDialog({ onClose, onStarted, ctx }: { onClose: () => void; onStarted: () => void; ctx: PanelContext }) {
  const app = useApp();
  const projectId = ctx.session.work_item_id;
  const settings = useQuery(() => (projectId ? api.verifySettingsGet(projectId) : Promise.resolve(null)), [projectId], `verify-settings:${projectId ?? ""}`);
  const [command, setCommand] = useState<string | null>(null);
  const [url, setUrl] = useState<string | null>(null);
  const [plan, setPlan] = useState("");
  const [focus, setFocus] = useState("");
  const [act, busy] = useAction(app.fail);
  const commandText = command ?? settings.data?.run_command ?? "";
  const urlText = url ?? settings.data?.url ?? "";
  const steps = useMemo(() => plan.split("\n").map((s) => s.trim()).filter(Boolean), [plan]);

  const saveSettings = async () => {
    if (projectId) await api.verifySettingsSet({ work_item_id: projectId, run_command: commandText.trim() || null, url: urlText.trim() || null });
  };
  const start = () =>
    act(async () => {
      if (projectId) await saveSettings();
      await api.verifyStart({
        work_item_id: projectId,
        session_id: ctx.session.id,
        folder: ctx.session.cwd,
        run_command: commandText.trim() || null,
        url: urlText.trim() || null,
        plan: steps.length ? steps : undefined,
        focus: focus.trim() || null,
      });
      onStarted();
    });

  return (
    <Dialog
      title="Record a test run"
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button icon="play" onClick={() => void start()} busy={busy} disabled={!commandText.trim() && !urlText.trim()}>
            Start recording
          </Button>
        </>
      }
    >
      <div className="rec-start">
        <label className="field">
          <span className="field-label">How the app starts</span>
          <input className="input mono" value={commandText} onChange={(e) => setCommand(e.target.value)} placeholder="bun run dev" />
        </label>
        <label className="field">
          <span className="field-label">Where it answers (blank: read from its output)</span>
          <input className="input mono" value={urlText} onChange={(e) => setUrl(e.target.value)} placeholder="http://localhost:5173" />
        </label>
        <label className="field">
          <span className="field-label">Test plan, one step per line (blank: derived from the diff)</span>
          <textarea className="input" rows={4} value={plan} onChange={(e) => setPlan(e.target.value)} placeholder={"Open the app\nAdd one item\nThe count shows 1"} />
        </label>
        <label className="field">
          <span className="field-label">What to focus on</span>
          <input className="input" value={focus} onChange={(e) => setFocus(e.target.value)} placeholder="The new empty state" />
        </label>
        <p className="set-note"><Icon name="alert" /> A run takes a few minutes and costs a model call. Screenshots stay in the project's recordings folder.</p>
      </div>
    </Dialog>
  );
}
