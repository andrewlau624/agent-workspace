// Everything a session view knows about a session while it is open: the stored transcript, the blocks being
// streamed, what the agent is doing right now, the queue, subagents, and the notices that never reach the transcript.
import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from "react";
import { api } from "../../api";
import { humanError } from "../../lib/errors";
import { atWork } from "../../lib/model";
import { toolCapability } from "../../lib/tools";
import { applyStream, type StreamedBlock } from "../../liveTypes";
import type { LiveEvent, LiveState, Message, PermissionMode, QueuedMessage, Session, SlashCommand, TaskUsage, TodoItem } from "../../types";

export interface TaskRun {
  task_id: string;
  tool_use_id: string | null;
  description: string;
  subagent_type: string | null;
  usage: TaskUsage | null;
  summary: string | null;
  last_tool: string | null;
  status: "running" | "completed" | "failed" | "stopped";
  started: number;
  messages: Message[];
  /** SDK task kind: local_agent, local_bash, monitor, local_workflow, ... */
  task_type: string | null;
  /** Runs past the end of the turn (run_in_background shell, Monitor, backgrounded agent). */
  background: boolean;
  /** Where an ended task left its output, as `task_notification` reported it. Shown only: the output is read by task id (`sessionTaskOutput`). */
  output_file: string | null;
  /** The task of the subagent this task runs under (a subagent's own background shell), else null. */
  parent_task_id: string | null;
}

/** Something that happened in the session and is not a message: it is drawn in the conversation at the time it happened. */
export type Notice =
  | { key: string; at: number; kind: "output"; text: string; uuid: string | null }
  | { key: string; at: number; kind: "denied"; tool: string; reason: string; subagent: boolean }
  | { key: string; at: number; kind: "alert" | "info"; text: string };

export interface Activity {
  status: "compacting" | "requesting" | null;
  retry: { attempt: number; max: number; until: number } | null;
  thinking: number;
  tool: { id: string; name: string; since: number } | null;
}
const IDLE: Activity = { status: null, retry: null, thinking: 0, tool: null };

interface Data {
  blocks: StreamedBlock[];
  busy: boolean;
  since: number | null;
  activity: Activity;
  queue: QueuedMessage[];
  held: boolean;
  tasks: Record<string, TaskRun>;
  notices: Notice[];
  /** Why the last turn failed, in the SDK's words. */
  failure: string | null;
  cause: string | null;
  commands: SlashCommand[] | null;
  mode: PermissionMode | null;
  suggestion: string | null;
  /** SDK messages nobody shaped: counted, never dropped. */
  others: number;
  /** Bumped when a turn ends: what depends on the work done (changes, checkpoints) is asked for again. */
  turns: number;
}
const EMPTY: Data = { blocks: [], busy: false, since: null, activity: IDLE, queue: [], held: false, tasks: {}, notices: [], failure: null, cause: null, commands: null, mode: null, suggestion: null, others: 0, turns: 0 };

