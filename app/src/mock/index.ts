// MOCK BACKEND. In-memory, not persisted, not real. It serves the browser preview only
// (`bun run dev:mock`, or VITE_COCKPIT_MOCK=all): inside the app src/api.ts never reaches it.
import { createConnectorControlsMock } from "./connectorControls";
import type { Backend, SourceCandidate } from "../api";
import { rrwMock, wikiArtifactBody, wikiArtifacts } from "../rrw/mock";
import type { ItemHome, RowKey, WorkRows, AttentionItem, Harness, LaunchDefaults, ModelInfo, SessionInspection, SettingChange, Unavailable, ActivityItem, Artifact, BragEntry, BragPeriod, Canvas, CanvasNode, InboxAnswer, InboxItem, LinkedRepo, Message, ProjectResource, SearchHit, Session, TerminalInfo, WorkItem, WorkflowRun, DbChanged, Topic, Place, RepoCommands } from "../types";
import * as data from "./data";
import { subjectKey } from "../lib/remedy";
import { toolCapability } from "../lib/tools";
import { createLiveMock } from "./live";
import { createAgentsMock } from "./agents";
import { createUpdateMock } from "../updateApi";

const delay = <T,>(value: T, ms = 60): Promise<T> => new Promise((r) => setTimeout(() => r(structuredClone(value)), ms));
const nowIso = () => new Date().toISOString().replace(/\.\d+Z$/, "Z");
let seq = 0;
const id = (prefix: string) => `${prefix}-${Date.now().toString(36)}${(seq++).toString(36)}`;

const listeners = new Set<(change: DbChanged) => void>();
/** The mock does not track which table a write touched: every change names every topic. */
const ALL: Topic[] = ["sessions", "work_items", "inbox_items", "github_events", "pr_checks", "workspaces", "project_resources", "session_pr_links", "session_tickets", "github_repos"];
const changed = () => listeners.forEach((l) => l({ topics: ALL }));

const state = {
  launchDefaults: {} as Partial<Record<Harness, LaunchDefaults>>,
  sessions: [...data.sessions],
  inbox: [...data.inboxItems],
  workItems: [...data.workItems],
  workspaces: [...data.workspaces],
  learnings: structuredClone(data.learnings),
  brag: [...data.bragEntries],
  invocations: [...data.skillInvocations],
  workflows: [...data.workflows],
  runs: [...data.workflowRuns],
  automations: structuredClone(data.automations),
  artifacts: [...data.artifacts],
  transcripts: new Map<string, Message[]>(),
  followers: new Map<string, Set<(batch: Message[]) => void>>(),
  terminals: [] as TerminalInfo[],
  termSinks: new Map<string, Set<(d: string) => void>>(),
  termLines: new Map<string, string>(),
  termLogs: new Map<string, string>(), // what the backend would keep as scrollback
  termCommands: new Map<string, string>(), // "Run…": the last command per repo
};

function transcript(sessionId: string): Message[] {
  let t = state.transcripts.get(sessionId);
  if (!t) {
    t = data.transcriptFor(sessionId);
    state.transcripts.set(sessionId, t);
  }
  return t;
}

const said = (sessionId: string, role: Message["role"], text: string): Message => ({ id: id("m"), session_id: sessionId, role, blocks: [{ type: "text", text }], timestamp: nowIso() });

function push(sessionId: string, m: Message) {
  transcript(sessionId).push(m);
  state.followers.get(sessionId)?.forEach((f) => f([m]));
}

function need<T>(v: T | undefined, what: string): T {
  if (v === undefined) throw new Error(`mock: no ${what}`);
  return v;
}

/** A project as the backend would create it. */
const newItem = (title: string): WorkItem => ({
  id: id("wi"), source: "manual", kind: null, title, url: null, repo: null, number: null, status: "open", created_at: nowIso(), updated_at: nowIso(),
  description: "", pinned_at: null, upstream_state: null, role: null, author: null, body: null, head_ref: null, head_sha: null, base_ref: null, review_decision: null, unresolved_threads: null, checks_failed: 0, is_draft: false, mergeable: null, merge_state: null, seen_at: null, parent_id: null, needs_attention: false, changed_since_seen: false, activity_at: nowIso(), stale: false,
});
function mockPlaces(cwd: string | null, sessions: Session[], wid: string | null): Place[] {
  const places: Place[] = [];
  const add = (path: string | null, repo: string | null, branch: string | null, workspace_id: string | null) => {
    if (!path || places.some((p) => p.path === path)) return;
    const name = path.split("/").filter(Boolean).pop() ?? path;
    const main = repo && mockWorktrees[repo]?.[0]?.path === path;
    places.push({ path, repo, branch, label: repo ? `${repo.split("/").pop()} · ${branch ?? name}` : name, workspace_id, is_cwd: path === cwd, kind: main ? "clone" : "folder", pull_request: null });
  };
  const me = sessions.find((x) => x.cwd === cwd);
  add(cwd, me?.repo ?? null, me?.branch ?? null, me?.workspace_id ?? null);
  for (const w of state.workspaces) if (wid && w.work_item_id === wid) add(w.path, w.repo, w.branch, w.id);
  for (const x of sessions) add(x.cwd, x.repo, x.branch, x.workspace_id);
  return places;
}
/** What `git worktree list` says for each linked repo's clone, the main checkout first: the app's worktrees, and ones the user made by hand. */
const mockWorktrees: Record<string, { path: string; branch: string }[]> = {
  "acme/ledger-api": [
    { path: "~/code/ledger-api", branch: "main" },
    { path: "~/code/ledger-api.wt/412-retry-queue", branch: "fix/412-retry-queue" },
    { path: "~/code/ledger-api.wt/431-keyset", branch: "feat/keyset-invoices" },
    { path: "~/code/ledger-api.wt/retry-reconnect", branch: "fix/retry-reconnect" },
    { path: "~/code/ledger-api.wt/spike-cursor-bench", branch: "spike/cursor-bench" },
  ],
  "acme/console": [
    { path: "~/code/console", branch: "main" },
    { path: "~/code/console.wt/88-dark-tokens", branch: "feat/dark-tokens" },
    { path: "~/code/console.wt/invoice-pager", branch: "feat/invoice-pager" },
    { path: "~/code/console.wt/streaming-csv", branch: "exp/streaming-csv" },
  ],
};
const worktreePlaces = (repo: string): Place[] =>
  (mockWorktrees[repo] ?? []).map((w, n) => ({ path: w.path, repo, branch: w.branch, label: `${repo.split("/").pop()} · ${w.branch}`, workspace_id: state.workspaces.find((x) => x.path === w.path)?.id ?? null, is_cwd: false, kind: n === 0 ? "clone" : "worktree", pull_request: null }));
/** The backend's `PlaceService::for_terminal`: the session's places, every worktree of its repos and of its pull requests' repos, each place on one of its pull requests' branches marked; own first, then its pull requests'. */
function mockTerminalPlaces(sid: string): Place[] {
  const ses = sessionOf(sid);
  const related = state.sessions.filter((x) => x.id === sid || x.parent_session_id === sid || (ses.work_item_id && x.work_item_id === ses.work_item_id));
  const places = mockPlaces(ses.cwd, related, ses.work_item_id);
  const prs = mockSessionPrs(sid);
  const repos = new Set([...places.map((p) => p.repo), ...prs.map((pr) => pr.repo)].filter((r): r is string => !!r));
  for (const repo of repos) for (const w of worktreePlaces(repo)) if (!places.some((p) => p.path === w.path)) places.push(w);
  for (const p of places) {
    const pr = prs.find((x) => x.repo === p.repo && x.head_ref === p.branch);
    p.pull_request = pr ? { id: pr.id, number: pr.number ?? 0 } : null;
  }
  return places.sort((a, b) => Number(b.is_cwd) - Number(a.is_cwd) || Number(!!b.pull_request) - Number(!!a.pull_request));
}
/** "Run…" suggestions: what each mock repo's package.json or Makefile declares. */
const mockCommands: Record<string, RepoCommands["suggestions"]> = {
  "acme/ledger-api": ["ci-local", "lint", "test", "test-impacted"].map((t) => ({ command: `make ${t}`, source: "make_target" })),
  "acme/console": ["build", "dev", "lint", "test"].map((t) => ({ command: `bun run ${t}`, source: "package_script" })),
};

/** Each tracked pull request's and issue's home (the backend's `WorkGraphService::rows`, without places or stacks): its
 * project, else the first chat that acted on it (that chat's project or itself), else its own row. */
function mockWorkRows(): WorkRows {
  const sessionHome = (sid: string): RowKey => {
    const s = sessionOf(sid);
    return s.work_item_id ? { kind: "item", id: data.prOf[s.work_item_id] ?? s.work_item_id } : { kind: "session", id: sid };
  };
  const same = (a: RowKey, b: RowKey) => a.kind === b.kind && a.id === b.id;
  const homes: ItemHome[] = state.workItems
    .filter((w) => w.source === "github")
    .map((w) => {
      const links = data.sessionLinks[w.id] ?? [];
      const project = data.prOf[w.id];
      const [home, rule]: [RowKey, ItemHome["rule"]] = project ? [{ kind: "item", id: project }, "member"] : links[0] ? [sessionHome(links[0]), "session_link"] : [{ kind: "item", id: w.id }, "itself"];
      return { work_item_id: w.id, home, rule, also_touched: links.filter((sid) => !same(sessionHome(sid), home)) };
    });
  const tickets = data.sessionTickets.map((t) => ({ row: sessionHome(t.session_id), identifier: t.identifier, url: t.url, title: t.title, state: t.state }));
  return { homes, tickets };
}

