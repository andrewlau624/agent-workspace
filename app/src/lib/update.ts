// The app update, as the backend last reported it (src-tauri/src/updates.rs). One subscription for the window:
// Settings › About shows the row, the sidebar's Settings entry a dot. "Later" hides one version until a newer one.
import { useSyncExternalStore } from "react";
import { api, type UpdateState } from "../api";

const LATER = "cockpit.update.later";
const listeners = new Set<() => void>();
let current: UpdateState | null = null;
let later: string | null = localStorage.getItem(LATER);
let started = false;

const publish = (next: UpdateState) => {
  current = next;
  listeners.forEach((l) => l());
};
function start() {
  if (started) return;
  started = true;
  api.onUpdate(publish);
  api.updateState().then(publish, () => {});
}

export interface UpdateView {
  state: UpdateState | null;
  /** A newer version is waiting to be installed and was not put off with "Later" (an installed one is not offered). */
  offered: boolean;
}

let view: UpdateView = { state: null, offered: false };
const snapshot = (): UpdateView => {
  const offered = !!current?.available && current.available !== later && current.phase !== "installed";
  if (view.state !== current || view.offered !== offered) view = { state: current, offered };
  return view;
};

export function useUpdate(): UpdateView {
  start();
  return useSyncExternalStore((l) => (listeners.add(l), () => listeners.delete(l)), snapshot);
}

/** Hides the offered version until a newer one is found. */
export function putOff() {
  if (!current?.available) return;
  later = current.available;
  localStorage.setItem(LATER, later);
  listeners.forEach((l) => l());
}

/** Shows the download at once; progress, failure and the restart come from the backend. */
export function install() {
  if (current) publish({ ...current, phase: "downloading", downloaded: 0, total: null, error: null });
  // A refusal's reason arrives in the state too; read it again in case no event came.
  api.updateInstall().catch(() => api.updateState().then(publish, () => {}));
}

/** Restarts into the installed update without waiting for sessions at work; a refusal's reason arrives in the state. */
export function restartNow() {
  api.updateRestartNow().catch(() => api.updateState().then(publish, () => {}));
}

export function checkNow() {
  if (current) publish({ ...current, phase: "checking" });
  api.updateCheck().then(publish, () => {});
}
