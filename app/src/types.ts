// Every shape that crosses the backend boundary, in one file.
// Part 1 mirrors Rust structs that exist today (crates/core, app/src-tauri/src/types.rs).
// Part 2 is ASSUMED: the shapes the mocks use until learn/insight/agents/ops land.
// app/WIRING.md lists each assumed shape next to the function that returns it.
import type { ModelChoice } from "./agentsApi";

// ───────── Part 1: mirrors of Rust (do not drift) ─────────

// cockpit_core::types (text_enum!, snake_case)
export type Harness = "claude_code" | "opencode" | "codex";
export type SessionOrigin = "app" | "terminal" | "workflow";
/** `background`: the turn ended but subagents or background tasks it started still run (`Session.background_tasks`). */
export type SessionState = "working" | "waiting" | "background" | "idle" | "done" | "failed";
/** Why a session stopped on its own. `app_stopped`: the app quit or crashed while it worked. */
export type StopCause = "user_interrupt" | "turn_failed" | "rate_limited" | "process_lost" | "app_stopped";
export type WorkItemSource = "github" | "manual";
export type WorkspaceKind = "worktree" | "folder" | "none";
export type InboxKind = "question" | "permission" | "decision" | "learning" | "notice" | "digest";
export type InboxState = "open" | "answered" | "dismissed";

// app/src-tauri/src/types.rs DbChanged: the tables whose rows changed (topics of cockpit_core::changes are table names).
export interface DbChanged {
  topics: string[];
}
/** The tables views declare they read (useQuery), so a change to any other table does not reload them. */
export type Topic = "sessions" | "work_items" | "inbox_items" | "github_events" | "pr_checks" | "workspaces" | "project_resources" | "session_pr_links" | "session_tickets" | "github_repos" | "worktree_setups" | "connector_names" | "connector_policy" | "connector_calls" | "kv";

// cockpit_core::remedy
/** What the user can do about a failure (`Remedy`); `lib/remedy.ts` turns it into a button. */
export type Remedy = { action: "link_repository"; repo: string } | { action: "pause_connector"; name: string } | { action: "sign_in_connector"; name: string } | { action: "open_connectors" } | { action: "retry_setup"; workspace_id: string };
/** A failure that did not stop the work it happened in, with its remedy. */
export interface Problem {
  message: string;
  remedy: Remedy | null;
}

// cockpit_core::attention
export type AttentionKind = "question" | "permission" | "decision" | "waiting" | "agent_notice" | "session_stopped" | "checks_failed" | "changes_requested" | "open_threads" | "new_activity" | "automation_failed" | "sync_failed" | "connector_unhealthy" | "problem" | "command_held";
/** `blocking`: an agent waits for the user, and keeps needing them until answered. Only `info` gets no banner. */
export type Severity = "info" | "warning" | "error" | "blocking";
/** Which news gets a macOS banner. `needs_me`: only `blocking` items. `everything` (the default): all but `info`. The Dock badge counts at every level. */
export type NotificationLevel = "off" | "needs_me" | "everything";
export type SettingsSection = "repositories" | "connectors";
/** The place an item belongs to: opening it marks the item seen. `app`: the feed itself (Home). */
export type Subject = { kind: "session"; id: string } | { kind: "project"; id: string } | { kind: "automation"; name: string } | { kind: "settings"; section: SettingsSection } | { kind: "app" };
/** One thing in the "needs attention" feed (`attentionList`). */
export interface AttentionItem {
  /** Stable for the same fact; a recurring one keeps its key and moves `created_at`. */
  key: string;
  kind: AttentionKind;
  subject: Subject;
  title: string;
  reason: string;
  severity: Severity;
  created_at: string;
  /** When its place was opened after it happened; null: not seen yet. */
  seen_at: string | null;
  /** Counts toward the Home dot and the Dock badge: unseen, or blocking until resolved. */
  needs_you: boolean;
  /** `kind` is a chat asking for the user; only these fill "Needs you" and the Dock badge (`AttentionKind::from_chat`). */
  from_chat: boolean;
  /** The inbox item to answer, for the inbox's kinds. */
  inbox_item_id: string | null;
  remedy: Remedy | null;
}

// cockpit_core::lifecycle::StopRecord
export interface SessionStop {
  cause: StopCause;
  detail: string | null;
  stopped_at: string;
  /** When the app resumes it on its own; null: no retry pending. */
  retry_at: string | null;
  /** When the agent was told about the stop (its next turn carried the note). */
  acknowledged_at: string | null;
}

// cockpit_core::lifecycle::RunningCall
/** The tool call a session's turn waits on: the main thread's oldest foreground call still running. */
export interface RunningCall {
  tool_use_id: string;
  tool: string;
  /** The call's input in one line (the command, the file, the query). */
  summary: string;
  started_at: string;
}

// cockpit_core::lifecycle::RunningTask
export interface RunningTask {
  task_id: string;
  description: string;
  /** local_agent | local_bash | local_workflow | ... as Claude Code names it. */
  task_type: string | null;
  parent_task_id: string | null;
  started_at: string;
}

// cockpit_core::sessions::Session
export interface Session {
  id: string;
  harness: Harness;
  origin: SessionOrigin;
  state: SessionState;
  cwd: string | null;
  repo: string | null;
  branch: string | null;
  title: string | null;
  model: string | null;
  transcript_path: string | null;
  work_item_id: string | null;
  workspace_id: string | null;
  summary: string | null;
  started_at: string;
  updated_at: string;
  ended_at: string | null;
  /** Something changed since the user last opened it: a turn finished, failed or blocked, or an artifact arrived. */
  changed_since_seen: boolean;
  /** How it last stopped on its own, and the retry pending; null on a session that never did. */
  stop: SessionStop | null;
  /** The subagents and background tasks it started that still run; non-empty while `state` is `background`. */
  background_tasks: RunningTask[];
  /** The tool call its turn waits on, once it has run a few seconds; null when none does. */
  running_call: RunningCall | null;
  /** The session this one was started from (a fork, a child). The list pane nests it under that row. */
  parent_session_id: string | null;
  /** What started it; null: unknown (a session recorded before the app kept it). */
  started_by: StartedBy | null;
  /** The app closed its process to save memory; non-null only while it is closed, cleared once it works again. */
  sleep: SessionSleep | null;
  /** When the user last sent it a message; null: never, or before the app kept it. */
  user_sent_at: string | null;
  /** Non-null while archived (the Archive view). */
  archive: SessionArchive | null;
  /** When the user last brought it back from the Archive; the chat tidy sweep counts that as the user touching it. */
  restored_at: string | null;
}

