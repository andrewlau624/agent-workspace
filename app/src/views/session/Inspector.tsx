// What the session is made of: context, usage, what was loaded, tools. The one place where numbers and file paths
// are welcome. Anything the backend could not determine is left out, never shown as "N/A".
import { modeLabel } from "../../lib/modes";
import { useState, type ReactNode } from "react";
import { Icon, IconButton, Menu } from "../../components/ui";
import { ago, baseName } from "../../lib/model";
import type { SessionInspection, TokenCounts } from "../../types";

const n = (v: number) => v.toLocaleString("en-US");
const k = (v: number) => (v >= 1_000_000 ? `${(v / 1_000_000).toFixed(1)}M` : v >= 10_000 ? `${Math.round(v / 1000)}k` : v >= 1000 ? `${(v / 1000).toFixed(1)}k` : String(v));
const pct = (v: number) => `${Math.round(v * 100)}%`;
const secs = (ms: number) => (ms >= 60_000 ? `${Math.round(ms / 60_000)}m` : `${(ms / 1000).toFixed(1)}s`);
const usd = (v: number) => `$${v < 1 ? v.toFixed(3) : v.toFixed(2)}`;
const short = (model: string) => model.replace(/^claude-/, "").replace(/-\d{8}$/, "");

/** How full the context window is, as the meter and the inspector both read it. */
export function contextUse(i: SessionInspection | undefined): { used: number; window: number; ratio: number; warn: boolean; compacted: boolean } | null {
  const c = i?.context;
  if (!c || c.used_tokens == null || !c.window_tokens) return null;
  const ratio = Math.min(1, c.used_tokens / c.window_tokens);
  const limit = c.auto_compact_threshold ? c.auto_compact_threshold / c.window_tokens : 0.9;
  const compacted = c.compactions.length > 0;
  return { used: c.used_tokens, window: c.window_tokens, ratio, warn: ratio >= Math.min(0.8, limit * 0.9) || compacted, compacted };
}

function Ring({ ratio }: { ratio: number }) {
  const r = 6.5;
  const around = 2 * Math.PI * r;
  return (
    <svg width="18" height="18" viewBox="0 0 18 18" aria-hidden="true">
      <circle className="meter-track" cx="9" cy="9" r={r} />
      {ratio > 0 && <circle className="meter-used" cx="9" cy="9" r={r} strokeDasharray={`${Math.max(ratio * around, 1)} ${around}`} />}
    </svg>
  );
}

/**
 * A tag in the breadcrumb: context used against the window, as a small ring and a percentage. The numbers are its tooltip. It opens a menu:
 * compact now, compact keeping what you say, or the inspector.
 */
export function ContextMenu({ inspection, onInspect, onCompact, onCompactWith }: { inspection: SessionInspection | undefined; onInspect: () => void; onCompact?: () => void; onCompactWith?: () => void }) {
  const use = contextUse(inspection);
  // Before the window size is known the ring is empty; compacting is still offered.
  if (!use && !onCompact) return null;
  const label = use ? `${n(use.used)} of ${n(use.window)} tokens · ${pct(use.ratio)}${use.compacted ? " · compacted" : ""}` : "not measured yet";
  return (
    <span className="meter-menu" title={`Context: ${label}`}>
      <Menu
        align="start"
        label={`Context: ${label}`}
        items={[
          onCompact && { label: "Compact the conversation", icon: "archive", onSelect: onCompact },
          onCompact && onCompactWith && { label: "Compact with instructions", icon: "edit", onSelect: onCompactWith },
          { label: "Inspector", icon: "gauge", onSelect: onInspect },
        ]}
        trigger={
          <span className="crumb-tag meter" data-warn={use?.warn || undefined}>
            <Ring ratio={use?.ratio ?? 0} />
            {use && pct(use.ratio)}
          </span>
        }
      />
    </span>
  );
}

