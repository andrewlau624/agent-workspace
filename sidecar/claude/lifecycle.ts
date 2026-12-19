// How a hosted session's turn ends and how the session goes away, apart from index.ts so it can be
// tested without a Claude Code process. The Rust side turns what this reports (`finished.failure`,
// `closed`, `tasks_running`) into the session's stop record (crates/agents/src/lifecycle).

export type Json = Record<string, unknown>;
export type SessionState = "working" | "waiting" | "background" | "idle" | "done" | "failed";

export interface QueuedItem {
  id: string;
  text: string;
  attachments: unknown[];
  queuedAt: string;
}

/** What happened during the running turn that says how it ended, from the SDK's typed fields. */
export interface TurnSignals {
  /** The user interrupted it (`interrupt`). */
  interrupted: boolean;
  /** The last `rate_limit_event` of the turn whose status was `rejected`. */
  rateLimit?: { resetsAt: number | null; rateLimitType: string | null };
  /** The `error` of the last assistant message that failed (SDKAssistantMessageError). */
  assistantError?: string;
}

/** The part of a live session this module reads and changes. */
export interface Tracked<Q extends QueuedItem = QueuedItem> {
  sessionId: string;
  state: SessionState;
  busy: boolean;
  queue: Q[];
  /** Set after a turn that was interrupted or failed: its end starts nothing; the next turn the user starts clears it. */
  holdQueue: boolean;
  /** Subagents and tasks that started (`task_started`) and have not ended, with `started_at` added. */
  tasks: Map<string, Json>;
  /** The SDK's level list of live background tasks (`background_tasks_changed`, replace semantics), nested shells included. */
  background: Map<string, Json>;
  turn: TurnSignals;
}

/** A task that still runs, as the Rust side stores it (`cockpit_core::lifecycle::RunningTask`). */
export interface RunningTask {
  task_id: string;
  description: string;
  task_type: string | null;
  parent_task_id: string | null;
  started_at: string;
}

/** Why a session's process is being closed. */
export type CloseReason = "idle" | "cap" | "shutdown" | "rewind" | "bypass" | "close" | "process_exit";

const text = (v: unknown): string | undefined => (typeof v === "string" ? v : undefined);

export function newTurnSignals(): TurnSignals {
  return { interrupted: false };
}

/** A turn starts: its signals are fresh, and a queue held since the last failed turn moves again after it. */
export function startTurn(s: Tracked): void {
  s.turn = newTurnSignals();
  s.holdQueue = false;
  s.busy = true;
}

/**
 * Claude Code started a turn by itself (a background task's notification, a peer's message): the session is busy
 * as in a turn the user started, so a message sent now queues instead of going into the turn, and a task that ends
 * meanwhile does not set it idle. A queue held since an interrupted or failed turn stays held: the user did not
 * start this one. True when this started a turn.
 */
export function startOwnTurn(s: Tracked): boolean {
  if (s.busy) return false;
  s.turn = newTurnSignals();
  s.busy = true;
  return true;
}

/**
 * The tasks running now: those started and not ended plus the SDK's background list, without the
 * ones the SDK marks `ambient` (not activity).
 */
export function runningTasks(s: Tracked): RunningTask[] {
  const byId = new Map<string, RunningTask>();
  for (const [taskId, raw] of [...s.tasks, ...s.background]) {
    if (raw.ambient === true) continue;
    const seen = byId.get(taskId);
    byId.set(taskId, {
      task_id: taskId,
      description: text(raw.description) ?? seen?.description ?? "",
      task_type: text(raw.task_type) ?? seen?.task_type ?? null,
      parent_task_id: text(raw.parent_task_id) ?? seen?.parent_task_id ?? null,
      started_at: seen?.started_at ?? text(raw.started_at) ?? new Date().toISOString(),
    });
  }
  return [...byId.values()];
}

const ENDED = new Set(["completed", "failed", "killed", "stopped"]);

