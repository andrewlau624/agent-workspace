// Profiles, connectors, children: types, the contract (`AgentsBackend`, merged into `Backend` in
// api.ts) and the real implementation. The mock is src/mock/agents.ts. See app/WIRING.md,
// "Profiles, connectors, children".
import { invoke } from "@tauri-apps/api/core";
import type { Effort, Harness, PermissionMode, SessionState, SessionStop } from "./types";

// ── profiles (cockpit_agents::profiles::types) ──

export type ThinkingMode = "adaptive" | "off";
/** Where a session of the profile starts when no folder is named. The new-session UI resolves it into `cwd` / `workspace_id`. */
export type FolderBehaviour = "project" | "worktree" | "scratch" | "ask";

export interface Avatar {
  emoji: string;
  /** A colour seed (a name or hex); the UI derives the tint. */
  color: string;
}

/** The editable part of a profile. `profileUpdate` replaces all of it. */
export interface ProfileInput {
  name: string;
  avatar: Avatar;
  description: string;
  /** Appended to Claude Code's own system prompt. OpenCode: put in front of the first prompt. */
  prompt_append: string;
  harness: Harness;
  /** null = the harness default. */
  model: string | null;
  effort: Effort | null;
  /** null = adaptive (the app default). */
  thinking: ThinkingMode | null;
  permission_mode: PermissionMode | null;
  /** Tools that run without asking (SDK `allowedTools`), e.g. "Read", "Bash(git status:*)". */
  allowed_tools: string[];
  /** Tools taken away (SDK `disallowedTools`), e.g. "Edit", "mcp__linear". */
  disallowed_tools: string[];
  /** MCP servers left on, by name; null = all of them. The cockpit's own server is always on. */
  mcp_servers: string[] | null;
  /** Skills the agent is told to prefer (a line in the appended prompt). */
  skills: string[];
  folder: FolderBehaviour;
  /** Nothing in the session's folders can be written: edit tools removed, Bash in the OS sandbox with writes there denied. */
  read_only: boolean;
  /** Claude Code profiles: offered to every Claude Code session as a subagent its Agent tool can pick. */
  subagent: boolean;
}

export interface Profile extends ProfileInput {
  id: string;
  /** The starter it came from (e.g. "general", "scout", "reviewer"); null for the user's own. */
  builtin_key: string | null;
  position: number;
  created_at: string;
  updated_at: string;
}

export interface ProfileLastSession {
  session_id: string;
  state: SessionState;
  title: string | null;
  /** The session's last agent message, when known. */
  line: string | null;
  updated_at: string;
}

export interface ProfileEntry extends Profile {
  last_session: ProfileLastSession | null;
  /** Sessions started from it that are not archived. */
  session_count: number;
}

/** What a session was given from its profile, frozen when it started. */
export interface AppliedProfile {
  model: string | null;
  effort: Effort | null;
  thinking: ThinkingMode | null;
  permission_mode: PermissionMode | null;
  append_system_prompt: string | null;
  allowed_tools: string[];
  disallowed_tools: string[];
  read_only: boolean;
}

export interface SessionProfile {
  session_id: string;
  profile_id: string;
  profile_name: string;
  applied: AppliedProfile;
  created_at: string;
}

// ── connectors (cockpit_agents::connectors::types) ──

/** "other": a claude.ai connector, a plugin's or a managed server; not added or removed here. */
export type ConnectorScope = "local" | "project" | "user" | "other";
/** `cockpit_agents::connectors::signin::SignInState`. */
export type SignInState = "running" | "signed_in" | "failed" | "timed_out";

/** One connector's sign-in from the app (`connectorSignIn`). */
export interface ConnectorSignIn {
  name: string;
  state: SignInState;
  /** The CLI's words when it failed, or the time limit when it timed out. */
  message: string | null;
  started_at: string;
  finished_at: string | null;
  /** Live sessions that reconnected it after the sign-in. */
  reconnected: string[];
  reconnect_failed: { session_id: string; error: string }[];
}

export type ConnectorHealth = "connected" | "needs_auth" | "failed" | "pending" | "not_checked" | "disabled" | "unknown";
export type ConnectorTransport = "stdio" | "http" | "sse";

export interface Connector {
  name: string;
  /** The command or URL, secrets masked. */
  target: string;
  transport: ConnectorTransport;
  health: ConnectorHealth;
  /** The CLI's own words, e.g. "Needs authentication". */
  status_text: string;
  /** null when the list was asked for without scopes, or the lookup failed. */
  scope: ConnectorScope | null;
  scope_text: string | null;
  /** The catalogue entry this server is, when it is a well-known one. */
  catalog_id: string | null;
  /** A server the user added while the claude.ai connector of the same catalogue entry is listed too: that one's name. */
  superseded_by: string | null;
}

