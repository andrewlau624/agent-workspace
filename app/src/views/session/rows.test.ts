import { describe, expect, test } from "bun:test";
import type { Message, WorkItem } from "../../types";
import { buildRows, withPrCards, type Row } from "./rows";

const T = (min: number) => new Date(Date.UTC(2026, 11, 8, 10, min)).toISOString();
const msg = (id: string, role: Message["role"], min: number, blocks: Message["blocks"]): Message => ({ id, session_id: "s", role, blocks, timestamp: T(min) });
const pr = (id: string, number: number, created: number, updated: number): WorkItem => ({ id, kind: "pr", repo: "o/app", number, title: `PR ${number}`, created_at: T(created), updated_at: T(updated), upstream_state: "open", needs_attention: false, review_decision: null }) as WorkItem;

// Two turns: 10:00–10:10 (a push through the shell, a subagent that opened another pull request) and 10:30–10:35.
const messages: Message[] = [
  msg("u1", "user", 0, [{ type: "text", text: "Ship both fixes" }]),
  msg("a1", "assistant", 2, [{ type: "tool_call", id: "c1", name: "Bash", input_summary: "", input: { command: "gh pr create --fill" } }]),
  msg("r1", "user", 3, [{ type: "tool_result", tool_call_id: "c1", text: "https://github.com/o/app/pull/7149", is_error: false }]),
  msg("a2", "assistant", 10, [{ type: "text", text: "Both are up." }]),
  msg("u2", "user", 30, [{ type: "text", text: "Thanks" }]),
  msg("a3", "assistant", 35, [{ type: "text", text: "You're welcome." }]),
];
const kinds = (rows: Row[]) => rows.map((r) => (r.kind === "pr" ? `pr:${r.pr.number}` : r.kind));

describe("buildRows", () => {
  test("a command's output is never read for pull requests", () => {
    expect(kinds(buildRows(messages, new Map(), false).rows)).toEqual(["user", "work", "text", "user", "text"]);
  });
});

describe("a turn a Stop hook blocked", () => {
  const block = (reason: string): Message["blocks"][number] => ({ type: "stop_hook_block", command: "python3 verify.py", reason });
  const call = (id: string, n: number) => msg(`a-${id}`, "assistant", n, [{ type: "tool_call", id, name: "Bash", input_summary: "", input: { command: "npm test" } }]);
  const turn = (after: Message[]): Message[] => [
    msg("u1", "user", 0, [{ type: "text", text: "Research it" }]),
    call("c1", 1),
    msg("r1", "user", 2, [{ type: "tool_result", tool_call_id: "c1", text: "ok", is_error: false }]),
    msg("a2", "assistant", 3, [{ type: "text", text: "The full report." }]),
    msg("h1", "system", 4, [block("npm test fails (exit 127)\n\nsh: jest: command not found")]),
    ...after,
  ];
  const steps = (rows: Row[]) => (rows[1] as Extract<Row, { kind: "work" }>).steps.map((s) => s.kind);
  test("the report stays the answer, the hook is a note under it and the agent's reply is prose after the note", () => {
    const { rows } = buildRows(turn([msg("a3", "assistant", 5, [{ type: "thinking", text: "unrelated" }, { type: "text", text: "The hook failure is unrelated." }])]), new Map(), false);
    expect(kinds(rows)).toEqual(["user", "work", "text", "hook", "text"]);
    expect(rows[2]).toMatchObject({ text: "The full report." });
    expect(rows[3]).toMatchObject({ kind: "hook", thinking: ["unrelated"] });
    expect(rows[4]).toMatchObject({ text: "The hook failure is unrelated." });
    expect(steps(rows)).toEqual(["call"]);
  });
  test("with nothing said before the block, the reply is the answer", () => {
    const { rows } = buildRows([msg("u1", "user", 0, [{ type: "text", text: "Do it" }]), msg("h1", "system", 1, [block("no")]), msg("a1", "assistant", 2, [{ type: "text", text: "Done, then." }])], new Map(), false);
    expect(kinds(rows)).toEqual(["user", "hook", "text"]);
  });
  test("work after the block folds the report and the exchange into the turn, and what follows is the answer", () => {
    const { rows } = buildRows(turn([call("c2", 5), msg("r2", "user", 6, [{ type: "tool_result", tool_call_id: "c2", text: "pass", is_error: false }]), msg("a4", "assistant", 7, [{ type: "text", text: "Fixed and tests pass." }])]), new Map(), false);
    expect(kinds(rows)).toEqual(["user", "work", "text"]);
    expect(steps(rows)).toEqual(["call", "said", "quiet", "call"]);
    expect(rows[2]).toMatchObject({ text: "Fixed and tests pass." });
  });
  test("two blocks, then work: everything before the work folds in order and nothing is left behind or lost", () => {
    const { rows } = buildRows(
      turn([msg("a3", "assistant", 5, [{ type: "text", text: "reply one" }]), msg("h2", "system", 6, [block("second")]), call("c2", 7), msg("a5", "assistant", 9, [{ type: "text", text: "Fixed." }])]),
      new Map(),
      false,
    );
    expect(kinds(rows)).toEqual(["user", "work", "text"]);
    expect(steps(rows)).toEqual(["call", "said", "quiet", "said", "quiet", "call"]);
    expect(rows[2]).toMatchObject({ text: "Fixed." });
  });
  test("two blocks and no work: both notes and both replies stay visible after the report", () => {
    const { rows } = buildRows(turn([msg("a3", "assistant", 5, [{ type: "text", text: "reply one" }]), msg("h2", "system", 6, [block("second")]), msg("a4", "assistant", 7, [{ type: "text", text: "reply two" }])]), new Map(), false);
    expect(kinds(rows)).toEqual(["user", "work", "text", "hook", "text", "hook", "text"]);
  });
});

describe("withPrCards", () => {
  const rows = buildRows(messages, new Map(), false).rows;
  test("each pull request GitHub says was opened or changed during a turn gets a card after that turn's answer", () => {
    // 7149 opened and pushed in the first turn; 7153 opened then (by a subagent) and last pushed by a background task before the next prompt.
    const out = withPrCards(rows, [pr("a", 7149, 3, 8), pr("b", 7153, 5, 20)], false);
    expect(kinds(out)).toEqual(["user", "work", "text", "pr:7149", "pr:7153", "user", "text"]);
  });
  test("opened in one turn and changed in a later one: a card in each", () => {
    expect(kinds(withPrCards(rows, [pr("a", 7149, 3, 32)], false))).toEqual(["user", "work", "text", "pr:7149", "user", "text", "pr:7149"]);
  });
  test("a change before the session's first prompt, or after its last turn ended, is not the session's", () => {
    expect(withPrCards(rows, [pr("old", 1, -60, -30), pr("later", 2, -60, 50)], false)).toBe(rows);
  });
  test("while the session works (or a task of it runs), its last turn is still open", () => {
    expect(kinds(withPrCards(rows, [pr("later", 2, -60, 50)], true))).toEqual(["user", "work", "text", "user", "text", "pr:2"]);
  });
  test("card keys are stable and unique per turn and pull request", () => {
    const keys = withPrCards(rows, [pr("a", 7149, 3, 32)], false).filter((r) => r.kind === "pr").map((r) => r.key);
    expect(new Set(keys).size).toBe(2);
  });
});
