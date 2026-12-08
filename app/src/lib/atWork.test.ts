import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import type { ChildSession } from "../agentsApi";
import { sessionGlyph } from "../components/glyphs";
import type { Session } from "../types";
import { rowTasks, settleTasks } from "../views/session/live";
import { atWork, childAtWork, homeSplit, inTurn, sessionMark } from "./model";

const session = (over: Partial<Session>): Session =>
  ({ id: "s1", harness: "claude_code", origin: "app", state: "idle", cwd: null, repo: null, branch: null, title: null, model: null, transcript_path: null, work_item_id: null, workspace_id: null, summary: null, started_at: "2026-12-08T10:00:00Z", updated_at: "2026-12-08T10:00:00Z", ended_at: null, changed_since_seen: false, stop: null, background_tasks: [], ...over }) as Session;
// The turn ended; a shell it started still runs. It changed since the user looked (its turn finished).
const background = session({ state: "background", changed_since_seen: true, background_tasks: [{ task_id: "b7", description: "make ci-local", task_type: "local_bash", parent_task_id: null, started_at: "2026-12-08T10:01:00Z" }] });

describe("a session whose turn ended while its background tasks run is running", () => {
  test("its mark, its row glyph and the rule itself say running", () => {
    expect(atWork(background)).toBe(true);
    expect(inTurn(background)).toBe(false);
    expect(sessionMark(background, false)).toBe("running");
    expect(sessionGlyph(background, false, []).kind).toBe("working");
  });
  test("Home lists it under Running, not as finished and unseen", () => {
    const { running, unseen } = homeSplit([background, session({ id: "s2", changed_since_seen: true })], new Set(), new Set());
    expect(running.map((s) => s.id)).toEqual(["s1"]);
    expect(unseen.map((s) => s.id)).toEqual(["s2"]);
  });
  test("a child in the background counts as at work", () => {
    const child = { state: "started", session_state: "background" } as ChildSession;
    expect(childAtWork(child)).toBe(true);
    expect(childAtWork({ ...child, session_state: "idle" })).toBe(false);
    expect(childAtWork({ ...child, state: "failed" })).toBe(false);
  });
  test("its transcript shows the tasks its row lists until the live stream names them", () => {
    expect(rowTasks(background, {}).map((t) => [t.task_id, t.status, t.description])).toEqual([["b7", "running", "make ci-local"]]);
    expect(rowTasks(background, { x: { ...rowTasks(background, {})[0]! } })).toEqual([]);
    expect(rowTasks(session({ background_tasks: background.background_tasks }), {})).toEqual([]);
  });
});

// Every view asks `atWork` / `inTurn` / `childAtWork` (lib/model.ts). A direct comparison of a session's (or a
// child's) state with "working" is how a background session went missing from the running lists before.
const ROOT = join(import.meta.dir, "..");
const ALLOWED = new Set(["lib/model.ts"]);
const COMPARES_WORKING = /\b(state|session_state)\s*[!=]==?\s*["']working["']|["']working["']\s*[!=]==?\s*[\w.?]*\b(state|session_state)\b/;

function sources(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return name === "mock" || name === "node_modules" ? [] : sources(path);
    return /\.(ts|tsx)$/.test(name) ? [path] : [];
  });
}

test("no view compares a session's state with \"working\" outside lib/model.ts", () => {
  const found = sources(ROOT)
    .map((path) => relative(ROOT, path))
    .filter((file) => !ALLOWED.has(file))
    .flatMap((file) => readFileSync(join(ROOT, file), "utf8").split("\n").flatMap((line, i) => (COMPARES_WORKING.test(line) ? [`${file}:${i + 1}: ${line.trim()}`] : [])));
  expect(found).toEqual([]);
});

describe("the branch mark comes from git's default branch, not the branch's name", () => {
  test("a session on its repo's default branch has no branch mark; one on another branch does", () => {
    const onMain = session({ branch: "main" });
    expect(sessionGlyph(onMain, false, [], null).kind).toBe("idle");
    expect(sessionGlyph(session({ branch: "feat/x" }), false, [], "feat/x").kind).toBe("branch");
  });
});

describe("a task cannot outlive its session's process", () => {
  const running = { task_id: "t1", tool_use_id: null, description: "make ci-local", subagent_type: null, usage: null, summary: null, last_tool: null, status: "running" as const, started: 0, messages: [], task_type: "local_bash", background: true, output_file: null, parent_task_id: null };
  test("the stream left a task running and the session stopped: the task shows as stopped", () => {
    const settled = settleTasks({ tasks: { t1: running }, busy: false }, session({ state: "idle" }));
    expect(settled.tasks.t1!.status).toBe("stopped");
    expect(settleTasks({ tasks: { t1: running }, busy: false }, session({ state: "failed" })).tasks.t1!.status).toBe("stopped");
  });
  test("while the session is at work, or the stream says a turn runs, it stays running", () => {
    expect(settleTasks({ tasks: { t1: running }, busy: false }, background).tasks.t1!.status).toBe("running");
    expect(settleTasks({ tasks: { t1: running }, busy: true }, session({ state: "idle" })).tasks.t1!.status).toBe("running");
  });
});