/** Who archived a session (cockpit_core::types::ArchivedBy). rule: the chat tidy sweep, undone when the user writes to it or a linked PR reopens. */
export type ArchivedBy = "user" | "rule";
/** Why a rule archived a session (cockpit_core::types::ArchiveReason). merged_untouched: its PRs are done, one merged, and the user never wrote to it; finished_stale: it finished and went quiet for the set days. */
export type ArchiveReason = "merged_untouched" | "finished_stale";
/** cockpit_core::sessions::SessionArchive. `reason` is set when `by` is "rule". */
export interface SessionArchive {
  at: string;
  by: ArchivedBy;
  reason: ArchiveReason | null;
}

/**
 * What started a session (cockpit_core::types::StartedBy). user: the user's composer in the app; project: a project's
 * Start / intent (WorkItemService::start); cli: `cockpit sessions start`; child: another session's spawn_session (the
 * parent is `parent_session_id`); fork: the user forked a session; automation: a workflow run; terminal: a Claude Code
 * session the user started in a terminal, adopted from its hooks.
 */
export type StartedBy = "user" | "project" | "cli" | "child" | "fork" | "automation" | "terminal";
/** Why the app closed a session's process. idle: it rested past the idle-close setting; cap: more sessions were live than the cap allows. */
export type SleepCause = "idle" | "cap";
/** The app closed the session's process to save memory (cockpit_core::lifecycle::SleepRecord). It reopens when the user sends. */
export interface SessionSleep {
  cause: SleepCause;
  /** RFC3339. */
  since: string;
}

// cockpit_core::inbox::InboxItem
export interface InboxItem {
  id: string;
  kind: InboxKind;
  state: InboxState;
  session_id: string | null;
  work_item_id: string | null;
  title: string;
  body: string;
  payload: InboxPayload;
  answer: InboxAnswer | null;
  notified_at: string | null;
  created_at: string;
  answered_at: string | null;
}

// cockpit_app::types
/** What the app and the processes it started use right now, in MB (`memory_usage`). */
export interface MemoryUsage {
  app_mb: number;
  /** WebKit's helper processes for the window. */
  webview_mb: number;
  sidecar_mb: number;
  /** `claude` processes and the MCP servers they run. */
  agents_mb: number;
  agent_processes: number;
  terminals_mb: number;
  total_mb: number;
  /** Sessions with a Claude Code process right now; null while none has been started. */
  live_sessions: number | null;
  /** The cap on those; 0 = none. */
  max_live: number;
}

export interface AppInfo {
  version: string;
  cockpit_home: string;
  db_path: string;
}
export type PermissionMode = "default" | "accept_edits" | "plan" | "bypass_permissions" | "dont_ask" | "auto"; // cockpit_agents::types
export interface StartSessionRequest {
  harness: Harness;
  cwd: string | null; // null = a scratch folder under the cockpit home
  prompt: string;
  model: string | null;
  permission_mode: PermissionMode | null;
  /** The project. Without `cwd` the session starts where the project works (its primary worktree, created if missing, or its primary folder). */
  work_item_id: string | null;
  workspace_id: string | null;
  /** More folders the agent may work in. A project's other worktrees and folders are added by the backend. */
  additional_dirs?: string[];
  /** Images and PDFs sent with the first prompt (Claude Code). */
  attachments?: import("./liveTypes").Attachment[];
  /** The agent profile to start from (`Profile.id`). A `model` or `permission_mode` named here wins over the profile's. */
  profile_id?: string | null;
  /** Connectors left out of this session only. Their processes are not started. */
  connectors_off?: string[];
  /** "scratch": "No folder" picked on purpose (a fresh scratch folder, also in a project; no `cwd`). Default "auto". */
  folder?: FolderChoice;
}
/** What the composer's folder chip says: "auto" = `cwd` if given, else where the project works, else scratch. */
export type FolderChoice = "auto" | "scratch";
/** What a new session of a harness starts with when neither the composer nor its profile chose (cockpit_agents::launch::LaunchDefaults). */
export interface LaunchDefaults {
  model: string | null;
  permission_mode: PermissionMode | null;
}

// ───────── Part 2: assumed shapes (mock-backed) ─────────

// inbox_items.payload / .answer are free JSON in core. These are the keys the UI reads
// and writes; every key is optional so an unknown payload still renders title + body.
export interface InboxPayload {
  source?: "adapter" | "hook" | "mcp"; // who created the item (agents crate)
  /** permission/question: false when no agent is waiting on the answer (a terminal session without a waiting hook). */
  answerable?: boolean;
  tool_name?: string; // permission
  input?: unknown; // permission: tool input
  can_always_allow?: boolean; // permission: an "always allow" reply is meaningful
  questions?: Question[]; // question (agents: AskUserQuestion / OpenCode forms)
  options?: string[]; // decision (MCP request_decision)
  level?: string; // notice
  notification_type?: string; // notice from a harness hook: the session is waiting for the user (idle_prompt, agent_needs_input, …)
  tool?: string; // decision from an MCP tool: "spawn_session" asks to start a child session
  images?: string[]; // spawn_session: images sent with the child's first prompt (only Claude Code takes them)
  parent_harness?: Harness; // spawn_session: what "Like the parent" runs on
  profile?: string | null; // spawn_session: the agent profile the child runs as
  harness?: Harness; // spawn_session: the harness it runs on
  model?: string | null; // spawn_session: the model it runs (null: the harness default)
  model_choice?: ModelChoice; // spawn_session: who chose that model (routed: near the usage limit)
}
// cockpit_agents::types::Question
export interface QuestionOption {
  label: string;
  description: string | null;
  value: unknown;
}
export interface Question {
  key: string; // answers are reported under this key
  question: string;
  header: string | null;
  options: QuestionOption[];
  multi_select: boolean;
  allow_custom: boolean; // free text is accepted
  value_type: string;
  required: boolean;
}
/** cockpit_agents::types::Reply: what a permission or question item is answered with. */
export type Reply =
  | {
      type: "allow";
      always?: boolean;
      /** allow every similar call for the rest of this session */ session?: boolean;
      /** the permission mode to continue in; approving a plan with accept_edits | auto | default picks what happens next */ mode?: PermissionMode;
      /** which of the payload's `suggestions` to save, by index; without it `always` saves them all */ suggestions?: number[];
    }
  | { type: "deny"; message?: string }
  | { type: "answers"; answers: Record<string, string | string[]> };
