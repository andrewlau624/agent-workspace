import { useEffect, useRef, useState } from "react";
import { useApp } from "../../App";
import { Menu, type MenuItem } from "../../components/ui";
import { useActive, useQuery } from "../../lib/hooks";
import type { Effort, ModelInfo, PermissionMode, SessionInspection } from "../../types";
import { api } from "../../api";
import { modelName } from "../../lib/model";
import { factsFor, factsHint } from "../../lib/routing";
import { bypassConfirmed, confirmBypass, CYCLE, CYCLE_EVENT, MODES, modeLabel } from "../../lib/modes";

const EFFORT_LABEL: Record<Effort, string> = { low: "Low", medium: "Medium", high: "High", xhigh: "Extra high", max: "Max" };
const short = (model: string) => model.replace(/^claude-/, "").replace(/-\d{8}$/, "");

/** What a chat that does not exist yet will start with. */
export interface Choice {
  model: string | null;
  mode: PermissionMode | null;
}

/** Subscribes to what the session is made of: one snapshot, then every change. Undefined until the first arrives or when it cannot be had. */
export function useInspection(sessionId: string): SessionInspection | undefined {
  const [inspection, setInspection] = useState<SessionInspection>();
  useEffect(() => {
    let live = true;
    setInspection(undefined);
    // A session with no row or transcript yet cannot be inspected: not an error to show, the follow below sends the snapshot once it can.
    void api.sessionInspect(sessionId).then((i) => live && setInspection(i), () => {});
    const off: unknown = api.sessionInspectFollow(sessionId, (u) => live && u.type === "snapshot" && setInspection(u.inspection));
    // (Mock builds return a promise here; nothing to report from it.)
    if (typeof off !== "function") void Promise.resolve(off).catch(() => {});
    return () => {
      live = false;
      if (typeof off === "function") off();
    };
  }, [sessionId]);
  return inspection;
}

export interface Control {
  /** What the tag shows. */
  label: string;
  items: MenuItem[];
}

/**
 * The model and effort of a session (or of a chat that does not exist yet). With a session, a choice applies to it
 * (now, or from the next message); without one, it is what the new chat starts with.
 */
export function useModelControl({ sessionId, inspection, choice, onChoice }: { sessionId?: string; inspection?: SessionInspection; choice?: Choice; onChoice?: (next: Choice) => void }): Control & { effort: string | null } {
  const app = useApp();
  const models = useQuery(() => api.modelsList(), [], undefined, []);
  const list: ModelInfo[] = models.data ?? [];
  // What each model was measured at (speed, all-in cost), found by the id its name resolves to.
  const facts = useQuery(() => api.modelFacts(), [], "model-facts").data;
  // What was just picked shows at once; the session's own report replaces it, and a refusal takes it back.
  const [picked, setPicked] = useState<{ model?: string; effort?: string }>({});
  const saidModel = inspection?.chosen_model ?? inspection?.model ?? null;
  const saidEffort = inspection?.chosen_effort ?? inspection?.effort ?? null;
  useEffect(() => setPicked({}), [saidModel, saidEffort, sessionId]);
  const model = sessionId ? (picked.model ?? saidModel) : (choice?.model ?? null);
  const effort = picked.effort ?? saidEffort;
  const undo = (e: unknown) => (setPicked({}), app.fail(e));
  const current = list.find((m) => m.value === model || (model && m.resolved_model === model));
  const told = (change: { applied: string }) => change.applied === "next_resume" && app.notify("Applies from your next message");

  const items: MenuItem[] = [
    ...list.map((m, n) => ({
      label: modelName(m),
      title: m.description || undefined,
      hint: factsHint(factsFor(facts, "claude_code", m.resolved_model, m.value)),
      section: n === 0 ? "Model" : undefined,
      checked: m === current || (!current && !model && m.value === "default"),
      onSelect: () => (sessionId ? (setPicked((p) => ({ ...p, model: m.value })), void api.sessionSetModel(sessionId, m.value).then(told, undo)) : onChoice?.({ model: m.value, mode: choice?.mode ?? null })),
    })),
    ...(sessionId && current?.supports_effort
      ? current.effort_levels.map((e, n) => ({
          label: EFFORT_LABEL[e],
          section: n === 0 ? "Effort" : undefined,
          checked: effort === e,
          onSelect: () => (setPicked((p) => ({ ...p, effort: e })), void api.sessionSetEffort(sessionId, e).then(told, undo)),
        }))
      : []),
  ];
  return { label: current ? modelName(current) : model ? short(model) : "Auto", items, effort: effort && effort in EFFORT_LABEL ? EFFORT_LABEL[effort as Effort] : null };
}

