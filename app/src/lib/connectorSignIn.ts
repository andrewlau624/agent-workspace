// Signing a connector in from the app: `connectorSignIn` starts `claude mcp login` in the background (the browser opens)
// and this waits for the job to end by polling `connectorSignInStatus`. See WIRING.md "Connectors" → Sign-in.
import type { AgentsBackend, ConnectorSignIn } from "../agentsApi";

type SignInCalls = Pick<AgentsBackend, "connectorSignIn" | "connectorSignInStatus">;

const POLL_MS = 1000;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Starts the sign-in and resolves with the finished job once it is signed in; rejects with the CLI's words when it
 *  failed or timed out. */
export async function signInConnector(backend: SignInCalls, name: string, cwd: string | null = null, pollMs = POLL_MS): Promise<ConnectorSignIn> {
  let job = await backend.connectorSignIn(name, cwd);
  while (job.state === "running") {
    await sleep(pollMs);
    const now = await backend.connectorSignInStatus(name);
    if (!now) throw new Error(`the sign-in to ${name} is no longer known (the app restarted?)`);
    job = now;
  }
  switch (job.state) {
    case "signed_in":
      return job;
    case "failed":
      throw new Error(job.message ?? `signing in to ${name} failed`);
    case "timed_out":
      throw new Error(job.message ?? `signing in to ${name} took too long`);
    default: {
      const unknown: never = job.state;
      throw new Error(`unknown sign-in state ${String(unknown)}`);
    }
  }
}

/** What to tell the user once signed in: which open sessions got the connector back. */
export function signedInText(label: string, job: ConnectorSignIn): string {
  const n = job.reconnected.length;
  const back = n === 0 ? "" : ` · reconnected in ${n} open ${n === 1 ? "session" : "sessions"}`;
  const failed = job.reconnect_failed.length ? ` · ${job.reconnect_failed.length} could not reconnect: use Reconnect in the session` : "";
  return `${label} signed in${back}${failed}`;
}