/** decision: the MCP tool hands the JSON to the agent as is. */
export interface DecisionAnswer {
  choice: string;
  /** spawn_session, approved: the agent and/or model the user picked on the card instead of what was asked for. */
  run_as?: RunAs;
}
/** Another agent (a profile, or like the parent), and/or another model on a harness. */
export type RunAs = ({ profile_id: string } | { like_parent: true } | { profile_id?: undefined; like_parent?: undefined }) & { harness?: Harness; model?: string };
export type InboxAnswer = Reply | DecisionAnswer;


// cockpit_ops::work_items::WorkItem, cockpit_ops::workspaces::Workspace (serde shapes, do not drift)
export type WorkItemKind = "issue" | "pr";
/** cockpit_ops::work_items::Mergeable */
export type Mergeable = "mergeable" | "conflicting" | "unknown";
/** cockpit_ops::work_items::MergeState (GitHub's mergeStateStatus) */
export type MergeState = "behind" | "blocked" | "clean" | "dirty" | "draft" | "has_hooks" | "unknown" | "unstable";
/** The project's own state: open, or done (`done`: the user said so; `merged` / `closed`: every pull request and issue in it is). */
export type WorkItemStatus = "open" | "closed" | "merged" | "done";
/** What GitHub says about one issue or pull request. */
export type UpstreamState = "open" | "closed" | "merged";
/** Why an issue or pull request is tracked. `review`: the user's review was requested. `linked`: attached by URL. */
export type WorkItemRole = "author" | "assignee" | "review" | "linked";
/** A project. A GitHub issue or pull request is one too, unless it is attached to another (`parent_id`). */
export interface WorkItem {
  id: string;
  source: WorkItemSource;
  kind: WorkItemKind | null;
  title: string;
  url: string | null;
  repo: string | null;
  number: number | null;
  status: WorkItemStatus;
  created_at: string;
  updated_at: string;
  /** The user's own note on the project. */
  description: string;
  pinned_at: string | null;
  upstream_state: UpstreamState | null;
  role: WorkItemRole | null;
  author: string | null;
  /** The ticket text from GitHub. */
  body: string | null;
  head_ref: string | null; // a pull request's head branch
  head_sha: string | null;
  base_ref: string | null;
  review_decision: string | null; // approved | changes_requested | review_required
  unresolved_threads: number | null; // null = not known
  /** Failed check runs on its own head commit (a pull request; 0 otherwise). */
  checks_failed: number;
  /** A pull request opened as a draft (synced from GitHub's `isDraft`). */
  is_draft: boolean;
  /** GitHub's `mergeable`; null when not known. */
  mergeable: Mergeable | null;
  /** GitHub's `mergeStateStatus`: `behind` needs its base merged in, `dirty` has conflicts, `blocked` waits on required reviews or checks; null when not known. */
  merge_state: MergeState | null;
  /** Its last real activity: its own update, its members' check runs and GitHub events (cockpit_ops WorkItem::activity_at). */
  activity_at: string;
  /** No activity for 30 days: Home folds it under "Older". */
  stale: boolean;
  seen_at: string | null;
  /** The project this issue or pull request is attached to: it is shown inside that project, not as a card. */
  parent_id: string | null;
  /** A failed check, an open review thread, requested changes, or something said since the user last looked. */
  needs_attention: boolean;
  /** Anything happened on its issues and pull requests since the user last opened the project. */
  changed_since_seen: boolean;
}
/** `work_items::Project` in the UI's words. */
export type Project = WorkItem;
// cockpit_ops::work_items::CheckOutcome
export type CheckOutcome = "passed" | "failed" | "cancelled" | "skipped" | "neutral" | "stale" | "running" | "unrecognized";
// cockpit_ops::work_items::Check (a check run or a commit status): one check run on a pull request's head commit (running ones included)
export interface Check {
  work_item_id: string; // the pull request (a project can hold several)
  number: number | null;
  name: string;
  status: string; // queued | in_progress | completed
  conclusion: string; // GitHub's once completed: success, failure, cancelled, skipped, ...; "" while running
  outcome: CheckOutcome; // decided by the backend from status + conclusion; only "passed" is a pass
  failed: boolean; // outcome is "failed"
  url: string | null;
  completed_at: string | null;
}

// cockpit_ops::work_items (projects)
/** `url`, `github` and `linear` are the project's connected sources; the rest are where it works. */
export type ResourceKind = "folder" | "file" | "url" | "github" | "repo" | "linear";
export interface LinkedItem {
  id: string;
  kind: WorkItemKind | null;
  repo: string | null;
  number: number | null;
  title: string;
  upstream_state: UpstreamState | null;
  head_ref: string | null;
  review_decision: string | null;
  unresolved_threads: number | null;
  checks_total: number;
  checks_failed: number;
  checks_passed: number;
  checks_running: number;
  merge_state: MergeState | null; // GitHub's mergeStateStatus; null when not known
}
export interface ProjectResource {
  id: string; // `self:<work item id>` for the project's own issue or pull request (cannot be removed)
  work_item_id: string;
  kind: ResourceKind;
  value: string; // absolute path, URL, or issue / pull request URL
  label: string | null;
  is_primary: boolean; // folder or repo: where new sessions start
  created_at: string;
  item: LinkedItem | null; // github: the linked issue or pull request and its state
  state?: string | null; // linear: the issue's state as last read ("In Progress"); null until read
}
export interface ProjectPatch {
  title?: string;
  description?: string;
  pinned?: boolean;
  done?: boolean; // true marks done, false reopens
}
export interface NewProject {
  title: string; // may be empty with github_url: GitHub's title is used
  folder?: string | null;
  github_url?: string | null;
  description?: string | null;
}
export interface SessionPlace {
  cwd: string | null; // the primary repo's worktree, else the primary folder; null = a scratch folder
  workspace_id: string | null;
  repo: string | null;
  branch: string | null;
  additional_dirs: string[];
  warnings: Problem[]; // the repos of the project that could not be used, why, and what to do
}
/** A folder a session can run in or open a terminal in (cockpit_ops::places::Place): an app-known folder or a worktree git lists. */
export interface Place {
  path: string;
  repo: string | null; // null: not in a git repo
  branch: string | null; // null outside git or on a detached HEAD
  label: string; // "name · branch", or the folder's name
  workspace_id: string | null; // the app's worktree row, when it has one
  is_cwd: boolean; // the session's own folder (never for a project's places)
  kind: PlaceKind;
  /** The session's pull request checked out here; only `sessionTerminalPlaces` fills it. */
  pull_request: PlacePullRequest | null;
}
/** `folder`: one the app knows for it, not a main checkout; `clone`: a repo's main checkout; `worktree`: another worktree git lists for one of its repos. */
export type PlaceKind = "folder" | "clone" | "worktree";
export interface PlacePullRequest {
  id: string; // the tracked work item
  number: number;
}

