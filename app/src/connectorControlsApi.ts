// Connector controls: tools, on/off per level, a session's own connectors, use, memory, preflight
// and connector triggers. Types, the contract (`ConnectorControlsBackend`, merged into `Backend` in
// ./api.ts) and the real calls. See WIRING.md "Connector controls".
import { invoke } from "@tauri-apps/api/core";
import type { ConnectorHealth } from "./agentsApi";
import type { SettingChange } from "./types";

export interface ConnectorTool {
  name: string;
  description: string | null;
  /** From the server's own annotations; null when it gives none. */
  read_only: boolean | null;
  destructive: boolean | null;
}
export interface ConnectorTools {
  name: string;
  tools: ConnectorTool[];
  seen_at: string;
  session_id: string | null;
  /** Tool names that were not in the snapshot before the latest change. */
  added: string[];
  removed: string[];
}

export type PolicyTarget = { kind: "global" } | { kind: "project"; work_item_id: string } | { kind: "profile"; profile_id: string };
export interface ConnectorPolicy {
  /** Connector names not started. */
  off: string[];
  /** Connector name → tool names removed (the connector itself stays on). */
  tools_off: Record<string, string[]>;
}

export type OffBy = "session" | "profile" | "project" | "global";
/** cli: GitHub through gh. remote: no local process. local: one process per session. */
export type ConnectorKind = "cli" | "remote" | "local";
export interface ResolvedConnector {
  name: string;
  catalog_id: string | null;
  kind: ConnectorKind;
  on: boolean;
  /** The most specific level that switches it off; null when on. */
  off_by: OffBy | null;
  health: ConnectorHealth;
  /** null unless local. */
  per_session_mb: number | null;
  /** true: `per_session_mb` is the 90 MB assumption. Say "about". */
  estimated: boolean;
}
export interface ResolvedConnectors {
  items: ResolvedConnector[];
  /** What the local connectors that are on add to each session. */
  local_mb_per_session: number;
}
export interface ResolveRequest {
  cwd?: string | null;
  work_item_id?: string | null;
  profile_id?: string | null;
  /** The composer's "not this time" names. */
  connectors_off?: string[];
}

export type SessionConnectorState = "available" | "used" | "off" | "needs_auth" | "failed";
export interface SessionConnector {
  name: string;
  kind: ConnectorKind;
  state: SessionConnectorState;
  calls: number;
  last_tool: string | null;
  last_used_at: string | null;
  /** This session's copy, measured now. null: remote, off, or the session is not open in the app. */
  rss_mb: number | null;
}

export interface ConnectorUsage {
  calls: number;
  last_used_at: string | null;
  /** Newest first, at most 10. */
  sessions: { session_id: string; title: string | null; tool: string; at: string }[];
  by_tool: { tool: string; calls: number }[];
}
export interface ConnectorUsers {
  projects: { work_item_id: string; name: string; on: boolean }[];
  profiles: { profile_id: string; name: string; on: boolean }[];
}

export interface SessionSource {
  kind: "automation" | "github" | "connector" | "child";
  workflow: string | null;
  run_id: string | null;
  /** "github", "linear", …; null for a plain schedule or a child session. */
  connector: string | null;
  summary: string;
  url: string | null;
  at: string;
  /** kind "child": the session that started it. */
  parent_session_id: string | null;
}

export interface ConnectorMemory {
  name: string;
  kind: ConnectorKind;
  /** What one copy costs while it works. null for a remote connector. */
  per_session_mb: number | null;
  estimated: boolean;
  /** Copies running now under any Claude Code process on this Mac. */
  live_copies: number;
  /** What those copies hold in memory now. Idle copies are compressed by macOS, so this can be far below copies × cost. */
  live_mb: number;
}

export type PreflightState = "ready" | "missing" | "needs_auth" | "failed" | "off" | "not_installed";
export interface PreflightItem {
  need: string;
  name: string | null;
  state: PreflightState;
  fix: { kind: "add" | "login" | "gh_login" | "turn_on" | "install_hint"; command: string | null } | null;
}
export interface Preflight {
  ready: boolean;
  items: PreflightItem[];
}

