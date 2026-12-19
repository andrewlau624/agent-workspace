// MOCK: profiles, connectors, children. In memory, for the browser preview only (see ./index.ts).
// It behaves like the backend where a screen can tell: starters, ordering, the child cap and its
// message, a CLI that refuses a duplicate name. Nothing here runs a CLI or an agent.
import type {
  AgentsBackend,
  CatalogEntry,
  ChildSession,
  ChildSettings,
  Connector,
  ConnectorChange,
  ConnectorList,
  ConnectorSignIn,
  GithubConnector,
  ModelFacts,
  Profile,
  ProfileInput,
  RoutingSettings,
  SessionLink,
  SessionProfile,
  UsageWindow,
} from "../agentsApi";
import { toolsWith } from "../lib/tools";
import type { Session, StartSessionRequest } from "../types";

interface Host {
  id(prefix: string): string;
  now(): string;
  changed(): void;
  sessions(): Session[];
  /** The mock's own `sessionStart`. */
  start(request: StartSessionRequest): Promise<Session>;
}

const inMinutes = (m: number) => new Date(Date.now() + m * 60_000).toISOString().replace(/\.\d{3}Z$/, "Z");
/** The plan's usage windows as the backend keeps them: the 5-hour one past the routing threshold. */
export const MOCK_USAGE = (): UsageWindow[] => [
  { kind: "five_hour", used_percent: 86, resets_at: inMinutes(100), status: "allowed_warning", is_using_overage: false, updated_at: inMinutes(-3) },
  { kind: "seven_day", used_percent: 31.5, resets_at: inMinutes(4 * 24 * 60), status: null, is_using_overage: null, updated_at: inMinutes(-3) },
  { kind: "seven_day_opus", used_percent: 12, resets_at: inMinutes(4 * 24 * 60), status: null, is_using_overage: null, updated_at: inMinutes(-3) },
];
const measured = (tokens_per_second: number | null, usd_per_m_output: number | null, turns: number) => ({ turns, output_tokens: turns * 1800, tokens_per_second, usd_per_m_output, last_used: inMinutes(-turns * 7) });
/** What the mock's models were measured at, cheapest measured first (as `model_facts` sorts). */
const FACTS: ModelFacts[] = [
  { harness: "opencode", model: "opencode-go/deepseek-v4.1-flash", measured: measured(22, 0.91, 14), list_price: { input_per_m: 0.27, output_per_m: 1.1 } },
  { harness: "claude_code", model: "claude-haiku-5-5", measured: measured(120, 5, 61), list_price: null },
  { harness: "claude_code", model: "claude-sonnet-5-5", measured: measured(84, 14.2, 212), list_price: null },
  { harness: "claude_code", model: "claude-opus-5-5", measured: measured(61, 23.5, 97), list_price: null },
  { harness: "opencode", model: "opencode-go/kimi-k3", measured: null, list_price: { input_per_m: 0.6, output_per_m: 2.5 } },
  { harness: "opencode", model: "opencode-go/deepseek-v4-pro", measured: null, list_price: { input_per_m: 0.55, output_per_m: 2.2 } },
];

const starter = (key: string, name: string, emoji: string, color: string, description: string, prompt_append: string, more: Partial<ProfileInput> = {}): Omit<Profile, "id" | "position" | "created_at" | "updated_at"> => ({
  builtin_key: key, name, avatar: { emoji, color }, description, prompt_append, harness: "claude_code", model: null, effort: null, thinking: null, permission_mode: null,
  allowed_tools: [], disallowed_tools: [], mcp_servers: null, skills: [], folder: "project", read_only: false, subagent: true, ...more,
});