/** What starting work asks the agent to do. Picks the prompt, built from the item's own data. */
export type WorkIntent = "explain" | "review" | "fix_checks" | "address_review" | "resolve_conflicts";

/** The pull requests of one session, by id, own folder's first (cockpit_ops::places::SessionPullRequests). */
export interface SessionPullRequests {
  session_id: string;
  pull_request_ids: string[];
  /** The branch of the session's own folder when git says it is not the repo's default branch (`origin/HEAD`). */
  feature_branch: string | null;
}
// cockpit_ops::work_graph
/** What a row of Home is: a project (manual, or an issue or pull request that is its own) or a chat with no project. */
export type RowKind = "item" | "session";
/** Which rule gave a pull request or issue its home, first that applies (`HomeRule`). */
export type HomeRule = "member" | "session_link" | "own_place" | "stack" | "itself";
/** A row of Home, keyed as `buildEntries` keys it: `${kind}:${id}`. */
export interface RowKey {
  kind: RowKind;
  id: string;
}
/** Where a tracked pull request or issue shows: its one home row, and the other chats that acted on it. */
export interface ItemHome {
  work_item_id: string;
  home: RowKey;
  rule: HomeRule;
  /** Chats with another home that acted on it, first to act first: shown on its row as "also touched", never merged. */
  also_touched: string[];
}
/** A Linear ticket shown on a row: a project's source, or one found for a chat outside projects. */
export interface RowTicket {
  row: RowKey;
  identifier: string | null;
  url: string;
  title: string;
  state: string | null;
}
/** Everything Home groups by (`work_rows`). */
export interface WorkRows {
  homes: ItemHome[];
  tickets: RowTicket[];
}

/** A Linear ticket of a chat outside projects, named by it or by the branches of its pull requests (cockpit_ops::project_sources::SessionTicket). */
export interface SessionTicket {
  session_id: string;
  /** `ENG-123`. */
  identifier: string;
  url: string;
  title: string;
  /** As Linear names it: `In Progress`, ... */
  state: string | null;
}

export interface StartedWork {
  work_item: WorkItem;
  session_id: string;
  workspaces: Workspace[]; // one worktree per repo of the project
  place: SessionPlace;
  created_session: boolean; // false: the project already had a session, which is the one returned
  intent: WorkIntent;
  prompted: boolean; // false only when an existing session was returned and nothing was sent to it
}
export interface Cleanup {
  removed: Workspace[];
  kept: { workspace: Workspace; reason: string }[];
}

// cockpit_ops::repos
export interface LinkedRepo {
  repo: string; // owner/name
  path: string | null; // the local clone; null for a repo config.toml lists without one
  added_at: string | null;
  last_synced_at: string | null;
  last_ok_at: string | null;
  last_error: string | null;
  open_items: number;
}
export interface GithubStatus {
  repos: LinkedRepo[];
  login: string | null;
  last_synced_at: string | null;
  last_error: string | null; // a failure that stopped the whole sync (gh missing, not logged in, bad config.toml)
}

// cockpit_ops::repo_setup
/** `run`: the app runs it in each new worktree of the repo. `tell`: a session in the repo is told it at start. */
export type SetupStepKind = "run" | "tell";
export type SetupState = "pending" | "running" | "ok" | "failed" | "partial";
export interface SetupStep {
  kind: SetupStepKind;
  text: string; // run: a shell command; tell: a line for the agent
}
export interface RepoSetup {
  repo: string; // as Workspace.repo names it: owner/name, else the clone's folder name
  steps: SetupStep[];
}
/** The run of a recipe's `run` steps in one worktree the app made. */
export interface WorktreeSetup {
  workspace_id: string;
  repo: string;
  path: string;
  work_item_id: string | null;
  state: SetupState;
  output: string; // the tail of what the steps printed
  queued_at: string;
  started_at: string | null;
  finished_at: string | null;
}

// cockpit_core::nav::NavTarget: where the UI goes for a search hit or a catch-up entry
export type NavTarget =
  | { type: "project"; work_item_id: string }
  | { type: "session"; session_id: string; work_item_id: string | null }
  | { type: "artifact"; artifact_id: string; work_item_id: string | null; session_id: string | null }
  | { type: "inbox"; inbox_item_id: string; session_id: string | null; work_item_id: string | null }
  | { type: "workflow_run"; workflow: string; run_id: string }
  | { type: "learnings" }
  | { type: "url"; url: string; work_item_id: string | null };

// cockpit_core::search
export type SearchKind = "project" | "session" | "artifact" | "resource"; // artifact: agent artifacts and the user's notes
export interface SearchHit {
  kind: SearchKind;
  id: string;
  title: string;
  snippet: string | null;
  field: string; // what matched: title, description, body, first prompt, ...
  archived: boolean;
  updated_at: string | null;
  target: NavTarget;
}

// cockpit_agents::claude::owner::SessionOwner
export interface SessionOwner {
  owner: "app" | "terminal" | "none"; // terminal: a `claude` process in a terminal has it open
  pid: number | null;
}
export interface Workspace {
  id: string;
  kind: WorkspaceKind;
  path: string | null;
  repo: string | null;
  branch: string | null;
  work_item_id: string | null;
  created_at: string;
}
/** "wiki": a page of the project's generated wiki (see rrw/types.ts). */
export type ArtifactKind = "markdown" | "mermaid" | "wiki";
export type ArtifactOrigin = "agent" | "user";
// cockpit_core::artifacts::Artifact: an agent's artifact or a note the user wrote
export interface Artifact {
  id: string;
  work_item_id: string | null;
  session_id: string | null;
  title: string;
  kind: ArtifactKind;
  path: string; // under the cockpit home, never in a worktree
  origin: ArtifactOrigin;
  created_at: string;
  updated_at: string;
}
export interface NewNote {
  title: string;
  markdown: string;
  work_item_id: string | null;
  session_id: string | null; // the session it was kept from (a selected assistant message, say)
}
export interface ArtifactContent {
  artifact: Artifact;
  content: string; // markdown (may contain ```mermaid fences) or raw mermaid
}
// cockpit_ops::github::SyncReport
export interface SyncReport {
  repos: number; // repos synced; 0 with no errors = no repository is linked
  requests: number; // reached GitHub
  not_modified: number; // of those, answered 304
  within_poll_interval: number; // served from the cache without a request
  work_items: number;
  new_events: number;
  ignored_own: number; // dropped by the loop guard
  pr_state_changes: number; // pull requests that opened, merged, closed or reopened: what chat tidy reads
  errors: string[]; // repos whose sync failed, as `owner/name: why`
}

