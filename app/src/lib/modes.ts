// Permission modes, as the Agent SDK has them, and what a new session starts with.
import type { PermissionMode } from "../types";

/** Every mode Claude Code has, in the order they are offered. The third entry is the tooltip. */
export const MODES: [PermissionMode, string, string][] = [
  ["default", "Ask", "Asks before edits and commands"],
  ["accept_edits", "Accept edits", "Edits files without asking; still asks before commands"],
  ["plan", "Plan", "Reads and plans; changes nothing"],
  ["auto", "Auto", "A classifier approves or blocks each action; asks when it cannot decide"],
  ["dont_ask", "Don't ask", "Never asks; anything not already allowed is refused"],
  ["bypass_permissions", "Bypass permissions", "Runs everything without asking"],
];
export const modeLabel = (mode: PermissionMode) => MODES.find(([m]) => m === mode)?.[1] ?? mode;
/** What ⇧Tab steps through, as in Claude Code: the two that never ask are chosen from the menu only. */
export const CYCLE: PermissionMode[] = ["default", "accept_edits", "plan", "auto"];
export const CYCLE_EVENT = "cockpit:cycle-mode";

const KEY = { mode: "cockpit.default.mode", model: "cockpit.default.model", bypass: "cockpit.bypass.confirmed" };
const read = (key: string) => {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
};
const write = (key: string, value: string | null) => {
  try {
    if (value === null) localStorage.removeItem(key);
    else localStorage.setItem(key, value);
  } catch {
    /* private mode: the choice lasts for this window */
  }
};
/** The mode and model a new session starts with (Settings). Null: Claude Code's own default. */
export const defaults = {
  mode: (): PermissionMode | null => {
    const stored = read(KEY.mode);
    return MODES.some(([m]) => m === stored) ? (stored as PermissionMode) : null;
  },
  model: () => read(KEY.model),
  setMode: (mode: PermissionMode | null) => write(KEY.mode, mode === "default" ? null : mode),
  setModel: (model: string | null) => write(KEY.model, model === "default" ? null : model),
};
/** Bypass is confirmed once per machine. */
export const bypassConfirmed = () => read(KEY.bypass) === "1";
export const confirmBypass = () => write(KEY.bypass, "1");