export interface ConnectorDetail {
  name: string;
  scope: ConnectorScope | null;
  scope_text: string | null;
  health: ConnectorHealth;
  status_text: string;
  transport: ConnectorTransport | null;
  command: string | null;
  args: string | null;
  url: string | null;
  /** Every `Key: value` line the CLI printed, secrets masked. */
  fields: [string, string][];
  /** What to run in a terminal to sign in. */
  login_command: string;
}

export interface GithubConnector {
  installed: boolean;
  authenticated: boolean;
  account: string | null;
  host: string | null;
  scopes: string[];
  /** Every signed-in account, the active one first. */
  accounts: string[];
  message: string;
}

export interface ConnectorList {
  connectors: Connector[];
  github: GithubConnector;
  /** The well-known connectors, each marked when the user has it (no second CLI run). */
  catalog: CatalogEntry[];
  cwd: string | null;
  checked_at: string;
}

export interface AddConnector {
  name: string;
  transport: ConnectorTransport;
  /** The URL (http, sse) or the command (stdio). */
  target: string;
  args?: string[];
  env?: Record<string, string>;
  headers?: Record<string, string>;
  /** Omitted = "project" (the project's .mcp.json). */
  scope?: ConnectorScope | null;
}

export interface ConnectorChange {
  name: string;
  scope: ConnectorScope | null;
  /** The command that ran, secrets masked. */
  command: string;
  message: string;
}

export interface CatalogEntry {
  id: string;
  name: string;
  /** "cli": connected through its own command-line tool (GitHub through gh); no MCP server. */
  kind: "mcp" | "cli";
  description: string;
  unlocks: string[];
  transport: ConnectorTransport | null;
  target: string | null;
  args: string[];
  add_command: string;
  needs: string;
  docs_url: string;
  /** The add command was checked against Claude Code's docs or this machine. */
  verified: boolean;
  /** The name `claude mcp list` gives this service's claude.ai connector ("claude.ai Slack"); with it listed, the entry is installed. */
  claude_ai_name: string | null;
  installed: boolean;
  /** The configured server's name when installed under another name. */
  installed_as: string | null;
}

// ── children (cockpit_agents::children::types) ──

export type ChildState = "awaiting_approval" | "queued" | "starting" | "started" | "denied" | "failed";

export interface NewChild {
  parent_session_id: string;
  /** The child's first prompt. */
  task: string;
  /** A profile id or name. */
  profile?: string | null;
  /** The agent runtime; null = the profile's, else the parent's. */
  harness?: Harness | null;
  /** Claude: a model id; OpenCode: providerID/modelID. null = the profile's, else the default. */
  model?: string | null;
  /** Absolute paths of images or PDFs sent with the first prompt (Claude Code only). */
  images?: string[];
}

export interface ChildSession {
  id: string;
  parent_session_id: string;
  /** null until it started. */
  session_id: string | null;
  task: string;
  profile_id: string | null;
  profile_name: string | null;
  /** The runtime asked for; null = the profile's, else the parent's. */
  harness?: Harness | null;
  /** The model asked for; null = the profile's, else the default. */
  model?: string | null;
  /** Image and PDF paths sent with its first prompt. */
  images?: string[];
  /** Who chose its model; null for children recorded before this was kept. */
  model_choice?: ModelChoice | null;
  state: ChildState;
  workspace_id: string | null;
  worktree_path: string | null;
  branch: string | null;
  /** Why it was not started, or why its worktree could not be removed. */
  error: string | null;
  worktree_removed: boolean;
  session_state: SessionState | null;
  title: string | null;
  /** The child's last message: its result once `session_state` is idle or done. */
  result: string | null;
  /** How its session last stopped on its own (cause, detail, retry); null when it has not. A failed child's result is this. */
  stop?: SessionStop | null;
  archived: boolean;
  created_at: string;
  updated_at: string;
}

// ── routing (cockpit_agents::routing::types; serde shapes, do not drift) ──

/** A plan usage window, as the Claude Agent SDK names it. */
export type UsageWindowKind = "five_hour" | "seven_day" | "seven_day_opus" | "seven_day_sonnet" | "seven_day_overage_included" | "seven_day_oauth_apps" | "overage";
export type LimitStatus = "allowed" | "allowed_warning" | "rejected";
/** Who chose a child's model. "routed": the app moved it to the first fallback near the usage limit. */
export type ModelSource = "agent" | "user" | "profile" | "default" | "routed";