export interface TriggerSource {
  /** "schedule", "github", or a connector's name. */
  id: string;
  name: string;
  ready: boolean;
  reason: string | null;
  /** push: events arrive on their own. poll: a scheduled check, one model run each. */
  kind: "push" | "poll";
}
export interface TriggerCheck {
  checked_at: string;
  items: { id: string; title: string; url: string | null }[];
  new_ids: string[];
  error: string | null;
  tokens: number | null;
  /** Runs this check started (always empty for a dry run). */
  started_run_ids: string[];
}

export interface ConnectorControlsBackend {
  /** A connector's tools as a session open in the app last reported them (filled by `sessionConnectors`); null until one has. */
  connectorTools(name: string): Promise<ConnectorTools | null>;
  connectorPolicyGet(target: PolicyTarget): Promise<ConnectorPolicy>;
  /** Replaces the level's switches. Applies to sessions started afterwards. The cockpit's own connector is dropped from it. */
  connectorPolicySet(target: PolicyTarget, policy: ConnectorPolicy): Promise<ConnectorPolicy>;
  /** Pauses or resumes one connector everywhere (new and reopened sessions get it in `deniedMcpServers`). Answers the global policy: its `off` is the paused list. */
  connectorPause(name: string, paused: boolean): Promise<ConnectorPolicy>;
  /** What a session started this way would get and which level switched off what. One `claude mcp list` (seconds). */
  connectorsResolve(request: ResolveRequest): Promise<ResolvedConnectors>;
  sessionConnectors(sessionId: string): Promise<SessionConnector[]>;
  /** "live": switched now, and the Claude CLI keeps it for the session's folder until switched back. "next_resume": stored for the reopen. */
  sessionConnectorSet(sessionId: string, name: string, enabled: boolean): Promise<SettingChange>;
  /** Only for a session open in the app. */
  sessionConnectorReconnect(sessionId: string, name: string): Promise<void>;
  /** Calls in the last `days` (30 when omitted). "github" counts `gh` run through Bash. */
  connectorUsage(name: string, days?: number): Promise<ConnectorUsage>;
  connectorUsers(name: string): Promise<ConnectorUsers>;
  /** null for a session the owner started. */
  sessionSource(sessionId: string): Promise<SessionSource | null>;
  /** Every session that has a source, by session id (the list pane, one call). */
  sessionSources(): Promise<Record<string, SessionSource>>;
  connectorsMemory(): Promise<ConnectorMemory[]>;
  /** `needs` are catalogue ids or connector names. */
  connectorsPreflight(needs: string[], cwd?: string | null): Promise<Preflight>;
  triggerSources(cwd?: string | null): Promise<TriggerSource[]>;
  /** One connector check now: a model run on the cheapest model (takes 10 to 40 s). `dry_run` lists and starts nothing. */
  triggerCheck(workflow: string, triggerIndex: number, dry_run: boolean): Promise<TriggerCheck>;
}

export const connectorControlsReal: ConnectorControlsBackend = {
  connectorTools: (name) => invoke("connector_tools", { name }),
  connectorPolicyGet: (target) => invoke("connector_policy_get", { target }),
  connectorPolicySet: (target, policy) => invoke("connector_policy_set", { target, policy }),
  connectorPause: (name, paused) => invoke("connector_pause", { name, paused }),
  connectorsResolve: (request) => invoke("connectors_resolve", { request }),
  sessionConnectors: (sessionId) => invoke("session_connectors", { sessionId }),
  sessionConnectorSet: (sessionId, name, enabled) => invoke("session_connector_set", { sessionId, name, enabled }),
  sessionConnectorReconnect: (sessionId, name) => invoke("session_connector_reconnect", { sessionId, name }),
  connectorUsage: (name, days) => invoke("connector_usage", { name, days: days ?? null }),
  connectorUsers: (name) => invoke("connector_users", { name }),
  sessionSource: (sessionId) => invoke("session_source", { sessionId }),
  sessionSources: () => invoke("session_sources"),
  connectorsMemory: () => invoke("connectors_memory"),
  connectorsPreflight: (needs, cwd) => invoke("connectors_preflight", { needs, cwd: cwd ?? null }),
  triggerSources: (cwd) => invoke("trigger_sources", { cwd: cwd ?? null }),
  triggerCheck: (workflow, triggerIndex, dry_run) => invoke("trigger_check", { workflow, triggerIndex, dryRun: dry_run }),
};
