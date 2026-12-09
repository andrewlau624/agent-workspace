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

/** The Rust side's `timing::types::ToolTiming`: one tool call, from its `tool_use` to its `tool_result`. */
export interface ToolTiming {
  tool_use_id: string;
  tool: string;
  /** The call's input, for the Rust side's one-line summary of it (`transcript::summarize_input`). */
  input: unknown;
  /** When it was asked for (epoch ms): tool calls of one turn can overlap. */
  started_at_ms: number;
  ms: number;
  /** Called inside a subagent (its message carried a `parent_tool_use_id`). */
  subagent: boolean;
  /** Its input asked to run in the background (`run_in_background`), so its result came back at once. */
  background: boolean;
  /** The result was an error; `null`: the call never finished. */
  is_error: boolean | null;
  /** `false`: the turn ended (an interrupt, a failure) with the call still running; `ms` runs to that end. */
  finished: boolean;
}

/** The main thread's oldest foreground call still running (the Rust side's `timing::types::ForegroundCall`). */
export interface ForegroundCall {
  tool_use_id: string;
  tool: string;
  /** For the Rust side's one-line summary (`transcript::summarize_input`). */
  input: unknown;
  started_at_ms: number;
}

interface Running {
  tool: string;
  input: unknown;
  startedAt: number;
  subagent: boolean;
  background: boolean;
}

type Block = { type?: unknown; id?: unknown; name?: unknown; input?: unknown; tool_use_id?: unknown; is_error?: unknown };

/** Times each tool call of a turn, from the assistant message that asked for it to the user message with its result. */
export class ToolClock {
  private running = new Map<string, Running>();
  private done: ToolTiming[] = [];
  /** The foreground call the app was last told about (`foregroundChange`). */
  private shown: ForegroundCall | null = null;
  private now: () => number;

  constructor(now: () => number = Date.now) {
    this.now = now;
  }

  /** One `assistant` or `user` message's content; `subagent`: it carried a `parent_tool_use_id`. */
  onMessage(role: "assistant" | "user", content: unknown, subagent: boolean): void {
    if (!Array.isArray(content)) return;
    for (const block of content as Block[]) {
      if (role === "assistant" && block.type === "tool_use" && typeof block.id === "string") {
        const input = (block.input ?? {}) as { run_in_background?: unknown };
        this.running.set(block.id, { tool: String(block.name ?? ""), input: block.input ?? null, startedAt: this.now(), subagent, background: input.run_in_background === true });
      } else if (role === "user" && block.type === "tool_result" && typeof block.tool_use_id === "string") {
        const call = this.running.get(block.tool_use_id);
        if (!call) continue;
        this.running.delete(block.tool_use_id);
        this.done.push(this.timing(block.tool_use_id, call, block.is_error === true, true));
      }
    }
  }

  /** The turn ended: every call timed since the last `take`, those still running marked unfinished. */
  take(): ToolTiming[] {
    const out = this.done;
    for (const [id, call] of this.running) out.push(this.timing(id, call, null, false));
    this.running.clear();
    this.done = [];
    return out;
  }

  /** The main thread's oldest call still running that holds the turn: not a subagent's, not sent to the background. */
  foreground(): ForegroundCall | null {
    let oldest: ForegroundCall | null = null;
    for (const [id, call] of this.running) {
      if (call.subagent || call.background || (oldest && oldest.started_at_ms <= call.startedAt)) continue;
      oldest = { tool_use_id: id, tool: call.tool, input: call.input, started_at_ms: call.startedAt };
    }
    return oldest;
  }

  /**
   * What to tell the app about the foreground call: the call once it has run `after` ms, `null` once the one it was
   * told about returned (or the turn ended), `undefined` when nothing changed. Calls shorter than `after` are never told.
   */
  foregroundChange(after: number): ForegroundCall | null | undefined {
    const call = this.foreground();
    const show = call && this.now() - call.started_at_ms >= after ? call : null;
    if ((show?.tool_use_id ?? null) === (this.shown?.tool_use_id ?? null)) return undefined;
    this.shown = show;
    return show;
  }

  /** The foreground call the app was told about and that still runs. */
  shownCall(): ForegroundCall | null {
    return this.shown;
  }

  /** How long until the foreground call not yet told about has run `after` ms; `null`: there is none. */
  untilShown(after: number): number | null {
    const call = this.foreground();
    if (!call || call.tool_use_id === this.shown?.tool_use_id) return null;
    return Math.max(0, call.started_at_ms + after - this.now());
  }

  private timing(id: string, call: Running, isError: boolean | null, finished: boolean): ToolTiming {
    return { tool_use_id: id, tool: call.tool, input: call.input, started_at_ms: call.startedAt, ms: Math.max(0, this.now() - call.startedAt), subagent: call.subagent, background: call.background, is_error: isError, finished };
  }
}
