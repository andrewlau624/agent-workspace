import "../styles/library.css";
import "../styles/automations.css";
import { useEffect, useState } from "react";
import { optimistic } from "../lib/cache";
import { useApp } from "../App";
import { api } from "../api";
import { Glyph } from "../components/glyphs";
import { ListPane, PaneEmpty, PaneRow } from "../components/shell/ListPane";
import { Button, Empty, Icon, IconButton, pressable, Segmented, type IconName } from "../components/ui";
import { Page, Section } from "../components/layout";
import { useQuery } from "../lib/hooks";
import { baseName, relTime, RUN_LABEL, RUN_TONE, triggerText, type Tone } from "../lib/model";
import type { Automation, AutomationEvent, AutomationOptions, Autonomy, CostSeries, EventOutcome, EventReason, FailureKind, LinkedRepo, RunStatus, WorkflowRun } from "../types";
import type { TriggerCheck } from "../connectorControlsApi";
import { connectorName } from "../components/brandMarks";

export const WORKFLOWS_SHORTCUTS: { keys: string; label: string }[] = [{ keys: "↑ / ↓", label: "Move through the automations (with the list focused)" }];

const RUNS = 12;
const RUN_ICON: Record<RunStatus, IconName> = { running: "play", waiting: "help", succeeded: "check-circle", failed: "x-circle", skipped: "circle" };
/** What an automation may do, by consequence. */
const MAY: Record<Autonomy, string> = { shell: "No model", reads: "Reads only", edits: "Edits", publishes: "Publishes" };
const ACRONYMS = new Set(["pr", "ci"]);

/** `pr-feedback` → "PR feedback". */
const title = (name: string) =>
  name
    .split(/[-_]/)
    .map((w, i) => (ACRONYMS.has(w) ? w.toUpperCase() : i === 0 ? w.charAt(0).toUpperCase() + w.slice(1) : w))
    .join(" ");

const money = (usd: number) => (usd > 0 ? `$${usd.toFixed(2)}` : "");
const EVENTS = 50;
const EVENT_ICON: Record<EventOutcome, IconName> = { fired: "check-circle", skipped: "circle", queued: "clock", dropped: "x", failed: "x-circle", expired: "help" };
const EVENT_TONE: Record<EventOutcome, Tone> = { fired: "ok", skipped: "neutral", queued: "run", dropped: "neutral", failed: "danger", expired: "neutral" };
const EVENT_LABEL: Record<EventOutcome, string> = { fired: "Fired", skipped: "Skipped", queued: "Queued", dropped: "Dropped", failed: "Failed", expired: "Expired" };
/** Why, in a few words; the row's detail says the rest. */
const REASON: Record<EventReason, string> = {
  paused: "paused",
  not_in_projects: "not one of its projects",
  hourly_cap: "hourly cap",
  daily_budget: "daily budget",
  preflight: "preflight failed",
  already_running: "a run is going on it",
  superseded: "a newer event replaced it",
  missed: "missed while asleep",
  session_busy: "a session works there",
  no_session: "no live session",
  no_messenger: "session not reachable",
  check_failed: "check failed",
  unanswered: "question unanswered",
  dismissed: "question dismissed",
  step: "its step failed",
  rate_limit: "rate limit",
  budget: "stopped at its budget",
  missing_clone: "no local clone",
  workspace: "worktree or folder not ready",
};
/** Failures that are the machine's or the account's, not the automation's: they do not count toward the pause. */
const NOT_COUNTED: Record<FailureKind, boolean> = { step: false, rate_limit: true, budget: true, missing_clone: true, workspace: true };
const fail = (app: ReturnType<typeof useApp>) => (e: unknown) => app.fail(e instanceof Error ? e.message : String(e));

function Switch({ on, label, onChange }: { on: boolean; label: string; onChange: (next: boolean) => void }) {
  return <button type="button" role="switch" className="switch" aria-checked={on} aria-label={label} title={on ? "On" : "Off"} onClick={() => onChange(!on)} />;
}

