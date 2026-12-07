// Limits on what the sidecar keeps running: which live sessions to hibernate so that at most `maxLive` keep a
// CLI process, and one probe at a time per question. Pure, so it is tested
// without the SDK (`bun test`).

export interface Candidate {
  sessionId: string;
  /** Nothing running, queued or awaited: closing it loses nothing, `send` resumes it. */
  idle: boolean;
  /** When it became idle (ms since the epoch). */
  idleSince: number;
}

/**
 * Runs one `work` per key at a time: a caller that arrives while it runs gets the same promise.
 * Once it settles, the next call starts a new one (a failure is not remembered).
 */
export function singleFlight(): { run<T>(key: string, work: () => Promise<T>): Promise<T>; size(): number } {
  const running = new Map<string, Promise<unknown>>();
  return {
    run<T>(key: string, work: () => Promise<T>): Promise<T> {
      const current = running.get(key) as Promise<T> | undefined;
      if (current) return current;
      const started = work().finally(() => running.delete(key));
      running.set(key, started);
      return started;
    },
    size: () => running.size,
  };
}

/** The idle sessions to close, longest idle first. Busy sessions are never chosen, so the result may fall short. */
export function overCap(sessions: Candidate[], maxLive: number): string[] {
  if (!(maxLive > 0)) return [];
  const excess = sessions.length - maxLive;
  if (excess <= 0) return [];
  return sessions
    .filter((s) => s.idle)
    .sort((a, b) => a.idleSince - b.idleSince)
    .slice(0, excess)
    .map((s) => s.sessionId);
}