// transcripts (cockpit_agents::types::{Message, Block})
export type MessageRole = "user" | "assistant" | "system";
export type Block =
  | { type: "text"; text: string }
  | { type: "thinking"; text: string }
  | { type: "tool_call"; id: string; name: string; input_summary: string; input: unknown }
  | { type: "tool_result"; tool_call_id: string; text: string; is_error: boolean; /** the tool's structured output: an edit's patch, the todo list */ detail?: import("./liveTypes").ToolDetail }
  /** A Stop hook refused to let the agent end its turn (a system message); `reason` is the feedback the agent got. */
  | { type: "stop_hook_block"; command: string; reason: string };
export interface Message {
  id: string | null;
  session_id: string;
  role: MessageRole;
  blocks: Block[];
  timestamp: string | null;
}
// cockpit_app::ops request shapes (app/src-tauri/src/ops.rs)
export interface PromoteRequest {
  session_id: string;
  title: string; // the new project's name; ignored with work_item_id
  work_item_id?: string | null; // an existing project to put the session in
}
export interface ItemWorktreeRequest {
  work_item_id: string;
  repo_path: string | null; // a path inside the clone; null = the clone config.toml maps the item's repo to
  branch: string | null; // null = a PR's head branch, else a branch named after the item
}
export interface CreateWorktreeRequest {
  repo_path: string;
  work_item_id: string | null;
  branch: string | null;
  base: string | null;
  fetch: boolean;
}

// cockpit_ops::terminals
export interface TerminalInfo {
  id: string;
  cwd: string;
  cmd: string[] | null; // null = the login shell
  cols: number;
  rows: number;
  running: boolean;
  command: string | null; // what "Run…" typed into it; null for a plain shell
}
/** Where a suggested command comes from: a package.json script, or a Makefile target. */
export type CommandSource = "package_script" | "make_target";
export interface CommandSuggestion {
  command: string; // as typed: "npm run test", "make test-impacted"
  source: CommandSource;
}
/** What "Run…" offers for one place (cockpit_ops::terminals::RepoCommands). */
export interface RepoCommands {
  repo: string; // the memory key: owner/name, or the path outside git
  remembered: string | null;
  suggestions: CommandSuggestion[];
}
/** `TerminalEvent`. Output is raw PTY bytes, batched over ~8 ms; the first one after attaching is the scrollback. */
/** `done` is called once the bytes have been drawn: the backend sends no more than about 1 MB ahead of it (flow control). */
export type TerminalEvent = { type: "output"; bytes: Uint8Array; done: () => void } | { type: "exit"; code: number | null };

// cockpit_ops::scheduler + cockpit_ops::workflows
export type Day = "mon" | "tue" | "wed" | "thu" | "fri" | "sat" | "sun";
export type Missed = "skip" | "run_once" | "run_all";
export type GithubEventKind = "pr_review_comment" | "issue_comment" | "pr_review" | "bot_review" | "ci_completed" | "ci_failed" | "review_requested" | "merged" | "closed" | "reopened" | "pr_opened" | "issue_assigned" | "label_added";
export type WorkflowTrigger =
  | { type: "every"; seconds: number }
  | { type: "at"; hour: number; minute: number; days: Day[] } // local wall-clock time
  | { type: "github"; kinds: GithubEventKind[]; repos: string[]; label: string | null } // repos empty = any; label narrows label_added
  | { type: "manual" }
  // A scheduled check of a connector for new items, one model run each. `scheduled: false` (the default): only
  // checked when asked (`triggerCheck`). When on: every `every_seconds` (default 900, minimum 300).
  | { type: "connector"; connector: string; what: string; matching: string; every_seconds: number; max_new: number; include_existing: boolean; scheduled: boolean };
export type DueReason =
  | { type: "scheduled"; at: string }
  | { type: "github"; event_id: number }
  | { type: "manual" }
  | { type: "connector"; connector: string; item_id: string; title: string; url: string | null };
