// Everything working under this session, in one list: its subagents (this turn's and earlier ones), the shells and
// monitors it left running in the background, and the child sessions it started. A subagent opens to what it said
// and did, a shell or monitor to its output; a child session opens in its own view.
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type RefObject } from "react";
import { useApp } from "../../../App";
import { api } from "../../../api";
import type { ChildSession, ProfileEntry } from "../../../agentsApi";
import { Button, Chip, Dialog, Empty, Icon, Live as LiveDot } from "../../../components/ui";
import { humanError } from "../../../lib/errors";
import { childAtWork, HARNESS_NAME, keptWorktree } from "../../../lib/model";
import { useQuery } from "../../../lib/hooks";
import { choiceChip, modelLabel } from "../../../lib/routing";
import { Markdown } from "../../../components/Markdown";
import type { Message, Session, TaskOutput } from "../../../types";
import type { Live, TaskRun } from "../live";
import { SubagentBody, taskLine, useNow } from "../Work";

/** A task kind as people say it; agents are named by their type instead. */
export const TASK_KIND: Record<string, string> = { local_bash: "Shell", monitor: "Monitor", local_workflow: "Workflow", mcp_task: "Tool" };

export interface AgentEntry {
  /** The Agent call's tool_use_id, else the task id. */
  key: string;
  name: string;
  description: string;
  task: TaskRun | null;
  /** The Agent call's result, once it returned. */
  result: string | null;
  /** An Agent call (has a transcript to open) rather than a shell or monitor. */
  agent: boolean;
  /** The model it runs on: the Agent call's own choice, else the model of the agent profile it is (see `withProfileModels`). */
  model: string | null;
}

/** What to call a task. Claude Code reports a Monitor as a local_bash task, so the tool that started it decides. */
export const taskKind = (t: TaskRun, toolName?: string): string | null => (toolName === "Monitor" ? "Monitor" : (TASK_KIND[t.task_type ?? ""] ?? t.subagent_type));

const taskEntry = (key: string, t: TaskRun, toolName?: string): AgentEntry => {
  const agent = !t.task_type || t.task_type === "local_agent";
  return { key, name: taskKind(t, toolName) ?? "Agent", description: t.description, task: t, result: null, agent, model: null };
};

/** The tasks a subagent started itself (its own background shells), by the subagent's task id; all of them with `null`. */
const subtasks = (tasks: Record<string, TaskRun>, parentTaskId: string | null) =>
  Object.entries(tasks)
    .filter(([, t]) => (parentTaskId ? t.parent_task_id === parentTaskId : !!t.parent_task_id))
    .map(([key, t]) => taskEntry(key, t));

/** The session's subagents and background tasks, newest last: Agent calls from the transcript joined to live tasks.
 *  A subagent's own tasks are listed under it (`subtasks`), not here. */
export function agentEntries(messages: Message[], tasks: Record<string, TaskRun>): AgentEntry[] {
  const out = new Map<string, AgentEntry>();
  const results = new Map<string, string>();
  const tools = new Map<string, string>();
  for (const m of messages) for (const b of m.blocks) if (b.type === "tool_result") results.set(b.tool_call_id, b.text);
  else if (b.type === "tool_call") tools.set(b.id, b.name);
  for (const m of messages)
    for (const b of m.blocks)
      if (b.type === "tool_call" && b.name === "Agent") {
        const input = (b.input ?? {}) as Record<string, unknown>;
        const task = tasks[b.id] ?? null;
        out.set(b.id, { key: b.id, name: task?.subagent_type ?? (typeof input.subagent_type === "string" ? input.subagent_type : "Agent"), description: (typeof input.description === "string" ? input.description : b.input_summary) || task?.description || "", task, result: results.get(b.id) ?? null, agent: true, model: typeof input.model === "string" ? input.model : null });
      }
  for (const [key, t] of Object.entries(tasks)) if (!out.has(key) && !t.parent_task_id) out.set(key, taskEntry(key, t, t.tool_use_id ? tools.get(t.tool_use_id) : undefined));
  return [...out.values()];
}

/** The name the Agent tool knows a profile by (`profiles::service::subagent_name`). */
const subagentName = (profileName: string) => profileName.toLowerCase().split(/[^a-z0-9]+/).filter(Boolean).join("-");

