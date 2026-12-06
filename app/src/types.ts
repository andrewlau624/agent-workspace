// Every shape that crosses the backend boundary, in one file.
// Part 1 mirrors Rust structs that exist today (crates/core, app/src-tauri/src/types.rs).
// Part 2 is ASSUMED: the shapes the mocks use until learn/insight/agents/ops land.
// app/WIRING.md lists each assumed shape next to the function that returns it.

// ───────── Part 1: mirrors of Rust (do not drift) ─────────

// cockpit_core::types (text_enum!, snake_case)
export type Harness = "claude_code" | "opencode";
export type SessionOrigin = "app" | "terminal" | "workflow";
export type SessionState = "working" | "waiting" | "idle" | "done" | "failed";
export type WorkItemSource = "github" | "manual";
export type WorkspaceKind = "worktree" | "folder" | "none";
export type InboxKind = "question" | "permission" | "decision" | "learning" | "notice" | "digest";
export type InboxState = "open" | "answered" | "dismissed";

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

// cockpit_core::canvas: what is laid out on a work item's canvas, and where
export type CanvasNodeKind = "item" | "session" | "artifact" | "note" | "link";
export type CanvasEdgeOrigin = "auto" | "user";
export interface CanvasNode {
  id: string;
  kind: CanvasNodeKind;
  ref_id: string | null; // the work item, session or artifact the node stands for; null for a note or link
  text: string;
  x: number;
  y: number;
  w: number;
  h: number;
}
export interface CanvasEdge {
  id: string;
  from_node: string;
  to_node: string;
  origin: CanvasEdgeOrigin;
}
export interface Canvas {
  work_item_id: string;
  nodes: CanvasNode[];
  edges: CanvasEdge[];
}

// cockpit_app::types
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
  work_item_id: string | null;
  workspace_id: string | null;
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
  | { type: "allow"; always?: boolean }
  | { type: "deny"; message?: string }
  | { type: "answers"; answers: Record<string, string | string[]> };
/** decision: the MCP tool hands the JSON to the agent as is. */
export interface DecisionAnswer {
  choice: string;
}
export type InboxAnswer = Reply | DecisionAnswer;


// cockpit_ops::work_items::WorkItem, cockpit_ops::workspaces::Workspace (serde shapes, do not drift)
export type WorkItemKind = "issue" | "pr";
export type WorkItemStatus = "open" | "closed" | "merged" | "done";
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
}
// cockpit_ops::work_items::Check: the latest result of one CI check on a pull request
export interface Check {
  name: string;
  conclusion: string; // GitHub's: success, failure, cancelled, skipped, ...
  url: string | null;
  completed_at: string;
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
export type ArtifactKind = "markdown" | "mermaid";
export interface Artifact {
  id: string;
  work_item_id: string | null;
  session_id: string | null;
  title: string;
  kind: ArtifactKind;
  path: string;
  created_at: string;
}
export interface ArtifactContent {
  artifact: Artifact;
  content: string; // markdown (may contain ```mermaid fences) or raw mermaid
}
// cockpit_ops::github::SyncReport
export interface SyncReport {
  repos: number; // 0 = no repos configured in config.toml
  requests: number; // reached GitHub
  not_modified: number; // of those, answered 304
  within_poll_interval: number; // served from the cache without a request
  work_items: number;
  new_events: number;
  ignored_own: number; // dropped by the loop guard
}

// transcripts (cockpit_agents::types::{Message, Block})
export type MessageRole = "user" | "assistant" | "system";
export type Block =
  | { type: "text"; text: string }
  | { type: "thinking"; text: string }
  | { type: "tool_call"; id: string; name: string; input_summary: string; input: unknown }
  | { type: "tool_result"; tool_call_id: string; text: string; is_error: boolean };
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
  title: string;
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
}
/** `TerminalEvent`. Output is raw PTY bytes, batched over ~8 ms; the first one after attaching is the scrollback. */
export type TerminalEvent = { type: "output"; bytes: Uint8Array } | { type: "exit"; code: number | null };

// cockpit_ops::scheduler + cockpit_ops::workflows
export type Day = "mon" | "tue" | "wed" | "thu" | "fri" | "sat" | "sun";
export type Missed = "skip" | "run_once" | "run_all";
export type GithubEventKind = "pr_review_comment" | "issue_comment" | "pr_review" | "bot_review" | "ci_completed" | "ci_failed" | "review_requested";
export type WorkflowTrigger =
  | { type: "every"; seconds: number }
  | { type: "at"; hour: number; minute: number; days: Day[] } // local wall-clock time
  | { type: "github"; kind: GithubEventKind; repos: string[] } // repos empty = any
  | { type: "manual" };
export type DueReason = { type: "scheduled"; at: string } | { type: "github"; event_id: number } | { type: "manual" };
export type WorkspaceMode = "item_worktree" | "folder" | "none";
export type WorkflowCheckin = "never" | "on_decision" | "before_push" | "always";
export type WorkflowPermissionMode = "auto" | "accept_edits" | "dont_ask" | "plan" | "bypass_permissions";
export type WorkflowStep = { type: "agent"; prompt: string } | { type: "shell"; run: string };
export type RunStatus = "running" | "succeeded" | "failed";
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
  finished_at: string | null;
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
}
export interface WorkflowState {
  name: string;
  next_run: string | null; // null for github and manual triggers
  event_cursor: number;
  trigger_sig: string | null;
  running_run_id: string | null;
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
export type LearnTargetKind = "lessons" | "profile" | "agents_md" | "skill" | "new_skill" | "hook";
export type StructuralKind = "rewrite_skill" | "merge_skills" | "split_skill" | "retire_skill" | "new_skill" | "rule_to_hook";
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