/** The last 30 days of spend as a line; nothing when it spent nothing. */
function Sparkline({ cost }: { cost: CostSeries }) {
  if (cost.total_usd <= 0) return null;
  const top = Math.max(...cost.days);
  const step = 100 / Math.max(1, cost.days.length - 1);
  const points = cost.days.map((d, i) => `${(i * step).toFixed(1)},${(30 - (d / top) * 28 - 1).toFixed(1)}`).join(" ");
  const said = `$${cost.total_usd.toFixed(2)} in the last 30 days`;
  return (
    <svg className="auto-spark" viewBox="0 0 100 30" preserveAspectRatio="none" role="img" aria-label={said}>
      <title>{said}</title>
      <polyline points={points} fill="none" stroke="currentColor" strokeWidth="1.5" vectorEffect="non-scaling-stroke" />
    </svg>
  );
}

/** Where an automation applies: repositories of a GitHub trigger, or the one folder it works in. */
function Scope({ a, repos, onChange }: { a: Automation; repos: LinkedRepo[]; onChange: (options: AutomationOptions) => void }) {
  const w = a.workflow;
  if (!w) return null;
  if (w.trigger.type === "github") {
    const value = w.trigger.repos[0] ?? "";
    const known = repos.some((r) => r.repo === value);
    return (
      <select className="auto-scope" aria-label={`Repositories for ${title(a.name)}`} value={value} onChange={(e) => onChange({ repos: e.target.value ? [e.target.value] : [] })}>
        <option value="">{repos.length ? "All repos" : "No repos linked"}</option>
        {value && !known && <option value={value}>{w.trigger.repos.join(", ")}</option>}
        {repos.map((r) => (
          <option key={r.repo} value={r.repo}>
            {r.repo}
          </option>
        ))}
      </select>
    );
  }
  if (w.workspace === "folder") {
    const cloned = repos.filter((r) => r.path);
    const current = cloned.find((r) => r.path === w.folder);
    return (
      <select className="auto-scope" aria-label={`Repository for ${title(a.name)}`} title={w.folder ?? undefined} value={current?.path ?? ""} onChange={(e) => e.target.value && onChange({ folder: e.target.value })}>
        {!current && <option value="">{a.installed && w.folder ? baseName(w.folder) : "Choose a repo"}</option>}
        {cloned.map((r) => (
          <option key={r.repo} value={r.path!}>
            {r.repo}
          </option>
        ))}
      </select>
    );
  }
  return null;
}

/** The one quiet line under a name: what it does, unless something needs saying first. */
function line(a: Automation): { text: string; danger?: boolean } {
  if (a.error) return { text: a.error, danger: true };
  if (a.state?.paused_reason) return { text: `Paused after ${a.state.paused_reason}`, danger: true };
  return { text: a.description.replace(/\.$/, "") };
}

function Detail({ a, onRun, onOptions }: { a: Automation; onRun: () => void; onOptions: (options: AutomationOptions) => void }) {
  const w = a.workflow;
  if (!w) return null;
  const at = w.trigger.type === "at" ? `${String(w.trigger.hour).padStart(2, "0")}:${String(w.trigger.minute).padStart(2, "0")}` : null;
  const trigger = triggerText(w.trigger.type === "github" ? { ...w.trigger, repos: [] } : w.trigger).replace(" · ", " ");
  const when = w.schedule ? (w.trigger.type === "manual" ? w.schedule.summary : `${trigger}; ${w.schedule.summary.charAt(0).toLowerCase()}${w.schedule.summary.slice(1)}`) : trigger;
  const facts = [
    at ? "" : when.charAt(0).toUpperCase() + when.slice(1),
    w.action.type === "project_session" ? "Messages the project's session" : w.action.type === "session" ? "Messages one session" : "",
    w.preflight ? (w.preflight.type === "shell" ? `Checks \`${w.preflight.run}\` first` : w.preflight.check === "clone" ? "Checks for a clone first" : "Checks the worktree first") : "",
    a.autonomy ? MAY[a.autonomy] : "",
    a.enabled && a.state?.next_run ? `Next ${relTime(a.state.next_run)}` : "",
    w.step.type !== "shell" ? `Up to $${w.max_cost.toFixed(2)} a run` : "",
  ].filter(Boolean);
  return (
    <div className="auto-detail">
      {a.installed && w.trigger.type !== "github" && (
        <Button icon="play" busy={!!a.state?.running_run_id} aria-label={`Run ${title(a.name)} now`} onClick={onRun}>
          Run now
        </Button>
      )}
      {at && <input className="input" type="time" aria-label="Time of day" defaultValue={at} onBlur={(e) => e.target.value && e.target.value !== at && onOptions({ at: e.target.value })} />}
      {facts.map((f) => (
        <span key={f}>{f}</span>
      ))}
      {a.installed && w.trigger.type === "connector" && <ConnectorCheck workflow={a.name} connector={w.trigger.connector} folder={w.folder} />}
    </div>
  );
}

