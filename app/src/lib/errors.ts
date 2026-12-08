// One way to turn a rejected command into a line a person can read. No paths, no error chains.
import type { Remedy } from "../types";

/** A command that failed and says what to do about it (`CmdError` with a remedy, src-tauri/src/types.rs). */
export class CommandError extends Error {
  constructor(
    message: string,
    readonly remedy: Remedy,
  ) {
    super(message);
  }
}

/** What the user can do about the failure, when it says. */
export const remedyOf = (e: unknown): Remedy | null => (e instanceof CommandError ? e.remedy : null);

export const message = (e: unknown): string => (e instanceof Error ? e.message : typeof e === "string" ? e : JSON.stringify(e));

const PATH = /(?:~|\/(?:Users|home|private|var|tmp|opt|usr|Applications))\/[^\s:'"`)\]]+/g;
const leaf = (path: string) => path.replace(/\/+$/, "").split("/").pop() || path;

/** The agent runtime (the Claude sidecar) is missing or still installing: sending cannot work yet, retrying soon will. */
export const sidecarNotReady = (e: unknown): boolean => /sidecar/i.test(message(e)) && /not installed|install|not ready|not found|missing|spawn|start/i.test(message(e));

const KNOWN: [RegExp, string][] = [
  [/no claude code transcript/i, "This session has no conversation to show"],
  [/no repos configured/i, "No repository is linked yet"],
  [/head branch .* is not known/i, "This pull request's branch is not known yet. Sync and try again"],
  [/uncommitted changes/i, "The worktree has uncommitted changes"],
  [/gh: command not found|gh.*not logged|gh auth/i, "GitHub CLI is not signed in"],
  [/already belongs to/i, "It already belongs to a project"],
  [/not a git repository/i, "That folder is not a git repository"],
];

/** A short human line for a toast or an inline error. */
export function humanError(e: unknown): string {
  const raw = message(e);
  if (sidecarNotReady(e)) return "The agent is still getting ready";
  for (const [test, text] of KNOWN) if (test.test(raw)) return text;
  // The last link of an error chain is the cause; the first is the outermost wrapper. Keep the first sentence, drop paths.
  const first = raw.split(/\n|: caused by|Caused by:/)[0] ?? raw;
  const clean = first.replace(PATH, (p) => leaf(p)).replace(/\s+/g, " ").trim();
  const text = clean.length > 160 ? `${clean.slice(0, 157)}…` : clean;
  return text ? text[0]!.toUpperCase() + text.slice(1) : "Something went wrong";
}
