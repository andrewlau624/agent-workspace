// App updates: types, the contract (`UpdateBackend`, merged into `Backend` in ./api.ts) and the real calls
// (src-tauri/src/updates.rs). The backend checks on launch and every six hours; nothing here interrupts. An installed
// update restarts the app once no session it hosts is at work (`installed` until then), or on `updateRestartNow`.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface UpdateState {
  current: string;
  /** False in a dev build: nothing is checked or installed. */
  enabled: boolean;
  /** The newer version the last check found. */
  available: string | null;
  notes: string | null;
  phase: "idle" | "checking" | "downloading" | "installing" | "installed";
  downloaded: number;
  total: number | null;
  /** While `installed`: the hosted sessions at work (working or running background tasks) the restart waits for. */
  busy_sessions: number;
  /** The last check or install that failed, in plain words. */
  error: string | null;
}

export interface UpdateBackend {
  updateState(): Promise<UpdateState>;
  /** Checks now; resolves to the state after the check. */
  updateCheck(): Promise<UpdateState>;
  /** Downloads and installs what the last check found; the app restarts once no hosted session is at work. Rejects with the reason it could not. */
  updateInstall(): Promise<void>;
  /** Restarts into the installed update now, sessions at work or not. */
  updateRestartNow(): Promise<void>;
  onUpdate(callback: (state: UpdateState) => void): () => void;
}

const UPDATE_CHANGED = "cockpit://update"; // src-tauri/src/updates.rs

export const updateReal: UpdateBackend = {
  updateState: () => invoke("update_state"),
  updateCheck: () => invoke("update_check"),
  updateInstall: () => invoke("update_install"),
  updateRestartNow: () => invoke("update_restart_now"),
  onUpdate: (callback) => {
    const pending = listen<UpdateState>(UPDATE_CHANGED, (e) => callback(e.payload));
    return () => void pending.then((off) => off());
  },
};

/** The browser preview: a newer version is waiting; installing it runs a short fake download, then waits for two sessions at work. */
export function createUpdateMock(): UpdateBackend {
  let state: UpdateState = { current: "0.1.0", enabled: true, available: "0.2.0", notes: null, phase: "idle", downloaded: 0, total: null, busy_sessions: 0, error: null };
  const listeners = new Set<(s: UpdateState) => void>();
  const set = (patch: Partial<UpdateState>) => {
    state = { ...state, ...patch };
    listeners.forEach((l) => l(state));
  };
  return {
    updateState: async () => state,
    updateCheck: async () => state,
    updateInstall: async () => {
      const total = 40 * 1024 * 1024;
      set({ phase: "downloading", downloaded: 0, total, error: null });
      for (let done = 0; done < total; done += total / 10) {
        await new Promise((r) => setTimeout(r, 40));
        set({ downloaded: done });
      }
      set({ phase: "installing" });
      await new Promise((r) => setTimeout(r, 100));
      set({ phase: "installed", busy_sessions: 2 });
    },
    updateRestartNow: async () => {
      set({ error: "Could not restart: this is the browser preview" });
      throw new Error("browser preview");
    },
    onUpdate: (callback) => {
      listeners.add(callback);
      return () => void listeners.delete(callback);
    },
  };
}