/** A connector trigger: whether its connector can answer now, and one check on demand that lists what it finds and starts nothing. */
function ConnectorCheck({ workflow, connector, folder }: { workflow: string; connector: string; folder: string | null }) {
  const app = useApp();
  // One `claude mcp list` (seconds), only for an automation that a connector starts.
  const source = useQuery(() => api.triggerSources(folder).then((list) => list.find((s) => s.id === connector) ?? null), [connector, folder]);
  const [busy, setBusy] = useState(false);
  const [check, setCheck] = useState<TriggerCheck | null>(null);
  const run = () => {
    setBusy(true);
    api.triggerCheck(workflow, 0, true).then(
      (c) => (setBusy(false), setCheck(c)),
      (e) => (setBusy(false), app.fail(e)),
    );
  };
  const name = connectorName(connector);
  const blocked = source.data === null ? `Connect ${name} first` : source.data && !source.data.ready ? `${name}: ${source.data.reason ?? "not ready"}` : null;
  return (
    <>
      {blocked && <span className="tone-danger">{blocked}</span>}
      <Button busy={busy} disabled={!!blocked} title="One check now, on the cheapest model. Lists what it finds and starts nothing." onClick={run}>
        Check now
      </Button>
      {check && <span className={check.error ? "tone-danger" : undefined}>{check.error ?? (check.items.length ? `${check.items.length} found: ${check.items.slice(0, 3).map((i) => i.title).join(", ")}${check.items.length > 3 ? "…" : ""}` : "Nothing found")}</span>}
    </>
  );
}

