import { useEffect, useState } from "react";
import { useApp } from "../../App";
import { Icon, Menu, type MenuItem } from "../../components/ui";
import { useQuery } from "../../lib/hooks";
import type { Effort, ModelInfo, PermissionMode, SessionInspection } from "../../types";
import { api } from "../../api";

const MODES: [PermissionMode, string][] = [
  ["default", "Ask first"],
  ["accept_edits", "Accept edits"],
  ["plan", "Plan only"],
];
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
    void api.sessionInspect(sessionId).then((i) => live && setInspection(i), () => {});
    const off: unknown = api.sessionInspectFollow(sessionId, (u) => live && u.type === "snapshot" && setInspection(u.inspection));
    if (typeof off !== "function") void Promise.resolve(off).catch(() => {});
    return () => {
      live = false;
      if (typeof off === "function") off();
    };
  }, [sessionId]);
  return inspection;
}

/**
 * The model, top left: its name and a caret. The same menu carries effort and how much the agent asks before acting.
 * With a session, a choice applies to it (now, or from the next message); without one, it is what the new chat starts with.
 */
export function ModelMenu({ sessionId, inspection, choice, onChoice }: { sessionId?: string; inspection?: SessionInspection; choice?: Choice; onChoice?: (next: Choice) => void }) {
  const app = useApp();
  const models = useQuery(() => api.modelsList(), []);
  const list: ModelInfo[] = models.data ?? [];
  const model = sessionId ? (inspection?.chosen_model ?? inspection?.model ?? null) : (choice?.model ?? null);
  const mode = sessionId ? (inspection?.chosen_permission_mode ?? inspection?.permission_mode ?? "default") : (choice?.mode ?? "default");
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
    ...MODES.map(([value, label], n) => ({
      label,
      section: n === 0 ? "Before it acts" : undefined,
      checked: mode === value,
      onSelect: () => (sessionId ? void api.sessionSetPermissionMode(sessionId, value).then(told, app.fail) : onChoice?.({ model: choice?.model ?? null, mode: value })),
    })),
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