// Mirrors `cockpit_agents::profiles::service::builtins` (prompts shortened).
const EDIT_TOOLS = toolsWith(["edits"]);
const READ_ONLY: Partial<ProfileInput> = { disallowed_tools: EDIT_TOOLS, read_only: true };
const STARTERS = [
  starter("general", "General", "🧭", "slate", "Use for a whole task with no special shape: Claude Code as it comes, with your settings, every tool and connector, on the model you pick.", "", { subagent: false }),
  starter("scout", "Scout", "🛰️", "sky", "Use to find where something lives or how code is wired before changing it: fast, cheap, read-only search that returns conclusions with file:line evidence.", "You are searching, not changing anything.", { model: "haiku", ...READ_ONLY }),
  starter("planner", "Planner", "🗺️", "indigo", "Use before a change that spans several files or has more than one reasonable design: returns a step-by-step plan. Cannot edit files.", "You are planning, not building.", { model: "opus", effort: "high", ...READ_ONLY }),
  starter("builder", "Builder", "🛠️", "green", "Use for an implementation task whose shape is already clear: makes the change, runs the narrowest check, reports what was verified.", "You are building something already decided.", { model: "sonnet", effort: "medium" }),
  starter("debugger", "Debugger", "🐞", "red", "Use when something is broken and the cause is not known: reproduces it, finds the root cause, makes the smallest fix.", "You are debugging.", { model: "opus", effort: "high" }),
  starter("verifier", "Verifier", "✅", "emerald", "Use after a change to prove it works: runs tests and builds, exercises the change, reports pass or fail with evidence.", "You are verifying, not building.", { model: "sonnet", effort: "medium" }),
  starter("reviewer", "Reviewer", "🔎", "amber", "Use when a change is ready and needs an independent read: reports bugs, risks and missing tests by severity. Cannot edit files.", "You are reviewing, not building.", { model: "opus", effort: "high", ...READ_ONLY }),
  starter("explainer", "Explainer", "💡", "teal", "Use when someone needs to understand code, a change or a design: walks through it step by step. Cannot edit files.", "You are explaining, not changing anything.", { model: "sonnet", skills: ["explain"], ...READ_ONLY }),
  starter("writer", "Writer", "✍️", "rose", "Use to write or update documentation, READMEs, changelogs, PR descriptions or code comments: short, plain and accurate.", "You are writing for people.", { model: "sonnet" }),
  starter("quick", "Quick", "⚡", "violet", "Use for small, mechanical jobs: a short answer, a lookup, a rename, a simple edit. Cheapest and fastest.", "Keep it short.", { model: "haiku", thinking: "off" }),
  starter("second_opinion", "Second opinion", "🧪", "orange", "Use for an independent view from a different model family (OpenAI Codex): a review, a plan check, a fresh attempt at a hard bug. Cannot edit files.", "You are giving a second opinion.", { harness: "codex", read_only: true }),
  starter("work_mapper", "Work Mapper", "🔗", "cyan", "Use to find what belongs together — which chats, pull requests, tickets, branches and projects are one piece of work — starting from any of them, to explain why something is or isn't grouped, or to fix the grouping: reads the work graph and changes links only after you approve.", "You map how the user's work fits together.", { model: "sonnet", effort: "medium", ...READ_ONLY }),
];

/** One profile the user made, on OpenCode: a spawn card with images offers it disabled. */
const PORTER = { ...starter("porter", "Porter", "🚚", "teal", "Ports code on OpenCode's cheaper models.", "", { harness: "opencode", model: "opencode-go/qwen3-coder" }), builtin_key: null };

