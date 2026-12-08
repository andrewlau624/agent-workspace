import { expect, test } from "bun:test";
import { turnModels, type ModelTotals } from "./measure.ts";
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
