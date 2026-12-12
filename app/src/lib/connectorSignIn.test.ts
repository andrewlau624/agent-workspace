import { expect, test } from "bun:test";
import type { ConnectorSignIn, SignInState } from "../agentsApi";
import { signedInText, signInConnector } from "./connectorSignIn";

const job = (state: SignInState, more: Partial<ConnectorSignIn> = {}): ConnectorSignIn => ({ name: "sentry", state, message: null, started_at: "t", finished_at: null, reconnected: [], reconnect_failed: [], ...more });

/** A backend whose status answers are `states`, in turn. */
function backend(...states: ConnectorSignIn[]) {
  const calls: string[] = [];
  return {
    calls,
    connectorSignIn: async (name: string, cwd?: string | null) => (calls.push(`start ${name} ${cwd}`), job("running")),
    connectorSignInStatus: async (name: string) => (calls.push(`status ${name}`), states.shift() ?? null),
  };
}

test("a sign-in is polled until it ends, and a finished one resolves", async () => {
  const b = backend(job("running"), job("signed_in", { reconnected: ["s1", "s2"] }));
  const done = await signInConnector(b, "sentry", "/w", 0);
  expect(done.reconnected).toEqual(["s1", "s2"]);
  expect(b.calls).toEqual(["start sentry /w", "status sentry", "status sentry"]);
  expect(signedInText("Sentry", done)).toBe("Sentry signed in · reconnected in 2 open sessions");
  expect(signedInText("Sentry", job("signed_in", { reconnect_failed: [{ session_id: "s3", error: "x" }] }))).toBe("Sentry signed in · 1 could not reconnect: use Reconnect in the session");
});

test("a failed or timed-out sign-in rejects with what went wrong", async () => {
  await expect(signInConnector(backend(job("failed", { message: "Server ctx is not an HTTP or SSE server" })), "ctx", null, 0)).rejects.toThrow("not an HTTP or SSE server");
  await expect(signInConnector(backend(job("timed_out", { message: "Nobody finished signing in within 5 minutes" })), "ctx", null, 0)).rejects.toThrow("within 5 minutes");
  await expect(signInConnector(backend(), "ctx", null, 0)).rejects.toThrow("no longer known");
});