const clock = (unix: number | null) => (unix ? new Date(unix * 1000).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" }) : null);
const words = (s: string) => s.replace(/_/g, " ");
const LIMIT: Record<string, string> = { five_hour: "5-hour", seven_day: "weekly", seven_day_opus: "weekly Opus", seven_day_sonnet: "weekly Sonnet", overage: "extra usage" };

let serial = 0;
function notice(d: Data, n: { kind: "output"; text: string; uuid: string | null } | { kind: "denied"; tool: string; reason: string; subagent: boolean } | { kind: "alert" | "info"; text: string }, key?: string): Data {
  const made = { ...n, key: key ?? `n${++serial}`, at: Date.now() } as Notice;
  return { ...d, notices: [...d.notices.filter((x) => x.key !== made.key), made] };
}
const task = (d: Data, key: string, patch: Partial<TaskRun>): Data => {
  const now = d.tasks[key] ?? { task_id: key, tool_use_id: null, description: "", subagent_type: null, usage: null, summary: null, last_tool: null, status: "running" as const, started: Date.now(), messages: [], task_type: null, background: false, output_file: null, parent_task_id: null };
  return { ...d, tasks: { ...d.tasks, [key]: { ...now, ...patch } } };
};
/** The tasks the session's row lists as still running (`Session.background_tasks`, kept by the lifecycle) that the
 *  live stream has not named, as task runs: what a transcript opened after the turn ended shows as running. */
export function rowTasks(session: Session, tasks: Record<string, TaskRun>): TaskRun[] {
  if (!atWork(session)) return [];
  const known = new Set(Object.values(tasks).map((t) => t.task_id));
  return session.background_tasks
    .filter((t) => !known.has(t.task_id))
    .map((t) => ({ task_id: t.task_id, tool_use_id: null, description: t.description, subagent_type: null, usage: null, summary: null, last_tool: null, status: "running" as const, started: Date.parse(t.started_at), messages: [], task_type: t.task_type, background: true, output_file: null, parent_task_id: t.parent_task_id }));
}
const taskKey = (d: Data, taskId: string, toolUseId?: string | null) => Object.keys(d.tasks).find((k) => d.tasks[k]!.task_id === taskId) ?? toolUseId ?? taskId;

function step(d: Data, ev: LiveEvent, stored: ReadonlySet<string>): Data {
  const now = Date.now();
  switch (ev.kind) {
    case "block_start":
    case "delta":
    case "block_final":
    case "stream_end": {
      const blocks = applyStream(d.blocks, ev, stored);
      if (ev.parent_tool_use_id !== null) return { ...d, blocks };
      let activity = d.activity.status === "requesting" || d.activity.retry ? { ...d.activity, status: null, retry: null } : d.activity;
      if (ev.kind === "block_start") activity = { ...activity, tool: ev.block === "tool_use" && ev.tool_use_id ? { id: ev.tool_use_id, name: ev.tool_name ?? "Tool", since: now } : null };
      return { ...d, blocks, activity, busy: true, since: d.since ?? now };
    }
    case "command_lifecycle":
      return ev.state === "started" ? { ...d, busy: true, since: now, failure: null, cause: null, activity: IDLE, suggestion: null } : d;
    case "turn_result": {
      const stopped = /^aborted|interrupt/.test(ev.terminal_reason ?? "");
      const failure = ev.ok || stopped ? null : ev.errors.filter(Boolean).join(" · ") || d.cause || [ev.terminal_reason ? words(ev.terminal_reason) : words(ev.subtype), ev.api_error_status].filter(Boolean).join(" · ");
      const next: Data = { ...d, blocks: applyStream(d.blocks, ev, stored), busy: false, since: null, activity: IDLE, failure: failure ? failure.charAt(0).toUpperCase() + failure.slice(1) : null, cause: null, turns: d.turns + 1 };
      // A stop is not announced here: the stored transcript carries it ("[Request interrupted by user]", drawn as "Stopped").
      return next;
    }
    case "assistant_error":
      return { ...d, cause: ev.text || words(ev.error) };
    case "local_command_output":
      return ev.content.trim() ? notice(d, { kind: "output", text: ev.content, uuid: ev.uuid }, ev.uuid ?? undefined) : d;
    case "queue_changed":
      return { ...d, queue: ev.items, held: ev.held };
    case "queue_delivered":
      return { ...d, queue: d.queue.filter((q) => q.id !== ev.id) };
    case "secrets_redacted": {
      const list = ev.names.map((n) => `{{secret:${n}}}`).join(", ");
      return notice(d, { kind: "info", text: `Hidden from the agent: ${list}. It can still use ${ev.names.length === 1 ? "it" : "them"} in commands and files.` }, `secrets:${ev.names.join(",")}`);
    }
    case "status": {
      let next: Data = { ...d, activity: { ...d.activity, status: ev.status, retry: null }, mode: ev.permission_mode ?? d.mode };
      if (ev.compact_result === "success") next = notice(next, { kind: "info", text: "Conversation compacted" });
      if (ev.compact_result === "failed") next = notice(next, { kind: "alert", text: `Compacting failed${ev.compact_error ? `: ${ev.compact_error}` : ""}` });
      return next;
    }
    case "api_retry":
      return { ...d, cause: ev.error ? words(ev.error) : d.cause, activity: { ...d.activity, retry: { attempt: ev.attempt, max: ev.max_retries, until: now + ev.retry_delay_ms } } };
    case "thinking_tokens":
      return { ...d, activity: { ...d.activity, thinking: ev.estimated_tokens } };
    case "tool_progress":
      return ev.parent_tool_use_id !== null || d.activity.tool?.id === ev.tool_use_id ? d : { ...d, activity: { ...d.activity, tool: { id: ev.tool_use_id, name: ev.tool_name, since: now - ev.elapsed_time_seconds * 1000 } } };
    case "rate_limit": {
      if (ev.status === "allowed") return d;
      const which = LIMIT[ev.rate_limit_type ?? ""] ?? "usage";
      const resets = clock(ev.resets_at);
      const text = ev.status === "rejected" ? `The ${which} limit is reached${resets ? ` · resets ${resets}` : ""}` : `${ev.utilization != null ? `${Math.round(ev.utilization * 100)}% of the` : "Close to the"} ${which} limit${resets ? ` · resets ${resets}` : ""}`;
      return notice(d, { kind: ev.status === "rejected" ? "alert" : "info", text }, `rate:${ev.rate_limit_type}:${ev.status}`);
    }
    case "auth_status":
      return ev.error ? notice(d, { kind: "alert", text: ev.error }, "auth") : ev.is_authenticating ? notice(d, { kind: "info", text: "Signing in" }, "auth") : d;
    case "permission_denied":
      return notice(d, { kind: "denied", tool: ev.tool_name, reason: ev.decision_reason || ev.message, subagent: ev.agent_id !== null }, `denied:${ev.tool_use_id}`);
    case "commands_changed":
      return { ...d, commands: ev.commands };
    case "task_started":
      return task(d, ev.tool_use_id ?? ev.task_id, { task_id: ev.task_id, tool_use_id: ev.tool_use_id, description: ev.description, subagent_type: ev.subagent_type, status: "running", started: now, task_type: ev.task_type, background: ev.is_backgrounded, parent_task_id: ev.parent_task_id });
    case "task_progress":
      return task(d, taskKey(d, ev.task_id, ev.tool_use_id), { task_id: ev.task_id, description: ev.description || undefined, usage: ev.usage, summary: ev.summary, last_tool: ev.last_tool_name });
    case "task_updated": {
      const s = ev.patch.status;
      const status = s === "completed" ? "completed" : s === "failed" ? "failed" : s === "killed" ? "stopped" : undefined;
      return task(d, taskKey(d, ev.task_id), { ...(status ? { status } : {}), ...(ev.patch.description ? { description: ev.patch.description } : {}), ...(ev.patch.is_backgrounded ? { background: true } : {}) } as Partial<TaskRun>);
    }
    case "background_tasks_changed": {
      // Level signal with replace semantics: the payload is every live background task.
      const live = new Set(ev.tasks.map((t) => t.task_id));
      let next = d;
      for (const k of Object.keys(d.tasks)) {
        const t = d.tasks[k]!;
        if (t.background && t.status === "running" && !live.has(t.task_id)) next = task(next, k, { status: "completed" });
      }
      for (const t of ev.tasks) next = task(next, taskKey(next, t.task_id), { task_id: t.task_id, description: t.description || next.tasks[taskKey(next, t.task_id)]?.description || "", subagent_type: t.subagent_type, task_type: t.task_type, background: true, status: "running", parent_task_id: t.parent_task_id });
      return next;
    }
    case "task_notification":
      return task(d, taskKey(d, ev.task_id, ev.tool_use_id), { task_id: ev.task_id, status: ev.status, summary: ev.summary || null, output_file: ev.output_file || null, ...(ev.usage ? { usage: ev.usage } : {}) });
    case "subagent_message": {
      const key = ev.parent_tool_use_id;
      const with_ = d.tasks[key] ? d : task(d, key, { tool_use_id: key, subagent_type: ev.subagent_type });
      return task(with_, key, { messages: [...with_.tasks[key]!.messages, ev.message] });
    }
    case "notification":
      return /high|immediate/.test(ev.priority) && ev.text.trim() ? notice(d, { kind: "info", text: ev.text.replace(/\s*·\s*ctrl\+\w+ to .*$/i, "") }, `note:${ev.key}`) : d;
    case "model_refusal":
      return notice(d, { kind: "alert", text: ev.content || "The model declined to answer" });
    case "session_writes_lost":
      return notice(d, { kind: "alert", text: "Part of this conversation could not be saved" }, "writes-lost");
    case "prompt_suggestion":
      return { ...d, suggestion: ev.suggestion };
    case "other":
      return { ...d, others: d.others + 1 };
    default:
      return d;
  }
}

type Action = { type: "events"; batch: LiveEvent[]; stored: ReadonlySet<string> } | { type: "state"; state: LiveState } | { type: "stored"; stored: ReadonlySet<string> } | { type: "sent" } | { type: "rewound"; at: number } | { type: "reset" };
function reduce(d: Data, a: Action): Data {
  switch (a.type) {
    case "events":
      return a.batch.reduce((acc, ev) => step(acc, ev, a.stored), d);
    case "stored": {
      const blocks = d.blocks.filter((b) => !(b.final_uuid && a.stored.has(b.final_uuid)));
      return blocks.length === d.blocks.length ? d : { ...d, blocks };
    }
    case "state": {
      if (!a.state.live) return d;
      let next: Data = { ...d, busy: d.busy || a.state.busy, since: d.since ?? (a.state.busy ? Date.now() : null), queue: a.state.queue, held: a.state.queue_held, mode: a.state.permission_mode ?? d.mode };
      for (const ev of a.state.streaming) next = { ...next, blocks: applyStream(next.blocks, ev) };
      for (const ev of a.state.tasks) next = d.tasks[ev.tool_use_id ?? ev.task_id] ? next : step(next, ev, new Set());
      return next;
    }
    case "sent":
      return { ...d, failure: null, cause: null };
    case "rewound":
      return { ...d, blocks: [], failure: null, notices: d.notices.filter((n) => n.at < a.at) };
    case "reset":
      return EMPTY;
  }
}

export interface Live extends Data {
  messages: Message[];
  /** Stream keys by the id of the stored message that replaced a streamed block: the row keeps its key, so nothing is redrawn. */
  aliases: ReadonlyMap<string, string>;
  loadError: string | null;
  checklist: TodoItem[];
  /** Reads the transcript again from the start (after a rewind, or a failed load). */
  refollow: (rewoundAt?: number) => void;
  /** Bytes of earlier conversation that were not loaded (a long transcript opens at its end). */
  earlier: number;
  /** Reads the whole transcript instead of its end. */
  loadAll: () => void;
  /** Messages read but let go to stay within HELD; `trimmedUsers` of them were yours. */
  trimmed: number;
  trimmedUsers: number;
  /** Holds HELD more messages and reads the transcript again from its start to fill them. */
  loadEarlier: () => void;
  sent: () => void;
}

/**
 * A transcript file larger than this opens at its end: the last 16 MB are read and shown, the rest
 * on request. Measured on a 114 MB transcript: opening it whole peaked at 470 MB in the app and
 * 300 MB in the web view (docs/audit/memory.md).
 */
const TAIL_BYTES = 16 * 1024 * 1024;

/**
 * At most this many messages are held per session; older ones are let go as new ones arrive and are read again on
 * request (scrolling to the top, or "Load earlier"). Six sessions stay mounted (components/shell/Kept.tsx), so this
 * and TAIL_BYTES are what bound the transcript memory of the window (docs/DESIGN.md, "Nothing reloads").
 */
export const HELD = 1000;

/**
 * A task can run only while its session is at work. When the session is not (its process ended: the app quit, it
 * crashed, it was stopped), no "task ended" event ever comes, so a task the stream left running is settled as stopped
 * here, once, for every view that reads `live.tasks`. `live.busy` counts as at work: the stream knows a turn started
 * before the session's row does.
 */
export function settleTasks<L extends Pick<Live, "tasks" | "busy">>(live: L, session: Session | undefined): L {
  if (!session || atWork(session) || live.busy) return live;
  const running = Object.entries(live.tasks).filter(([, t]) => t.status === "running");
  if (running.length === 0) return live;
  return { ...live, tasks: { ...live.tasks, ...Object.fromEntries(running.map(([k, t]) => [k, { ...t, status: "stopped" as const }])) } };
}

export function useLive(sessionId: string): Live {
  const [messages, setMessages] = useState<Message[]>([]);
  const [data, dispatch] = useReducer(reduce, EMPTY);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [checklist, setChecklist] = useState<TodoItem[]>([]);
  const [follow, setFollow] = useState(0);
  const [earlier, setEarlier] = useState(0);
  /** The session whose whole transcript the user asked for. */
  const [wholeOf, setWholeOf] = useState<string | null>(null);
  const whole = wholeOf === sessionId;
  const [held, setHeld] = useState<{ of: string; n: number }>({ of: sessionId, n: HELD });
  const limit = held.of === sessionId ? held.n : HELD;
  const [trimmed, setTrimmed] = useState({ all: 0, users: 0 });
  const ids = useRef(new Set<string>());
  const aliases = useRef(new Map<string, string>());

  useEffect(() => {
    // One stream carries the history and then the live tail, so nothing can fall between the two.
    const seen = new Set<string>();
    ids.current = seen;
    let got = false;
    let live = true;
    setMessages([]);
    setLoadError(null);
    setEarlier(0);
    setTrimmed({ all: 0, users: 0 });
    let list: Message[] = [];
    let dropped = 0;
    let droppedUsers = 0;
    const todos = () => void api.sessionChecklist(sessionId).then((t) => live && setChecklist(t), () => {});
    todos();
    const onBatch = (batch: Message[]) => {
      if (!got) setLoadError(null);
      got = true;
      const fresh = batch.filter((m) => m.id === null || (!seen.has(m.id) && seen.add(m.id)));
      if (fresh.length === 0) return;
      list = [...list, ...fresh];
      if (list.length > limit) {
        const gone = list.slice(0, list.length - limit);
        dropped += gone.length;
        droppedUsers += gone.filter((m) => m.role === "user" && m.blocks.some((b) => b.type === "text")).length;
        list = list.slice(-limit);
        setTrimmed({ all: dropped, users: droppedUsers });
      }
      setMessages(list);
      dispatch({ type: "stored", stored: seen });
      if (fresh.some((m) => m.blocks.some((b) => (b.type === "tool_call" && toolCapability(b.name) === "tracks") || (b.type === "tool_result" && (b.detail?.kind === "todos" || b.detail?.kind === "task_change"))))) todos();
    };
    const off = api.transcriptFollow(sessionId, onBatch, whole ? undefined : { bytes: TAIL_BYTES, onSkipped: (bytes) => live && setEarlier(bytes) });
    // The stream reports nothing when it cannot start. If it stays silent, ask once (the end of the
    // transcript is enough to find out) and show why.
    const probe = setTimeout(() => {
      if (!got) api.transcriptTail(sessionId).catch((e) => live && setLoadError(humanError(e)));
    }, 1500);
    return () => ((live = false), clearTimeout(probe), off());
  }, [sessionId, follow, whole, limit]);

  useEffect(() => {
    let live = true;
    dispatch({ type: "reset" });
    aliases.current = new Map();
    const off = api.sessionLiveFollow(sessionId, (batch) => {
      if (!live) return;
      for (const ev of batch) if (ev.kind === "block_final" && ev.uuid && ev.parent_tool_use_id === null) aliases.current.set(ev.uuid, `s:${ev.message_id}:${ev.index}`);
      dispatch({ type: "events", batch, stored: ids.current });
    });
    // Nothing is replayed: a turn already running is picked up once.
    void api.sessionLiveState(sessionId).then((state) => live && dispatch({ type: "state", state }), () => {});
    return () => ((live = false), off());
  }, [sessionId]);

  const refollow = useCallback((rewoundAt?: number) => {
    if (rewoundAt !== undefined) dispatch({ type: "rewound", at: rewoundAt });
    setFollow((n) => n + 1);
  }, []);
  const sent = useCallback(() => dispatch({ type: "sent" }), []);
  const loadAll = useCallback(() => setWholeOf(sessionId), [sessionId]);
  const loadEarlier = useCallback(() => {
    setHeld((now) => ({ of: sessionId, n: (now.of === sessionId ? now.n : HELD) + HELD }));
    setWholeOf(sessionId);
  }, [sessionId]);
  return useMemo(
    () => ({ ...data, messages, aliases: aliases.current, loadError, checklist, refollow, sent, earlier, loadAll, trimmed: trimmed.all, trimmedUsers: trimmed.users, loadEarlier }),
    [data, messages, loadError, checklist, refollow, sent, earlier, loadAll, trimmed, loadEarlier],
  );

}