export type WorkspaceMode = "item_worktree" | "folder" | "none";
export type WorkflowCheckin = "never" | "on_decision" | "before_push" | "always";
export type WorkflowPermissionMode = "auto" | "accept_edits" | "dont_ask" | "plan" | "bypass_permissions";
export type WorkflowStep = { type: "agent"; prompt: string } | { type: "shell"; run: string } | { type: "review"; model: string; validator: string; comment: boolean };
/** How often a schedule rule repeats (RFC 5545 FREQ). */
export type Freq = "daily" | "weekly" | "monthly";
/** An automation's `schedule:` (cockpit_ops::scheduler::Recurrence): an iCalendar RRULE in local time, apart from its trigger. */
export interface Recurrence {
  rrule: string; // normalised: "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO;BYHOUR=9;BYMINUTE=0"
  freq: Freq;
  interval: number;
  by_day: { nth: number | null; day: Day }[]; // nth: 1 = first, -1 = last (monthly rules only)
  by_month_day: number[]; // negative counts from the end
  times: { hour: number; minute: number }[];
  start: string; // YYYY-MM-DD: the first day, and what INTERVAL counts from
  until: string | null; // YYYY-MM-DD
  summary: string; // "Every 2 weeks on Mon at 09:00"
}
/** A built-in preflight: the repo has a local clone, or the run's worktree can be created. */
export type BuiltinCheck = "clone" | "worktree";
/** A cheap check before a run; its failure skips the event without counting toward the auto-pause. */
export type Preflight = { type: "shell"; run: string } | { type: "check"; check: BuiltinCheck };
/** What an agent step does with its prompt: a session of its own, or a message to an existing one. */
export type WorkflowAction = { type: "new_session" } | { type: "project_session" } | { type: "session"; id: string };
/** Why a failed run failed. Only `step` counts toward the auto-pause. */
export type FailureKind = "step" | "rate_limit" | "budget" | "missing_clone" | "workspace";
/** `waiting`: parked on a decision (no process, no lock). `skipped`: a guard stopped it from starting; `error` says why. */
export type RunStatus = "running" | "waiting" | "succeeded" | "failed" | "skipped";
/** What the run says happened; an exit code of 0 is not one of these. */
export type RunOutcome = "done" | "blocked" | "needs_decision" | "nothing_to_do";
/** What an automation may do: run a shell command, read, edit files, or edit and have the app publish. */
export type Autonomy = "shell" | "reads" | "edits" | "publishes";
/** What the app's publish step pushed. */
export interface Published {
  branch: string;
  commit: string;
  pr_url: string | null;
  draft: boolean;
}
export interface WorkflowRun {
  id: string;
  workflow: string;
  reason: DueReason;
  status: RunStatus;
  pid: number | null;
  session_id: string | null;
  event_id: number | null;
  cwd: string | null;
  output_tail: string; // the end of the agent's reply or the command's output
  error: string | null;
  started_at: string;
  finished_at: string | null; // null while running or waiting
  scope_key: string; // the issue or pull request (work item id) the run is about; "" for none
  work_item_id: string | null; // the project the run's session belongs to
  outcome: RunOutcome | null;
  summary: string | null; // one line: what it did
  cost_usd: number;
  turns: number;
  inbox_item_id: string | null; // the decision a waiting run is parked on
  stage: "agent" | "publish" | null;
  published: Published | null;
  failure: FailureKind | null; // why a failed run failed
}
export interface Workflow {
  name: string;
  description: string;
  trigger: WorkflowTrigger;
  missed: Missed;
  agent: Harness;
  model: string | null;
  workspace: WorkspaceMode;
  folder: string | null;
  step: WorkflowStep;
  checkin: WorkflowCheckin;
  permission_mode: WorkflowPermissionMode;
  timeout_seconds: number;
  enabled: boolean;
  edits: boolean; // may change files; false = read-only
  publish: boolean; // the app commits, pushes and opens the pull request afterwards
  verify: string | null; // shell command that must pass for "done" to count
  max_cost: number; // USD per run
  max_runs_per_hour: number;
  pause_after: number; // failures in a row that pause it
  allow: string[];
  projects: string[]; // only these projects (work item ids); empty = any
  schedule: Recurrence | null; // a calendar rule it also runs on
  preflight: Preflight | null;
  action: WorkflowAction;
}
export interface WorkflowState {
  name: string;
  next_run: string | null; // null for github and manual triggers
  event_cursor: number;
  trigger_sig: string | null;
  running_run_id: string | null;
  consecutive_failures: number;
  paused_reason: string | null; // why it paused itself; null = not paused
}
/** One row of the Automations screen (cockpit_ops::workflows::Automation): a library entry, installed or not, or a file of the user's own. */
export interface Automation {
  name: string;
  description: string;
  library: boolean; // ships with the app
  installed: boolean; // has a file in the workflows directory
  enabled: boolean;
  error: string | null; // why the file does not parse
  workflow: Workflow | null;
  autonomy: Autonomy | null;
  state: WorkflowState | null;
  last_run: WorkflowRun | null;
  week: { runs: number; ok: number; cost_usd: number };
  cost: CostSeries; // the last 30 days (the list's sparkline)
  path: string;
}
/** What an automation spent per local day, oldest first (cockpit_ops::workflows::CostSeries). */
export interface CostSeries {
  total_usd: number;
  days: number[]; // 30 entries
}
export type EventSource = "github" | "schedule" | "connector" | "manual";
/** What became of an event: `queued` waits for its item's lock or an agent slot; `dropped` will never run; `expired`: its question went unanswered. */
export type EventOutcome = "fired" | "skipped" | "queued" | "dropped" | "failed" | "expired";
export type EventReason =
  | "paused"
  | "not_in_projects"
  | "hourly_cap"
  | "daily_budget"
  | "preflight"
  | "already_running"
  | "superseded"
  | "missed"
  | "session_busy"
  | "no_session"
  | "no_messenger"
  | "check_failed"
  | "unanswered"
  | "dismissed"
  | FailureKind;
/** One row of an automation's Events tab (cockpit_ops::workflows::AutomationEvent). */
export interface AutomationEvent {
  id: string;
  workflow: string;
  source: EventSource;
  source_key: string; // github:<id>, schedule:<time>, connector:<name>:<item>, manual:<run id>
  title: string;
  outcome: EventOutcome;
  reason: EventReason | null;
  detail: string | null;
  run_id: string | null;
  session_id: string | null; // the session it started or was delivered to
  cost_usd: number;
  occurred_at: string;
  updated_at: string;
}
/** What the switch and the scope chooser may change in the file. Absent or null leaves a key as it is. */
export interface AutomationOptions {
  repos?: string[] | null; // of a GitHub trigger; [] = every linked repository
  projects?: string[] | null; // work item ids; [] = any
  at?: string | null; // "HH:MM" of a clock trigger
  folder?: string | null; // the repository of an automation that runs in one folder
}
/** A definition proposed from a sentence; it exists only after its decision card is answered "Add". */
export interface AutomationProposal {
  inbox_item_id: string;
  name: string;
  yaml: string;
  summary: string;
  cost_usd: number;
}
/** One file in the workflows directory: the parsed workflow, or why it is invalid (cockpit_app::ops::WorkflowEntry). */
export interface WorkflowEntry {
  path: string;
  workflow: Workflow | null;
  error: string | null;
  state: WorkflowState | null; // null until the first scheduler tick saw the workflow
  last_run: WorkflowRun | null; // always null from workflowsValidate
}