/** Subagents that are agent profiles get the profile's model when the Agent call chose none. */
const withProfileModels = (entries: AgentEntry[], profiles: ProfileEntry[]): AgentEntry[] => {
  const models = new Map(profiles.filter((p) => p.harness === "claude_code" && p.subagent && p.model).map((p) => [subagentName(p.name), p.model!]));
  return entries.map((e) => (e.agent && !e.model && models.has(e.name) ? { ...e, model: models.get(e.name)! } : e));
};

/** A shell or monitor: it opens to what it wrote. */
const hasOutput = (e: AgentEntry) => !e.agent && (e.task?.task_type === "local_bash" || e.task?.task_type === "monitor");
const opens = (e: AgentEntry) => e.agent || hasOutput(e);

const statusWord = (e: AgentEntry) => (e.task?.status === "running" ? null : e.task?.status === "failed" ? "Failed" : e.task?.status === "stopped" ? "Stopped" : null);

const childAgent = (k: ChildSession) => [k.profile_name ?? (k.harness ? HARNESS_NAME[k.harness] : "Claude Code"), k.model && modelLabel({ harness: k.harness ?? "claude_code", model: k.model })].filter(Boolean).join(" · ");
/** Why it runs this model, shown only when routed or picked by the agent or you. */
const childChoice = (k: ChildSession) => {
  const chip = choiceChip(k.model_choice);
  const title = k.model_choice?.source === "routed" ? "Usage was near the plan's limit, so the app ran it on your first fallback model (Settings → Usage)" : k.model_choice?.source === "agent" ? "The agent chose this model" : "You chose this model";
  return chip && <Chip title={title}>{chip}</Chip>;
};
const childState = (k: ChildSession) => (k.state === "started" ? (childAtWork(k) ? null : (k.session_state ?? "started")) : k.state.replace(/_/g, " "));

export function AgentsPanel({ session, live, kids, focus, onFocus }: { session: Session; live: Live; kids: ChildSession[]; focus: string | null; onFocus: (key: string | null) => void }) {
  const app = useApp();
  const profiles = useQuery(() => api.profilesList(), [], "profiles").data;
  const entries = useMemo(() => withProfileModels(agentEntries(live.messages, live.tasks), profiles ?? []), [live.messages, live.tasks, profiles]);
  const running = Object.values(live.tasks).some((t) => t.status === "running");
  const now = useNow(running);
  const stop = (taskId: string) => void api.sessionStopTask(session.id, taskId).catch(app.fail);
  const background = (toolUseId: string) => void api.sessionBackgroundTask(session.id, toolUseId).then((ok) => ok || app.notify("It had already finished"), app.fail);
  const kidsWorking = kids.some((k) => childAtWork(k) || (k.state === "started" && k.session_state === "waiting"));
  const [stopping, setStopping] = useState(false);
  const stopChildren = () => {
    setStopping(true);
    api.childrenStop(session.id).then(
      (ids) => (setStopping(false), app.notify(ids.length ? `Stopped ${ids.length} child session${ids.length === 1 ? "" : "s"}` : "Nothing to stop")),
      (e) => (setStopping(false), app.fail(e)),
    );
  };
  // A kept worktree (its removal was refused, usually for uncommitted work) can be removed anyway, after a confirm.
  const [removing, setRemoving] = useState<ChildSession | null>(null);
  const removeWorktree = (k: ChildSession) => {
    setRemoving(null);
    api.childRemoveWorktree(k.id, true).then(() => app.notify(`Removed the worktree of ${k.title ?? k.task}`), app.fail);
  };
  const open = entries.find((e) => e.key === focus) ?? subtasks(live.tasks, null).find((e) => e.key === focus);
  if (open) {
    // A subagent's own task goes back to that subagent.
    const parent = open.task?.parent_task_id ? Object.keys(live.tasks).find((k) => live.tasks[k]!.task_id === open.task!.parent_task_id) : undefined;
    const own = open.agent && open.task ? subtasks(live.tasks, open.task.task_id) : [];
    return <AgentDetail session={session} entry={open} own={own} now={now} back={parent ? (entries.find((e) => e.key === parent)?.name ?? "Back") : "All"} onBack={() => onFocus(parent ?? null)} onOpen={onFocus} onStop={stop} onBackground={background} />;
  }

  return (
    <div className="panel-body agents-panel" role="tabpanel">
      {entries.length > 0 && (
        <ul className="list" aria-label="Subagents and background tasks">
          {entries.map((e) => (
            <EntryRow key={e.key} entry={e} now={now} onOpen={onFocus} onStop={stop} onBackground={background} />
          ))}
        </ul>
      )}
      {kids.length > 0 && (
        <ul className="list" aria-label="Child sessions">
          {kids.map((k) => (
            <li key={k.id} className="row agents-row" role={k.session_id ? "button" : undefined} tabIndex={k.session_id ? 0 : undefined} onClick={k.session_id ? () => app.go({ view: "session", id: k.session_id! }) : undefined} onKeyDown={k.session_id ? (ev) => ev.key === "Enter" && app.go({ view: "session", id: k.session_id! }) : undefined}>
              <span className="row-main">
                <span className="row-title">
                  {childAgent(k)}
                  {childChoice(k)}
                  <span className="agents-desc"> · {k.title ?? k.task}</span>
                </span>
                <span className="row-meta">{[childState(k), k.branch, keptWorktree(k) ? `Worktree kept: ${k.error}` : (k.result ?? k.error)].filter(Boolean).join(" · ") || " "}</span>
              </span>
              <span className="row-end">
                {keptWorktree(k) && (
                  <button type="button" className="link" onClick={(ev) => (ev.stopPropagation(), setRemoving(k))}>
                    Remove worktree anyway
                  </button>
                )}
                {childAtWork(k) && <LiveDot />}
                {k.session_id && <Icon name="arrow-right" size="sm" />}
              </span>
            </li>
          ))}
        </ul>
      )}
      {kidsWorking && (
        <button type="button" className="link agents-stop-all" disabled={stopping} onClick={stopChildren}>
          Stop child sessions
        </button>
      )}
      {entries.length === 0 && kids.length === 0 && <Empty>Nothing has run under this session yet</Empty>}
      {removing && (
        <Dialog
          title="Remove the worktree anyway?"
          onClose={() => setRemoving(null)}
          footer={
            <>
              <Button onClick={() => setRemoving(null)}>Keep it</Button>
              <Button variant="danger" onClick={() => removeWorktree(removing)}>
                Remove
              </Button>
            </>
          }
        >
          <p>{removing.worktree_path ?? "The worktree"} was kept: {removing.error}. Removing it anyway deletes the folder and anything not committed in it.</p>
        </Dialog>
      )}
    </div>
  );
}

