// Reviews, recordings (verify runs) and wiki: mirrors of the Rust structs in
// crates/ops/src/{reviews,recordings,wiki}/types.rs. Contract: app/WIRING.md, "Reviews, recordings, wiki".

// ───────── reviews ─────────

export type ReviewStatus = "running" | "done" | "failed";
/** p0 breaks production or loses data, p1 a real bug most users hit, p2 an edge case, p3 minor. */
export type Severity = "p0" | "p1" | "p2" | "p3";
/** `posted` only ever follows an explicit `reviewPost` call. */
export type FindingState = "open" | "dismissed" | "sent_to_agent" | "posted";
export type Risk = "low" | "medium" | "high";

export interface Review {
  id: string;
  /** `pr:owner/name#12` or `dir:/abs/folder@branch`. Findings of one target carry over between its reviews. */
  target_key: string;
  work_item_id: string | null;
  /** The session that owns the reviewed work; "have the agent address these" goes there. */
  session_id: string | null;
  repo: string | null;
  pr_number: number | null;
  folder: string | null;
  branch: string | null;
  /** The diff reviewed is `base_sha..head_sha`. */
  base_sha: string | null;
  head_sha: string | null;
  /** Only what changed since the last reviewed commit was examined. */
  incremental: boolean;
  status: ReviewStatus;
  summary: string | null;
  error: string | null;
  cost_usd: number;
  created_at: string;
  finished_at: string | null;
  /** Findings this run raised, and how many of them the second pass confirmed. */
  finding_count: number;
  validated_count: number;
}

export interface Finding {
  id: string;
  review_id: string;
  target_key: string;
  /** Path relative to the repo root. */
  file: string;
  line_start: number;
  line_end: number;
  severity: Severity;
  title: string;
  explanation: string;
  suggested_fix: string | null;
  /** The second pass checked it against the code and confirmed it. */
  validated: boolean;
  /** What the second pass said. */
  validation_note: string | null;
  state: FindingState;
  state_changed_at: string | null;
  sent_session_id: string | null;
  /** The GitHub review it was posted in. */
  posted_url: string | null;
  created_at: string;
}

/** Give a pull request (`repo` + `pr_number`), a `folder`, a `session_id` (its folder) or a `work_item_id` (its pull request, else where the project works). */
export interface ReviewRequest {
  work_item_id?: string | null;
  session_id?: string | null;
  repo?: string | null;
  pr_number?: number | null;
  folder?: string | null;
  /** Review everything again instead of only what changed since the last review. */
  full?: boolean;
  /** Pass 1 and pass 2 models (default `sonnet` for both; pass 2 is a fresh session). */
  model?: string | null;
  validator?: string | null;
  /** USD both passes may spend together (default 2.00). */
  max_cost?: number | null;
}

export interface ReviewFilter {
  work_item_id?: string | null;
  session_id?: string | null;
  repo?: string | null;
  pr_number?: number | null;
  limit?: number | null;
}

export interface PrFile {
  path: string;
  additions: number;
  deletions: number;
}

export interface PrCheck {
  name: string;
  /** `queued`, `in_progress` or `completed`. */
  status: string;
  /** `success`, `failure`, `neutral`, `skipped`, `cancelled`…; null while it runs. */
  conclusion: string | null;
  url: string | null;
}

export interface PrAnalysis {
  head_sha: string;
  summary: string;
  risk: Risk;
  risk_reason: string;
  /** What a reviewer should look at, most important first. */
  what_to_check: string[];
  cost_usd: number;
  created_at: string;
}

export interface PrDetails {
  repo: string;
  number: number;
  title: string;
  /** `OPEN`, `CLOSED` or `MERGED`. */
  state: string;
  is_draft: boolean;
  author: string | null;
  /** The pull request merges `head_ref` into `base_ref`. */
  base_ref: string;
  head_ref: string;
  head_sha: string;
  url: string;
  changed_files: number;
  additions: number;
  deletions: number;
  files: PrFile[];
  checks: PrCheck[];
  /** null until generated for this head commit. */
  analysis: PrAnalysis | null;
}

export interface AddressRequest {
  session_id: string;
  /** The message that was sent into the session. */
  text: string;
  finding_ids: string[];
}

export interface PostOutcome {
  posted: string[];
  url: string | null;
  /** false: GitHub refused the line comments, so the findings went into the review's body. */
  inline: boolean;
}

// ───────── recordings ─────────

/** `passed`: every step passed. `failed`: a step failed. `stopped`: by the user. `error`: the run itself broke. */
export type RecordingStatus = "running" | "passed" | "failed" | "stopped" | "error";
export type StepStatus = "pending" | "running" | "passed" | "failed";
export type RecordingTrigger = "manual" | "pr_opened";
export type PlanSource = "user" | "diff";
export type AutoRun = "after_pr_with_run_command" | "off";

export interface RecordingStep {
  /** 1-based position in the plan. */
  index: number;
  title: string;
  instruction: string;
  status: StepStatus;
  started_at: string | null;
  duration_ms: number | null;
  /** Absolute path of the screenshot; null until taken or after retention removed it. Load it with `recordingStepImage`. */
  image: string | null;
  /** One line from the agent: what it saw, or why the step failed. */
  note: string | null;
}