const CATALOG: Omit<CatalogEntry, "installed" | "installed_as">[] = [
  { id: "github", name: "GitHub", kind: "cli", description: "Pull requests, issues, checks and reviews through the gh CLI.", unlocks: ["Open and update pull requests", "Read issues, reviews and CI results"], transport: null, target: null, args: [], add_command: "gh auth login", needs: "The gh CLI, signed in.", docs_url: "https://cli.github.com/manual/gh_auth_login", verified: true, claude_ai_name: null },
  { id: "linear", name: "Linear", kind: "mcp", description: "Issues, projects and cycles in Linear.", unlocks: ["Read and search issues", "Create and update issues"], transport: "http", target: "https://mcp.linear.app/mcp", args: [], add_command: "claude mcp add --scope project --transport http linear https://mcp.linear.app/mcp", needs: "Sign in once after adding.", docs_url: "https://linear.app/docs/mcp", verified: false, claude_ai_name: "claude.ai Linear" },
  { id: "sentry", name: "Sentry", kind: "mcp", description: "Errors, issues and traces from Sentry.", unlocks: ["Look up an error and its stack trace"], transport: "http", target: "https://mcp.sentry.dev/mcp", args: [], add_command: "claude mcp add --scope project --transport http sentry https://mcp.sentry.dev/mcp", needs: "Sign in once after adding.", docs_url: "https://docs.sentry.io/product/sentry-mcp/", verified: true, claude_ai_name: null },
  { id: "playwright", name: "Playwright", kind: "mcp", description: "Drives a real browser: open pages, click, type, take screenshots.", unlocks: ["Test a web app end to end", "Take screenshots of a page"], transport: "stdio", target: "npx", args: ["-y", "@playwright/mcp@latest"], add_command: "claude mcp add --scope project playwright -- npx -y @playwright/mcp@latest", needs: "Node.js 18 or later.", docs_url: "https://github.com/microsoft/playwright-mcp", verified: true, claude_ai_name: null },
  { id: "notion", name: "Notion", kind: "mcp", description: "Pages and databases in Notion.", unlocks: ["Read and write pages"], transport: "http", target: "https://mcp.notion.com/mcp", args: [], add_command: "claude mcp add --scope project --transport http notion https://mcp.notion.com/mcp", needs: "Sign in once after adding.", docs_url: "https://developers.notion.com/docs/mcp", verified: false, claude_ai_name: "claude.ai Notion" },
  { id: "figma", name: "Figma", kind: "mcp", description: "Designs and assets in Figma.", unlocks: ["Read designs and export assets"], transport: "http", target: "https://mcp.figma.com/mcp", args: [], add_command: "claude mcp add --scope project --transport http figma https://mcp.figma.com/mcp", needs: "Sign in once after adding.", docs_url: "https://help.figma.com/", verified: false, claude_ai_name: null },
  { id: "slack", name: "Slack", kind: "mcp", description: "Channels and messages in Slack.", unlocks: ["Read and send messages"], transport: "http", target: "https://mcp.slack.com/mcp", args: [], add_command: "claude mcp add --scope project --transport http slack https://mcp.slack.com/mcp", needs: "Sign in once after adding.", docs_url: "https://api.slack.com/", verified: false, claude_ai_name: "claude.ai Slack" },
  { id: "context7", name: "Context7", kind: "mcp", description: "Current documentation and examples for libraries.", unlocks: ["Look up a library's current API"], transport: "stdio", target: "npx", args: ["-y", "@upstash/context7-mcp"], add_command: "claude mcp add --scope project context7 -- npx -y @upstash/context7-mcp", needs: "Node.js.", docs_url: "https://github.com/upstash/context7", verified: true, claude_ai_name: null },
];