function Section({ title, summary, open: initial, children }: { title: string; summary?: string; open?: boolean; children: ReactNode }) {
  const [open, setOpen] = useState(Boolean(initial));
  return (
    <section className="insp-section">
      <button type="button" className="insp-head" aria-expanded={open} onClick={() => setOpen(!open)}>
        <Icon name={open ? "chevron-down" : "chevron-right"} size={13} />
        <span className="insp-title">{title}</span>
        {summary && <span className="insp-num">{summary}</span>}
      </button>
      {open && <div className="insp-body">{children}</div>}
    </section>
  );
}
/** A name and its number. With `more`, the row opens to that text (a hook's injected context, an error). */
function Line({ name, value, title, more, tone }: { name: ReactNode; value?: ReactNode; title?: string; more?: string | null; tone?: "danger" }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <div className={`insp-line ${more ? "insp-open" : ""} ${tone === "danger" ? "tone-danger" : ""}`} title={title} onClick={more ? () => setOpen(!open) : undefined} role={more ? "button" : undefined}>
        <span className="insp-name">{name}</span>
        {value !== undefined && value !== null && <span className="insp-num">{value}</span>}
      </div>
      {open && more && <pre className="code insp-more">{more}</pre>}
    </>
  );
}
const Group = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="insp-group">
    <h4 className="insp-label">{label}</h4>
    {children}
  </div>
);
const tokens = (t: TokenCounts) => `${k(t.input_tokens + t.cache_read_tokens + t.cache_write_tokens)} in · ${k(t.output_tokens)} out`;

