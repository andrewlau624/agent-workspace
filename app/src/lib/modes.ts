// Permission modes, as the Agent SDK has them.
import { api } from "../api";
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
/**
 * The model and mode a new session starts with live in the backend now (`launch_defaults`), so every way of
 * starting a session gets them. Ones an earlier version kept in this window's storage move there once.
 */
export async function moveLocalDefaults(): Promise<void> {
  const mode = read(KEY.mode);
  const model = read(KEY.model);
  if (mode === null && model === null) return;
  const now = await api.launchDefaults("claude_code");
  await api.launchDefaultsSet("claude_code", { model: now.model ?? model, permission_mode: now.permission_mode ?? (MODES.some(([m]) => m === mode) ? (mode as PermissionMode) : null) });
  write(KEY.mode, null);
  write(KEY.model, null);
}
/** Bypass is confirmed once per machine. */
export const bypassConfirmed = () => read(KEY.bypass) === "1";
export const confirmBypass = () => write(KEY.bypass, "1");