/** One subagent, shell or monitor: it opens when there is something to open; a running one can be stopped (or backgrounded). */
function EntryRow({ entry: e, now, onOpen, onStop, onBackground }: { entry: AgentEntry; now: number; onOpen: (key: string) => void; onStop: (taskId: string) => void; onBackground: (toolUseId: string) => void }) {
  return (
    <li className="row agents-row" data-agent={e.key} role={opens(e) ? "button" : undefined} tabIndex={opens(e) ? 0 : undefined} onClick={opens(e) ? () => onOpen(e.key) : undefined} onKeyDown={opens(e) ? (ev) => (ev.key === "Enter" || ev.key === " ") && (ev.preventDefault(), onOpen(e.key)) : undefined}>
      <span className="row-main">
        <span className="row-title">
          {[e.name, e.model].filter(Boolean).join(" · ")}
          {e.description && <span className="agents-desc"> · {e.description}</span>}
        </span>
        <span className="row-meta">{[statusWord(e), e.task?.background && e.task.status === "running" ? "In the background" : null, e.task ? taskLine(e.task, now) : null].filter(Boolean).join(" · ") || (e.result ? "Done" : " ")}</span>
      </span>
      <span className="row-end">
        {e.task?.status === "running" && <LiveDot />}
        {e.task?.status === "running" && (
          <>
            {!e.task.background && e.task.tool_use_id && (
              <button type="button" className="link" title="Keep it running and give the conversation back" onClick={(ev) => (ev.stopPropagation(), onBackground(e.task!.tool_use_id!))}>
                Background
              </button>
            )}
            <button type="button" className="link" onClick={(ev) => (ev.stopPropagation(), onStop(e.task!.task_id))}>
              Stop
            </button>
          </>
        )}
        {opens(e) && <Icon name="chevron-right" size="sm" />}
      </span>
    </li>
  );
}

