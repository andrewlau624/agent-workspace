// Everything working under this session, in one list: its subagents (this turn's and earlier ones), the shells and
// monitors it left running in the background, and the child sessions it started. A subagent opens to what it said
// and did; a child session opens in its own view.
import { useEffect, useMemo, useState } from "react";
import { useApp } from "../../../App";
import { api } from "../../../api";
import type { ChildSession } from "../../../agentsApi";
import { Empty, Icon, Live as LiveDot } from "../../../components/ui";
import { Markdown } from "../../../components/Markdown";
import type { Message, Session } from "../../../types";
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
}

/** The session's subagents and background tasks, newest last: Agent calls from the transcript joined to live tasks. */
export function agentEntries(messages: Message[], tasks: Record<string, TaskRun>): AgentEntry[] {
  const out = new Map<string, AgentEntry>();
  const results = new Map<string, string>();
  for (const m of messages) for (const b of m.blocks) if (b.type === "tool_result") results.set(b.tool_call_id, b.text);
  for (const m of messages)
    for (const b of m.blocks)
      if (b.type === "tool_call" && b.name === "Agent") {
        const input = (b.input ?? {}) as Record<string, unknown>;
        const task = tasks[b.id] ?? null;
        out.set(b.id, { key: b.id, name: task?.subagent_type ?? (typeof input.subagent_type === "string" ? input.subagent_type : "Agent"), description: (typeof input.description === "string" ? input.description : b.input_summary) || task?.description || "", task, result: results.get(b.id) ?? null, agent: true });
      }
  for (const [key, t] of Object.entries(tasks)) {
    if (out.has(key)) continue;
    const agent = !t.task_type || t.task_type === "local_agent";
    out.set(key, { key, name: TASK_KIND[t.task_type ?? ""] ?? t.subagent_type ?? "Agent", description: t.description, task: t, result: null, agent });
  }
  return [...out.values()];
}

const statusWord = (e: AgentEntry) => (e.task?.status === "running" ? null : e.task?.status === "failed" ? "Failed" : e.task?.status === "stopped" ? "Stopped" : null);

const childAgent = (k: ChildSession) => [k.profile_name ?? (k.harness === "opencode" ? "OpenCode" : "Claude Code"), k.model].filter(Boolean).join(" · ");
const childState = (k: ChildSession) => (k.state === "started" ? (k.session_state === "working" ? null : (k.session_state ?? "started")) : k.state.replace(/_/g, " "));

export function AgentsPanel({ session, live, kids, focus, onFocus }: { session: Session; live: Live; kids: ChildSession[]; focus: string | null; onFocus: (key: string | null) => void }) {
  const app = useApp();
  const entries = useMemo(() => agentEntries(live.messages, live.tasks), [live.messages, live.tasks]);
  const running = entries.some((e) => e.task?.status === "running");
  const now = useNow(running);
  const stop = (taskId: string) => void api.sessionStopTask(session.id, taskId).catch(app.fail);
  const background = (toolUseId: string) => void api.sessionBackgroundTask(session.id, toolUseId).then((ok) => ok || app.notify("It had already finished"), app.fail);
  const kidsWorking = kids.some((k) => k.state === "started" && (k.session_state === "working" || k.session_state === "waiting"));
  const [stopping, setStopping] = useState(false);
  const stopChildren = () => {
    setStopping(true);
    api.childrenStop(session.id).then(
      (ids) => (setStopping(false), app.notify(ids.length ? `Stopped ${ids.length} child session${ids.length === 1 ? "" : "s"}` : "Nothing to stop")),
      (e) => (setStopping(false), app.fail(e)),
    );
  };
  const open = entries.find((e) => e.key === focus);
  if (open) return <AgentDetail session={session} entry={open} now={now} onBack={() => onFocus(null)} onStop={stop} onBackground={background} />;

  const actions = (e: AgentEntry) =>
    e.task?.status === "running" && (
      <>
        {!e.task.background && e.task.tool_use_id && (
          <button type="button" className="link" title="Keep it running and give the conversation back" onClick={(ev) => (ev.stopPropagation(), background(e.task!.tool_use_id!))}>
            Background
          </button>
        )}
        <button type="button" className="link" onClick={(ev) => (ev.stopPropagation(), stop(e.task!.task_id))}>
          Stop
        </button>
      </>
    );

  return (
    <div className="panel-body agents-panel" role="tabpanel">
      {entries.length > 0 && (
        <ul className="list" aria-label="Subagents and background tasks">
          {entries.map((e) => (
            <li key={e.key} className="row agents-row" data-agent={e.key} role={e.agent ? "button" : undefined} tabIndex={e.agent ? 0 : undefined} onClick={e.agent ? () => onFocus(e.key) : undefined} onKeyDown={e.agent ? (ev) => (ev.key === "Enter" || ev.key === " ") && (ev.preventDefault(), onFocus(e.key)) : undefined}>
              <span className="row-main">
                <span className="row-title">
                  {e.name}
                  {e.description && <span className="agents-desc"> · {e.description}</span>}
                </span>
                <span className="row-meta">{[statusWord(e), e.task?.background && e.task.status === "running" ? "In the background" : null, e.task ? taskLine(e.task, now) : null].filter(Boolean).join(" · ") || (e.result ? "Done" : " ")}</span>
              </span>
              <span className="row-end">
                {e.task?.status === "running" && <LiveDot />}
                {actions(e)}
                {e.agent && <Icon name="chevron-right" size="sm" />}
              </span>
            </li>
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
                  <span className="agents-desc"> · {k.title ?? k.task}</span>
                </span>
                <span className="row-meta">{[childState(k), k.branch, k.result ?? k.error].filter(Boolean).join(" · ") || " "}</span>
              </span>
              <span className="row-end">
                {k.state === "started" && k.session_state === "working" && <LiveDot />}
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
    </div>
  );
}

function AgentDetail({ session, entry, now, onBack, onStop, onBackground }: { session: Session; entry: AgentEntry; now: number; onBack: () => void; onStop: (taskId: string) => void; onBackground: (toolUseId: string) => void }) {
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
  return (
    <div className="panel-body agents-panel" role="tabpanel">
      <div className="agents-head">
        <button type="button" className="link agents-back" onClick={onBack}>
          <Icon name="chevron-left" size="sm" />
          All
        </button>
        <span className="agents-title">
          {entry.name}
          {entry.description && <span className="agents-desc"> · {entry.description}</span>}
        </span>
        <span className="row-end">
          {t?.status === "running" && <LiveDot />}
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
      <SubagentBody task={t ?? undefined} messages={messages} />
      {messages.length === 0 && t?.status !== "running" && stored !== null && !entry.result && <Empty>Its transcript was not kept</Empty>}
      {entry.result && <Markdown className="step-result" source={entry.result} />}
    </div>
  );
}
