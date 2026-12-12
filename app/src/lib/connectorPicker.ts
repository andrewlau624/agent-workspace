// What a connector picker draws and what a switch writes, for each level a connector can be switched at: everywhere
// (a pause), a project, an agent (its "only these" list), the composer's "not this time" list, and a live session.
// The component is views/connectors/ConnectorPicker.tsx; this file has no React so it can be tested alone.
import { connectorName, isOwnServer } from "../components/brandMarks";
import type { ConnectorKind, OffBy, Preflight, PreflightState, ResolvedConnectors, SessionConnector } from "../connectorControlsApi";

/** Levels, most specific first. A connector switched off at a broader level cannot be switched on at a narrower one. */
const LEVELS: OffBy[] = ["session", "profile", "project", "global"];

const OFF_BY: Record<OffBy, string> = { session: "Off for this session", profile: "Off for this agent", project: "Off for this project", global: "Paused everywhere" };

export interface PickerRow {
  /** The connector's name as the Claude CLI knows it (what every switch writes). */
  name: string;
  label: string;
  kind: ConnectorKind;
  on: boolean;
  /** false: a broader level decides (`note` says which), or it is GitHub through `gh`, which is always there. */
  switchable: boolean;
  note: string | null;
  /** Needs sign-in or is not working: words for the row. */
  problem: string | null;
  /** What one session's copy costs; null unless local. */
  mb: number | null;
  estimated: boolean;
  /** A live session's connector that failed: a reconnect could bring it back. */
  reconnect: boolean;
  /** It needs sign-in: Sign in runs the login from the app (`connectorSignIn`), then the live sessions reconnect it. */
  signIn: boolean;
}

/** The rows for a level from `connectorsResolve` asked with that level's ids (and nothing narrower). */
export function resolvedRows(resolved: ResolvedConnectors, level: OffBy): PickerRow[] {
  const at = LEVELS.indexOf(level);
  return resolved.items
    .filter((c) => !isOwnServer(c.name))
    .map((c) => {
      const by = c.off_by;
      if (by !== null && LEVELS.indexOf(by) < at) throw new Error(`${c.name} is off for a ${by}, which a ${level} picker was not asked about`);
      const locked = by !== null && by !== level;
      return {
        name: c.name,
        label: connectorName(c.name),
        kind: c.kind,
        on: c.on,
        switchable: c.kind !== "cli" && !locked,
        note: c.kind === "cli" ? "Through the gh command" : locked ? OFF_BY[by] : null,
        problem: c.health === "needs_auth" ? "Needs sign-in" : c.health === "failed" ? "Not working" : null,
        mb: c.per_session_mb,
        estimated: c.estimated,
        reconnect: false,
        signIn: c.health === "needs_auth",
      };
    });
}

/** An agent's rows: what is configured (resolved for no agent), narrowed by its "only these" list (`null`: all of them). */
export function profileRows(resolved: ResolvedConnectors, only: string[] | null): PickerRow[] {
  return resolvedRows(resolved, "profile").map((r) => (r.switchable && only !== null && !only.includes(r.name) ? { ...r, on: false } : r));
}

/** The composer's or a level's off list after one switch. */
export function withOff(off: string[], name: string, on: boolean): string[] {
  const rest = off.filter((n) => n !== name);
  return on ? rest : [...rest, name];
}

/** An agent's "only these" list after one switch. Switching one off from "all of them" lists every other switchable one. */
export function withOnly(only: string[] | null, rows: PickerRow[], name: string, on: boolean): string[] | null {
  if (on) return only === null || only.includes(name) ? only : [...only, name];
  const from = only ?? rows.filter((r) => r.switchable).map((r) => r.name);
  return from.filter((n) => n !== name);
}

/** A live (or closed) session's connectors, from `sessionConnectors`. */
export function sessionRows(list: SessionConnector[]): PickerRow[] {
  return list
    .filter((c) => !isOwnServer(c.name))
    .map((c) => ({
      name: c.name,
      label: connectorName(c.name),
      kind: c.kind,
      on: c.state !== "off",
      switchable: c.kind !== "cli",
      note: c.calls > 0 ? `Used ${c.calls} ${c.calls === 1 ? "time" : "times"}${c.last_tool ? ` · last: ${c.last_tool.replace(/_/g, " ")}` : ""}` : c.state === "off" ? null : "Not used yet",
      problem: c.state === "needs_auth" ? "Needs sign-in" : c.state === "failed" ? "Not working" : null,
      mb: c.rss_mb,
      estimated: false,
      reconnect: c.state === "failed",
      signIn: c.state === "needs_auth",
    }));
}

/** "about 90 MB a session", "93 MB a session", "No local process", or nothing for GitHub. */
export function costText(row: PickerRow, live = false): string {
  if (row.kind === "cli") return "";
  if (row.kind === "remote") return "No local process";
  if (row.mb === null) return "";
  return `${row.estimated ? "About " : ""}${Math.round(row.mb)} MB${live ? " now" : " a session"}`;
}

/** The total under a picker: what the local connectors that are on add to each session. Empty when none are. */
export function totalText(rows: PickerRow[], live = false): string {
  const local = rows.filter((r) => r.on && r.kind === "local");
  if (local.length === 0) return "";
  const sum = local.reduce((n, r) => n + (r.mb ?? 0), 0);
  const about = local.some((r) => r.estimated || r.mb === null);
  const what = `${local.length} local ${local.length === 1 ? "connector" : "connectors"}`;
  return live ? `${what} running: ${Math.round(sum)} MB now` : `${what} ${local.length === 1 ? "starts" : "start"} with each session: ${about ? "about " : ""}${Math.round(sum)} MB`;
}

/** The connectors that failed or need sign-in in a session, for its header's notice. */
export function sessionProblems(list: SessionConnector[]): SessionConnector[] {
  return list.filter((c) => !isOwnServer(c.name) && (c.state === "failed" || c.state === "needs_auth"));
}

const PREFLIGHT: Record<Exclude<PreflightState, "ready">, string> = {
  missing: "is not added",
  needs_auth: "needs sign-in",
  failed: "is not working",
  off: "is paused",
  not_installed: "is not installed",
};

/** One line per need that is not ready, with the command that fixes it when there is one. */
export function preflightLines(preflight: Preflight): { text: string; command: string | null }[] {
  return preflight.items.flatMap((i) => (i.state === "ready" ? [] : [{ text: `${connectorName(i.name ?? i.need)} ${PREFLIGHT[i.state]}`, command: i.fix?.command ?? null }]));
}