function AgentDetail(props: { session: Session; entry: AgentEntry; own: AgentEntry[]; now: number; back: string; onBack: () => void; onOpen: (key: string) => void; onStop: (taskId: string) => void; onBackground: (toolUseId: string) => void }) {
  const { session, entry, own, now, back, onBack, onOpen, onStop, onBackground } = props;
  const t = entry.task;
  const liveMessages = t?.messages ?? [];
  // A subagent of an earlier turn (or from before the app opened this session) is read from its own transcript.
  const [stored, setStored] = useState<Message[] | null>(null);
  useEffect(() => {
    if (!entry.agent || liveMessages.length > 0 || t?.status === "running") return;
    let gone = false;
    api.sessionSubagentMessages(session.id, entry.key).then((m) => gone || setStored(m), () => gone || setStored([]));
    return () => void (gone = true);
  }, [session.id, entry.key, entry.agent, liveMessages.length, t?.status]);
  const messages = liveMessages.length > 0 ? liveMessages : (stored ?? []);
  const output = hasOutput(entry);
  const body = useRef<HTMLDivElement>(null);
  return (
    <div ref={body} className="panel-body agents-panel" role="tabpanel">
      <div className="agents-head">
        <button type="button" className="link agents-back" onClick={onBack}>
          <Icon name="chevron-left" size="sm" />
          {back}
        </button>
        <span className="agents-title">
          {[entry.name, entry.model].filter(Boolean).join(" · ")}
          {entry.description && <span className="agents-desc"> · {entry.description}</span>}
        </span>
        <span className="row-end">
          {t?.status === "running" && <LiveDot />}
          {output && t && t.status !== "running" && <span>{t.status.charAt(0).toUpperCase() + t.status.slice(1)}</span>}
          {t && taskLine(t, now) && <span>{taskLine(t, now)}</span>}
          {t?.status === "running" && !t.background && t.tool_use_id && (
            <button type="button" className="link" onClick={() => onBackground(t.tool_use_id!)}>
              Background
            </button>
          )}
          {t?.status === "running" && (
            <button type="button" className="link" onClick={() => onStop(t.task_id)}>
              Stop
            </button>
          )}
        </span>
      </div>
      {own.length > 0 && (
        <ul className="list agents-subtasks" aria-label="Its shells and monitors">
          {own.map((c) => (
            <EntryRow key={c.key} entry={c} now={now} onOpen={onOpen} onStop={onStop} onBackground={onBackground} />
          ))}
        </ul>
      )}
      {output && t ? (
        <TaskOutputBody sessionId={session.id} task={t} scroller={body} />
      ) : (
        <SubagentBody task={t ?? undefined} messages={messages} />
      )}
      {!output && messages.length === 0 && t?.status !== "running" && stored !== null && !entry.result && <Empty>Its transcript was not kept</Empty>}
      {entry.result && <Markdown className="step-result" source={entry.result} />}
    </div>
  );
}

const POLL_MS = 1500;

/** What a shell or monitor wrote: polled while it runs, read once more in full (its last 64 KB) when it ends. */
function TaskOutputBody({ sessionId, task, scroller }: { sessionId: string; task: TaskRun; scroller: RefObject<HTMLDivElement | null> }) {
  const running = task.status === "running";
  const [out, setOut] = useState<TaskOutput | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let gone = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    // Once it ended, the full read waits for the backend to have the file the session reported: a few more tries.
    let tries = running ? Infinity : 5;
    const tick = () =>
      api.sessionTaskOutput(sessionId, task.task_id).then(
        (o) => {
          if (gone) return;
          setOut(o);
          setError(null);
          if (!o.done && --tries > 0) timer = setTimeout(tick, POLL_MS);
        },
        (e) => {
          if (gone) return;
          setError(humanError(e));
          if (--tries > 0) timer = setTimeout(tick, POLL_MS);
        },
      );
    void tick();
    return () => ((gone = true), clearTimeout(timer));
  }, [sessionId, task.task_id, running]);

  // Stays at the end as it grows, unless the reader scrolled up.
  const pinned = useRef(true);
  useEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const onScroll = () => void (pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24);
    el.addEventListener("scroll", onScroll, { passive: true });
    return () => el.removeEventListener("scroll", onScroll);
  }, [scroller]);
  useLayoutEffect(() => {
    const el = scroller.current;
    if (el && pinned.current && running) el.scrollTop = el.scrollHeight;
  }, [out?.text, running, scroller]);

  return (
    <>
      {task.summary && !running && <p className="row-meta agents-summary">{task.summary}</p>}
      {out?.truncated && <p className="row-meta">Showing the end of the output</p>}
      {out?.text ? <pre className="code step-code step-out agents-output">{out.text}</pre> : out && <Empty>{running ? "No output yet" : "It wrote nothing"}</Empty>}
      {error && <p className="row-meta">{error}</p>}
    </>
  );
}