/** `of`: the automation whose page lists the run, so its name is left out of the row. */
function RunRow({ run, of }: { run: WorkflowRun; of?: string }) {
  const app = useApp();
  const [open, setOpen] = useState(false);
  const sessionId = run.session_id;
  // One plain line: the output's last line is often Markdown, which a row title does not render.
  const plain = (text: string) => text.replace(/^\s*[-*#>]+\s+/, "").replace(/[`*]/g, "");
  const said = plain(run.summary ?? run.error ?? run.output_tail.trim().split("\n").pop() ?? "");
  // The error is the row's title when nothing else is: expanding says what the title did not.
  const out = [run.error && plain(run.error) !== said ? run.error : "", run.output_tail.trim()].filter(Boolean).join("\n\n");
  return (
    <li>
      <div className="row run-row" aria-expanded={sessionId ? undefined : open} {...pressable(() => (sessionId ? app.go({ view: "session", id: sessionId }) : setOpen(!open)))}>
        <span className={`row-icon tone-${RUN_TONE[run.status]}`} title={RUN_LABEL[run.status]}>
          <Icon name={RUN_ICON[run.status]} />
        </span>
        <span className="row-main">
          <span className="row-title">{said || RUN_LABEL[run.status]}</span>
          <span className="row-meta">{[of ? "" : title(run.workflow), relTime(run.started_at), run.published?.draft ? "draft" : "", run.failure && NOT_COUNTED[run.failure] ? `${REASON[run.failure]}, not counted toward pausing` : ""].filter(Boolean).join(" · ")}</span>
        </span>
        <span className="row-end run-cost">{money(run.cost_usd)}</span>
      </div>
      {open && out && <pre className="code run-out">{out}</pre>}
    </li>
  );
}

/** One event the automation saw: what it was, what became of it and why, its session and cost. */
function EventRow({ event }: { event: AutomationEvent }) {
  const app = useApp();
  const [open, setOpen] = useState(false);
  const session = event.session_id;
  const why = event.reason ? REASON[event.reason] : "";
  return (
    <li>
      <div className="row run-row" aria-expanded={session ? undefined : open} {...pressable(() => (session ? app.go({ view: "session", id: session }) : setOpen(!open)))}>
        <span className={`row-icon tone-${EVENT_TONE[event.outcome]}`} title={EVENT_LABEL[event.outcome]}>
          <Icon name={EVENT_ICON[event.outcome]} />
        </span>
        <span className="row-main">
          <span className="row-title">{event.title}</span>
          <span className="row-meta">{[EVENT_LABEL[event.outcome], why, relTime(event.occurred_at)].filter(Boolean).join(" · ")}</span>
        </span>
        <span className="row-end run-cost">{money(event.cost_usd)}</span>
      </div>
      {open && event.detail && <pre className="code run-out">{event.detail}</pre>}
    </li>
  );
}

/** The automation's Events tab, newest first. */
function Events({ name }: { name: string }) {
  const events = useQuery(() => api.automationEvents(name, EVENTS), [name]);
  if (events.error) return <p className="inline-error">{events.error}</p>;
  if (events.data && events.data.length === 0) return <Empty>No events yet</Empty>;
  return <ul className="list">{(events.data ?? []).map((e) => <EventRow key={e.id} event={e} />)}</ul>;
}

function NewAutomation({ onDone }: { onDone: () => void }) {
  const app = useApp();
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const propose = () => {
    if (!text.trim() || busy) return;
    setBusy(true);
    api
      .automationPropose(text.trim())
      .then(() => {
        app.notify("Proposed. Confirm it on Home", { label: "Open", run: () => app.go({ view: "home" }) });
        onDone();
      }, fail(app))
      .finally(() => setBusy(false));
  };
  return (
    <form
      className="auto-new"
      onSubmit={(e) => {
        e.preventDefault();
        propose();
      }}
    >
      <input className="input" autoFocus aria-label="Describe the automation" placeholder="Every weekday at 8, list my open pull requests" value={text} onChange={(e) => setText(e.target.value)} onKeyDown={(e) => e.key === "Escape" && onDone()} />
      <Button type="submit" variant="primary" busy={busy} disabled={!text.trim()}>
        Propose
      </Button>
    </form>
  );
}

/** The automation library in the list pane: each with its state and, when it is on, its next run. */
export function AutomationsPane() {
  const app = useApp();
  const automations = useQuery(() => api.automationsList(), [], "automations");
  const selected = app.route.view === "automations" ? app.route.name : undefined;
  const state = (a: Automation) => (a.error ? "error" : a.state?.paused_reason ? "paused" : a.enabled ? "on" : "off");
  const next = (a: Automation) => (a.error ? a.error : a.state?.paused_reason ? `Paused after ${a.state.paused_reason}` : a.enabled && a.state?.next_run ? `Next ${relTime(a.state.next_run)}` : a.description.replace(/\.$/, ""));
  return (
    <ListPane title="Automations" actions={<IconButton icon="plus" label="New automation" onClick={() => app.go({ view: "automations" })} />}>
      {automations.error && <p className="inline-error">{automations.error}</p>}
      <div className="pane-list">
        {(automations.data ?? []).map((a) => (
          <PaneRow
            key={a.name}
            row={`automation:${a.name}`}
            href={`#/automations/${encodeURIComponent(a.name)}`}
            active={a.name === selected}
            glyph={<Glyph kind={a.workflow?.trigger.type === "github" ? "pr" : "clock"} tone="draft" />}
            title={title(a.name)}
            phrase={next(a)}
            end={
              <span className="auto-end">
                <Sparkline cost={a.cost} />
                {state(a)}
              </span>
            }
            tall
          />
        ))}
      </div>
      {automations.data?.length === 0 && <PaneEmpty>No automations yet</PaneEmpty>}
    </ListPane>
  );
}

/** One automation with its controls and its runs; with none selected, what ran lately and the way to add one. */
export function AutomationsMain({ name }: { name?: string }) {
  const app = useApp();
  const automations = useQuery(() => api.automationsList(), [], "automations");
  const runs = useQuery(() => api.runsRecent(RUNS * 4), []);
  const repos = useQuery(() => api.repoList(), []);
  const a = name ? automations.data?.find((x) => x.name === name) : undefined;
  const [shown, setShown] = useState(RUNS);
  const [tab, setTab] = useState<"runs" | "events">("runs");
  useEffect(() => setShown(RUNS), [name]);

  const reload = () => (automations.reload(), runs.reload());
  // Every control is an edit to the automation's own file; the list is read back from disk.
  const change = (a: Automation, on: boolean, options?: AutomationOptions) => void optimistic<Automation[], unknown>("automations", (list) => list.map((x) => (x.name === a.name ? { ...x, enabled: on } : x)), api.automationEnable(a.name, on, options)).then(reload, fail(app));
  const resume = (a: Automation) => void api.automationResume(a.name).then(reload, fail(app));
  // A run can take minutes, so nothing waits on it: its row shows up as running at once.
  const runNow = (a: Automation) => {
    void api.workflowRun(a.name).then(reload, fail(app));
    setTimeout(reload, 400);
  };
  const said = a ? line(a) : null;
  const list = (runs.data ?? []).filter((r) => !name || r.workflow === name);

  return (
    <Page
      title={a ? title(a.name) : name ? "Automations" : "New automation"}
      actions={
        a ? (
          <>
            {a.state?.paused_reason ? (
              <Button variant="ghost" onClick={() => resume(a)}>
                Resume
              </Button>
            ) : null}
            {(a.enabled || (a.workflow?.workspace === "folder" && a.library)) && <Scope a={a} repos={repos.data ?? []} onChange={(options) => change(a, true, options)} />}
            {!a.error && <Switch on={a.enabled} label={title(a.name)} onChange={(on) => change(a, on)} />}
          </>
        ) : null
      }
    >
      {!a && !name && <NewAutomation onDone={() => undefined} />}
      {automations.error && <p className="inline-error">{automations.error}</p>}
      {name && automations.data && !a && <Empty>This automation no longer exists</Empty>}
      {a && said && (
        <div className="auto-one" data-automation={a.name}>
          <p className={`auto-said ${said.danger ? "tone-danger" : ""}`}>{said.text}</p>
          <Detail a={a} onRun={() => runNow(a)} onOptions={(options) => change(a, a.enabled, options)} />
        </div>
      )}
      {a && (
        <Segmented
          label="Runs or events"
          value={tab}
          onChange={setTab}
          options={[
            { value: "runs", label: "Runs" },
            { value: "events", label: "Events" },
          ]}
        />
      )}
      {a && tab === "events" ? (
        <Section className="auto-recent">
          <Events name={a.name} />
        </Section>
      ) : (
        <Section className="auto-recent">
          {runs.error && <p className="inline-error">{runs.error}</p>}
          {runs.data && list.length === 0 ? <Empty>Nothing has run yet</Empty> : <ul className="list">{list.slice(0, shown).map((r) => <RunRow key={r.id} run={r} of={name} />)}</ul>}
          {list.length > shown && (
            <Button variant="ghost" onClick={() => setShown(shown + RUNS)}>
              Show more
            </Button>
          )}
        </Section>
      )}
    </Page>
  );
}
