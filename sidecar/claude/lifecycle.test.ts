import { describe, expect, test } from "bun:test";
import { type QueuedItem, type Tracked, canHibernate, closedEvent, isHosted, newTurnSignals, nextAfterTurn, noteSignal, restingState, runningTasks, startOwnTurn, startTurn, trackTask, turnFailure } from "./lifecycle.ts";

function session(): Tracked {
  return { sessionId: "s1", state: "working", busy: true, queue: [], holdQueue: false, tasks: new Map(), background: new Map(), turn: newTurnSignals() };
}

const queued = (id: string, text: string): QueuedItem => ({ id, text, attachments: [{}], queuedAt: "2026-12-08T10:00:00Z" });

// Fixture SDK messages, shaped as the Agent SDK sends them.
const started = (task_id: string, description: string, task_type = "local_bash") => ({ type: "system", subtype: "task_started", task_id, description, task_type, tool_use_id: "toolu_1" });
const notified = (task_id: string) => ({ type: "system", subtype: "task_notification", task_id, status: "completed", output_file: "/tmp/out", summary: "" });

describe("background work", () => {
  test("a turn that ends with a background task rests in background, and becomes idle when it ends", () => {
    const s = session();
    expect(trackTask(s, started("b1", "make ci-local"), "2026-12-08T10:00:00Z")).toBe(true);
    s.busy = false;
    expect(restingState(s)).toBe("background");
    expect(runningTasks(s)).toEqual([{ task_id: "b1", description: "make ci-local", task_type: "local_bash", parent_task_id: null, started_at: "2026-12-08T10:00:00Z" }]);
    expect(trackTask(s, notified("b1"))).toBe(true);
    expect(restingState(s)).toBe("idle");
    expect(trackTask(s, { type: "system", subtype: "status" })).toBe(false);
  });

  test("a shell a subagent started is listed under it from the SDK's level list, and ambient tasks are not work", () => {
    const s = session();
    trackTask(s, started("a1", "Run the checks", "local_agent"), "2026-12-08T10:00:00Z");
    trackTask(s, {
      type: "system",
      subtype: "background_tasks_changed",
      tasks: [
        { task_id: "b7", task_type: "local_bash", description: "make ci-local", parent_task_id: "a1" },
        { task_id: "w1", task_type: "local_bash", description: "file watcher", ambient: true },
      ],
    }, "2026-12-08T10:01:00Z");
    // The subagent itself ends; the shell it started runs on.
    trackTask(s, notified("a1"));
    expect(runningTasks(s)).toEqual([{ task_id: "b7", description: "make ci-local", task_type: "local_bash", parent_task_id: "a1", started_at: "2026-12-08T10:01:00Z" }]);
    expect(restingState(s)).toBe("background");
    // Replace semantics: the next list without it ends it, and keeps the start time of those that stay.
    trackTask(s, { type: "system", subtype: "background_tasks_changed", tasks: [{ task_id: "b7", task_type: "local_bash", description: "make ci-local" }] }, "2026-12-08T10:09:00Z");
    expect(runningTasks(s)[0].started_at).toBe("2026-12-08T10:01:00Z");
    trackTask(s, { type: "system", subtype: "task_updated", task_id: "b7", patch: { status: "killed" } });
    expect(restingState(s)).toBe("idle");
  });
});

describe("the queue", () => {
  test("a failed turn delivers nothing and holds the queue until the next turn starts", () => {
    const s = session();
    s.queue.push(queued("q1", "also fix the lint"), queued("q2", "then push"));
    expect(nextAfterTurn(s, false)).toBeUndefined();
    expect([s.holdQueue, s.queue.length]).toEqual([true, 2]);
    // The retry (or the user) starts a turn: once it goes through, the queue moves again.
    startTurn(s);
    expect(s.holdQueue).toBe(false);
    expect(nextAfterTurn(s, true)?.id).toBe("q1");
  });

  test("a turn Claude Code starts itself makes the session busy once and keeps a held queue held", () => {
    const s = session();
    s.busy = false;
    s.holdQueue = true;
    s.queue.push(queued("q1", "x"));
    trackTask(s, started("b1", "make ci-local"));
    expect(startOwnTurn(s)).toBe(true);
    expect(startOwnTurn(s)).toBe(false);
    expect([s.busy, s.holdQueue]).toEqual([true, true]);
    // The task that woke it ends during the turn: the session is still busy, so it does not rest.
    trackTask(s, notified("b1"));
    expect(s.busy).toBe(true);
    expect(nextAfterTurn(s, true)).toBeUndefined();
  });

  test("an interrupted turn holds the queue the same way", () => {
    const s = session();
    s.queue.push(queued("q1", "x"));
    s.holdQueue = true;
    expect(nextAfterTurn(s, true)).toBeUndefined();
    expect(s.holdQueue).toBe(true);
  });
});