export interface Recording {
  id: string;
  work_item_id: string | null;
  session_id: string | null;
  folder: string;
  title: string;
  status: RecordingStatus;
  trigger: RecordingTrigger;
  plan_source: PlanSource;
  run_command: string | null;
  url: string | null;
  head_sha: string | null;
  summary: string | null;
  error: string | null;
  cost_usd: number;
  dir: string;
  started_at: string;
  finished_at: string | null;
  steps: RecordingStep[];
}

/** Payload of `onRecordingProgress`. */
export interface RecordingProgress {
  recording_id: string;
  work_item_id: string | null;
  session_id: string | null;
  status: RecordingStatus;
  phase: "planning" | "starting" | "testing" | "finished";
  /** "Planning", "Starting the app", "Testing 3/12", "Tested: 11 of 12 passed". */
  label: string;
  done: number;
  total: number;
  /** The step that just changed, when one did. */
  step: RecordingStep | null;
}

export interface VerifyRequest {
  work_item_id?: string | null;
  session_id?: string | null;
  /** Defaults to the session's folder, else where the project works. */
  folder?: string | null;
  /** Overrides for the project's saved run command and URL. */
  run_command?: string | null;
  url?: string | null;
  /** The test plan, one step per entry. Empty: derived from the diff. */
  plan?: string[];
  /** Free words on what to test, given to the planner. */
  focus?: string | null;
  /** Most steps a derived plan may have (default 8, at most 20). */
  max_steps?: number | null;
  /** USD the whole run may spend (default 1.50). */
  max_cost?: number | null;
  model?: string | null;
}

export interface VerifySettings {
  work_item_id: string;
  /** Shell command that starts the app; null: nothing is started. */
  run_command: string | null;
  /** Where the app answers; null: read from the command's output. */
  url: string | null;
}

export interface RecordingSettings {
  /** Default `after_pr_with_run_command`. */
  auto_run: AutoRun;
  /** Recordings per project that keep their screenshots (default 10). */
  keep_recordings: number;
}

// ───────── wiki ─────────
// One wiki per project (work item), written from its repos and folders, its notes and artifacts,
// its sessions and its pull requests. Each page is a project artifact of kind "wiki".

export type WikiStatus = "empty" | "generating" | "ready" | "failed";
export type WikiSourceKind = "repo" | "note" | "sessions" | "prs";

/** One thing the project's wiki is written from, with the version it has now. */
export interface WikiSource {
  /** `repo:<label>`, `note:<slug>`, `sessions`, `prs`. */
  key: string;
  kind: WikiSourceKind;
  /** The repo's folder name, the note's title, "Sessions", "Pull requests". */
  label: string;
  /** Repo: its folder. Note: its file. */
  path: string | null;
  /** Repo: the commit checked out ("untracked" for a plain folder). Note: when it last changed. Sessions, PRs: a fingerprint. */
  version: string;
  /** False: no page is written from it yet; the next refresh plans again. */
  covered: boolean;
}

export interface WikiPage {
  work_item_id: string;
  slug: string;
  title: string;
  parent_slug: string | null;
  position: number;
  purpose: string;
  /** Markdown; diagrams are ```mermaid blocks; other pages are linked as [[slug]]. Empty until written. */
  markdown: string;
  /** `<repo label>/<path>` (folders end in `/`), `note:<slug>`, `sessions`, `prs`. */
  sources: string[];
  /** Source key → the version the page was written at. */
  source_state: Record<string, string>;
  /** The artifact (kind "wiki") holding the page: in the project's artifact list, opens like one, can go on the canvas. */
  artifact_id: string | null;
  updated_at: string | null;
  stale: boolean;
}

export interface WikiNode {
  slug: string;
  title: string;
  artifact_id: string | null;
  stale: boolean;
  updated_at: string | null;
  children: WikiNode[];
}

export interface WikiState {
  work_item_id: string;
  status: WikiStatus;
  synced_at: string | null;
  /** A page is stale, or a source has no page yet. */
  stale: boolean;
  stale_pages: string[];
  sources: WikiSource[];
  page_count: number;
  error: string | null;
  cost_usd: number;
}

export interface WikiRequest {
  /** The project. */
  work_item_id: string;
  /** Plan again and rewrite every page. Default: only stale pages; the plan is redone only when a source was added or removed. */
  full?: boolean;
  /** Most pages to plan (default and ceiling 30). */
  max_pages?: number | null;
  model?: string | null;
  /** USD this run may spend (default 3.00). */
  max_cost?: number | null;
}

export interface WikiReport {
  state: WikiState;
  written: string[];
  kept: string[];
  /** Pages removed because their source left the project. */
  removed: string[];
  /** `slug: reason` for each page that should have been written and was not. */
  failed: string[];
  cost_usd: number;
}

/** Payload of `onWikiProgress`. */
export interface WikiProgress {
  work_item_id: string;
  phase: "planning" | "writing" | "finished";
  /** "Planning", "Writing 3/12", "Wiki up to date". */
  label: string;
  done: number;
  total: number;
  slug: string | null;
}

export interface WikiCitation {
  /** A wiki page of the project, or a source: `<repo label>/<path>` or `note:<slug>`. */
  page: string | null;
  title: string | null;
  file: string | null;
}

export interface WikiAnswer {
  answer: string;
  citations: WikiCitation[];
  cost_usd: number;
}

export interface WikiHit {
  work_item_id: string;
  slug: string;
  title: string;
  artifact_id: string | null;
  excerpt: string;
  score: number;
}