export function createAgentsMock(host: Host): AgentsBackend & { noteStart(session: Session, request: StartSessionRequest): void } {
  const later = <T,>(value: T, ms = 60): Promise<T> => new Promise((r) => setTimeout(() => r(structuredClone(value)), ms));
  let profiles: Profile[] = [...STARTERS, PORTER].map((s, position) => ({ ...s, id: `prof-${s.builtin_key ?? s.name.toLowerCase()}`, position, created_at: host.now(), updated_at: host.now() }));
  const sessionProfiles = new Map<string, SessionProfile>();
  let connectors: Connector[] = [
    // As the real CLI lists them from the cockpit home: claude.ai's connectors first, local servers "Not checked" (the
    // folder is not trusted), one custom server that fails. Playwright is paused (see ./connectorControls.ts).
    { name: "claude.ai Linear", target: "https://mcp.linear.app/mcp", transport: "http", health: "connected", status_text: "Connected", scope: null, scope_text: null, catalog_id: "linear", superseded_by: null },
    { name: "claude.ai Gmail", target: "https://gmailmcp.googleapis.com/mcp/v1", transport: "http", health: "connected", status_text: "Connected", scope: null, scope_text: null, catalog_id: null, superseded_by: null },
    { name: "claude.ai Notion", target: "https://mcp.notion.com/mcp", transport: "http", health: "needs_auth", status_text: "Needs authentication", scope: null, scope_text: null, catalog_id: "notion", superseded_by: null },
    { name: "claude.ai Slack", target: "https://mcp.slack.com/mcp", transport: "http", health: "connected", status_text: "Connected", scope: null, scope_text: null, catalog_id: "slack", superseded_by: null },
    { name: "slack", target: "https://mcp.slack.com/mcp", transport: "http", health: "failed", status_text: "Failed to connect — HTTP 401", scope: "user", scope_text: "User config (available in all your projects)", catalog_id: "slack", superseded_by: "claude.ai Slack" },
    { name: "context7", target: "npx -y @upstash/context7-mcp", transport: "stdio", health: "not_checked", status_text: "Not checked (folder not trusted; run `claude` here)", scope: "user", scope_text: "User config (available in all your projects)", catalog_id: "context7", superseded_by: null },
    { name: "playwright", target: "npx -y @playwright/mcp@latest", transport: "stdio", health: "not_checked", status_text: "Not checked (folder not trusted; run `claude` here)", scope: "user", scope_text: "User config (available in all your projects)", catalog_id: "playwright", superseded_by: null },
    { name: "my-db-server", target: "my-db-server --port 5432", transport: "stdio", health: "failed", status_text: "Failed to connect — spawn my-db-server ENOENT", scope: "user", scope_text: "User config (available in all your projects)", catalog_id: null, superseded_by: null },
    { name: "cockpit", target: "cockpit mcp", transport: "stdio", health: "connected", status_text: "Connected", scope: "user", scope_text: "User config (available in all your projects)", catalog_id: null, superseded_by: null },
  ];
  const signIns = new Map<string, ConnectorSignIn>();
  const github: GithubConnector = { installed: true, authenticated: true, account: "you", host: "github.com", scopes: ["repo", "read:org", "workflow"], accounts: ["you"], message: "Signed in to github.com as you" };
  // Two children of ses-retry: one the app routed to DeepSeek near the 5-hour limit, one whose model the agent named.
  const kid = (id: string, task: string, more: Partial<ChildSession>): ChildSession => ({
    id, parent_session_id: "ses-retry", session_id: null, task, profile_id: null, profile_name: null, state: "started", workspace_id: `ws-${id}`, worktree_path: `~/.cockpit/worktrees/ledger-api/child-${id}`, branch: `child/${id}`,
    error: null, worktree_removed: false, session_state: "working", title: null, result: null, stop: null, archived: false, created_at: host.now(), updated_at: host.now(), ...more,
  });
  let children: ChildSession[] = [
    kid("c-scan", "Find every caller of listInvoices and say which pass an offset", { profile_id: "prof-scout", profile_name: "Scout", harness: "opencode", model: "opencode-go/deepseek-v4.1-flash", model_choice: { source: "routed", window: "five_hour", used_percent: 86 } }),
    kid("c-review", "Review the keyset cursor encoding for ordering bugs", { profile_id: "prof-reviewer", profile_name: "Reviewer", harness: "claude_code", model: "opus", model_choice: { source: "agent" }, session_state: "idle", result: "No ordering bugs; one missing test for equal timestamps." }),
  ];
  let settings: ChildSettings = { max_children: 3, require_approval: true };
  let routing: RoutingSettings = { prefer_fallback_at: 80, fallback_models: [{ harness: "opencode", model: "opencode-go/deepseek-v4.1-flash" }] };
  const routingState = () => {
    const usage = MOCK_USAGE();
    const trigger = usage.find((w) => (w.used_percent ?? 0) >= routing.prefer_fallback_at) ?? null;
    const fallbacks = routing.fallback_models.map((m) => ({ ...m, installed: true, facts: FACTS.find((f) => f.harness === m.harness && f.model === m.model) ?? { ...m, measured: null, list_price: null } }));
    const active = !!trigger && fallbacks.length > 0;
    const guidance = active ? `Usage is at ${Math.round(trigger!.used_percent!)}% of the 5-hour window: prefer the fallback models below for new child sessions; they are cheaper but slower (measured 22 tok/s vs 84 tok/s), so keep latency-critical work on the current provider.` : "Stay on the current provider.";
    return { prefer_fallback_at: routing.prefer_fallback_at, active, trigger, usage, fallbacks, guidance };
  };

  const profile = (id: string): Profile => {
    const found = profiles.find((p) => p.id === id);
    if (!found) throw new Error(`no profile ${id}`);
    return found;
  };
  const renumber = () => profiles.forEach((p, i) => (p.position = i));
  const cleaned = (input: ProfileInput): ProfileInput => {
    if (!input.name.trim()) throw new Error("a profile needs a name");
    return { ...input, name: input.name.trim() };
  };
  const sessionOf = (sid: string | null) => host.sessions().find((s) => s.id === sid);
  /** A child as the backend joins it: with its session's state and last message. */
  const joined = (c: ChildSession): ChildSession => {
    const ses = sessionOf(c.session_id);
    return { ...c, session_state: ses?.state ?? null, title: ses?.title ?? null, result: ses?.summary ?? null };
  };
  const running = (parent: string) => children.filter((c) => c.parent_session_id === parent).map(joined).filter((c) => c.state === "started" && (c.session_state === "working" || c.session_state === "waiting")).length;
  const change = (name: string, scope: ConnectorChange["scope"], command: string, message: string): ConnectorChange => ({ name, scope, command, message });
  const catalog = (): CatalogEntry[] =>
    CATALOG.map((entry) => {
      const found = connectors.find((c) => c.catalog_id === entry.id);
      return { ...entry, installed: entry.kind === "cli" ? github.authenticated : !!found, installed_as: found && found.name !== entry.id ? found.name : null };
    });
  let lastList: ConnectorList | null = null;

  return {
    noteStart(session, request) {
      if (!request.profile_id) return;
      const p = profiles.find((x) => x.id === request.profile_id);
      if (!p) return;
      sessionProfiles.set(session.id, {
        session_id: session.id, profile_id: p.id, profile_name: p.name, created_at: host.now(),
        applied: { model: request.model ?? p.model, effort: p.effort, thinking: p.thinking, permission_mode: request.permission_mode ?? p.permission_mode, append_system_prompt: p.prompt_append || null, allowed_tools: p.allowed_tools, disallowed_tools: p.disallowed_tools, read_only: p.read_only },
      });
    },

    profilesList: () =>
      later(
        profiles.map((p) => {
          const started = [...sessionProfiles.values()].filter((sp) => sp.profile_id === p.id).map((sp) => sessionOf(sp.session_id)).filter((s): s is Session => !!s);
          const last = started.sort((a, b) => b.updated_at.localeCompare(a.updated_at))[0];
          return { ...p, session_count: started.length, last_session: last ? { session_id: last.id, state: last.state, title: last.title, line: last.summary, updated_at: last.updated_at } : null };
        }),
      ),
    profileGet: (id) => later(profile(id)),
    profileCreate: async (input) => {
      const created: Profile = { ...cleaned(input), id: host.id("prof"), builtin_key: null, position: profiles.length, created_at: host.now(), updated_at: host.now() };
      profiles.push(created);
      host.changed();
      return later(created);
    },
    profileUpdate: async (id, input) => {
      Object.assign(profile(id), cleaned(input), { updated_at: host.now() });
      host.changed();
      return later(profile(id));
    },
    profileDuplicate: async (id) => {
      const source = profile(id);
      const copy: Profile = { ...structuredClone(source), id: host.id("prof"), builtin_key: null, name: `${source.name} copy`, created_at: host.now(), updated_at: host.now() };
      profiles.splice(profiles.indexOf(source) + 1, 0, copy);
      renumber();
      host.changed();
      return later(copy);
    },
    profileDelete: async (id) => {
      profile(id);
      profiles = profiles.filter((p) => p.id !== id);
      renumber();
      host.changed();
    },
    profilesReorder: async (ids) => {
      ids.forEach(profile);
      profiles = [...ids.map(profile), ...profiles.filter((p) => !ids.includes(p.id))];
      renumber();
      host.changed();
      return later(profiles);
    },
    profilesRestoreDefaults: async () => {
      for (const s of STARTERS) {
        if (!profiles.some((p) => p.builtin_key === s.builtin_key)) profiles.push({ ...s, id: host.id("prof"), position: profiles.length, created_at: host.now(), updated_at: host.now() });
      }
      host.changed();
      return later(profiles);
    },
    sessionProfile: (sessionId) => later(sessionProfiles.get(sessionId) ?? null),

    // The real list takes seconds (the CLI checks each server); the mock waits a little so a loading state shows.
    connectorsList: (cwd, scopes) => {
      const list: ConnectorList = { connectors: connectors.map((c) => (scopes === false ? { ...c, scope: null, scope_text: null } : c)), github, catalog: catalog(), cwd: cwd ?? null, checked_at: host.now() };
      if (!cwd) lastList = list;
      return later(list, 1500);
    },
    connectorsCached: () => later(lastList),
    connectorGet: async (name) => {
      const c = connectors.find((x) => x.name === name);
      if (!c) throw new Error(`No MCP server named "${name}". Configured servers: ${connectors.map((x) => x.name).join(", ")}`);
      const http = c.transport !== "stdio";
      return later({
        name, scope: c.scope, scope_text: c.scope_text, health: c.health, status_text: c.status_text, transport: c.transport,
        command: http ? null : (c.target.split(" ")[0] ?? null), args: http ? null : c.target.split(" ").slice(1).join(" "), url: http ? c.target : null,
        fields: [["Scope", c.scope_text ?? ""], ["Status", c.status_text], ["Type", c.transport]], login_command: `claude mcp login ${name}`,
      });
    },
    connectorsCatalog: () => later(catalog(), 500),
    connectorAdd: async (request, cwd) => {
      const scope = request.scope ?? "project";
      if (!/^[A-Za-z0-9][A-Za-z0-9_-]*$/.test(request.name)) throw new Error(`a connector name is letters, digits, - and _ (got "${request.name}")`);
      if (scope !== "user" && !cwd) throw new Error("adding a connector to a project needs the project's folder; choose a project, or ask for it everywhere (user scope)");
      if (connectors.some((c) => c.name === request.name)) throw new Error(`MCP server ${request.name} already exists in ${scope} config`);
      const target = [request.target, ...(request.args ?? [])].join(" ");
      connectors.push({ name: request.name, target, transport: request.transport, health: request.transport === "stdio" ? "connected" : "needs_auth", status_text: request.transport === "stdio" ? "Connected" : "Needs authentication", scope, scope_text: `${scope} config`, catalog_id: CATALOG.find((e) => e.id === request.name)?.id ?? null, superseded_by: null });
      host.changed();
      return later(change(request.name, scope, `claude mcp add --scope ${scope} --transport ${request.transport} ${request.name} ${request.transport === "stdio" ? "-- " : ""}${target}`, `Added ${request.transport} MCP server ${request.name} to ${scope} config`));
    },
    connectorAddKnown: async function (id, scope, cwd) {
      const entry = CATALOG.find((e) => e.id === id);
      if (!entry) throw new Error(`no catalogue connector ${id}`);
      if (entry.kind === "cli" || !entry.transport || !entry.target) throw new Error(`${entry.name} is connected through its own CLI: run \`${entry.add_command}\` in a terminal`);
      return this.connectorAdd({ name: entry.id, transport: entry.transport, target: entry.target, args: entry.args, scope }, cwd);
    },
    connectorRemove: async (name, scope) => {
      if (!connectors.some((c) => c.name === name)) throw new Error(`No MCP server found with name: ${name}`);
      connectors = connectors.filter((c) => c.name !== name);
      host.changed();
      return later(change(name, scope ?? null, `claude mcp remove ${name}${scope ? ` --scope ${scope}` : ""}`, `Removed MCP server ${name}`));
    },
    connectorGithub: () => later(github),
    // Sign-in: running for 2 s, then signed in; the connector turns connected.
    connectorSignIn: async (name) => {
      const c = connectors.find((x) => x.name === name);
      if (!c) throw new Error(`No MCP server named "${name}"`);
      if (signIns.get(name)?.state === "running") throw new Error(`signing in to ${name} is already under way: finish it in the browser`);
      const job: ConnectorSignIn = { name, state: "running", message: null, started_at: host.now(), finished_at: null, reconnected: [], reconnect_failed: [] };
      signIns.set(name, job);
      setTimeout(() => {
        signIns.set(name, { ...job, state: "signed_in", finished_at: host.now() });
        c.health = "connected";
        c.status_text = "Connected";
        host.changed();
      }, 2000);
      return later(job);
    },
    connectorSignInStatus: (name) => later(signIns.get(name) ?? null),

    childSpawn: async (request) => {
      const parent = sessionOf(request.parent_session_id);
      if (!parent) throw new Error(`no session ${request.parent_session_id}`);
      if (!request.task.trim()) throw new Error("a child session needs a task prompt");
      const p = request.profile ? profiles.find((x) => x.id === request.profile || x.name.toLowerCase() === request.profile?.toLowerCase()) : undefined;
      if (request.profile && !p) throw new Error(`no profile named "${request.profile}"; the profiles are: ${profiles.map((x) => x.name).join(", ")}`);
      const busy = running(parent.id);
      if (busy >= settings.max_children) throw new Error(`this session already has ${busy} child session${busy === 1 ? "" : "s"} running or waiting to start, and the limit is ${settings.max_children}. Wait for one to finish (list_child_sessions shows them), or raise \"Child sessions at once\" in Agent Cockpit's Settings → New sessions.`);
      const cid = host.id("child");
      const branch = `child/${request.task.trim().toLowerCase().replace(/[^a-z0-9]+/g, "-").slice(0, 32)}-${cid.slice(-4)}`;
      const worktree = `~/.cockpit/worktrees/${(parent.cwd ?? "repo").split("/").pop()}/${branch.replace("/", "-")}`;
      const ses = await host.start({ harness: p?.harness ?? parent.harness, cwd: worktree, prompt: request.task.trim(), model: null, permission_mode: null, work_item_id: parent.work_item_id, workspace_id: host.id("ws"), profile_id: p?.id ?? null });
      Object.assign(need(sessionOf(ses.id)), { branch, repo: parent.repo });
      const child: ChildSession = {
        id: cid, parent_session_id: parent.id, session_id: ses.id, task: request.task.trim(), profile_id: p?.id ?? null, profile_name: p?.name ?? null, state: "started", workspace_id: ses.workspace_id, worktree_path: worktree, branch,
        error: null, worktree_removed: false, session_state: "working", title: null, result: null, stop: null, archived: false, created_at: host.now(), updated_at: host.now(),
      };
      children.push(child);
      host.changed();
      return later(joined(child));
    },
    childrenList: (parentSessionId) => later(children.filter((c) => c.parent_session_id === parentSessionId).map(joined)),
    sessionLinks: () => {
      const parentOf = new Map(children.filter((c) => c.session_id).map((c) => [c.session_id as string, c.parent_session_id]));
      const ids = new Set<string>([...parentOf.keys(), ...parentOf.values(), ...sessionProfiles.keys()]);
      const links: SessionLink[] = [...ids].map((sid) => ({
        session_id: sid, parent_session_id: parentOf.get(sid) ?? null, kind: parentOf.has(sid) ? "child" : null,
        child_ids: children.filter((c) => c.parent_session_id === sid && c.session_id).map((c) => c.session_id as string),
        profile_id: sessionProfiles.get(sid)?.profile_id ?? null, profile_name: sessionProfiles.get(sid)?.profile_name ?? null,
      }));
      return later(links);
    },
    childrenStop: async (parentSessionId) => {
      const stopped = children.filter((c) => c.parent_session_id === parentSessionId).map(joined).filter((c) => c.session_state === "working" || c.session_state === "waiting");
      for (const c of stopped) Object.assign(need(sessionOf(c.session_id)), { state: "idle", updated_at: host.now() });
      host.changed();
      return later(stopped.map((c) => c.session_id as string));
    },
    childRemoveWorktree: async (childId) => {
      const child = children.find((c) => c.id === childId);
      if (!child) throw new Error(`no child session ${childId}`);
      if (child.worktree_removed) throw new Error(`the worktree of child session ${childId} is already removed`);
      Object.assign(child, { worktree_removed: true, updated_at: host.now() });
      host.changed();
      return later(joined(child));
    },
    routingState: () => later(routingState()),
    routingSettings: () => later(routing),
    routingSetSettings: async (next) => {
      if (next.prefer_fallback_at < 1 || next.prefer_fallback_at > 100) throw new Error("the routing threshold is a share used between 1 and 100%");
      routing = { ...next, fallback_models: next.fallback_models.filter((m, i, all) => all.findIndex((o) => o.harness === m.harness && o.model === m.model) === i) };
      host.changed();
      return later(routing);
    },
    modelFacts: () => later(FACTS),
    childrenSettings: () => later(settings),
    childrenSetSettings: async (next) => {
      if (next.max_children < 1 || next.max_children > 8) throw new Error("children at once must be between 1 and 8");
      settings = { ...next };
      return later(settings);
    },
  };
}

function need<T>(value: T | undefined): T {
  if (value === undefined) throw new Error("mock: missing session");
  return value;
}
