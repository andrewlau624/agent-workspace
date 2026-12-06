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

// cockpit_app::types
export interface AppInfo {
  version: string;
  cockpit_home: string;
  db_path: string;
}
export interface NotifyRequest {
  item_id: string | null;
  title: string;
  body: string;
}

// ───────── Part 2: assumed shapes (mock-backed) ─────────

// inbox_items.payload / .answer are free JSON in core. These are the keys the UI reads
// and writes; every key is optional so an unknown payload still renders title + body.
export interface InboxPayload {
  options?: string[]; // question, decision: 1–4 choices
  allow_text?: boolean; // question: free-text answer allowed (default true)
  tool?: string; // permission: tool name
  input?: unknown; // permission: tool input
  markdown?: string; // digest: body to review
  // learning (when a proposal arrives as an inbox row)
  proposal_id?: string;
  op?: LearnOp;
  target?: string;
  diff?: string;
  quote?: string;
}
export interface InboxAnswer {
  choice?: string; // question, decision
  text?: string; // question free text
  decision?: "allow" | "deny" | "approve" | "reject"; // permission, learning, digest
  edited?: string; // learning/digest: text the user changed before approving
}

// work_items / workspaces / artifacts rows (tables exist in core's 001_core.sql; no service yet)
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
export interface GithubSyncResult {
  repos: number;
  added: number;
  updated: number;
  synced_at: string;
}

// transcripts (agents)
export type MessageRole = "user" | "assistant" | "tool" | "system";
export type ToolStatus = "running" | "ok" | "error";
export interface ToolCall {
  name: string;
  summary: string; // one line: the command, the file, the pattern
  input: string;
  output: string;
  status: ToolStatus;
  duration_ms: number | null;
}
export interface TranscriptMessage {
  id: string;
  session_id: string;
  role: MessageRole;
  ts: string;
  text: string; // markdown for user/assistant/system; empty for tool
  tool: ToolCall | null;
}
export interface StartSessionRequest {
  harness: Harness;
  cwd: string | null; // null = no folder
  prompt: string;
  work_item_id: string | null;
}
export interface PromoteRequest {
  session_id: string;
  title: string;
  to_worktree: boolean;
}

// terminals (ops)
export interface TerminalInfo {
  id: string;
  session_id: string;
  workspace_id: string | null;
  title: string;
  cwd: string | null;
}

// workflows (ops)
export type WorkflowTrigger =
  | { every: string }
  | { at: string; days: string }
  | { github: string; repos: string[] };
export type WorkflowCheckin = "never" | "on_decision" | "before_push" | "always";
export type RunStatus = "running" | "ok" | "failed" | "waiting" | "skipped";
export interface WorkflowRun {
  id: string;
  workflow: string;
  status: RunStatus;
  started_at: string;
  ended_at: string | null;
  session_id: string | null;
  summary: string;
}
export interface Workflow {
  name: string;
  trigger: WorkflowTrigger;
  agent: Harness;
  checkin: WorkflowCheckin;
  enabled: boolean;
  next_run: string | null; // null for github-triggered
  last_run: WorkflowRun | null;
}

// learn
export type LearnOp = "add" | "edit" | "merge" | "delete";
export type LearnTier = "delta" | "structural";
export type LearnCategory = "code_style" | "explanation_style" | "project_convention" | "workflow" | "never_do";
export type ProposalState = "pending" | "approved" | "rejected";
export interface LearnProposal {
  id: string;
  tier: LearnTier;
  op: LearnOp;
  category: LearnCategory;
  target: string; // file the change lands in
  title: string;
  why: string;
  quote: string; // what the user said that triggered it
  quote_session_id: string | null;
  diff: string; // unified diff body (lines starting with +, -, or space)
  evidence_count: number; // sessions the correction was seen in
  state: ProposalState;
  created_at: string;
}

// insight: skills
export interface SkillStat {
  skill: string;
  weekly_uses: number[]; // oldest → newest, 8 weeks; the last is the current week
  correction_rate: number; // 0..1 over the last 4 weeks
  prev_correction_rate: number; // 0..1 over the 4 weeks before
  harnesses: Harness[];
  last_used_at: string | null;
}
export interface UnusedSkill {
  skill: string;
  last_used_at: string | null; // null = never
}
export interface SkillsReport {
  generated_at: string;
  skills: SkillStat[];
  unused_30d: UnusedSkill[];
}

// insight: brag
export type BragTag = "feature" | "reliability" | "perf" | "mentoring" | "review" | "infra";
export type BragState = "candidate" | "approved" | "hidden";
export type BragCredit = "me" | "delegated";
export type BragPeriod = "week" | "month" | "quarter";
export interface BragLink {
  label: string;
  url: string;
}
export interface BragEntry {
  id: string;
  date: string; // YYYY-MM-DD
  title: string;
  impact: string;
  links: BragLink[];
  tags: BragTag[];
  repo: string | null;
  confidence: number; // 0..1
  credit: BragCredit;
  state: BragState;
  session_id: string | null;
}
export interface BragDigest {
  period: BragPeriod;
  label: string;
  entry_count: number;
  markdown: string;
}