/** No git here: a session's pull requests are the ones on the branch of it, its children, its project's sessions and worktrees, and its project's own. */
function mockSessionPrs(sid: string): WorkItem[] {
  const ses = sessionOf(sid);
  const related = state.sessions.filter((x) => x.id === sid || x.parent_session_id === sid || (ses.work_item_id && x.work_item_id === ses.work_item_id));
  const heads = [...related.map((x) => ({ repo: x.repo, branch: x.branch, own: x.id === sid })), ...state.workspaces.filter((w) => ses.work_item_id && w.work_item_id === ses.work_item_id).map((w) => ({ repo: w.repo, branch: w.branch, own: false }))];
  const own = (pr: WorkItem) => heads.some((h) => h.own && h.repo === pr.repo && h.branch === pr.head_ref);
  const on = (pr: WorkItem) => heads.some((h) => h.repo && h.branch && h.repo === pr.repo && h.branch === pr.head_ref);
  const member = (pr: WorkItem) => !!ses.work_item_id && (pr.id === ses.work_item_id || data.prOf[pr.id] === ses.work_item_id);
  const linked = (pr: WorkItem) => (data.sessionLinks[pr.id] ?? []).includes(sid);
  return state.workItems.filter((w) => w.kind === "pr" && (on(w) || member(w) || linked(w))).sort((a, b) => Number(own(b)) - Number(own(a)) || b.updated_at.localeCompare(a.updated_at));
}
const itemOf = (wid: string): WorkItem => need(state.workItems.find((w) => w.id === wid), `work item ${wid}`);
const sessionOf = (sid: string): Session => need(state.sessions.find((x) => x.id === sid), `session ${sid}`);
const artifactOf = (aid: string): Artifact => need(state.artifacts.find((a) => a.id === aid), `artifact ${aid}`);
const bodies: Record<string, string> = { ...data.artifactBodies };
const resources: ProjectResource[] = [
  { id: "res-1", work_item_id: "wi-m1", kind: "folder", value: "~/notes/on-call", label: null, is_primary: true, created_at: data.ago(4 * 1440), item: null },
  { id: "res-2", work_item_id: "wi-m1", kind: "url", value: "https://wiki.example.com/on-call", label: "Current handbook", is_primary: false, created_at: data.ago(4 * 1440), item: null },
  { id: "res-3", work_item_id: "wi-431", kind: "linear", value: "https://linear.app/acme/issue/LED-118", label: "Invoices API: keyset pagination", is_primary: false, created_at: data.ago(2 * 1440), item: null, state: "In Progress" },
  { id: "res-4", work_item_id: "wi-431", kind: "url", value: "https://docs.example.com/api/pagination", label: "Pagination design note", is_primary: false, created_at: data.ago(2 * 1440), item: null },
];
/** What the account has open, for the Add source picker. */
const fresh = { cycle: null, cycle_phase: null, stale: false } as const;
const GITHUB_OPEN: SourceCandidate[] = [
  { service: "github", kind: "pr", title: "Dark mode tokens for the settings pages", url: "https://github.com/acme/console/pull/88", identifier: "#88", repo: "acme/console", state: "open", is_draft: false, ...fresh, updated_at: data.ago(3 * 60) },
  { service: "github", kind: "issue", title: "Retry queue drops jobs when Redis reconnects", url: "https://github.com/acme/ledger-api/issues/412", identifier: "#412", repo: "acme/ledger-api", state: "open", is_draft: false, ...fresh, updated_at: data.ago(2 * 1440) },
  { service: "github", kind: "issue", title: "CSV export times out past 50k rows", url: "https://github.com/acme/console/issues/97", identifier: "#97", repo: "acme/console", state: "open", is_draft: false, ...fresh, updated_at: data.ago(5 * 1440) },
];
const cycle = (number: number, fromDays: number, toDays: number) => ({ number, name: null, starts_at: data.ago(-fromDays * 1440), ends_at: data.ago(-toDays * 1440) });
const LINEAR_OPEN: SourceCandidate[] = [
  { service: "linear", kind: "issue", title: "Invoices API: keyset pagination", url: "https://linear.app/acme/issue/LED-118", identifier: "LED-118", repo: null, state: "In Progress", is_draft: false, updated_at: data.ago(5 * 60), cycle: cycle(42, -6, 8), cycle_phase: "current", stale: false },
  { service: "linear", kind: "issue", title: "Old clients still page with offsets", url: "https://linear.app/acme/issue/LED-121", identifier: "LED-121", repo: null, state: "Todo", is_draft: false, updated_at: data.ago(40 * 1440), cycle: cycle(42, -6, 8), cycle_phase: "current", stale: false },
  { service: "linear", kind: "issue", title: "On-call rotation for Q1", url: "https://linear.app/acme/issue/OPS-7", identifier: "OPS-7", repo: null, state: "Backlog", is_draft: false, updated_at: data.ago(9 * 1440), cycle: null, cycle_phase: null, stale: false },
  { service: "linear", kind: "issue", title: "Audit log export to S3", url: "https://linear.app/acme/issue/LED-87", identifier: "LED-87", repo: null, state: "Todo", is_draft: false, updated_at: data.ago(120 * 1440), cycle: cycle(37, -76, -62), cycle_phase: "past", stale: true },
  { service: "linear", kind: "issue", title: "Spike: per-tenant rate limits", url: "https://linear.app/acme/issue/LED-64", identifier: "LED-64", repo: null, state: "Backlog", is_draft: false, updated_at: data.ago(200 * 1440), cycle: null, cycle_phase: null, stale: true },
];
/** `https://linear.app/<ws>/issue/ENG-12/slug` → its identifier and canonical URL. */
function linearOf(url: string): { identifier: string; url: string } | null {
  const m = url.trim().match(/^https?:\/\/linear\.app\/([^/]+)\/issue\/([a-z][a-z0-9]*-\d+)/i);
  return m && m[1] && m[2] ? { identifier: m[2].toUpperCase(), url: `https://linear.app/${m[1]}/issue/${m[2].toUpperCase()}` } : null;
}
let repos: LinkedRepo[] = [
  { repo: "acme/console", path: "~/code/console", added_at: data.ago(9 * 1440), last_synced_at: data.ago(1), last_ok_at: data.ago(1), last_error: null, open_items: 2 },
  { repo: "acme/ledger-api", path: "~/code/ledger-api", added_at: data.ago(9 * 1440), last_synced_at: data.ago(1), last_ok_at: data.ago(1), last_error: null, open_items: 2 },
];
/** The project's own issue or pull request first, the way the backend lists it. */
function resourcesOf(wid: string): ProjectResource[] {
  const item = itemOf(wid);
  const own: ProjectResource[] = item.source === "github" && item.url
    ? [{ id: `self:${item.id}`, work_item_id: item.id, kind: "github", value: item.url, label: null, is_primary: true, created_at: item.created_at, item: { id: item.id, kind: item.kind, repo: item.repo, number: item.number, title: item.title, upstream_state: item.upstream_state, head_ref: item.head_ref, review_decision: item.review_decision, unresolved_threads: item.unresolved_threads, checks_total: (data.checks[item.id] ?? []).length, checks_failed: (data.checks[item.id] ?? []).filter((c) => c.failed).length, checks_running: 0 } }]
    : [];
  return [...own, ...resources.filter((r) => r.work_item_id === wid)];
}
function activityOf(wid: string): ActivityItem[] {
  const item = itemOf(wid);
  if (item.kind === "issue") {
    const base = { work_item_id: item.id, repo: item.repo, number: item.number, item_title: item.title, item_kind: item.kind, path: null, line: null, state: null, name: null, url: item.url, needs_attention: false, intent: null } as const;
    return [
      { ...base, id: "event:i1", kind: "comment", author: "lee", body: "Seen this twice in production this week, both during the Redis failover window.", occurred_at: data.ago(2 * 1440), event_id: 11 },
      { ...base, id: "event:i2", kind: "comment", author: "dana-ops", body: "The worker drops `inFlight` in `onReconnect`; we could re-queue it instead.", occurred_at: data.ago(1440), event_id: 12 },
    ];
  }
  if (item.kind !== "pr") return [];
  const base = { work_item_id: item.id, repo: item.repo, number: item.number, item_title: item.title, item_kind: item.kind, path: null, line: null, event_id: null };
  const checks: ActivityItem[] = (data.checks[wid] ?? []).map((c) => ({ ...base, id: `check:${wid}:${c.name}`, kind: "check", author: null, body: "", state: c.conclusion || c.status, name: c.name, url: c.url, occurred_at: c.completed_at ?? nowIso(), needs_attention: c.failed && item.status === "open", intent: c.failed && item.status === "open" ? "fix_checks" : null }));
  const talk = { ...base, state: null, name: null, url: item.url, needs_attention: false, intent: null };
  const said: ActivityItem[] = item.id === "wi-431"
    ? [
        { ...talk, id: "event:431-1", kind: "review_comment", author: "ann", body: "This cursor is not stable when two invoices share a timestamp.", path: "src/invoices/cursor.ts", line: 41, occurred_at: data.ago(300), needs_attention: true, event_id: 31, intent: "address_review" },
        { ...talk, id: "event:431-2", kind: "review_comment", author: "mona-acme", body: "Good catch: I'll compare on `(created_at, id)`.", path: "src/invoices/cursor.ts", line: 41, occurred_at: data.ago(240), event_id: 32 },
        { ...talk, id: "event:431-3", kind: "review", author: "ann", body: "Two things before this can go in: the cursor tiebreaker, and a test for the last page.", state: "changes_requested", occurred_at: data.ago(299), event_id: 33 },
        { ...talk, id: "event:431-4", kind: "review_comment", author: "ann", body: "`limit=0` returns every row here.", path: "src/invoices/routes.ts", line: 88, occurred_at: data.ago(298), needs_attention: true, event_id: 34, intent: "address_review" },
        { ...talk, id: "event:431-5", kind: "comment", author: "lee", body: "The SDK pins `page` for one more release, so keep the offset path until 3.0.", occurred_at: data.ago(120), event_id: 35 },
      ]
    : item.needs_attention
    ? [{ ...base, id: "event:1", kind: "review_comment", author: "ann", body: "This cursor is not stable when two invoices share a timestamp.", state: null, name: null, path: "src/invoices/cursor.ts", line: 41, url: item.url, occurred_at: data.ago(50), needs_attention: true, event_id: 1, intent: (item.unresolved_threads ?? 0) > 0 ? "address_review" : null }]
    : [];
  return [...said, ...checks].sort((a, b) => b.occurred_at.localeCompare(a.occurred_at));
}

