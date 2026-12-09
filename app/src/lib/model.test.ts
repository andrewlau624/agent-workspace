import { expect, test } from "bun:test";
import type { ChildSession } from "../agentsApi";
import type { Session, WorkflowRun } from "../types";
import { keptWorktree, runningCallLine, runningRuns, runRoute, sessionNote } from "./model";

test("a kept worktree is a started child whose removal was refused; a failed start or a removed one is not", () => {
  const child = { id: "c1", state: "started", workspace_id: "w1", worktree_removed: false, error: "worktree has uncommitted changes" } as ChildSession;
  expect(keptWorktree(child)).toBe(true);
  expect(keptWorktree({ ...child, worktree_removed: true })).toBe(false);
  expect(keptWorktree({ ...child, error: null })).toBe(false);
  expect(keptWorktree({ ...child, state: "failed" })).toBe(false);
  expect(keptWorktree({ ...child, workspace_id: null })).toBe(false);
});

test("Home's Running adds in-progress automation runs, except a run whose session is already listed", () => {
  const run = (id: string, status: string, session_id: string | null) => ({ id, workflow: "ci-fix", status, session_id }) as WorkflowRun;
  const listed = [{ id: "s1" }] as Session[];
  const runs = [run("a", "running", null), run("b", "running", "s1"), run("c", "running", "s2"), run("d", "waiting", null), run("e", "succeeded", null)];
  expect(runningRuns(runs, listed).map((r) => r.id)).toEqual(["a", "c"]);
  expect(runRoute(run("a", "running", null))).toEqual({ view: "automations", name: "ci-fix" });
  expect(runRoute(run("c", "running", "s2"))).toEqual({ view: "session", id: "s2" });
});

test("a session's line names the call its turn waits on and how long, over its background work and its stop", () => {
  const now = Date.parse("2026-12-08T10:12:30Z");
  const call = { tool_use_id: "t1", tool: "Bash", summary: "gh run watch 12345678 --exit-status --interval 30", started_at: "2026-12-08T10:00:00Z" };
  const s = { state: "working", running_call: call, background_tasks: [], stop: null } as unknown as Session;
  expect(runningCallLine(s, now)).toBe("Bash · 13m · gh run watch 12345678 --exit-st…");
  expect(runningCallLine({ ...s, running_call: { ...call, summary: "cargo test", started_at: "2026-12-08T10:12:00Z" } }, now)).toBe("Bash · 30s · cargo test");
  expect(sessionNote({ ...s, stop: { cause: "turn_failed", detail: null, stopped_at: "2026-12-08T09:00:00Z", retry_at: null, acknowledged_at: null } }, now)).toBe("Bash · 13m · gh run watch 12345678 --exit-st…");
  expect(runningCallLine({ ...s, running_call: null }, now)).toBeNull();
});
