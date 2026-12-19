// Settings → Usage: the plan's usage windows (kept app-wide by the backend from every session's rate-limit events and
// plan-usage reads), the switch that moves child sessions to cheaper models near the limit, and the measured model
// table that backs the choice. See WIRING.md "Routing".
import { api } from "../../api";
import type { ModelRef, RoutingSettings, RoutingState } from "../../agentsApi";
import { Button, IconButton, Menu, QueryError } from "../../components/ui";
import { useQuery } from "../../lib/hooks";
import { HARNESS_NAME } from "../../lib/model";
import { factsHint, factsLine, meterOf, modelLabel, moved, offered, WINDOW_NAME } from "../../lib/routing";
import type { ReactNode } from "react";

const THRESHOLDS = [50, 60, 70, 75, 80, 85, 90, 95];
/** How many one-click suggestions an empty fallback list offers. */
const SUGGESTED = 3;

/** Whether routing is on now, and why, from the state's typed fields. */
function status(now: RoutingState, threshold: number): string {
  const first = now.fallbacks.find((f) => f.installed);
  if (!first) return "Off: none of these models is installed here.";
  if (!now.active || !now.trigger) return `Off now: no usage window is at ${threshold}% yet.`;
  return `On now: the ${WINDOW_NAME[now.trigger.kind].toLowerCase()} window is at ${Math.round(now.trigger.used_percent ?? 0)}%, so new child sessions nobody chose a model for run on ${modelLabel(first)}.`;
}