const mockLive = (sid: string) => state.sessions.find((x) => x.id === sid)?.state === "working";

function mockInspection(sid: string): SessionInspection {
  const live = mockLive(sid);
  const cold = (field: string): Unavailable => ({ field, reason: "needs the running Claude Code process; the session is not open in Agent Cockpit" });
  return {
    session_id: sid,
    harness: "claude_code",
    live,
    generated_at: new Date().toISOString(),
    transcript_path: `~/.claude/projects/-work-app/${sid}.jsonl`,
    model: "claude-sonnet-5-5",
    chosen_model: "sonnet",
    permission_mode: "accept_edits",
    chosen_permission_mode: null,
    mode_changes: [
      { at: new Date(Date.now() - 50 * 60_000).toISOString(), mode: "default" },
      { at: new Date(Date.now() - 20 * 60_000).toISOString(), mode: "accept_edits" },
    ],
    effort: "medium",
    chosen_effort: null,
    claude_code_version: "2.1.337",
    context: {
      source: live ? "sdk" : "transcript",
      used_tokens: 48200,
      window_tokens: live ? 400000 : null,
      percent: live ? 12.1 : null,
      auto_compact_threshold: live ? 367000 : null,
      categories: [
        { id: "system_tools", name: "System tools", tokens: 14300, estimated: !live },
        { id: "memory_files", name: "Memory files", tokens: 800, estimated: !live },
        { id: "skills", name: "Skills", tokens: 9000, estimated: !live },
        { id: "mcp_tools", name: "MCP tools", tokens: 2800, estimated: !live },
        { id: "messages", name: "Messages", tokens: 21300, estimated: !live },
      ],
      compactions: [{ at: "2026-12-01T10:05:00Z", trigger: "auto", pre_tokens: 215708, post_tokens: 21381, duration_ms: 46270 }],
      unavailable: live ? [] : [{ field: "window_tokens", reason: "the model's context window size is reported by the SDK when a turn ends in Agent Cockpit; this session has not finished a turn here" }, cold("categories")],
    },
    usage: {
      turns: [
        { index: 0, started_at: "2026-12-01T10:00:01Z", prompt: "why is the login slow", model: "claude-sonnet-5-5", input_tokens: 12, output_tokens: 1840, cache_read_tokens: 182000, cache_write_tokens: 31200, cache_hit_ratio: 0.85, responses: 6, duration_ms: 64000 },
        { index: 1, started_at: "2026-12-01T10:06:00Z", prompt: "fix it and add a test", model: "claude-sonnet-5-5", input_tokens: 9, output_tokens: 2610, cache_read_tokens: 301000, cache_write_tokens: 8400, cache_hit_ratio: 0.97, responses: 9, duration_ms: null },
      ],
      input_tokens: 21,
      output_tokens: 4450,
      cache_read_tokens: 483000,
      cache_write_tokens: 39600,
      cache_hit_ratio: 0.92,
      responses: 15,
      duration_ms: 131000,
      cost_usd: 0.4312,
      by_model: [{ model: "claude-sonnet-5-5", input_tokens: 21, output_tokens: 4450, cache_read_tokens: 483000, cache_write_tokens: 39600, responses: 15, cost_usd: 0.4312 }],
      unavailable: [{ field: "turns.cost_usd", reason: "Claude Code reports cost for the session, not per turn" }],
    },
    loaded: {
      memory_files: [
        { path: "~/.claude/CLAUDE.md", kind: "User", bytes: 2400, tokens: live ? 800 : null },
        { path: "/work/app/CLAUDE.md", kind: "Project", bytes: 5100, tokens: live ? 1650 : null },
      ],
      system_prompt_bytes: 5748,
      system_prompt_append: null,
      skills_available: ["learn", "explain", "code-review", "verify-pr"],
      skills_invoked: [{ name: "explain", at: "2026-12-01T10:00:20Z", via: "tool" }],
      mcp_servers: [
        { name: "cockpit", status: live ? "connected" : null, tool_count: 4, error: null },
        { name: "context7", status: live ? "pending" : null, tool_count: null, error: null },
      ],
      subagents: [{ tool_use_id: "toolu_01", agent_type: "Explore", description: "Find the session lookup", at: "2026-12-01T10:00:30Z", tokens: { input_tokens: 40, output_tokens: 900, cache_read_tokens: 52000, cache_write_tokens: 6100 }, responses: 4, model: "claude-haiku-5-5" }],
      agents_available: ["Explore", "Plan", "general-purpose"],
      hooks: [
        { event: "SessionStart", name: "SessionStart:startup", command: "python3 ~/.claude/agentmaxx/hooks/lessons.py hook session-start", at: "2026-12-01T10:00:00Z", outcome: "success", exit_code: 0, duration_ms: 860, injected: "Lessons from past corrections (follow them; they override defaults): ...", injected_bytes: 2895 },
        { event: "Stop", name: null, command: "python3 ~/.claude/agentmaxx/hooks/verify.py", at: "2026-12-01T10:01:05Z", outcome: "ran", exit_code: null, duration_ms: 80, injected: null, injected_bytes: 0 },
      ],
      hooks_total: 2,
      hook_events: [{ name: "PreToolUse", count: 14 }, { name: "PostToolUse", count: 13 }, { name: "Stop", count: 2 }],
      tools_available: live ? ["Bash", "Read", "Edit", "Write", "Agent", "Skill"] : ["Bash", "Read", "Edit"],
      slash_commands: live ? ["compact", "context", "model"] : [],
      unavailable: [{ field: "system_prompt_append", reason: "the transcript does not record a system-prompt append as its own field (sessions started by Agent Cockpit set none)" }, ...(live ? [] : [cold("mcp_servers.status"), cold("slash_commands")])],
    },
    tools: {
      by_tool: [{ name: "Bash", calls: 9, failures: 1 }, { name: "Read", calls: 7, failures: 0 }, { name: "Edit", calls: 3, failures: 0 }],
      total_calls: 19,
      total_failures: 1,
      failures: [{ tool: "Bash", at: "2026-12-01T10:06:40Z", error: "cargo test failed: 1 test failed" }],
      permission_decisions: [{ tool: "Bash", decision: "allow_session", asked_at: "2026-12-01T10:00:40Z", answered_at: "2026-12-01T10:00:52Z", message: null }],
      automatic_decisions: [{ name: "accept/config/mode", count: 12 }, { name: "accept/config/classifier", count: 6 }],
      unavailable: [],
    },
    unavailable: live ? [] : [{ field: "sdk", reason: "the session is not open in Agent Cockpit right now (it runs in a terminal, or has not been resumed here), so the running Claude Code process cannot be asked" }],
  };
}

const PERIOD_DAYS: Record<BragPeriod, number> = { week: 7, month: 30, quarter: 91 };
const PERIOD_LABEL: Record<BragPeriod, string> = { week: "This week", month: "Last 30 days", quarter: "This quarter" };

function brag(bid: string): BragEntry {
  return need(state.brag.find((x) => x.id === bid), `brag entry ${bid}`);
}

/** A stand-in for the real export (cockpit_insight::brag::export::render_md), which groups by section. */
function bragDocument(period: BragPeriod): string {
  const cutoff = Date.now() - PERIOD_DAYS[period] * 86_400_000;
  const entries = state.brag.filter((e) => e.status === "approved" && Date.parse(e.date) >= cutoff);
  const line = (e: BragEntry) => `- **${e.title}** (${e.date}). ${[e.problem, e.action, e.result].filter(Boolean).join(" ")}${e.links.length ? " " + e.links.map((l) => `<${l}>`).join(", ") : ""}`;
  const mine = entries.filter((e) => e.credited === "own");
  const delegated = entries.filter((e) => e.credited === "delegated");
  const parts = [`# ${PERIOD_LABEL[period]}`, "", `${entries.length} ${entries.length === 1 ? "entry" : "entries"}: ${mine.length} mine, ${delegated.length} delegated.`];
  if (mine.length) parts.push("", "## My work", "", ...mine.map(line));
  if (delegated.length) parts.push("", "## Delegated to agents", "", ...delegated.map(line));
  if (!entries.length) parts.push("", "Nothing recorded in this period yet.");
  return parts.join("\n");
}

/** The backend's `timing::service::HELD_NEWS_MS`. */
const HELD_NEWS_MS = 5 * 60_000;
const PROMPT = "\x1b[38;5;69m~/workspace\x1b[0m $ ";
function termReply(line: string): string {
  const cmd = line.trim();
  if (!cmd) return "";
  if (cmd === "ls") return "README.md  package.json  src  tests\r\n";
  if (cmd === "git status") return "On branch main\r\nnothing to commit, working tree clean\r\n";
  if (cmd === "clear") return "\x1b[2J\x1b[H";
  return `mock terminal: '${cmd}' was not run (PTY arrives with cockpit-ops)\r\n`;
}

