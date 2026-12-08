// Model routing in the UI: what each model was measured to cost and how fast it writes, the plan's usage
// windows as meters, and why a child runs the model it runs. Pure: the screens shape their rows here.
import type { ModelChoice, ModelFacts, ModelRef, UsageWindow, UsageWindowKind } from "../agentsApi";
import type { Harness } from "../types";

/** How a usage window reads ("5-hour", "Weekly"). */
export const WINDOW_NAME: Record<UsageWindowKind, string> = {
  five_hour: "5-hour",
  seven_day: "Weekly",
  seven_day_opus: "Weekly Opus",
  seven_day_sonnet: "Weekly Sonnet",
  seven_day_overage_included: "Weekly with extra usage",
  seven_day_oauth_apps: "Weekly apps",
  overage: "Extra usage",
};

const clock = (iso: string) => new Date(iso).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
const day = (iso: string) => new Date(iso).toLocaleDateString([], { weekday: "short" });

export interface Meter {
  key: UsageWindowKind;
  label: string;
  /** 0…100, null when not reported. */
  percent: number | null;
  /** "86% used · resets 15:40" */
  detail: string;
  /** At or above the routing threshold. */
  over: boolean;
}

/** One usage window as a meter row. A reset more than a day away is told by its day, a nearer one by its time. */
export function meterOf(w: UsageWindow, threshold: number, now = Date.now()): Meter {
  const percent = w.used_percent === null ? null : Math.max(0, Math.min(100, w.used_percent));
  const reset = w.resets_at ? `resets ${Date.parse(w.resets_at) - now > 24 * 3600_000 ? day(w.resets_at) : clock(w.resets_at)}` : null;
  const used = percent === null ? "Not reported" : `${Math.round(percent)}% used`;
  return { key: w.kind, label: WINDOW_NAME[w.kind], percent, detail: [used, reset].filter(Boolean).join(" · "), over: percent !== null && percent >= threshold };
}

const money = (usd: number) => (usd >= 10 ? `$${usd.toFixed(0)}` : `$${usd.toFixed(2)}`);

/** The facts of a model, found by its id or the id its name resolves to. */
export function factsFor(all: ModelFacts[] | undefined, harness: Harness, ...models: (string | null | undefined)[]): ModelFacts | undefined {
  return models.flatMap((m) => (m ? (all ?? []).filter((f) => f.harness === harness && f.model === m) : []))[0];
}

/** Short, for a menu: "85 tok/s · $14/M out", "list $3.30/M out"; null when nothing is known. */
export function factsHint(f: ModelFacts | undefined): string | null {
  const speed = f?.measured?.tokens_per_second;
  const paid = f?.measured?.usd_per_m_output;
  const parts = [speed != null ? `${Math.round(speed)} tok/s` : null, paid != null ? `${money(paid)}/M out` : f?.list_price ? `list ${money(f.list_price.output_per_m)}/M out` : null].filter(Boolean);
  return parts.length ? parts.join(" · ") : null;
}

/** For a row: the hint, or "Not measured yet". */
export const factsLine = (f: ModelFacts | undefined) => factsHint(f) ?? "Not measured yet";

/** The model as people read it: OpenCode's `provider/model` without the provider. */
export const modelLabel = (m: ModelRef) => (m.harness === "opencode" ? (m.model.split("/").slice(1).join("/") || m.model) : m.model);

const same = (a: ModelRef, b: ModelRef) => a.harness === b.harness && a.model === b.model;

/**
 * Installed OpenCode and Codex models not already chosen, cheapest first: measured cost, then list price, then the
 * rest in the order the harness listed them. What the fallback list offers, and its one-click suggestions.
 */
export function offered(installed: ModelRef[], facts: ModelFacts[] | undefined, chosen: ModelRef[]): (ModelRef & { facts: ModelFacts | undefined })[] {
  const rank = (f: ModelFacts | undefined) => (f?.measured?.usd_per_m_output != null ? [0, f.measured.usd_per_m_output] : f?.list_price ? [1, f.list_price.output_per_m] : [2, 0]) as [number, number];
  return installed
    .filter((m) => m.harness !== "claude_code" && !chosen.some((c) => same(c, m)))
    .map((m, n) => ({ ...m, facts: factsFor(facts, m.harness, m.model), n }))
    .sort((a, b) => {
      const [ra, rb] = [rank(a.facts), rank(b.facts)];
      return ra[0] - rb[0] || ra[1] - rb[1] || a.n - b.n;
    })
    .map(({ n: _n, ...m }) => m);
}

/** The list with item `at` moved one place up (-1) or down (+1); unchanged at an end. */
export function moved<T>(list: T[], at: number, by: -1 | 1): T[] {
  const to = at + by;
  if (to < 0 || to >= list.length) return list;
  const next = [...list];
  [next[at], next[to]] = [next[to]!, next[at]!];
  return next;
}

/** A child's reason chip: only when it was routed or someone other than its profile chose the model. */
export function choiceChip(choice: ModelChoice | null | undefined): string | null {
  switch (choice?.source) {
    case "routed":
      return choice.used_percent != null ? `routed at ${Math.round(choice.used_percent)}%` : "routed";
    case "agent":
      return "agent's pick";
    case "user":
      return "your pick";
    default:
      return null;
  }
}
