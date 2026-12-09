import { expect, test } from "bun:test";
import { ToolClock, turnModels, type ModelTotals } from "./measure.ts";
import { StreamState } from "./stream.ts";

const totals = (input: number, output: number, cost: number): ModelTotals => ({ inputTokens: input, outputTokens: output, cacheReadInputTokens: 10 * input, cacheCreationInputTokens: 0, costUSD: cost });

test("a turn's share is the difference from the last result, per model, with its timed responses", () => {
  const first = { "claude-opus-5": totals(100, 50, 0.01) };
  expect(turnModels({}, first, [{ model: "claude-opus-5", outputTokens: 50, ms: 1000 }])).toEqual([
    { model: "claude-opus-5", input_tokens: 100, output_tokens: 50, cache_read_tokens: 1000, cache_write_tokens: 0, cost_usd: 0.01, timed_output_tokens: 50, generation_ms: 1000 },
  ]);
  // The next turn: Opus wrote 30 more, a Haiku subagent ran for the first time; two Haiku responses were timed.
  const second = { "claude-opus-5": totals(150, 80, 0.03), "claude-haiku-5": totals(20, 40, 0.001) };
  const turn = turnModels(first, second, [{ model: "claude-haiku-5", outputTokens: 25, ms: 200 }, { model: "claude-haiku-5", outputTokens: 15, ms: 200 }]);
  expect(turn.map((t) => [t.model, t.output_tokens, t.timed_output_tokens, t.generation_ms])).toEqual([["claude-opus-5", 30, 0, null], ["claude-haiku-5", 40, 40, 400]]);
  expect(turn[0]!.cost_usd).toBeCloseTo(0.02);
});

test("totals that went down started over (/clear), and a model that did nothing this turn is left out", () => {
  const before = { "claude-opus-5": totals(500, 300, 0.5), "claude-haiku-5": totals(20, 40, 0.001) };
  const after = { "claude-opus-5": totals(40, 20, 0.02), "claude-haiku-5": totals(20, 40, 0.001) };
  expect(turnModels(before, after, []).map((t) => [t.model, t.input_tokens, t.output_tokens, t.cost_usd])).toEqual([["claude-opus-5", 40, 20, 0.02]]);
});

test("the stream times each response from message_start to message_stop, per model", () => {
  let clock = 1000;
  const stream = new StreamState(() => {}, 40, () => clock);
  stream.onEvent({ type: "message_start", message: { id: "m1", model: "claude-opus-5" } }, null);
  stream.onEvent({ type: "message_start", message: { id: "m2", model: "claude-haiku-5" } }, "toolu_1");
  clock = 3000;
  stream.onEvent({ type: "message_delta", delta: { stop_reason: "end_turn" }, usage: { output_tokens: 170 } }, null);
  stream.onEvent({ type: "message_stop" }, null);
  // A response that reports no output tokens is not timed.
  stream.onEvent({ type: "message_stop" }, "toolu_1");
  expect(stream.takeGenerated()).toEqual([{ model: "claude-opus-5", outputTokens: 170, ms: 2000 }]);
  expect(stream.takeGenerated()).toEqual([]);
});

test("a tool call is timed from its tool_use to its tool_result; one still running at the turn's end is unfinished", () => {
  let t = 1000;
  const clock = new ToolClock(() => t);
  clock.onMessage("assistant", [{ type: "text", text: "x" }, { type: "tool_use", id: "a", name: "Bash", input: { command: "make" } }, { type: "tool_use", id: "b", name: "Bash", input: { command: "sleep 9", run_in_background: true } }], false);
  t = 1200;
  clock.onMessage("user", [{ type: "tool_result", tool_use_id: "b", content: "started" }], false);
  clock.onMessage("assistant", [{ type: "tool_use", id: "c", name: "Read", input: {} }], true);
  t = 4000;
  clock.onMessage("user", [{ type: "tool_result", tool_use_id: "a", is_error: true, content: "boom" }], false);
  // A result whose call this clock never saw (the session was reopened mid-turn) is not a timing.
  clock.onMessage("user", [{ type: "tool_result", tool_use_id: "zz" }], false);
  t = 5000;
  expect(clock.take()).toEqual([
    { tool_use_id: "b", tool: "Bash", input: { command: "sleep 9", run_in_background: true }, started_at_ms: 1000, ms: 200, subagent: false, background: true, is_error: false, finished: true },
    { tool_use_id: "a", tool: "Bash", input: { command: "make" }, started_at_ms: 1000, ms: 3000, subagent: false, background: false, is_error: true, finished: true },
    { tool_use_id: "c", tool: "Read", input: {}, started_at_ms: 1200, ms: 3800, subagent: true, background: false, is_error: null, finished: false },
  ]);
  expect(clock.take()).toEqual([]);
});

test("the main thread's oldest foreground call is reported once it has run long enough, and cleared when it returns or the turn ends", () => {
  let t = 1000;
  const clock = new ToolClock(() => t);
  expect(clock.foregroundChange(5000)).toBeUndefined();
  // A background command, a subagent's call and a foreground test run, started together.
  clock.onMessage("assistant", [{ type: "tool_use", id: "bg", name: "Bash", input: { command: "npm run dev", run_in_background: true } }, { type: "tool_use", id: "run", name: "Bash", input: { command: "cargo test" } }], false);
  clock.onMessage("assistant", [{ type: "tool_use", id: "sub", name: "Bash", input: { command: "ls" } }], true);
  const run = { tool_use_id: "run", tool: "Bash", input: { command: "cargo test" }, started_at_ms: 1000 };
  expect(clock.foreground()).toEqual(run);
  // Too young to report: the sidecar wakes when it is due.
  t = 3000;
  expect(clock.foregroundChange(5000)).toBeUndefined();
  expect(clock.untilShown(5000)).toBe(3000);
  t = 6000;
  expect(clock.foregroundChange(5000)).toEqual(run);
  expect(clock.foregroundChange(5000)).toBeUndefined();
  expect(clock.shownCall()).toEqual(run);
  expect(clock.untilShown(5000)).toBeNull();
  // A second foreground call started later; the first returns, so the second (old enough by now) is the one.
  clock.onMessage("assistant", [{ type: "tool_use", id: "watch", name: "Bash", input: { command: "gh run watch" } }], false);
  t = 12_000;
  clock.onMessage("user", [{ type: "tool_result", tool_use_id: "run", content: "ok" }], false);
  expect(clock.foregroundChange(5000)).toEqual({ tool_use_id: "watch", tool: "Bash", input: { command: "gh run watch" }, started_at_ms: 6000 });
  // The turn ends (an interrupt) with it still running: cleared.
  clock.take();
  expect(clock.foregroundChange(5000)).toBeNull();
  expect(clock.shownCall()).toBeNull();
  // A call that returned before it was reported is never told.
  clock.onMessage("assistant", [{ type: "tool_use", id: "quick", name: "Bash", input: { command: "git status" } }], false);
  t = 13_000;
  clock.onMessage("user", [{ type: "tool_result", tool_use_id: "quick", content: "" }], false);
  expect(clock.foregroundChange(5000)).toBeUndefined();
});