/** Canvases grow on every load, the way the backend's do: the item, its sessions (a fork hangs off its parent), their artifacts. */
const canvases = new Map<string, Canvas>();
function canvasOf(workItemId: string): Canvas {
  const c = canvases.get(workItemId) ?? { work_item_id: workItemId, nodes: [], edges: [] };
  canvases.set(workItemId, c);
  const SIZE = { item: [0, 300, 140, 0], session: [420, 340, 220, 0], artifact: [880, 340, 260, 0], source: [0, 300, 96, 180] } as const;
  const ensure = (kind: "item" | "session" | "artifact" | "source", ref: string, from: string | null) => {
    let node = c.nodes.find((n) => n.kind === kind && n.ref_id === ref);
    if (!node) {
      const [x, w, h, top] = SIZE[kind];
      const column = c.nodes.filter((n) => n.kind === kind);
      node = { id: id("cn"), kind, ref_id: ref, text: "", x, y: column.length ? Math.max(...column.map((n) => n.y + n.h)) + 40 : top, w, h };
      c.nodes.push(node);
      if (from) c.edges.push({ id: id("ce"), from_node: from, to_node: node.id, origin: "auto" });
    }
    return node.id;
  };
  const item = ensure("item", workItemId, null);
  const own = state.sessions.filter((s) => s.work_item_id === workItemId).sort((a, b) => a.started_at.localeCompare(b.started_at));
  const nodeOfSession = new Map<string, string>();
  for (const s of own) {
    const parent = data.forkOf[s.id];
    nodeOfSession.set(s.id, ensure("session", s.id, (parent && nodeOfSession.get(parent)) || item));
  }
  for (const a of state.artifacts.filter((a) => a.work_item_id === workItemId || (a.session_id && nodeOfSession.has(a.session_id)))) ensure("artifact", a.id, (a.session_id && nodeOfSession.get(a.session_id)) || item);
  // Connected sources: under the item, joined to the sessions on their branch (a PR) or naming them (a Linear issue).
  const sources = resources.filter((r) => r.work_item_id === workItemId && (r.kind === "github" || r.kind === "linear" || r.kind === "url"));
  const gone = c.nodes.filter((n) => n.kind === "source" && !sources.some((r) => r.id === n.ref_id)).map((n) => n.id);
  c.nodes = c.nodes.filter((n) => !gone.includes(n.id));
  c.edges = c.edges.filter((e) => !gone.includes(e.from_node) && !gone.includes(e.to_node));
  for (const r of sources) {
    const ident = linearOf(r.value)?.identifier.toLowerCase();
    const related = own.filter((s) => (r.item?.head_ref && s.branch === r.item.head_ref) || (ident && (s.branch?.toLowerCase().includes(ident) || s.title?.toLowerCase().includes(ident))));
    const first = related[0] ? nodeOfSession.get(related[0].id) ?? item : item;
    const node = ensure("source", r.id, first);
    for (const s of related.slice(1)) {
      const from = nodeOfSession.get(s.id);
      if (from && !c.edges.some((e) => e.from_node === from && e.to_node === node)) c.edges.push({ id: id("ce"), from_node: from, to_node: node, origin: "auto" });
    }
  }
  return c;
}
/** Archived ids (sessions and work items) and rows removed from Recent; the first is seeded so the Archived page has content. */
const archived = new Map<string, string>([["session:ses-deps", new Date(Date.now() - 3 * 86_400_000).toISOString()]]);
const hiddenRecents: Record<string, string> = {};
const live = (kind: "session" | "item", id: string) => !archived.has(`${kind}:${id}`);
const nodeOf = (nodeId: string): CanvasNode => need([...canvases.values()].flatMap((c) => c.nodes).find((n) => n.id === nodeId), `canvas node ${nodeId}`);

const liveMock = createLiveMock({
  id,
  now: nowIso,
  transcript,
  push,
  setState: (sid, to) => {
    const ses = state.sessions.find((x) => x.id === sid);
    if (ses) Object.assign(ses, { state: to, updated_at: nowIso() });
    changed();
  },
  cwdOf: (sid) => state.sessions.find((x) => x.id === sid)?.cwd ?? null,
  ask: (sid, title, payload) =>
    new Promise((resolve) => {
      const item: InboxItem = { id: id("in"), kind: "permission", state: "open", session_id: sid, work_item_id: state.sessions.find((x) => x.id === sid)?.work_item_id ?? null, title, body: "", payload, answer: null, notified_at: null, created_at: nowIso(), answered_at: null };
      state.inbox.push(item);
      asked.set(item.id, resolve);
      changed();
    }),
});
/** Permission requests the live mock waits on, by inbox item. */
const asked = new Map<string, (answer: InboxAnswer) => void>();
let mockMaxLive = 4;

const agentsMock = createAgentsMock({ id, now: nowIso, changed, sessions: () => state.sessions, start: (request) => mock.sessionStart(request) });

/** When each place was last looked at (`attention_seen`). */
const attentionSeen = new Map<string, string>();
/** Items the user cleared, and when (`attention_dismissed`): out of the feed until they happen again. */
const attentionDismissed = new Map<string, string>();