/** Applies a `system` message about tasks. True when the set of running tasks changed. */
export function trackTask(s: Tracked, raw: Json, now = new Date().toISOString()): boolean {
  const taskId = text(raw.task_id);
  switch (raw.subtype) {
    case "task_started":
      if (!taskId) return false;
      s.tasks.set(taskId, { ...raw, started_at: now });
      return true;
    case "task_notification":
      return taskId ? ended(s, taskId) : false;
    case "task_updated":
      return taskId && ENDED.has(String((raw.patch as Json | undefined)?.status)) ? ended(s, taskId) : false;
    case "background_tasks_changed": {
      const list = Array.isArray(raw.tasks) ? (raw.tasks as Json[]) : [];
      const next = new Map<string, Json>();
      for (const task of list) {
        const id = text(task.task_id);
        if (!id) continue;
        const since = text(s.background.get(id)?.started_at) ?? text(s.tasks.get(id)?.started_at) ?? now;
        next.set(id, { ...task, started_at: since });
      }
      s.background = next;
      return true;
    }
    default:
      return false;
  }
}

function ended(s: Tracked, taskId: string): boolean {
  const a = s.tasks.delete(taskId);
  const b = s.background.delete(taskId);
  return a || b;
}

/**
 * Whether `session` is still the one hosted under its id. A session that was closed (or replaced by a reopen under the
 * same id) is not, and must not report a state: the app would take it for live again after its `closed`.
 */
export function isHosted(hosted: ReadonlyMap<string, object>, session: Pick<Tracked, "sessionId">): boolean {
  return hosted.get(session.sessionId) === session;
}

/** Where a session rests once its turn is over: `background` while something it started still runs. */
export function restingState(s: Tracked): SessionState {
  return runningTasks(s).length > 0 ? "background" : "idle";
}

/** Nothing runs: idle, or a turn that failed. Background work is not rest. */
export function atRest(s: Tracked): boolean {
  return s.state === "idle" || s.state === "failed";
}

/** Closing the process loses nothing: at rest, nothing queued, no task that closing would kill. */
export function canHibernate(s: Tracked): boolean {
  return atRest(s) && !s.busy && s.queue.length === 0 && runningTasks(s).length === 0;
}

/** Notes what an SDK message says about how the turn is going (a failed response, a rate limit). */
export function noteSignal(s: Tracked, message: Json): void {
  if (message.type === "assistant" && typeof message.error === "string" && message.parent_tool_use_id == null) s.turn.assistantError = message.error;
  if (message.type === "rate_limit_event") {
    const info = (message.rate_limit_info ?? {}) as Json;
    if (info.status === "rejected") s.turn.rateLimit = { resetsAt: typeof info.resetsAt === "number" ? info.resetsAt : null, rateLimitType: text(info.rateLimitType) ?? null };
  }
}

/** How a turn that did not succeed ended, from the result's and the turn's typed fields (never from text). */
export function turnFailure(result: Json, s: Tracked): Json {
  return {
    subtype: text(result.subtype) ?? null,
    terminalReason: text(result.terminal_reason) ?? null,
    apiErrorStatus: typeof result.api_error_status === "number" ? result.api_error_status : null,
    assistantError: s.turn.assistantError ?? null,
    rateLimited: s.turn.rateLimit !== undefined,
    rateLimitResetsAt: s.turn.rateLimit?.resetsAt ?? null,
    interrupted: s.turn.interrupted,
  };
}

/**
 * A turn ended. Returns the queued message that starts the next turn, if any. A turn that failed or
 * was interrupted starts nothing: the queue is held (not lost) until the next turn is started.
 */
export function nextAfterTurn<Q extends QueuedItem>(s: Tracked<Q>, ok: boolean): Q | undefined {
  if (!ok || s.holdQueue) {
    s.holdQueue = s.queue.length > 0;
    return undefined;
  }
  return s.queue.shift();
}

export function queueItems(s: Tracked): Json[] {
  return s.queue.map((q) => ({ id: q.id, text: q.text, attachments: q.attachments.length, queued_at: q.queuedAt }));
}

/** The `closed` event: sent before a session is removed, with everything it held, so nothing goes silently. */
export function closedEvent(s: Tracked, reason: CloseReason, pending: string[], error?: string): Json {
  return { reason, state: s.state, busy: s.busy, queue: queueItems(s), tasks: runningTasks(s), pending, error: error ?? null };
}