// learn: cockpit_learn::types (serde shapes, do not drift)
export type LearnOp = "add" | "edit" | "merge" | "delete";
export type LearnTier = "delta" | "structural";
export type RuleKind = "code_style" | "explanation_style" | "project_convention" | "workflow" | "never_do";
export type LearnScope = "project" | "global";
export type LearnTargetKind = "lessons" | "profile" | "agents_md" | "skill" | "new_skill" | "hook" | "repo_lint" | "automation";
export type StructuralKind = "rewrite_skill" | "merge_skills" | "split_skill" | "retire_skill" | "new_skill" | "rule_to_hook" | "tighten_check";
export type ProposalState = "pending" | "approved" | "rejected" | "failed" | "undone";
export type EvalStatus = "not_run" | "passed" | "failed" | "unavailable";
export interface RuleDraft {
  rule: string;
  why: string;
  example: string;
  kind: RuleKind;
  scope: LearnScope;
  confidence: number; // 0.3..0.9
}
export interface LearnDelta {
  section: string | null;
  old: string[];
  new: string[];
}
export interface EvidenceRef {
  session_id: string | null;
  quote: string;
  at: string;
}
export interface EvalRun {
  exit_code: number;
  json_path: string;
  at: string;
}
export interface EvalInfo {
  status: EvalStatus;
  command: string;
  validation: string;
  before: EvalRun | null;
  after: EvalRun | null;
  note: string;
}
// cockpit_learn::types::Proposal
export interface LearnProposal {
  id: string;
  tier: LearnTier;
  op: LearnOp;
  structural: StructuralKind | null;
  state: ProposalState;
  candidate_id: string | null;
  rule_ids: string[];
  target_kind: LearnTargetKind;
  target_path: string; // file path, or `lessons:global` / `lessons:repo`
  cwd: string | null;
  delta: LearnDelta;
  rule: RuleDraft | null;
  quote: string; // the words that triggered it
  diff: string; // unified diff
  rationale: string | null;
  evidence: EvidenceRef[];
  eval: EvalInfo | null;
  branch: string | null;
  commit: string | null;
  error: string | null; // why it could not be applied (the proposal stays pending)
  created_at: string;
  decided_at: string | null;
}
/** cockpit_learn::types::Change: one row of the Learnings page. Its text carries names, never paths. */
export interface LearnChange {
  id: string;
  title: string; // what changed
  quote: string; // the words that triggered it; "" when it came from a pattern
  rationale: string | null;
  diff: string; // unified diff without its file header
  target: string; // file or skill name
  target_path: string; // tooltip only
  tier: LearnTier;
  error: string | null; // why the last attempt to apply it failed
  branch: string | null;
  at: string; // applied, or proposed while it waits
}
/** cockpit_learn::types::Learnings */
export interface Learnings {
  waiting: LearnChange[]; // oldest first
  applied: LearnChange[]; // newest first
}

// insight: skills (cockpit_insight::telemetry::types)
export type SkillSource = "project" | "user" | "synced" | "plugin";
export type SkillTrigger = "model" | "slash";
export type RecordSource = "hook" | "transcript" | "github" | "user" | "classifier";
export type SignalKind = "tool_failure" | "permission_denied" | "interrupt" | "correction" | "pr_merged" | "pr_closed" | "ci_green" | "ci_failed" | "reverted" | "rating_up" | "rating_down" | "discovery_miss";
export type SkillRating = "up" | "down";
/** Before/after the skill's last version change. */
export interface SkillTrend {
  version: string;
  changed_at: string;
  uses_per_week_before: number;
  uses_per_week_after: number;
  correction_rate_before: number | null;
  correction_rate_after: number | null;
}
// SkillReportRow
export interface SkillStat {
  skill: string;
  source: SkillSource | null;
  uses: number;
  uses_per_week: number; // uses in the last 28 days / 4
  last_used: string | null;
  correction_rate: number | null; // share of uses followed by a correction
  failure_rate: number | null; // share of uses followed by a tool failure, denial or interrupt
  thumbs_up: number;
  thumbs_down: number;
  pr_merged: number;
  trend: SkillTrend | null;
}
export interface TokenTotals {
  sessions: number;
  input: number;
  output: number;
  cache_read: number;
  cache_write: number;
  subagent: number;
}
// SkillReport
export interface SkillsReport {
  generated_at: string;
  skills: SkillStat[];
  unused_30_days: string[]; // installed project/user skills with no use in 30 days
  installed: number;
  tokens: TokenTotals;
  notes: string[];
}
// Invocation: one run of a skill, the thing a rating is given to
export interface SkillInvocation {
  id: string;
  skill: string;
  skill_version: string | null;
  trigger: SkillTrigger;
  source: RecordSource;
  session_id: string;
  repo: string | null;
  model: string | null;
  subagent: boolean;
  started_at: string;
  duration_ms: number | null;
  success: boolean | null;
  signals: SignalKind[];
}

// insight: brag (cockpit_insight::brag::types)
export type BragTag = "feature" | "reliability" | "perf" | "mentoring" | "review" | "infra" | "docs" | "learning";
/** There is no review step: an entry is recorded approved and stays so until the user hides it. */
export type BragStatus = "approved" | "hidden";
export type BragSource = "github_pr" | "github_review" | "github_issue" | "github_release" | "session" | "manual";
export type BragCredited = "own" | "delegated";
export type BragPeriod = "week" | "month" | "quarter";
// BragEntry (NewBragEntry flattened)
export interface BragEntry {
  id: string;
  source_ref: string;
  source: BragSource;
  date: string; // YYYY-MM-DD
  title: string;
  // impact statement: problem → action → result; empty parts are left out
  problem: string;
  action: string;
  result: string;
  links: string[]; // evidence URLs
  tags: BragTag[];
  repo: string | null;
  confidence: number; // 0..1
  credited: BragCredited;
  status: BragStatus;
  session_id: string | null;
  created_at: string;
  updated_at: string;
}
// WeekDigest: this week's entries (Monday to Sunday), hidden ones left out
export interface BragWeek {
  from: string; // YYYY-MM-DD
  to: string;
  entries: BragEntry[];
}
// BragEdit: absent fields are left as they are
export interface BragEdit {
  title?: string;
  problem?: string;
  action?: string;
  result?: string;
}
// app insight::BragAdd (what `cockpit brag add` takes); the entry is stored approved
export interface BragAdd {
  title: string;
  problem?: string;
  action?: string;
  result?: string;
  links?: string[];
  tags?: BragTag[];
  repo?: string | null;
  date?: string | null; // YYYY-MM-DD, today when absent
}

// ── session inspector (cockpit_agents::inspect::types) ──
export type Applied = "live" | "next_resume";
export type Effort = "low" | "medium" | "high" | "xhigh" | "max";
export type InspectSource = "sdk" | "transcript";
export type ModelsSource = "live" | "cached" | "probe";

export interface ModelInfo {
  /** What to pass to sessionSetModel, e.g. "sonnet". */
  value: string;
  display_name: string;
  description: string;
  resolved_model: string | null;
  supports_effort: boolean;
  effort_levels: Effort[];
  /** Where the list came from: a running session, the sidecar's cache, or a short-lived Claude Code process. */
  source: ModelsSource;
}

/** The outcome of a model / permission-mode / effort change. */
export interface SettingChange {
  /** "live": the running session has it now. "next_resume": stored; applies when the session is next reopened (its next message). */
  applied: Applied;
  /** The value now in effect or stored ("sonnet", "accept_edits", "high"). */
  value: string;
}