describe("closing", () => {
  test("shutdown and a dead process say what the session held before it goes", () => {
    const s = session();
    s.queue.push(queued("q1", "also fix the lint"));
    trackTask(s, started("b1", "make ci-local"), "2026-12-08T10:00:00Z");
    expect(closedEvent(s, "shutdown", ["req-1"])).toEqual({
      reason: "shutdown",
      state: "working",
      busy: true,
      queue: [{ id: "q1", text: "also fix the lint", attachments: 1, queued_at: "2026-12-08T10:00:00Z" }],
      tasks: [{ task_id: "b1", description: "make ci-local", task_type: "local_bash", parent_task_id: null, started_at: "2026-12-08T10:00:00Z" }],
      pending: ["req-1"],
      error: null,
    });
    const died = closedEvent(s, "process_exit", [], "Claude Code process exited with code 1");
    expect([died.reason, died.error, (died.queue as unknown[]).length]).toEqual(["process_exit", "Claude Code process exited with code 1", 1]);
  });
});

describe("how a turn failed", () => {
  test("a rejected rate limit and a failed response are read from typed fields", () => {
    const s = session();
    noteSignal(s, { type: "rate_limit_event", rate_limit_info: { status: "allowed_warning", resetsAt: 1 } });
    expect(s.turn.rateLimit).toBeUndefined();
    noteSignal(s, { type: "rate_limit_event", rate_limit_info: { status: "rejected", resetsAt: 1796742000, rateLimitType: "five_hour" } });
    noteSignal(s, { type: "assistant", error: "rate_limit", parent_tool_use_id: null, message: {} });
    noteSignal(s, { type: "assistant", error: "overloaded", parent_tool_use_id: "toolu_sub", message: {} });
    const result = { type: "result", subtype: "error_during_execution", is_error: true, terminal_reason: "api_error", api_error_status: 429, errors: ["whatever the text says"] };
    expect(turnFailure(result, s)).toEqual({ subtype: "error_during_execution", terminalReason: "api_error", apiErrorStatus: 429, assistantError: "rate_limit", rateLimited: true, rateLimitResetsAt: 1796742000, interrupted: false });
    // A new turn starts clean.
    startTurn(s);
    s.turn.interrupted = true;
    expect(turnFailure({ subtype: "error_during_execution" }, s)).toMatchObject({ rateLimited: false, assistantError: null, interrupted: true });
  });
});

describe("hibernation", () => {
  test("only a session that is at rest with nothing queued and no task is closed for being idle", () => {
    const s = session();
    s.state = "idle";
    s.busy = false;
    expect(canHibernate(s)).toBe(true);
    s.queue.push(queued("q1", "also lint"));
    expect(canHibernate(s)).toBe(false);
    s.queue.length = 0;
    trackTask(s, started("b1", "make ci-local"), "2026-12-08T10:00:00Z");
    expect(canHibernate(s)).toBe(false);
    s.tasks.clear();
    s.state = "failed";
    expect(canHibernate(s)).toBe(true);
    s.state = "background";
    expect(canHibernate(s)).toBe(false);
  });
});

describe("hosting", () => {
  test("a closed session, or one replaced by a reopen under its id, is no longer hosted and reports no state", () => {
    const first = session();
    const hosted = new Map<string, Tracked>([["s1", first]]);
    expect(isHosted(hosted, first)).toBe(true);
    hosted.delete("s1");
    expect(isHosted(hosted, first)).toBe(false);
    const reopened = session();
    hosted.set("s1", reopened);
    expect(isHosted(hosted, first)).toBe(false);
    expect(isHosted(hosted, reopened)).toBe(true);
  });
});
