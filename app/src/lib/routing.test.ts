import { expect, test } from "bun:test";
import type { ModelFacts, ModelRef, UsageWindow } from "../agentsApi";
import { choiceChip, factsFor, factsHint, factsLine, meterOf, modelLabel, moved, offered } from "./routing";

const window = (patch: Partial<UsageWindow>): UsageWindow => ({ kind: "five_hour", used_percent: 86, resets_at: null, status: "allowed_warning", is_using_overage: null, updated_at: "2026-12-08T14:00:00Z", ...patch });
const facts = (model: string, patch: Partial<ModelFacts> = {}): ModelFacts => ({ harness: "opencode", model, measured: null, list_price: null, ...patch });
const measured = (tps: number | null, usd: number | null) => ({ turns: 3, output_tokens: 9000, tokens_per_second: tps, usd_per_m_output: usd, last_used: "2026-12-08T10:00:00Z" });

test("a usage window reads as a meter: share used, when it resets, and whether it is over the threshold", () => {
  const now = Date.parse("2026-12-08T14:00:00Z");
  const soon = meterOf(window({ resets_at: "2026-12-08T15:40:00Z" }), 80, now);
  expect([soon.label, soon.percent, soon.over]).toEqual(["5-hour", 86, true]);
  expect(soon.detail.startsWith("86% used · resets ")).toBe(true);
  const week = meterOf(window({ kind: "seven_day", used_percent: 31.6, resets_at: "2026-12-12T09:00:00Z" }), 80, now);
  expect([week.label, week.percent, week.over, week.detail.startsWith("32% used · resets ")]).toEqual(["Weekly", 31.6, false, true]);
  expect(meterOf(window({ used_percent: null }), 80, now)).toMatchObject({ percent: null, over: false, detail: "Not reported" });
  expect(meterOf(window({ used_percent: 140 }), 80, now).percent).toBe(100);
});

test("facts read as speed and all-in cost, a list price when never used, else not measured yet", () => {
  expect(factsHint(facts("a", { measured: measured(85.4, 14.2) }))).toBe("85 tok/s · $14/M out");
  expect(factsHint(facts("b", { measured: measured(22, 0.91) }))).toBe("22 tok/s · $0.91/M out");
  expect(factsHint(facts("c", { list_price: { input_per_m: 1.1, output_per_m: 3.3 } }))).toBe("list $3.30/M out");
  expect(factsHint(facts("d", { measured: measured(null, null) }))).toBeNull();
  expect(factsLine(undefined)).toBe("Not measured yet");
  const all = [facts("claude-haiku-5", { harness: "claude_code" })];
  expect(factsFor(all, "claude_code", "haiku", "claude-haiku-5")?.model).toBe("claude-haiku-5");
  expect(factsFor(all, "opencode", "claude-haiku-5")).toBeUndefined();
  expect(modelLabel({ harness: "opencode", model: "opencode-go/deepseek-v4.1" })).toBe("deepseek-v4.1");
});

test("fallback suggestions are installed OpenCode and Codex models not chosen yet, cheapest measured first", () => {
  const installed: ModelRef[] = [
    { harness: "opencode", model: "opencode-go/kimi-k3" },
    { harness: "opencode", model: "opencode-go/deepseek-v4.1" },
    { harness: "codex", model: "gpt-5.5" },
    { harness: "opencode", model: "opencode/glm-5" },
    { harness: "claude_code", model: "haiku" },
  ];
  const known = [facts("opencode-go/kimi-k3", { list_price: { input_per_m: 0.5, output_per_m: 2 } }), facts("opencode-go/deepseek-v4.1", { measured: measured(22, 0.91) }), facts("opencode/glm-5", { list_price: { input_per_m: 0.3, output_per_m: 1.2 } })];
  expect(offered(installed, known, []).map((m) => m.model)).toEqual(["opencode-go/deepseek-v4.1", "opencode/glm-5", "opencode-go/kimi-k3", "gpt-5.5"]);
  expect(offered(installed, known, [{ harness: "opencode", model: "opencode-go/deepseek-v4.1" }]).map((m) => m.model)[0]).toBe("opencode/glm-5");
});

test("the fallback order moves one place at a time and a child's chip says only routed or picked", () => {
  expect(moved(["a", "b", "c"], 2, -1)).toEqual(["a", "c", "b"]);
  expect(moved(["a", "b", "c"], 0, -1)).toEqual(["a", "b", "c"]);
  expect(choiceChip({ source: "routed", window: "five_hour", used_percent: 86.4 })).toBe("routed at 86%");
  expect(choiceChip({ source: "agent" })).toBe("agent's pick");
  expect(choiceChip({ source: "user" })).toBe("your pick");
  expect([choiceChip({ source: "profile" }), choiceChip({ source: "default" }), choiceChip(null)]).toEqual([null, null, null]);
});