export function UsageSection({ popup, fail }: { popup: (value: ReactNode) => ReactNode; fail: (e: unknown) => void }) {
  const state = useQuery(() => api.routingState(), [], "routing-state");
  const facts = useQuery(() => api.modelFacts(), [], "model-facts");
  const opencode = useQuery(() => api.opencodeModels(), [], "opencode-models", []);
  const codex = useQuery(() => api.codexModels(), [], "codex-models");
  if (state.error) return <QueryError error={state.error} retry={state.reload} />;
  const listError = opencode.error ? `Could not list OpenCode models: ${opencode.error}` : codex.error ? `Could not list Codex models: ${codex.error}` : null;
  const now = state.data;
  const threshold = now?.prefer_fallback_at ?? 80;
  const chosen: ModelRef[] = (now?.fallbacks ?? []).map(({ harness, model }) => ({ harness, model }));
  const put = (patch: Partial<RoutingSettings>) => void api.routingSetSettings({ prefer_fallback_at: threshold, fallback_models: chosen, ...patch }).then(() => state.reload(), fail);
  const installed: ModelRef[] = [...(opencode.data ?? []).map((model) => ({ harness: "opencode" as const, model })), ...(codex.data ?? []).map((m) => ({ harness: "codex" as const, model: m.value }))];
  const offers = offered(installed, facts.data, chosen);
  const used = (facts.data ?? []).filter((f) => f.measured);
  const meters = (now?.usage ?? []).map((w) => meterOf(w, threshold));

  return (
    <>
      <section className="set-section" aria-label="Plan usage">
        {meters.map((m) => (
          <div key={m.key} className="set-row usage-row">
            <span>{m.label}</span>
            <span className="usage-meter" data-over={m.over || undefined} role="meter" aria-label={`${m.label} usage`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={m.percent ?? undefined}>
              <span className="usage-meter-fill" style={{ width: `${m.percent ?? 0}%` }} />
            </span>
            <span className="set-value usage-detail">{m.detail}</span>
          </div>
        ))}
        {now && meters.length === 0 && <p className="set-note">Usage shows here once a Claude Code session has reported it</p>}
      </section>

      <section className="set-section" aria-label="Cheaper models near the limit">
        <div className="set-row">
          <span title="When a usage window reaches this share, a child session that nobody chose a model for runs on the first fallback model below. A model the agent or you name always wins.">Switch child sessions to cheaper models at</span>
          <Menu label="Switch at" trigger={popup(`${threshold}%`)} items={THRESHOLDS.map((t) => ({ label: `${t}%`, checked: t === threshold, onSelect: () => put({ prefer_fallback_at: t }) }))} />
        </div>
        {(now?.fallbacks ?? []).map((f, i) => (
          <div key={`${f.harness}:${f.model}`} className="set-row fallback-row">
            <span className="fallback-main">
              <span className="fallback-name" title={f.model}>
                {i + 1}. {modelLabel(f)}
                <span className="fallback-harness"> · {HARNESS_NAME[f.harness]}</span>
              </span>
              <span className="fallback-facts">{f.installed ? factsLine(f.facts) : `${HARNESS_NAME[f.harness]} is not installed`}</span>
            </span>
            <span className="set-actions">
              <IconButton icon="arrow-up" label={`Move ${modelLabel(f)} up`} size="sm" disabled={i === 0} onClick={() => put({ fallback_models: moved(chosen, i, -1) })} />
              <IconButton icon="arrow-down" label={`Move ${modelLabel(f)} down`} size="sm" disabled={i === chosen.length - 1} onClick={() => put({ fallback_models: moved(chosen, i, 1) })} />
              <IconButton icon="x" label={`Remove ${modelLabel(f)}`} size="sm" onClick={() => put({ fallback_models: chosen.filter((_, n) => n !== i) })} />
            </span>
          </div>
        ))}
        <div className="set-row">
          <span>{chosen.length === 0 ? "Fallback models" : "Add a fallback model"}</span>
          <Menu
            label="Add a fallback model"
            trigger={popup(offers.length === 0 && (opencode.data || codex.data) ? "None installed" : "Add")}
            items={offers.map((m, n) => ({ label: modelLabel(m), hint: factsHint(m.facts), title: `${HARNESS_NAME[m.harness]} · ${m.model}`, section: n === 0 || offers[n - 1]!.harness !== m.harness ? HARNESS_NAME[m.harness] : undefined, onSelect: () => put({ fallback_models: [...chosen, { harness: m.harness, model: m.model }] }) }))}
          />
        </div>
        <QueryError error={listError} />
        {now && chosen.length === 0 && offers.length > 0 && (
          <div className="set-row fallback-suggest">
            <span className="set-note">Off until you pick one. Cheapest installed:</span>
            <span className="set-actions">
              {offers.slice(0, SUGGESTED).map((m) => (
                <Button key={`${m.harness}:${m.model}`} title={[m.model, factsHint(m.facts)].filter(Boolean).join(" · ")} onClick={() => put({ fallback_models: [{ harness: m.harness, model: m.model }] })}>
                  {modelLabel(m)}
                </Button>
              ))}
            </span>
          </div>
        )}
        {now && chosen.length > 0 && <p className="set-note">{status(now, threshold)}</p>}
      </section>

      {used.length > 0 && (
        <section className="set-section" aria-label="Models you have used">
          <div className="set-row model-facts-head">
            <span>Model</span>
            <span>Speed</span>
            <span>Cost per M output</span>
            <span>Turns</span>
          </div>
          {used.map((f) => (
            <div key={`${f.harness}:${f.model}`} className="set-row model-facts-row">
              <span className="fallback-name" title={`${HARNESS_NAME[f.harness]} · ${f.model}`}>
                {modelLabel(f)}
                <span className="fallback-harness"> · {HARNESS_NAME[f.harness]}</span>
              </span>
              <span className="set-value">{f.measured?.tokens_per_second != null ? `${Math.round(f.measured.tokens_per_second)} tok/s` : "Not measured"}</span>
              <span className="set-value">{f.measured?.usd_per_m_output != null ? `$${f.measured.usd_per_m_output.toFixed(2)}` : "Not reported"}</span>
              <span className="set-value">{f.measured?.turns}</span>
            </div>
          ))}
        </section>
      )}
    </>
  );
}