export const mock: Backend = {
  appInfo: () => delay({ version: "0.1.0", cockpit_home: "(mock data)", db_path: "(mock data)" }),

  sessionsList: (s) => delay(state.sessions.filter((x) => (!s || x.state === s) && live("session", x.id) && (!x.work_item_id || live("item", x.work_item_id))).sort((a, b) => b.updated_at.localeCompare(a.updated_at))),
  sessionsGet: (sid) => delay(state.sessions.find((x) => x.id === sid) ?? null),
  inboxList: (s, kind) => delay(state.inbox.filter((x) => (!s || x.state === s) && (!kind || x.kind === kind)).sort((a, b) => a.created_at.localeCompare(b.created_at))),
  inboxAnswer: async (iid, answer, note) => {
    const item = need(state.inbox.find((x) => x.id === iid && x.state === "open"), `open inbox item ${iid}`);
    Object.assign(item, { state: "answered", answer, answered_at: nowIso() } satisfies Partial<InboxItem>);
    const ses = state.sessions.find((x) => x.id === item.session_id);
    if (ses && ses.state === "waiting") Object.assign(ses, { state: "working", updated_at: nowIso() });
    if (ses && note?.trim()) push(ses.id, said(ses.id, "user", note.trim()));
    changed();
    asked.get(iid)?.(answer);
    asked.delete(iid);
    return ses ? structuredClone(ses) : null;
  },
  sessionInspect: (sid) => delay(mockInspection(sid)),
  sessionInspectFollow: (sid, onUpdate) => {
    const first = setTimeout(() => onUpdate({ type: "snapshot", inspection: mockInspection(sid) }), 60);
    let n = 0;
    const live = state.sessions.find((x) => x.id === sid)?.state === "working";
    const timer = live
      ? setInterval(() => {
          n += 1;
          onUpdate({ type: "event", event: { type: "usage", session_id: sid, kind: "message", model: "claude-sonnet-5-5", input_tokens: 4, output_tokens: 180 + n * 12, cache_read_tokens: 41000 + n * 900, cache_write_tokens: 700, cost_usd: null, duration_ms: null, context_tokens: null, context_window: null, subagent: false } });
        }, 2500)
      : undefined;
    return () => {
      clearTimeout(first);
      if (timer) clearInterval(timer);
    };
  },
  opencodeModels: async () => ["opencode-go/deepseek-v4.1-flash", "opencode-go/deepseek-v4-pro", "opencode-go/kimi-k3"],
  codexModels: async () => [
    { value: "gpt-5.5", display_name: "GPT-5.5", description: "Frontier model for complex coding, research, and real-world work.", resolved_model: "gpt-5.5", supports_effort: true, effort_levels: ["low", "medium", "high", "xhigh"], source: "live" },
    { value: "gpt-5.4-mini", display_name: "GPT-5.4 mini", description: "Smaller, faster model.", resolved_model: "gpt-5.4-mini", supports_effort: true, effort_levels: ["low", "medium", "high", "xhigh"], source: "live" },
  ],
  modelsList: () =>
    delay([
      { value: "default", display_name: "Default (recommended)", description: "Opus 5.5 · Best for everyday, complex tasks", resolved_model: "claude-opus-5-5", supports_effort: true, effort_levels: ["low", "medium", "high", "xhigh", "max"], source: "cached" },
      { value: "sonnet", display_name: "Sonnet", description: "Sonnet 5.5 · Efficient for routine tasks", resolved_model: "claude-sonnet-5-5", supports_effort: true, effort_levels: ["low", "medium", "high"], source: "cached" },
      { value: "haiku", display_name: "Haiku", description: "Haiku 5.5 · Fastest for quick answers", resolved_model: "claude-haiku-5-5", supports_effort: false, effort_levels: [], source: "cached" },
    ] satisfies ModelInfo[]),
  sessionSetModel: (sid, model) => delay({ applied: mockLive(sid) ? "live" : "next_resume", value: model } satisfies SettingChange),
  sessionSetPermissionMode: (sid, mode) => delay({ applied: mockLive(sid) ? "live" : "next_resume", value: mode } satisfies SettingChange),
  sessionSetEffort: (sid, effort) => delay({ applied: mockLive(sid) ? "live" : "next_resume", value: effort } satisfies SettingChange),
  sessionRename: async (sid, title) => {
    const ses = Object.assign(sessionOf(sid), { title: title?.trim() || null });
    changed();
    return structuredClone(ses);
  },
  sessionSetProject: async (sid, wid) => {
    if (wid) itemOf(wid);
    const ses = Object.assign(sessionOf(sid), { work_item_id: wid });
    for (const a of state.artifacts.filter((a) => a.session_id === sid)) a.work_item_id = wid;
    changed();
    return structuredClone(ses);
  },
  sessionOwner: async (sid) => {
    const ses = sessionOf(sid);
    return ses.origin === "terminal" && ses.state !== "done" && ses.state !== "failed" ? { owner: "terminal", pid: 4242 } : { owner: ses.state === "working" || ses.state === "waiting" ? "app" : "none", pid: null };
  },
  search: async (query, limit = 50) => {
    const terms = query.toLowerCase().split(/\s+/).filter(Boolean);
    if (!terms.length) return [];
    const has = (text: string | null | undefined) => !!text && terms.every((t) => text.toLowerCase().includes(t));
    const hits: SearchHit[] = [];
    for (const w of state.workItems) {
      const field = has(w.title) ? "title" : has(w.description) ? "description" : has(w.body) ? "body" : null;
      if (field) hits.push({ kind: "project", id: w.id, title: w.title, snippet: field === "title" ? null : (field === "body" ? w.body : w.description), field, archived: !live("item", w.id), updated_at: w.updated_at, target: { type: "project", work_item_id: w.parent_id ?? w.id } });
    }
    for (const x of state.sessions) {
      const prompt = data.prompts[x.id];
      const field = has(x.title) ? "title" : has(prompt) ? "first prompt" : null;
      if (field) hits.push({ kind: "session", id: x.id, title: x.title ?? prompt ?? "Session", snippet: field === "title" ? null : (prompt ?? null), field, archived: !live("session", x.id), updated_at: x.updated_at, target: { type: "session", session_id: x.id, work_item_id: x.work_item_id } });
    }
    for (const a of state.artifacts) {
      const field = has(a.title) ? "title" : has(bodies[a.id]) ? "body" : null;
      if (field) hits.push({ kind: "artifact", id: a.id, title: a.title, snippet: field === "body" ? (bodies[a.id] ?? "").slice(0, 160) : null, field, archived: false, updated_at: a.updated_at, target: { type: "artifact", artifact_id: a.id, work_item_id: a.work_item_id, session_id: a.session_id } });
    }
    for (const r of resources) if (has(r.value) || has(r.label)) hits.push({ kind: "resource", id: r.id, title: r.label ?? r.value, snippet: r.value, field: r.kind, archived: false, updated_at: r.created_at, target: { type: "project", work_item_id: r.work_item_id } });
    return structuredClone(hits.slice(0, limit));
  },
  inboxDismiss: async (iid) => {
    const item = need(state.inbox.find((x) => x.id === iid && x.state === "open"), `open inbox item ${iid}`);
    Object.assign(item, { state: "dismissed", answered_at: nowIso() } satisfies Partial<InboxItem>);
    changed();
  },
  canvasLoad: async (wid) => structuredClone(canvasOf(wid)),
  canvasPlace: async (nid, x, y, w, h) => void Object.assign(nodeOf(nid), { x, y, w, h }),
  canvasAdd: async (wid, kind, text, x, y) => {
    const node: CanvasNode = { id: id("cn"), kind, ref_id: null, text, x, y, w: 260, h: 140 };
    canvasOf(wid).nodes.push(node);
    return node.id;
  },
  canvasSetText: async (nid, text) => void (nodeOf(nid).text = text),
  canvasRemove: async (nid) => {
    for (const c of canvases.values()) Object.assign(c, { nodes: c.nodes.filter((n) => n.id !== nid), edges: c.edges.filter((e) => e.from_node !== nid && e.to_node !== nid) });
  },
  canvasConnect: async (from_node, to_node) => {
    const edge = { id: id("ce"), from_node, to_node, origin: "user" as const };
    need([...canvases.values()].find((c) => c.nodes.some((n) => n.id === from_node)), `canvas node ${from_node}`).edges.push(edge);
    return edge.id;
  },
  canvasDisconnect: async (eid) => {
    for (const c of canvases.values()) c.edges = c.edges.filter((e) => e.id !== eid);
  },
  onChange: (cb) => {
    listeners.add(cb);
    return () => listeners.delete(cb);
  },
  pickFile: async () => window.prompt("File to add (the browser preview has no file picker)", "~/code/my-repo/README.md")?.trim() || null,
  pickFolder: async () => window.prompt("Folder for the new session (the browser preview has no folder picker)", "~/code/my-repo")?.trim() || null,
  devLog: async (line) => console.info(line),
  memoryUsage: () => delay({ app_mb: 28, webview_mb: 96, sidecar_mb: 33, agents_mb: 690, agent_processes: 12, terminals_mb: 6, total_mb: 853, live_sessions: 2, max_live: mockMaxLive }),
  agentLimitSet: (maxLive) => delay((mockMaxLive = maxLive)),

  transcriptMessages: (sid) => delay(transcript(sid)),
  transcriptTail: (sid) => delay(transcript(sid).slice(-20)),
  transcriptFollow: (sid, onMessages) => {
    const set = state.followers.get(sid) ?? new Set();
    state.followers.set(sid, set);
    set.add(onMessages);
    setTimeout(() => set.has(onMessages) && onMessages(structuredClone(transcript(sid))), 60);
    let n = 0;
    const live = state.sessions.find((x) => x.id === sid)?.state === "working";
    const timer = live ? setInterval(() => n < 40 && push(sid, data.nextLiveMessage(sid, n++)), 2500) : undefined;
    return () => {
      set.delete(onMessages);
      if (timer) clearInterval(timer);
    };
  },
  // sessionSend and the rest of the live session path: ./live.ts (spread in below).
  ...liveMock,
  // Profiles, connectors, children: ./agents.ts.
  ...agentsMock,
  // Connector controls: ./connectorControls.ts.
  ...createConnectorControlsMock({ now: nowIso, changed, agents: agentsMock, sessions: () => state.sessions, workItems: () => state.workItems }),
  launchDefaults: async (harness) => structuredClone(state.launchDefaults[harness] ?? { model: null, permission_mode: null }),
  launchDefaultsSet: async (harness, defaults) => {
    state.launchDefaults[harness] = { model: defaults.model?.trim() || null, permission_mode: defaults.permission_mode };
    return structuredClone(state.launchDefaults[harness]);
  },
  sessionStart: async (req) => {
    const ses: Session = {
      id: id("ses"), harness: req.harness, origin: "app", state: "working", cwd: req.cwd, repo: null, branch: null,
      title: null, model: req.model ?? (req.harness === "opencode" ? "opencode-go/qwen3-coder" : "claude-sonnet-4-5"),
      transcript_path: null, work_item_id: req.work_item_id, workspace_id: req.workspace_id, summary: null, started_at: nowIso(), updated_at: nowIso(), ended_at: null, changed_since_seen: false, stop: null, background_tasks: [], running_call: null,
    };
    state.sessions.unshift(ses);
    state.transcripts.set(ses.id, req.prompt ? [said(ses.id, "user", req.prompt)] : []);
    changed();
    return structuredClone(ses);
  },
  sessionFork: async (sid) => {
    const src = state.sessions.find((x) => x.id === sid);
    const ses: Session = {
      ...(src ?? { harness: "claude_code", cwd: null, repo: null, branch: null, model: null, transcript_path: null, work_item_id: null, workspace_id: null, summary: null }),
      id: id("ses"), origin: "app", state: "idle", title: src?.title ? `${src.title} (fork)` : null, started_at: nowIso(), updated_at: nowIso(), ended_at: null, changed_since_seen: false, stop: null, background_tasks: [], running_call: null, parent_session_id: sid,
    };
    state.sessions.unshift(ses);
    data.forkOf[ses.id] = sid;
    state.transcripts.set(ses.id, transcript(sid).map((m) => ({ ...m, session_id: ses.id })));
    changed();
    return structuredClone(ses);
  },
  sessionPrompts: async () => {
    // A session started here is named by the first thing typed into it, as the backend names it from its transcript.
    const typed = state.sessions.filter((x) => !x.title).flatMap((x) => {
      const first = transcript(x.id).find((m) => m.role === "user")?.blocks.find((b) => b.type === "text");
      return first && first.type === "text" ? [[x.id, first.text] as const] : [];
    });
    return { ...Object.fromEntries(typed), ...data.prompts };
  },
  sessionResume: async () => {},
  sessionInterrupt: async (sid) => {
    liveMock.interrupt(sid);
    const ses = state.sessions.find((x) => x.id === sid);
    if (ses) Object.assign(ses, { state: "idle", updated_at: nowIso() });
    changed();
  },
  sessionRetryNow: async (sid) => {
    const ses = sessionOf(sid);
    if (!ses.stop?.retry_at) throw new Error("No retry is pending for this session");
    Object.assign(ses, { state: "working", updated_at: nowIso(), stop: { ...ses.stop, retry_at: null, acknowledged_at: nowIso() } });
    changed();
    return structuredClone(ses);
  },
  sessionPromote: async (req) => {
    const item = req.work_item_id ? itemOf(req.work_item_id) : newItem(req.title);
    if (!req.work_item_id) state.workItems.unshift(item);
    const ses = state.sessions.find((x) => x.id === req.session_id);
    if (ses) ses.work_item_id = item.id;
    changed();
    return structuredClone(item);
  },

  terminalsList: (cwd) => delay(state.terminals.filter((t) => t.cwd === (cwd ?? "~"))),
  terminalOpen: async (cwd, cols, rows) => {
    const term: TerminalInfo = { id: id("term"), cwd: cwd ?? "~", cmd: null, cols, rows, running: true, command: null };
    state.terminals.push(term);
    state.termLines.set(term.id, "");
    state.termLogs.set(term.id, `\x1b[2mmock terminal, no PTY attached\x1b[0m\r\n${PROMPT}`);
    return structuredClone(term);
  },
  terminalRun: async (cwd, repo, command, cols, rows) => {
    const term: TerminalInfo = { id: id("term"), cwd, cmd: null, cols, rows, running: true, command: command.trim() };
    state.termCommands.set(repo, command.trim());
    state.terminals.push(term);
    state.termLines.set(term.id, "");
    state.termLogs.set(term.id, `\x1b[2mmock terminal, no PTY attached\x1b[0m\r\n${PROMPT}${command.trim()}\r\n${termReply(command)}${PROMPT}`);
    return structuredClone(term);
  },
  terminalCommands: (repo) => delay({ repo, remembered: state.termCommands.get(repo) ?? null, suggestions: mockCommands[repo] ?? [] }),
  terminalAttach: (tid, onEvent) => {
    const bytes = new TextEncoder();
    const sink = (d: string) => onEvent({ type: "output", bytes: bytes.encode(d), done: () => {} });
    const set = state.termSinks.get(tid) ?? new Set();
    state.termSinks.set(tid, set);
    set.add(sink);
    setTimeout(() => set.has(sink) && sink(state.termLogs.get(tid) ?? ""), 0);
    return () => set.delete(sink);
  },
  terminalWrite: async (tid, input) => {
    const out = (d: string) => {
      state.termLogs.set(tid, (state.termLogs.get(tid) ?? "") + d);
      state.termSinks.get(tid)?.forEach((f) => f(d));
    };
    let line = state.termLines.get(tid) ?? "";
    for (const ch of input) {
      if (ch === "\r") {
        out("\r\n" + termReply(line) + PROMPT);
        line = "";
      } else if (ch === "\x7f") {
        if (line) {
          line = line.slice(0, -1);
          out("\b \b");
        }
      } else if (ch >= " ") {
        line += ch;
        out(ch);
      }
    }
    state.termLines.set(tid, line);
  },
  terminalResize: async () => {},
  terminalClose: async (tid) => {
    state.terminals = state.terminals.filter((t) => t.id !== tid);
    state.termSinks.delete(tid);
    state.termLines.delete(tid);
    state.termLogs.delete(tid);
  },

  workItemsList: () => delay(state.workItems.filter((w) => live("item", w.id)).sort((a, b) => Number(!a.pinned_at) - Number(!b.pinned_at))),
  projectCreate: async (project) => {
    if (!project.title.trim() && !project.github_url) throw new Error("a project needs a title");
    const item = newItem(project.title.trim() || project.github_url || "");
    if (project.github_url) Object.assign(item, { source: "github", kind: project.github_url.includes("/pull/") ? "pr" : "issue", url: project.github_url, upstream_state: "open", role: "linked" } satisfies Partial<WorkItem>);
    state.workItems.unshift(item);
    if (project.folder) resources.push({ id: id("res"), work_item_id: item.id, kind: "folder", value: project.folder, label: null, is_primary: true, created_at: nowIso(), item: null });
    changed();
    return structuredClone(item);
  },
  projectUpdate: async (wid, patch) => {
    const item = itemOf(wid);
    if (patch.title !== undefined && !patch.title.trim()) throw new Error("a project needs a title");
    if (patch.title !== undefined) item.title = patch.title.trim();
    if (patch.description !== undefined) item.description = patch.description.trim();
    if (patch.pinned !== undefined) item.pinned_at = patch.pinned ? (item.pinned_at ?? nowIso()) : null;
    if (patch.done !== undefined) item.status = patch.done ? "done" : "open";
    changed();
    return structuredClone(item);
  },
  projectDelete: async (wid) => {
    itemOf(wid);
    state.workItems = state.workItems.filter((w) => w.id !== wid);
    for (const x of state.sessions) if (x.work_item_id === wid) x.work_item_id = null;
    state.artifacts = state.artifacts.filter((a) => a.work_item_id !== wid);
    changed();
  },
  projectResources: (wid) => delay(resourcesOf(wid)),
  projectResourceAdd: async (wid, kind, value, label, primary) => {
    itemOf(wid);
    const place = kind === "folder" || kind === "repo";
    const first = place && !resources.some((r) => r.work_item_id === wid && r.is_primary);
    if (place && primary) resources.forEach((r) => r.work_item_id === wid && (r.is_primary = false));
    const res: ProjectResource = { id: id("res"), work_item_id: wid, kind, value: value.trim(), label: label ?? null, is_primary: place && (!!primary || first), created_at: nowIso(), item: null };
    if (kind === "github") {
      const [, repo, what, number] = value.match(/github\.com\/([^/]+\/[^/]+)\/(pull|issues)\/(\d+)/) ?? [];
      if (!repo) throw new Error(`\`${value}\` is not a GitHub issue or pull request URL`);
      res.item = { id: id("wi"), kind: what === "pull" ? "pr" : "issue", repo, number: Number(number), title: `${repo}#${number}`, upstream_state: "open", head_ref: null, review_decision: null, unresolved_threads: null, checks_total: 0, checks_failed: 0, checks_running: 0 };
    }
    resources.push(res);
    changed();
    return structuredClone(res);
  },
  projectResourceRemove: async (rid) => {
    if (rid.startsWith("self:")) throw new Error("this issue or pull request is the project itself; it cannot be detached");
    const at = resources.findIndex((r) => r.id === rid);
    if (at < 0) throw new Error(`mock: no resource ${rid}`);
    resources.splice(at, 1);
    changed();
  },
  projectResourceSetPrimary: async (rid) => {
    const res = need(resources.find((r) => r.id === rid), `resource ${rid}`);
    resources.forEach((r) => r.work_item_id === res.work_item_id && (r.is_primary = r === res));
    changed();
  },
  projectAddRepo: (wid, folder) => mock.projectResourceAdd(wid, "repo", folder, folder.split("/").slice(-2).join("/")),
  // ── connected sources and Generate (./sourcesApi.ts): nothing runs gh or a model here ──
  // ── app updates (../updateApi.ts) ──
  ...createUpdateMock(),
  sourceCandidates: (service) => delay(service === "github" ? GITHUB_OPEN : LINEAR_OPEN, service === "github" ? 300 : 900),
  projectSourceAdd: async (wid, url, title, sourceState) => {
    const linear = linearOf(url);
    if (linear) {
      const known = resources.find((r) => r.work_item_id === wid && r.kind === "linear" && r.value === linear.url);
      if (known) return structuredClone(known);
      const res: ProjectResource = { id: id("res"), work_item_id: wid, kind: "linear", value: linear.url, label: title ?? null, is_primary: false, created_at: nowIso(), item: null, state: sourceState ?? null };
      resources.push(res);
      changed();
      return structuredClone(res);
    }
    if (/github\.com\/[^/]+\/[^/]+\/(pull|issues)\/\d+/.test(url)) {
      const canonical = url.replace(/^(https?:\/\/github\.com\/[^/]+\/[^/]+\/(?:pull|issues)\/\d+).*$/, "$1");
      const added = await mock.projectResourceAdd(wid, "github", canonical);
      const tracked = state.workItems.find((w) => w.url === canonical);
      const row = need(resources.find((r) => r.id === added.id), `resource ${added.id}`);
      if (tracked && row.item) Object.assign(row.item, { id: tracked.id, title: tracked.title, upstream_state: tracked.upstream_state ?? "open", head_ref: tracked.head_ref, review_decision: tracked.review_decision, unresolved_threads: tracked.unresolved_threads, checks_total: (data.checks[tracked.id] ?? []).length, checks_failed: (data.checks[tracked.id] ?? []).filter((c) => c.failed).length });
      else if (row.item && title) row.item.title = title;
      return structuredClone(row);
    }
    if (!/^https?:\/\/\S+$/i.test(url.trim())) throw new Error("paste a GitHub, Linear or web link");
    return mock.projectResourceAdd(wid, "url", url.trim(), title);
  },
  projectSourceResolve: async (wid, rid) => {
    const res = need(resources.find((r) => r.id === rid && r.work_item_id === wid), `resource ${rid}`);
    const known = LINEAR_OPEN.find((c) => c.url === res.value);
    if (res.kind === "linear" && known) Object.assign(res, { label: known.title, state: known.state });
    changed();
    return delay(res, 700);
  },
  projectGenerateIdentity: async (wid) => {
    const item = itemOf(wid);
    const said = state.sessions.filter((x) => x.work_item_id === wid).map((x) => x.title).filter(Boolean) as string[];
    const title = said[0] ? said[0].replace(/^(fix|add|try)\s+/i, "").replace(/^\w/, (ch) => ch.toUpperCase()) : item.title;
    return delay({ title, description: said.length ? `${said.slice(0, 2).join(". ")}.` : item.description || item.title, cost_usd: 0.004 }, 1400);
  },
  projectGenerateLinks: async (wid) => {
    const added: ProjectResource[] = [];
    const wanted = LINEAR_OPEN.find((c) => !resources.some((r) => r.work_item_id === wid && r.value === c.url));
    if (wanted) added.push(await mock.projectSourceAdd(wid, wanted.url, wanted.title, wanted.state ?? undefined));
    return delay({ added, artifacts: [], skipped: [] }, 1600);
  },
  projectPlace: async (wid) => {
    const ws = state.workspaces.find((w) => w.work_item_id === wid && w.kind === "worktree");
    const folders = resources.filter((r) => r.work_item_id === wid && r.kind === "folder").sort((a, b) => Number(b.is_primary) - Number(a.is_primary)).map((r) => r.value);
    const dirs = [...(ws?.path ? [ws.path] : []), ...folders];
    return { cwd: dirs[0] ?? null, workspace_id: ws?.id ?? null, repo: ws?.repo ?? itemOf(wid).repo, branch: ws?.branch ?? null, additional_dirs: dirs.slice(1), warnings: [] };
  },
  // No git here: the places are the project's worktree rows and the folders its sessions (and a session's children) use.
  projectPlaces: async (wid) => delay(mockPlaces(null, state.sessions.filter((x) => x.work_item_id === wid), wid)),
  sessionPlaces: async (sid) => {
    const ses = need(state.sessions.find((x) => x.id === sid), `session ${sid}`);
    const related = state.sessions.filter((x) => x.id === sid || x.parent_session_id === sid || (ses.work_item_id && x.work_item_id === ses.work_item_id));
    return delay(mockPlaces(ses.cwd, related, ses.work_item_id));
  },
  sessionTerminalPlaces: async (sid) => delay(mockTerminalPlaces(sid)),
  linkedRepoPlaces: async () => delay(repos.filter((r) => r.path).map((r) => ({ repo: r.repo, places: worktreePlaces(r.repo) }))),
  sessionPullRequests: async (sid) => delay(mockSessionPrs(sid)),
  sessionsPullRequests: async (ids) => delay(ids.map((session_id) => ({ session_id, pull_request_ids: mockSessionPrs(session_id).map((pr) => pr.id), feature_branch: state.sessions.find((s) => s.id === session_id)?.branch ?? null }))),
  sessionsTickets: async (ids) => delay(data.sessionTickets.filter((t) => ids.includes(t.session_id))),
  workRows: async () => delay(mockWorkRows()),
  projectActivity: (wid) => delay(activityOf(wid)),
  projectMarkSeen: async (wid) => {
    Object.assign(itemOf(wid), { seen_at: nowIso(), changed_since_seen: false });
    changed();
  },
  sessionMarkSeen: async (id) => {
    const x = state.sessions.find((x) => x.id === id);
    if (x?.changed_since_seen) ((x.changed_since_seen = false), changed());
  },
  // The feed over the mock's own state: open inbox items, failed sessions, projects whose checks fail.
  attentionList: async () => {
    const item = (key: string, kind: AttentionItem["kind"], subject: AttentionItem["subject"], severity: AttentionItem["severity"], title: string, reason: string, created_at: string, inbox_item_id: string | null = null): AttentionItem => {
      const looked = attentionSeen.get(subjectKey(subject));
      const seen_at = looked && looked >= created_at ? looked : null;
      return { key, kind, subject, title, reason, severity, created_at, seen_at, needs_you: severity === "blocking" || seen_at === null, inbox_item_id, remedy: null };
    };
    const lead: Partial<Record<InboxItem["kind"], string>> = { question: "Question: ", permission: "Permission needed: ", decision: "Decision needed: " };
    const items = [
      ...state.inbox
        .flatMap((x) => {
          if (x.state !== "open" || x.kind === "learning" || x.kind === "digest") return [];
          const waiting = x.kind === "notice" && x.session_id !== null && typeof x.payload.notification_type === "string";
          const blocking = x.kind !== "notice" || waiting;
          const subject: AttentionItem["subject"] = x.session_id ? { kind: "session", id: x.session_id } : x.work_item_id ? { kind: "project", id: x.work_item_id } : { kind: "app" };
          return [item(`inbox:${x.id}`, x.kind === "notice" ? (waiting ? "waiting" : "agent_notice") : x.kind, subject, blocking ? "blocking" : "info", `${lead[x.kind] ?? ""}${x.title}`, x.body, x.created_at, x.id)];
        }),
      // `HeldCallSource`: a command the turn has waited on for 5 minutes or more.
      ...state.sessions.flatMap((x) => {
        const call = x.running_call;
        const ms = call ? Date.now() - Date.parse(call.started_at) : 0;
        if (!call || toolCapability(call.tool) !== "runs" || ms < HELD_NEWS_MS) return [];
        return [item(`held:${x.id}:${call.tool_use_id}`, "command_held", { kind: "session", id: x.id }, "info", `Held ${Math.floor(ms / 60_000)} min on: ${call.summary}`, x.title ?? "", new Date(Date.parse(call.started_at) + HELD_NEWS_MS).toISOString())];
      }),
      ...state.sessions.filter((x) => x.state === "failed").map((x) => item(`stop:${x.id}`, "session_stopped", { kind: "session", id: x.id }, "error", `${x.title ?? "A session"} failed`, "", x.updated_at)),
      ...state.workItems.filter((x) => x.needs_attention && x.status === "open").map((x) => item(`checks_failed:${x.id}`, "checks_failed", { kind: "project", id: x.parent_id ?? x.id }, "error", `Checks failed: ${x.title}`, "", x.updated_at)),
    ];
    const rank = { blocking: 3, error: 2, warning: 1, info: 0 } as const;
    const shown = items.filter((i) => !((attentionDismissed.get(i.key) ?? "") >= i.created_at));
    return delay(shown.sort((a, b) => Number(b.needs_you) - Number(a.needs_you) || rank[b.severity] - rank[a.severity] || b.created_at.localeCompare(a.created_at)));
  },
  attentionDismiss: async (keys) => {
    const items = await mock.attentionList();
    for (const key of keys) {
      const item = items.find((i) => i.key === key);
      if (!item) throw new Error(`no attention item ${key} to dismiss`);
      if (item.severity === "blocking") throw new Error(`${key} waits for an answer; it cannot be dismissed`);
    }
    for (const key of keys) attentionDismissed.set(key, nowIso());
    changed();
  },
  attentionMarkSeen: async (subject) => {
    attentionSeen.set(subjectKey(subject), nowIso());
    if (subject.kind === "session") await mock.sessionMarkSeen(subject.id);
    else if (subject.kind === "project") await mock.projectMarkSeen(subject.id);
    changed();
  },
  workItemStart: async (wid, intent) => {
    // An attached pull request starts work in the project it belongs to, on its own branch.
    const given = itemOf(wid);
    const item = given.parent_id ? itemOf(given.parent_id) : given;
    const chosen = intent ?? (item.role === "review" ? "review" : "explain");
    const own = state.sessions.filter((x) => x.work_item_id === item.id).sort((a, b) => b.updated_at.localeCompare(a.updated_at));
    const existing = own.find((x) => given.head_ref && x.branch === given.head_ref) ?? own[0];
    const ws = await mock.workItemCreateWorktree({ work_item_id: item.id, repo_path: null, branch: given.head_ref });
    const place = { cwd: ws.path, workspace_id: ws.id, repo: ws.repo, branch: ws.branch, additional_dirs: [], warnings: [] };
    const prompt = chosen === "explain" ? `/explain ${item.url ?? item.title}` : chosen === "review" ? `Review ${given.url ?? given.title}` : chosen === "fix_checks" ? `Fix the failing checks on ${given.url ?? given.title}` : `Address the open review on ${given.url ?? given.title}`;
    if (existing) {
      if (intent) await mock.sessionSend(existing.id, prompt);
      return { work_item: structuredClone(item), session_id: existing.id, workspaces: [ws], place, created_session: false, intent: chosen, prompted: !!intent };
    }
    const ses = await mock.sessionStart({ harness: "claude_code", cwd: ws.path, prompt, model: null, permission_mode: null, work_item_id: item.id, workspace_id: ws.id });
    return { work_item: structuredClone(item), session_id: ses.id, workspaces: [ws], place, created_session: true, intent: chosen, prompted: true };
  },
  workItemCleanup: async (wid) => {
    const removed = state.workspaces.filter((w) => w.work_item_id === wid && w.kind === "worktree");
    state.workspaces = state.workspaces.filter((w) => !removed.includes(w));
    changed();
    return { removed: structuredClone(removed), kept: [] };
  },
  repoAdd: async (folder) => {
    const name = folder.replace(/\/+$/, "").split("/").pop() ?? folder;
    const repo: LinkedRepo = { repo: `acme/${name}`, path: folder, added_at: nowIso(), last_synced_at: null, last_ok_at: null, last_error: null, open_items: 0 };
    repos = [...repos.filter((r) => r.repo !== repo.repo), repo].sort((a, b) => a.repo.localeCompare(b.repo));
    changed();
    return structuredClone(repo);
  },
  repoList: () => delay(repos),
  repoRemove: async (repo) => {
    if (!repos.some((r) => r.repo === repo)) throw new Error(`repository ${repo} is not linked`);
    repos = repos.filter((r) => r.repo !== repo);
    changed();
  },
  githubStatus: () => delay({ repos, login: "mock-user", last_synced_at: repos.length ? data.ago(1) : null, last_error: null }),
  archivedWorkItems: () => delay(state.workItems.filter((w) => !live("item", w.id))),
  archivedSessions: () => delay(state.sessions.filter((x) => !live("session", x.id))),
  archiveSet: async (kind, id, on) => {
    if (on) archived.set(`${kind}:${id}`, new Date().toISOString());
    else archived.delete(`${kind}:${id}`);
    changed();
  },
  recentsHidden: () => delay({ ...hiddenRecents }),
  recentHide: async (key) => {
    hiddenRecents[key] = new Date().toISOString();
    changed();
  },
  workItemPullRequests: (wid) => delay(state.workItems.filter((w) => w.kind === "pr" && (w.id === wid || data.prOf[w.id] === wid))),
  workItemChecks: (wid) => delay(data.checks[wid] ?? []),
  workItemCreateWorktree: async (req) => {
    const item = need(state.workItems.find((w) => w.id === req.work_item_id), `work item ${req.work_item_id}`);
    const existing = state.workspaces.find((w) => w.work_item_id === item.id && w.kind === "worktree");
    if (existing) return structuredClone(existing);
    const ws = { id: id("ws"), kind: "worktree" as const, path: `~/.cockpit/worktrees/${item.id}`, repo: item.repo, branch: req.branch ?? `cockpit/${item.number ?? item.id}`, work_item_id: item.id, created_at: nowIso() };
    state.workspaces.push(ws);
    changed();
    return structuredClone(ws);
  },
  githubSync: async () => {
    await delay(null, 500);
    repos = repos.map((r) => ({ ...r, last_synced_at: nowIso(), last_ok_at: nowIso(), last_error: null }));
    return { repos: repos.length, requests: 6, not_modified: 5, within_poll_interval: 0, work_items: state.workItems.filter((w) => w.source === "github").length, new_events: 0, ignored_own: 0, errors: [] };
  },
  workspacesList: (itemId) => delay(state.workspaces.filter((w) => !itemId || w.work_item_id === itemId)),
  workspaceCreate: async (req) => {
    const ws = { id: id("ws"), kind: "worktree" as const, path: `~/.cockpit/worktrees/${req.branch ?? req.work_item_id}`, repo: null, branch: req.branch, work_item_id: req.work_item_id, created_at: nowIso() };
    state.workspaces.push(ws);
    changed();
    return structuredClone(ws);
  },
  workspaceRemove: async (idOrPath) => {
    const ws = need(state.workspaces.find((w) => w.id === idOrPath || w.path === idOrPath), `workspace ${idOrPath}`);
    state.workspaces = state.workspaces.filter((w) => w !== ws);
    changed();
    return structuredClone(ws);
  },

  runsRecent: (limit) => delay(state.runs.slice(0, limit ?? 20)),
  projectRuns: (workItemId, limit) => delay(state.runs.filter((r) => r.work_item_id === workItemId && r.status !== "skipped").slice(0, limit ?? 20)),
  automationsList: () => delay(state.automations),
  automationEnable: (name, on, options) => {
    const a = need(state.automations.find((x) => x.name === name), `automation ${name}`);
    Object.assign(a, { enabled: on, installed: true });
    if (a.workflow) {
      a.workflow.enabled = on;
      if (options?.repos && a.workflow.trigger.type === "github") a.workflow.trigger.repos = options.repos;
      if (options?.folder) a.workflow.folder = options.folder;
    }
    a.state ??= { name, next_run: null, event_cursor: 0, trigger_sig: null, running_run_id: null, consecutive_failures: 0, paused_reason: null };
    if (on) Object.assign(a.state, { paused_reason: null, consecutive_failures: 0 });
    changed();
    return delay(state.automations);
  },
  automationResume: (name) => {
    const a = need(state.automations.find((x) => x.name === name), `automation ${name}`);
    if (a.state) Object.assign(a.state, { paused_reason: null, consecutive_failures: 0 });
    changed();
    return delay(state.automations);
  },
  automationPropose: (description) => delay({ inbox_item_id: id("in"), name: "new-automation", yaml: "", summary: description, cost_usd: 0.02 }),
  workflowsList: () => delay(state.workflows),
  workflowsValidate: () => delay(state.workflows.map((e) => ({ ...e, last_run: null }))),
  workflowRuns: (name) => delay(state.runs.filter((r) => r.workflow === name)),
  workflowRun: (name, _workItemId) => {
    const entry = need(state.automations.find((e) => e.name === name), `workflow ${name}`);
    const r: WorkflowRun = { id: id("r"), workflow: name, reason: { type: "manual" }, status: "running", pid: null, session_id: null, event_id: null, cwd: null, output_tail: "", error: null, started_at: nowIso(), finished_at: null, scope_key: "", work_item_id: null, outcome: null, summary: null, cost_usd: 0, turns: 0, inbox_item_id: null, stage: null, published: null };
    state.runs.unshift(r);
    entry.last_run = r;
    if (entry.state) entry.state.running_run_id = r.id;
    changed();
    // Like the backend: resolves when the run has finished.
    return new Promise((resolve) =>
      setTimeout(() => {
        Object.assign(r, { status: "succeeded", outcome: "done", summary: "Mock run finished", finished_at: nowIso(), output_tail: "Mock run finished" });
        if (entry.state) entry.state.running_run_id = null;
        changed();
        resolve(structuredClone(r));
      }, 2500),
    );
  },

  learnList: () => delay(state.learnings),
  learnApply: async (cid) => {
    const c = need(state.learnings.waiting.find((x) => x.id === cid), `proposal ${cid}`);
    state.learnings.waiting = state.learnings.waiting.filter((x) => x !== c);
    state.learnings.applied.unshift({ ...c, error: null, at: nowIso() });
    changed();
  },
  learnDismiss: async (cid) => {
    need(state.learnings.waiting.find((x) => x.id === cid), `proposal ${cid}`);
    state.learnings.waiting = state.learnings.waiting.filter((x) => x.id !== cid);
    changed();
  },
  learnUndo: async (cid) => {
    need(state.learnings.applied.find((x) => x.id === cid), `proposal ${cid}`);
    state.learnings.applied = state.learnings.applied.filter((x) => x.id !== cid);
    changed();
  },

  skillsReport: () =>
    delay({
      ...data.skillsReport,
      skills: data.skillsReport.skills.map((s) => {
        const signals = state.invocations.filter((i) => i.skill === s.skill).flatMap((i) => i.signals);
        return { ...s, thumbs_up: s.thumbs_up + signals.filter((k) => k === "rating_up").length, thumbs_down: s.thumbs_down + signals.filter((k) => k === "rating_down").length };
      }),
    }),
  skillsInvocations: (skill, limit = 20) => delay(state.invocations.filter((i) => !skill || i.skill === skill).sort((a, b) => b.started_at.localeCompare(a.started_at)).slice(0, limit)),
  skillsRate: async (invocationId, rating) => {
    const inv = need(state.invocations.find((i) => i.id === invocationId), `invocation ${invocationId}`);
    inv.signals = [...inv.signals.filter((k) => k !== "rating_up" && k !== "rating_down"), rating === "up" ? "rating_up" : "rating_down"];
    changed();
  },

  bragEntries: (status) => delay(state.brag.filter((e) => !status || e.status === status).sort((a, b) => a.date.localeCompare(b.date))),
  bragSetStatus: async (bid, status) => {
    Object.assign(brag(bid), { status, updated_at: nowIso() });
    changed();
  },
  bragEdit: async (bid, edit) => {
    if (edit.title !== undefined && !edit.title.trim()) throw new Error("an entry needs a title");
    const entry = Object.assign(brag(bid), edit, { updated_at: nowIso() });
    changed();
    return structuredClone(entry);
  },
  bragAdd: async (add) => {
    if (!add.title.trim()) throw new Error("an entry needs a title");
    const entry: BragEntry = {
      id: id("br"), source_ref: `manual:${id("m")}`, source: "manual", date: add.date ?? nowIso().slice(0, 10), title: add.title, problem: add.problem ?? "", action: add.action ?? "", result: add.result ?? "",
      links: add.links ?? [], tags: add.tags ?? [], repo: add.repo ?? null, confidence: 1, credited: "own", status: "approved", session_id: null, created_at: nowIso(), updated_at: nowIso(),
    };
    state.brag.push(entry);
    changed();
    return structuredClone(entry);
  },
  // A stand-in for the real week (Monday to Sunday): the last seven days.
  bragDigestWeek: () => {
    const from = new Date(Date.now() - 6 * 86_400_000).toISOString().slice(0, 10);
    return delay({ from, to: nowIso().slice(0, 10), entries: state.brag.filter((e) => e.status === "approved" && e.date >= from).sort((a, b) => a.date.localeCompare(b.date)) });
  },
  bragExport: (period) => delay(bragDocument(period)),

  artifactsList: (subject) =>
    delay(
      state.artifacts.filter(
        (a) => (!subject.session_id && !subject.work_item_id) || (subject.session_id && a.session_id === subject.session_id) || (subject.work_item_id && (a.work_item_id === subject.work_item_id || state.sessions.some((x) => x.id === a.session_id && x.work_item_id === subject.work_item_id))),
      ).concat(subject.work_item_id ? wikiArtifacts(subject.work_item_id) : []),
    ),
  artifactRead: async (aid) => {
    const page = wikiArtifactBody(aid);
    if (page) return delay({ artifact: wikiArtifacts("wi-431").find((a) => a.id === aid)!, content: page.markdown });
    return delay({ artifact: artifactOf(aid), content: bodies[aid] ?? "" });
  },
  noteCreate: async (note) => {
    if (!note.title.trim()) throw new Error("a note needs a title");
    const project = note.work_item_id ?? state.sessions.find((x) => x.id === note.session_id)?.work_item_id ?? null;
    const artifact: Artifact = { id: id("ar"), work_item_id: project, session_id: note.session_id, title: note.title.trim(), kind: "markdown", path: `~/.cockpit/notes/${id("note")}.md`, origin: "user", created_at: nowIso(), updated_at: nowIso() };
    state.artifacts.unshift(artifact);
    bodies[artifact.id] = note.markdown;
    changed();
    return structuredClone(artifact);
  },
  artifactUpdate: async (aid, patch) => {
    const artifact = artifactOf(aid);
    if (patch.title !== undefined && !patch.title.trim()) throw new Error("an artifact needs a title");
    if (patch.title !== undefined) artifact.title = patch.title.trim();
    if (patch.markdown !== undefined) bodies[aid] = patch.markdown;
    artifact.updated_at = nowIso();
    changed();
    return structuredClone(artifact);
  },
  artifactSetProject: async (aid, wid) => {
    const artifact = Object.assign(artifactOf(aid), { work_item_id: wid, updated_at: nowIso() });
    changed();
    return structuredClone(artifact);
  },
  artifactDelete: async (aid) => {
    artifactOf(aid);
    state.artifacts = state.artifacts.filter((a) => a.id !== aid);
    delete bodies[aid];
    changed();
  },

  // ── reviews, wiki (src/rrw/mock.ts) ──
  ...rrwMock,
};

// A session started from a profile remembers it (./agents.ts keeps the record).
const startWithoutProfile = mock.sessionStart;
mock.sessionStart = async (request) => {
  const session = await startWithoutProfile(request);
  agentsMock.noteStart(session, request);
  return session;
};