/** A field the inspector could not fill, and why. Show the reason; never show a guess. */
export interface Unavailable {
  field: string;
  reason: string;
}

export interface TokenCounts {
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
}

export interface ContextCategory {
  /** system_prompt | system_tools | mcp_tools | mcp_instructions | memory_files | skills | messages | tool_results | autocompact_buffer | ... */
  id: string;
  name: string;
  tokens: number;
  /** true: bytes / 4 from the transcript, not counted by Claude Code. */
  estimated: boolean;
}

export interface Compaction {
  at: string | null;
  trigger: string | null; // "auto" | "manual"
  pre_tokens: number | null;
  post_tokens: number | null;
  duration_ms: number | null;
}

export interface ContextSection {
  source: InspectSource | null;
  used_tokens: number | null;
  window_tokens: number | null;
  /** 0-100. */
  percent: number | null;
  auto_compact_threshold: number | null;
  categories: ContextCategory[];
  compactions: Compaction[];
  unavailable: Unavailable[];
}

export interface TurnUsage extends TokenCounts {
  index: number;
  started_at: string | null;
  prompt: string;
  model: string | null;
  /** 0-1. */
  cache_hit_ratio: number | null;
  /** Model responses (API calls) in the turn. */
  responses: number;
  duration_ms: number | null;
}

export interface ModelUsage extends TokenCounts {
  model: string;
  responses: number;
  cost_usd: number | null;
}

export interface UsageSection extends TokenCounts {
  turns: TurnUsage[];
  cache_hit_ratio: number | null;
  responses: number;
  duration_ms: number | null;
  /** Session total as Claude Code reports it (subagents included). */
  cost_usd: number | null;
  by_model: ModelUsage[];
  unavailable: Unavailable[];
}

export interface LoadedFile {
  path: string;
  kind: string | null; // "User" | "Project" | "Local" | ...
  bytes: number;
  tokens: number | null; // live sessions only
}

export interface InspectedSkill {
  name: string;
  at: string | null;
  via: string; // "tool" | "mention" | "loaded"
}

export interface McpServerInfo {
  name: string;
  status: string | null; // "connected" | "failed" | "needs-auth" | "pending" | "disabled"; null = unknown (cold)
  tool_count: number | null;
  error: string | null;
}

export interface SubagentRun {
  tool_use_id: string;
  agent_type: string | null;
  description: string | null;
  at: string | null;
  tokens: TokenCounts | null;
  responses: number | null;
  model: string | null;
}

export interface HookRun {
  event: string; // SessionStart | UserPromptSubmit | Stop | ...
  name: string | null;
  command: string | null;
  at: string | null;
  outcome: string; // success | additional_context | blocking_error | system_message | cancelled | ran | error
  exit_code: number | null;
  duration_ms: number | null;
  /** The start (400 chars) of what the hook put into the agent's context. */
  injected: string | null;
  injected_bytes: number;
}

export interface NameCount {
  name: string;
  count: number;
}

export interface LoadedSection {
  memory_files: LoadedFile[];
  system_prompt_bytes: number | null;
  system_prompt_append: string | null;
  skills_available: string[];
  skills_invoked: InspectedSkill[];
  mcp_servers: McpServerInfo[];
  subagents: SubagentRun[];
  agents_available: string[];
  /** The most recent 200; hooks_total is the full count. */
  hooks: HookRun[];
  hooks_total: number;
  /** Hook events `cockpit hook` stored, by event name. */
  hook_events: NameCount[];
  tools_available: string[];
  slash_commands: string[];
  unavailable: Unavailable[];
}

export interface ToolCount {
  name: string;
  calls: number;
  failures: number;
}

export interface ToolFailure {
  tool: string;
  at: string | null;
  error: string;
}

export interface PermissionDecision {
  tool: string;
  decision: string; // allow | allow_session | allow_always | deny | dismissed | open | answered
  asked_at: string;
  answered_at: string | null;
  message: string | null;
}

export interface ToolsSection {
  by_tool: ToolCount[];
  total_calls: number;
  total_failures: number;
  failures: ToolFailure[];
  /** What you decided in the inbox. */
  permission_decisions: PermissionDecision[];
  /** How Claude Code settled the rest, e.g. "accept/config/mode". */
  automatic_decisions: NameCount[];
  unavailable: Unavailable[];
}

export interface SessionInspection {
  session_id: string;
  harness: Harness;
  /** The app's sidecar is hosting the session: SDK data is included. */
  live: boolean;
  generated_at: string;
  transcript_path: string | null;
  model: string | null;
  /** Stored for the next reopen. */
  chosen_model: string | null;
  permission_mode: PermissionMode | null;
  chosen_permission_mode: PermissionMode | null;
  /** The mode the session started in, then every change of it, oldest first. */
  mode_changes: { at: string | null; mode: PermissionMode }[];
  effort: string | null;
  chosen_effort: Effort | null;
  claude_code_version: string | null;
  context: ContextSection;
  usage: UsageSection;
  loaded: LoadedSection;
  tools: ToolsSection;
  unavailable: Unavailable[];
}

/** Sent between snapshots while the app drives a turn (cockpit_agents::types::AgentEvent, three variants). */
export type InspectEvent =
  | ({
      type: "usage";
      session_id: string;
      /** "message": one model response. "turn": the turn that just ended. */
      kind: "message" | "turn" | null;
      model: string | null;
      /** turn only: session cost so far. */
      cost_usd: number | null;
      duration_ms: number | null;
      /** turn only: tokens in the context window now / its size. */
      context_tokens: number | null;
      context_window: number | null;
      /** message only: the response belongs to a subagent. */
      subagent: boolean;
    } & TokenCounts)
  | {
      type: "init";
      session_id: string;
      model: string | null;
      permission_mode: PermissionMode | null;
      effort: string | null;
      claude_code_version: string | null;
      tools: string[];
      mcp_servers: { name: string; status: string }[];
      skills: string[];
      slash_commands: string[];
      agents: string[];
    }
  | { type: "compacted"; session_id: string; trigger: string | null; pre_tokens: number | null; post_tokens: number | null };

export type InspectUpdate = { type: "snapshot"; inspection: SessionInspection } | { type: "event"; event: InspectEvent };

// The live session path: streaming, activity, queue, slash menu, rewind (app/WIRING.md "Parity round").
export * from "./liveTypes";

// Areas that own their file (the adoption spec under docs/audit §5.1): appended lines only.