/**
 * How much the agent asks before acting. ⇧Tab in the message box steps through the modes: call this once per screen.
 * With a session, a choice applies to it now (or from its next message); without one, the new chat starts with it.
 */
export function useModeControl({ sessionId, inspection, choice, onChoice }: { sessionId?: string; inspection?: SessionInspection; choice?: Choice; onChoice?: (next: Choice) => void }): Control & { mode: PermissionMode; pick: (mode: PermissionMode) => void } {
  const app = useApp();
  // The answer of the last change, until the session itself reports a mode again.
  const [picked, setPicked] = useState<PermissionMode | null>(null);
  // Open here: the mode Claude Code reports. Otherwise the one stored for when it is next opened.
  const reported = sessionId ? ((inspection?.live ? inspection.permission_mode : null) ?? inspection?.chosen_permission_mode ?? inspection?.permission_mode ?? null) : (choice?.mode ?? null);
  useEffect(() => setPicked(null), [reported, sessionId]);
  const mode: PermissionMode = picked ?? reported ?? "default";

  const apply = (value: PermissionMode) => {
    if (!sessionId) return onChoice?.({ model: choice?.model ?? null, mode: value });
    const before = picked;
    setPicked(value);
    void api.sessionSetPermissionMode(sessionId, value).then(
      (change) => {
        const now = MODES.some(([m]) => m === change.value) ? (change.value as PermissionMode) : value;
        setPicked(now);
        if (now !== value) app.notify(`Claude Code kept ${modeLabel(now)}`);
        else if (change.applied === "next_resume") app.notify("Applies from your next message");
      },
      (e) => (setPicked(before), app.fail(e)),
    );
  };
  const pick = (value: PermissionMode) => {
    if (value !== "bypass_permissions" || bypassConfirmed()) return apply(value);
    app.notify("Bypass runs every command and edit without asking", { label: "Turn on", run: () => (confirmBypass(), apply(value)) });
  };
  const step = useRef(() => {});
  step.current = () => pick(CYCLE[(CYCLE.indexOf(mode) + 1) % CYCLE.length]!);
  const active = useActive();
  useEffect(() => {
    if (!active) return;
    const cycle = () => step.current();
    window.addEventListener(CYCLE_EVENT, cycle);
    return () => window.removeEventListener(CYCLE_EVENT, cycle);
  }, [active]);

  return { mode, pick, label: modeLabel(mode), items: MODES.map(([value, label, title], n) => ({ label, title, section: n === 0 ? "Mode" : undefined, checked: mode === value, danger: value === "bypass_permissions", onSelect: () => pick(value) })) };
}

/** A quiet tag in the breadcrumb that opens its menu: the model, the mode. */
export function TagMenu({ control, label, mode }: { control: Control; label: string; mode?: PermissionMode }) {
  if (control.items.length === 0) return <span className="crumb-tag">{control.label}</span>;
  return (
    <span className="tag-menu" data-mode={mode} data-tag={label}>
      <Menu align="start" label={label} items={control.items.map((i, n) => (n === 0 ? { ...i, section: undefined } : i))} trigger={<span className="crumb-tag">{control.label}</span>} />
    </span>
  );
}

/** The one settings button of the message box: model, effort and mode in one menu. */
export function SettingsMenu({ model, mode, extra = [] }: { model: Control; mode: Control; extra?: MenuItem[] }) {
  return <Menu align="start" icon="sliders" label="Session settings" items={[...model.items, ...mode.items, ...extra]} />;
}
