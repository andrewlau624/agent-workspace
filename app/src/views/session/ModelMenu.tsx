import { useEffect, useRef, useState } from "react";
import { useApp } from "../../App";
import { Icon, Menu, type MenuItem } from "../../components/ui";
import { useQuery } from "../../lib/hooks";
import type { Effort, ModelInfo, PermissionMode, SessionInspection } from "../../types";
import { api } from "../../api";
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

/**
 * The model, top left: its name and a caret. The same menu carries effort.
 * With a session, a choice applies to it (now, or from the next message); without one, it is what the new chat starts with.
 */
export function ModelMenu({ sessionId, inspection, choice, onChoice }: { sessionId?: string; inspection?: SessionInspection; choice?: Choice; onChoice?: (next: Choice) => void }) {
  const app = useApp();
  const models = useQuery(() => api.modelsList(), []);
  const list: ModelInfo[] = models.data ?? [];
  const model = sessionId ? (inspection?.chosen_model ?? inspection?.model ?? null) : (choice?.model ?? null);
  const effort = inspection?.chosen_effort ?? inspection?.effort ?? null;
  const current = list.find((m) => m.value === model || (model && m.resolved_model === model));
  const told = (change: { applied: string }) => change.applied === "next_resume" && app.notify("Applies from your next message");

  const items: MenuItem[] = [
    ...list.map((m, n) => ({
      label: m.display_name,
      title: m.description || undefined,
      section: n === 0 ? "Model" : undefined,
      checked: m === current || (!current && !model && m.value === "default"),
      onSelect: () => (sessionId ? void api.sessionSetModel(sessionId, m.value).then(told, app.fail) : onChoice?.({ model: m.value, mode: choice?.mode ?? null })),
    })),
    ...(sessionId && current?.supports_effort
      ? current.effort_levels.map((e, n) => ({
          label: EFFORT_LABEL[e],
          section: n === 0 ? "Effort" : undefined,
          checked: effort === e,
          onSelect: () => void api.sessionSetEffort(sessionId, e).then(told, app.fail),
        }))
      : []),
  ];
  // Nothing to choose from (the list could not be had): the name alone, or nothing.
  if (list.length === 0 && !model) return null;
  const name = current?.display_name ?? (model ? short(model) : "Auto");
  return (
    <Menu
      align="start"
      label="Model"
      items={list.length ? items : []}
      trigger={
        <>
          <span className="model-name">{name}</span>
          <Icon name="chevron-down" size={13} />
        </>
      }
    />
  );
}

/**
 * How much the agent asks before acting, next to the model and always in view. ⇧Tab in the message box steps through
 * the modes. With a session, a choice applies to it now (or from its next message); without one, the new chat starts with it.
 */
export function ModeMenu({ sessionId, inspection, choice, onChoice }: { sessionId?: string; inspection?: SessionInspection; choice?: Choice; onChoice?: (next: Choice) => void }) {
  const app = useApp();
  // The answer of the last change, until the session itself reports a mode again.
  const [picked, setPicked] = useState<PermissionMode | null>(null);
  // Open here: the mode Claude Code reports. Otherwise the one stored for when it is next opened.
  const reported = sessionId ? ((inspection?.live ? inspection.permission_mode : null) ?? inspection?.chosen_permission_mode ?? inspection?.permission_mode ?? null) : (choice?.mode ?? null);
  useEffect(() => setPicked(null), [reported, sessionId]);
  const mode: PermissionMode = picked ?? reported ?? "default";

  const apply = (value: PermissionMode) => {
    if (!sessionId) return onChoice?.({ model: choice?.model ?? null, mode: value });
    void api.sessionSetPermissionMode(sessionId, value).then((change) => {
      const now = MODES.some(([m]) => m === change.value) ? (change.value as PermissionMode) : value;
      setPicked(now);
      if (now !== value) app.notify(`Claude Code kept ${modeLabel(now)}`);
      else if (change.applied === "next_resume") app.notify("Applies from your next message");
    }, app.fail);
  };
  const pick = (value: PermissionMode) => {
    if (value !== "bypass_permissions" || bypassConfirmed()) return apply(value);
    app.notify("Bypass runs every command and edit without asking", { label: "Turn on", run: () => (confirmBypass(), apply(value)) });
  };
  const step = useRef(() => {});
  step.current = () => pick(CYCLE[(CYCLE.indexOf(mode) + 1) % CYCLE.length]!);
  useEffect(() => {
    const cycle = () => step.current();
    window.addEventListener(CYCLE_EVENT, cycle);
    return () => window.removeEventListener(CYCLE_EVENT, cycle);
  }, []);

  return (
    <span className="mode-menu" data-mode={mode}>
      <Menu
        align="start"
        label="Permission mode"
        items={MODES.map(([value, label, title]) => ({ label, title, checked: mode === value, danger: value === "bypass_permissions", onSelect: () => pick(value) }))}
        trigger={
          <>
            <span className="model-name">{modeLabel(mode)}</span>
            <Icon name="chevron-down" size={13} />
          </>
        }
      />
    </span>
  );
}
