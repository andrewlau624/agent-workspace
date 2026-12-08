// "Open terminal in…" from a session's menu, anywhere in the app: the folder asked for waits here until that session's
// terminal panel opens it, so it does not matter whether the session was on screen yet.
import { useSyncExternalStore } from "react";

const asked = new Map<string, string | null>();
const listeners = new Set<() => void>();

/** Asks the session's terminal panel to open a terminal in `cwd` (null: the session's own folder). */
export function askTerminal(sessionId: string, cwd: string | null) {
  asked.set(sessionId, cwd);
  listeners.forEach((l) => l());
}
/** The folder asked for, once: the panel that opens it takes it. */
export function takeTerminalAsk(sessionId: string): { cwd: string | null } | undefined {
  if (!asked.has(sessionId)) return undefined;
  const cwd = asked.get(sessionId) ?? null;
  asked.delete(sessionId);
  listeners.forEach((l) => l());
  return { cwd };
}
/** Whether a terminal is waiting to be opened for the session. */
export const useTerminalAsked = (sessionId: string) =>
  useSyncExternalStore(
    (l) => (listeners.add(l), () => void listeners.delete(l)),
    () => asked.has(sessionId),
  );