/** The latest state of one usage window; past its reset time it reads as reset (0%, no reset time). */
export interface UsageWindow {
  kind: UsageWindowKind;
  /** 0…100; null when the report gave no share. */
  used_percent: number | null;
  /** RFC 3339. */
  resets_at: string | null;
  status: LimitStatus | null;
  is_using_overage: boolean | null;
  updated_at: string;
}

export interface ModelRef {
  harness: Harness;
  /** Claude Code: a model id or alias; OpenCode: providerID/modelID; Codex: a Codex model id. */
  model: string;
}

/** What a model's recorded turns add up to. */
export interface Measured {
  turns: number;
  output_tokens: number;
  /** All that was paid per million output tokens written, input and cache included. */
  usd_per_m_output: number | null;
  tokens_per_second: number | null;
  last_used: string;
}

/** What is known about a model from data. Both null: not measured yet. */
export interface ModelFacts {
  harness: Harness;
  model: string;
  measured: Measured | null;
  /** The provider's published price (OpenCode metadata), US$ per million tokens. */
  list_price: { input_per_m: number; output_per_m: number } | null;
}

export interface RoutingSettings {
  /** Routing is active when a usage window is at or above this share used (1…100, default 80). */
  prefer_fallback_at: number;
  /** First preferred. Empty: routing is off. */
  fallback_models: ModelRef[];
}

export interface Fallback extends ModelRef {
  /** Its harness is installed here. */
  installed: boolean;
  facts: ModelFacts;
}

export interface RoutingState {
  prefer_fallback_at: number;
  /** A fallback is configured and installed, and some window is at or above the threshold. */
  active: boolean;
  trigger: UsageWindow | null;
  /** Most used first. */
  usage: UsageWindow[];
  fallbacks: Fallback[];
  /** The sentence `list_agents` gives the agent. */
  guidance: string;
}

export interface ModelChoice {
  source: ModelSource;
  /** "routed": the window at or above the threshold, and how much of it was used. */
  window?: UsageWindowKind | null;
  used_percent?: number | null;
}

export interface ChildSettings {
  /** How many children of one session may run at once (1 to 8, default 3). */
  max_children: number;
  /** The agent's `spawn_session` tool asks with a decision card first (default true). */
  require_approval: boolean;
  /** Profile id a child runs as when the agent names no agent, harness or model; null = like its parent. */
  default_profile?: string | null;
}

/** One session's place in the nesting and its profile. Only sessions with a parent, children or a profile are listed. */
export interface SessionLink {
  session_id: string;
  parent_session_id: string | null;
  /** "child": started by the parent. "fork": copied from it. */
  kind: "child" | "fork" | null;
  child_ids: string[];
  profile_id: string | null;
  profile_name: string | null;
}

export interface AgentsBackend {
  // ── profiles (src-tauri/src/profiles.rs) ──
  /** In the user's order, each with the newest session started from it. */
  profilesList(): Promise<ProfileEntry[]>;
  profileGet(id: string): Promise<Profile>;
  profileCreate(input: ProfileInput): Promise<Profile>;
  /** Replaces every editable field. Sessions already started keep what they were given. */
  profileUpdate(id: string, input: ProfileInput): Promise<Profile>;
  /** "<name> copy", placed right after the original. */
  profileDuplicate(id: string): Promise<Profile>;
  profileDelete(id: string): Promise<void>;
  /** The named profiles first, in this order; returns the new order. */
  profilesReorder(ids: string[]): Promise<Profile[]>;
  /** Adds back the starter profiles that were deleted. */
  profilesRestoreDefaults(): Promise<Profile[]>;
  /** The profile a session was started from; null without one. */
  sessionProfile(sessionId: string): Promise<SessionProfile | null>;

