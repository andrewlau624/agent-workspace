import "../styles/library.css";
import "../styles/automations.css";
import { useEffect, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Button, Empty, Icon, IconButton, Page, type IconName } from "../components/ui";
import { useListNav, useQuery } from "../lib/hooks";
import { baseName, relTime, RUN_LABEL, RUN_TONE, triggerText } from "../lib/model";
import type { Automation, AutomationOptions, Autonomy, LinkedRepo, RunStatus, WorkflowRun } from "../types";

export const WORKFLOWS_SHORTCUTS: { keys: string; label: string }[] = [
  { keys: "j / k", label: "Select an automation" },
  { keys: "↵", label: "Open or close the selected automation" },
];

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
const fail = (app: ReturnType<typeof useApp>) => (e: unknown) => app.fail(e instanceof Error ? e.message : String(e));

function Switch({ on, label, onChange }: { on: boolean; label: string; onChange: (next: boolean) => void }) {
  return <button type="button" role="switch" className="switch" aria-checked={on} aria-label={label} title={on ? "On" : "Off"} onClick={() => onChange(!on)} />;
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
        <option value="">All repos</option>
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
  const when = triggerText(w.trigger.type === "github" ? { ...w.trigger, repos: [] } : w.trigger).replace(" · ", " ");
  const facts = [
    when.charAt(0).toUpperCase() + when.slice(1),
    a.autonomy ? MAY[a.autonomy] : "",
    a.enabled && a.state?.next_run ? `Next ${relTime(a.state.next_run)}` : "",
    w.step.type !== "shell" ? `Up to $${w.max_cost.toFixed(2)} a run` : "",
    a.week.runs ? `${a.week.runs} ${a.week.runs === 1 ? "run" : "runs"} this week, ${a.week.ok} ok${a.week.cost_usd ? `, ${money(a.week.cost_usd)}` : ""}` : "",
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
    </div>
  );
}

function RunRow({ run }: { run: WorkflowRun }) {
  const app = useApp();
  const [open, setOpen] = useState(false);
  const sessionId = run.session_id;
  const out = [run.error, run.output_tail.trim()].filter(Boolean).join("\n\n");
  // One plain line: the output's last line is often Markdown, which a row title does not render.
  const said = (run.summary ?? run.error ?? run.output_tail.trim().split("\n").pop() ?? "").replace(/^\s*[-*#>]+\s+/, "").replace(/[`*]/g, "");
  return (
    <li>
      <div className="row run-row" aria-expanded={sessionId ? undefined : open} onClick={() => (sessionId ? app.go({ view: "session", id: sessionId }) : setOpen(!open))}>
        <span className={`row-icon tone-${RUN_TONE[run.status]}`} title={RUN_LABEL[run.status]}>
          <Icon name={RUN_ICON[run.status]} size={14} />
        </span>
        <span className="row-main">
          <span className="row-title">{said || RUN_LABEL[run.status]}</span>
          <span className="row-meta">{[title(run.workflow), relTime(run.started_at), run.published?.draft ? "draft" : ""].filter(Boolean).join(" · ")}</span>
        </span>
        <span className="row-end run-cost">{money(run.cost_usd)}</span>
      </div>
      {open && out && <pre className="code run-out">{out}</pre>}
    </li>
  );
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
        app.notify("Proposed. Confirm it in the inbox", { label: "Open", run: () => app.go({ view: "inbox" }) });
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

export function WorkflowsView() {
  const app = useApp();
  const automations = useQuery(() => api.automationsList(), []);
  const runs = useQuery(() => api.runsRecent(RUNS * 4), []);
  const repos = useQuery(() => api.repoList(), []);
  const list = automations.data ?? [];
  const [open, setOpen] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [shown, setShown] = useState(RUNS);
  const toggle = (name: string) => setOpen((o) => (o === name ? null : name));
  const [selected, setSelected] = useListNav(list.length, (i) => toggle(list[i]!.name), !adding, -1);
  useEffect(() => document.querySelector(".auto-row[aria-selected='true']")?.scrollIntoView({ block: "nearest" }), [selected]);

  const reload = () => (automations.reload(), runs.reload());
  // Every control is an edit to the automation's own file; the list is read back from disk.
  const change = (a: Automation, on: boolean, options?: AutomationOptions) => void api.automationEnable(a.name, on, options).then(reload, fail(app));
  const resume = (a: Automation) => void api.automationResume(a.name).then(reload, fail(app));
  // A run can take minutes, so nothing waits on it: its row shows up as running at once.
  const runNow = (a: Automation) => {
    void api.workflowRun(a.name).then(reload, fail(app));
    setTimeout(reload, 400);
  };

  return (
    <Page title="Automations" actions={<IconButton icon="plus" label="New automation" active={adding} onClick={() => setAdding(!adding)} />}>
      {adding && <NewAutomation onDone={() => setAdding(false)} />}
      {automations.error && <p className="inline-error">{automations.error}</p>}
      <ul className="list">
        {list.map((a, i) => {
          const w = a.workflow;
          const said = line(a);
          return (
            <li key={a.name}>
              <div className={`row auto-row ${a.enabled ? "" : "auto-off"}`} aria-selected={i === selected} aria-expanded={open === a.name}>
                <span className="row-main" onClick={() => (setSelected(i), toggle(a.name))}>
                  <span className="row-title" title={a.path}>
                    {title(a.name)}
                  </span>
                  <span className={`row-meta ${said.danger ? "tone-danger" : ""}`} title={said.text}>
                    {said.text}
                  </span>
                </span>
                <span className="row-end">
                  {a.state?.paused_reason ? (
                    <Button variant="ghost" onClick={() => resume(a)}>
                      Resume
                    </Button>
                  ) : null}
                  {a.enabled && <Scope a={a} repos={repos.data ?? []} onChange={(options) => change(a, true, options)} />}
                  {!a.enabled && w?.workspace === "folder" && a.library && <Scope a={a} repos={repos.data ?? []} onChange={(options) => change(a, true, options)} />}
                  {!a.error && <Switch on={a.enabled} label={title(a.name)} onChange={(on) => change(a, on)} />}
                </span>
              </div>
              {open === a.name && <Detail a={a} onRun={() => runNow(a)} onOptions={(options) => change(a, a.enabled, options)} />}
            </li>
          );
        })}
      </ul>

      <section className="auto-recent">
        <div className="auto-label">Recent</div>
        {runs.error && <p className="inline-error">{runs.error}</p>}
        {runs.data?.length === 0 ? <Empty>Nothing has run yet</Empty> : <ul className="list">{runs.data?.slice(0, shown).map((r) => <RunRow key={r.id} run={r} />)}</ul>}
        {(runs.data?.length ?? 0) > shown && (
          <Button variant="ghost" onClick={() => setShown(shown + RUNS)}>
            Show more
          </Button>
        )}
      </section>
    </Page>
  );
}
