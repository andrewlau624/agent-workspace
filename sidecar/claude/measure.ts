// Each model's share of one turn, for what models cost and how fast they write (the Rust side's
// `routing::ModelFactsService`). Pure, so it is tested without the SDK (`bun test`).
//
// Cost and tokens come from the result's `modelUsage`, which in a streaming-input session is the
// running total of the whole `query()` call (reset by /clear, and restored when a session resumes):
// a turn's share is the difference from the previous result's. Speed comes from the stream: each
// response timed from its `message_start` to its `message_stop` (`StreamState.takeGenerated`).

/** One model's running totals in a result's `modelUsage` (the SDK's `ModelUsage`, the fields used here). */
export interface ModelTotals {
  inputTokens: number;
  outputTokens: number;
  cacheReadInputTokens: number;
  cacheCreationInputTokens: number;
  costUSD: number;
}

/** What one model wrote in timed responses this turn. */
export interface Generated {
  model: string;
  outputTokens: number;
  ms: number;
}

/** The Rust side's `routing::types::ModelTurn`. */
export interface ModelTurn {
  model: string;
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  cost_usd: number | null;
  timed_output_tokens: number;
  generation_ms: number | null;
}

const FIELDS = ["inputTokens", "outputTokens", "cacheReadInputTokens", "cacheCreationInputTokens", "costUSD"] as const;

/** This turn's totals of one model: `now` less `before`, or all of `now` when the totals started over (any of them went down). */
function delta(before: ModelTotals | undefined, now: ModelTotals): ModelTotals {
  if (!before || FIELDS.some((f) => (now[f] ?? 0) < (before[f] ?? 0))) return now;
  return Object.fromEntries(FIELDS.map((f) => [f, (now[f] ?? 0) - (before[f] ?? 0)])) as unknown as ModelTotals;
}

/** Each model's share of the turn whose result carried `now`, after the result that carried `before`. */
export function turnModels(before: Record<string, ModelTotals>, now: Record<string, ModelTotals>, generated: Generated[]): ModelTurn[] {
  const turns = new Map<string, ModelTurn>();
  const of = (model: string) => {
    let t = turns.get(model);
    if (!t) turns.set(model, (t = { model, input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, cost_usd: null, timed_output_tokens: 0, generation_ms: null }));
    return t;
  };
  for (const [model, totals] of Object.entries(now)) {
    const d = delta(before[model], totals);
    if (FIELDS.every((f) => (d[f] ?? 0) === 0)) continue;
    Object.assign(of(model), { input_tokens: d.inputTokens ?? 0, output_tokens: d.outputTokens ?? 0, cache_read_tokens: d.cacheReadInputTokens ?? 0, cache_write_tokens: d.cacheCreationInputTokens ?? 0, cost_usd: d.costUSD ?? null });
  }
  for (const g of generated) {
    const t = of(g.model);
    t.timed_output_tokens += g.outputTokens;
    t.generation_ms = (t.generation_ms ?? 0) + g.ms;
  }
  return [...turns.values()];
}