  // ── connectors (src-tauri/src/connectors.rs) ──
  /** `claude mcp list` from `cwd` (null = the user's own servers) plus GitHub. Takes seconds: the CLI checks each server. */
  connectorsList(cwd?: string | null, scopes?: boolean): Promise<ConnectorList>;
  /** The user's own servers as the last `connectorsList(null)` found them: a file read, no CLI. null before the first list. */
  connectorsCached(): Promise<ConnectorList | null>;
  connectorGet(name: string, cwd?: string | null): Promise<ConnectorDetail>;
  connectorsCatalog(cwd?: string | null): Promise<CatalogEntry[]>;
  /** Runs `claude mcp add`. Project and local scope need `cwd`. Rejects with the CLI's own message. */
  connectorAdd(request: AddConnector, cwd?: string | null): Promise<ConnectorChange>;
  connectorAddKnown(id: string, scope?: ConnectorScope | null, cwd?: string | null): Promise<ConnectorChange>;
  /** Runs `claude mcp remove`. */
  connectorRemove(name: string, scope?: ConnectorScope | null, cwd?: string | null): Promise<ConnectorChange>;
  connectorGithub(): Promise<GithubConnector>;
  /** Runs `claude mcp login <name>` in the background (the browser opens; up to 5 minutes), then reconnects the live
   *  sessions waiting on it. Answers at once with the running job; poll `connectorSignInStatus`. Rejects while one runs. */
  connectorSignIn(name: string, cwd?: string | null): Promise<ConnectorSignIn>;
  /** The last sign-in of `name` in this app run; null when none was started. */
  connectorSignInStatus(name: string): Promise<ConnectorSignIn | null>;

  // ── children (src-tauri/src/children.rs) ──
  /** Starts a child now, in its own worktree. Rejects with the limit in the message when the parent has no free slot. */
  childSpawn(request: NewChild): Promise<ChildSession>;
  childrenList(parentSessionId: string): Promise<ChildSession[]>;
  /** The nesting and profiles, to join with `sessionsList`. */
  sessionLinks(): Promise<SessionLink[]>;
  /** Interrupts the parent's children that are at work; returns their session ids. */
  childrenStop(parentSessionId: string): Promise<string[]>;
  /** Removes a child's worktree now; without `force` one with uncommitted work is refused. */
  childRemoveWorktree(childId: string, force?: boolean): Promise<ChildSession>;
  childrenSettings(): Promise<ChildSettings>;
  childrenSetSettings(settings: ChildSettings): Promise<ChildSettings>;

  // ── routing (src-tauri/src/routing.rs) ──
  routingState(): Promise<RoutingState>;
  routingSettings(): Promise<RoutingSettings>;
  routingSetSettings(settings: RoutingSettings): Promise<RoutingSettings>;
  /** Every model used or priced, cheapest measured first. */
  modelFacts(): Promise<ModelFacts[]>;
}

export const agentsReal: AgentsBackend = {
  profilesList: () => invoke("profiles_list"),
  profileGet: (id) => invoke("profile_get", { id }),
  profileCreate: (input) => invoke("profile_create", { input }),
  profileUpdate: (id, input) => invoke("profile_update", { id, input }),
  profileDuplicate: (id) => invoke("profile_duplicate", { id }),
  profileDelete: async (id) => void (await invoke("profile_delete", { id })),
  profilesReorder: (ids) => invoke("profiles_reorder", { ids }),
  profilesRestoreDefaults: () => invoke("profiles_restore_defaults"),
  sessionProfile: (sessionId) => invoke("session_profile", { sessionId }),

  connectorsList: (cwd, scopes) => invoke("connectors_list", { cwd: cwd ?? null, scopes: scopes ?? null }),
  connectorsCached: () => invoke("connectors_cached"),
  connectorGet: (name, cwd) => invoke("connector_get", { name, cwd: cwd ?? null }),
  connectorsCatalog: (cwd) => invoke("connectors_catalog", { cwd: cwd ?? null }),
  connectorAdd: (request, cwd) => invoke("connector_add", { request, cwd: cwd ?? null }),
  connectorAddKnown: (id, scope, cwd) => invoke("connector_add_known", { id, scope: scope ?? null, cwd: cwd ?? null }),
  connectorRemove: (name, scope, cwd) => invoke("connector_remove", { name, scope: scope ?? null, cwd: cwd ?? null }),
  connectorGithub: () => invoke("connector_github"),
  connectorSignIn: (name, cwd) => invoke("connector_sign_in", { name, cwd: cwd ?? null }),
  connectorSignInStatus: (name) => invoke("connector_sign_in_status", { name }),

  childSpawn: (request) => invoke("child_spawn", { request }),
  childrenList: (parentSessionId) => invoke("children_list", { parentSessionId }),
  sessionLinks: () => invoke("session_links"),
  childrenStop: (parentSessionId) => invoke("children_stop", { parentSessionId }),
  childRemoveWorktree: (childId, force) => invoke("child_remove_worktree", { childId, force: force ?? null }),
  childrenSettings: () => invoke("children_settings"),
  childrenSetSettings: (settings) => invoke("children_set_settings", { settings }),
  routingState: () => invoke("routing_state"),
  routingSettings: () => invoke("routing_settings"),
  routingSetSettings: (settings) => invoke("routing_set_settings", { settings }),
  modelFacts: () => invoke("model_facts"),
};