export function Inspector({ inspection, onClose, unshaped = 0 }: { inspection: SessionInspection | undefined; /** Absent inside the workspace, which has its own close. */ onClose?: () => void; /** SDK messages of this session that nothing in the app shaped. */ unshaped?: number }) {
  const i = inspection;
  const use = contextUse(i);
  return (
    <>
      {onClose && (
        <div className="side-panel-head">
          <span className="side-panel-title">Inspector</span>
          <span className="tabstrip-end">
            <IconButton icon="x" label="Close" onClick={onClose} />
          </span>
        </div>
      )}
      <div className="side-panel-body insp">
        {unshaped > 0 && <Line name="Unrecognized events" value={n(unshaped)} title="Messages from Claude Code this version of the app does not know" />}
        {i && (
          <>
            {(i.permission_mode ?? i.chosen_permission_mode) && (
              <Section title="Permission mode" summary={modeLabel((i.permission_mode ?? i.chosen_permission_mode)!)}>
                {i.mode_changes.map((c, at) => (
                  <Line key={at} name={modeLabel(c.mode)} value={c.at ? ago(c.at) : undefined} title={c.at ?? undefined} />
                ))}
                {i.chosen_permission_mode && i.chosen_permission_mode !== i.mode_changes[i.mode_changes.length - 1]?.mode && <Line name={modeLabel(i.chosen_permission_mode)} value="now" />}
              </Section>
            )}
            <Section title="Context" summary={use ? `${k(use.used)} of ${k(use.window)}` : i.context.used_tokens != null ? `${k(i.context.used_tokens)} tokens` : undefined} open>
              {use && (
                <div className="insp-bar" data-warn={use.warn || undefined} title={`${n(use.used)} of ${n(use.window)} tokens`}>
                  <i style={{ width: `${Math.max(1, use.ratio * 100)}%` }} />
                </div>
              )}
              {i.context.categories
                .filter((c) => c.tokens > 0)
                .map((c) => (
                  <Line key={c.id} name={c.name} value={`${c.estimated ? "≈ " : ""}${n(c.tokens)}`} />
                ))}
              {i.context.compactions.map((c, x) => (
                <Line key={x} name={`Compacted${c.at ? ` ${ago(c.at)} ago` : ""}`} value={c.pre_tokens != null && c.post_tokens != null ? `${k(c.pre_tokens)} → ${k(c.post_tokens)}` : undefined} />
              ))}
            </Section>

            {(i.usage.turns.length > 0 || i.usage.responses > 0) && (
              <Section title="Usage" summary={i.usage.cost_usd != null ? usd(i.usage.cost_usd) : tokens(i.usage)}>
                <Line name="Input" value={n(i.usage.input_tokens)} />
                <Line name="Output" value={n(i.usage.output_tokens)} />
                <Line name="Cache read" value={n(i.usage.cache_read_tokens)} />
                <Line name="Cache write" value={n(i.usage.cache_write_tokens)} />
                {i.usage.cache_hit_ratio != null && <Line name="Cache hits" value={pct(i.usage.cache_hit_ratio)} />}
                {i.usage.cost_usd != null && <Line name="Cost" value={usd(i.usage.cost_usd)} />}
                {i.usage.duration_ms != null && <Line name="Time" value={secs(i.usage.duration_ms)} />}
                {i.usage.by_model.length > 1 && (
                  <Group label="By model">
                    {i.usage.by_model.map((m) => (
                      <Line key={m.model} name={short(m.model)} value={`${tokens(m)}${m.cost_usd != null ? ` · ${usd(m.cost_usd)}` : ""}`} />
                    ))}
                  </Group>
                )}
                {i.usage.turns.length > 0 && (
                  <Group label="Turns">
                    {[...i.usage.turns].reverse().map((t) => (
                      <Line
                        key={t.index}
                        name={t.prompt || `Turn ${t.index + 1}`}
                        title={[t.model, `in ${n(t.input_tokens)}`, `out ${n(t.output_tokens)}`, `cache read ${n(t.cache_read_tokens)}`, `cache write ${n(t.cache_write_tokens)}`].filter(Boolean).join(" · ")}
                        value={tokens(t)}
                      />
                    ))}
                  </Group>
                )}
              </Section>
            )}

            {(i.loaded.memory_files.length > 0 || i.loaded.skills_available.length > 0 || i.loaded.skills_invoked.length > 0 || i.loaded.mcp_servers.length > 0 || i.loaded.hooks.length > 0 || i.loaded.subagents.length > 0) && (
              <Section title="Loaded">
                {i.loaded.memory_files.length > 0 && (
                  <Group label="Memory and rules">
                    {i.loaded.memory_files.map((f) => (
                      <Line key={f.path} name={<span className="mono">{f.path.replace(/^\/Users\/[^/]+/, "~")}</span>} title={f.path} value={f.tokens != null ? `≈ ${n(f.tokens)}` : `${n(f.bytes)} B`} />
                    ))}
                  </Group>
                )}
                {(i.loaded.skills_available.length > 0 || i.loaded.skills_invoked.length > 0) && (
                  <Group label="Skills">
                    {i.loaded.skills_invoked.map((s, x) => (
                      <Line key={x} name={s.name} value={`used${s.at ? ` ${ago(s.at)} ago` : ""}`} />
                    ))}
                    {i.loaded.skills_available.length > 0 && <Line name="Available" value={i.loaded.skills_available.length} more={i.loaded.skills_available.join("\n")} />}
                  </Group>
                )}
                {i.loaded.mcp_servers.length > 0 && (
                  <Group label="MCP servers">
                    {i.loaded.mcp_servers.map((m) => (
                      <Line key={m.name} name={m.name} tone={m.error ? "danger" : undefined} more={m.error} value={[m.status, m.tool_count != null && `${m.tool_count} tools`].filter(Boolean).join(" · ")} />
                    ))}
                  </Group>
                )}
                {i.loaded.hooks.length > 0 && (
                  <Group label="Hooks">
                    {i.loaded.hooks.map((h, x) => (
                      <Line key={x} name={`${h.event}${h.name ? ` · ${h.name}` : h.command ? ` · ${baseName(h.command.split(" ")[0] ?? "")}` : ""}`} title={h.command ?? undefined} tone={h.outcome === "error" || (h.exit_code ?? 0) !== 0 ? "danger" : undefined} value={h.injected_bytes > 0 ? `injected ${n(h.injected_bytes)} B` : h.outcome} more={h.injected} />
                    ))}
                  </Group>
                )}
                {i.loaded.subagents.length > 0 && (
                  <Group label="Agents">
                    {i.loaded.subagents.map((a) => (
                      <Line key={a.tool_use_id} name={a.description ?? a.agent_type ?? "Agent"} value={a.tokens ? tokens(a.tokens) : undefined} />
                    ))}
                  </Group>
                )}
              </Section>
            )}

            {i.tools.total_calls > 0 && (
              <Section title="Tools" summary={`${n(i.tools.total_calls)}${i.tools.total_failures ? ` · ${i.tools.total_failures} failed` : ""}`}>
                {i.tools.by_tool.map((t) => (
                  <Line key={t.name} name={t.name} value={`${n(t.calls)}${t.failures ? ` · ${t.failures} failed` : ""}`} />
                ))}
                {i.tools.failures.length > 0 && (
                  <Group label="Failures">
                    {i.tools.failures.map((f, x) => (
                      <Line key={x} name={f.tool} tone="danger" value={f.at ? `${ago(f.at)} ago` : undefined} more={f.error} />
                    ))}
                  </Group>
                )}
                {(i.tools.permission_decisions.length > 0 || i.tools.automatic_decisions.length > 0) && (
                  <Group label="Permissions">
                    {i.tools.permission_decisions.map((d, x) => (
                      <Line key={x} name={d.tool} value={d.decision} more={d.message} />
                    ))}
                    {i.tools.automatic_decisions.map((d) => (
                      <Line key={d.name} name={d.name} value={n(d.count)} />
                    ))}
                  </Group>
                )}
              </Section>
            )}
          </>
        )}
      </div>
    </>
  );
}
