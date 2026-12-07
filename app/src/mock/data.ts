// MOCK DATA. Not real. Served only through src/mock/index.ts, behind src/mock/flag.ts.
// Shapes are the assumed phase-2 contracts recorded in app/WIRING.md.
import type {
  Artifact,
  BragEntry,
  Check,
  InboxItem,
  LearnChange,
  Learnings,
  Session,
  SkillInvocation,
  SkillsReport,
  Message,
  WorkItem,
  Workflow,
  WorkflowEntry,
  WorkflowRun,
  Workspace,
} from "../types";

const NOW = Date.now();
export const ago = (minutes: number): string => new Date(NOW - minutes * 60_000).toISOString().replace(/\.\d+Z$/, "Z");
export const ahead = (minutes: number): string => ago(-minutes);
const day = (daysAgo: number): string => ago(daysAgo * 1440).slice(0, 10);
const H = 60;
const D = 1440;

/** The audit round's fields, at what an untouched item has. */
const wi = (p: Pick<WorkItem, "id" | "source" | "kind" | "title" | "url" | "repo" | "number" | "status" | "created_at" | "updated_at"> & Partial<WorkItem>): WorkItem => ({
  description: "", pinned_at: null, upstream_state: p.source === "github" ? (p.status === "done" ? "open" : p.status) : null, role: p.source === "github" ? "author" : null, author: null, body: null,
  head_ref: null, head_sha: null, base_ref: null, review_decision: null, unresolved_threads: null, seen_at: null, parent_id: null, needs_attention: false, changed_since_seen: false, ...p,
});

export const workItems: WorkItem[] = [
  wi({ id: "wi-412", source: "github", kind: "issue", title: "Retry queue drops jobs when Redis reconnects", url: "https://github.com/acme/ledger-api/issues/412", repo: "acme/ledger-api", number: 412, status: "open", created_at: ago(3 * D), updated_at: ago(4) }),
  wi({ id: "wi-431", source: "github", kind: "pr", title: "Paginate /v2/invoices with keyset cursors", url: "https://github.com/acme/ledger-api/pull/431", repo: "acme/ledger-api", number: 431, status: "open", head_ref: "feat/keyset-invoices", base_ref: "main", needs_attention: true, review_decision: "changes_requested", unresolved_threads: 2, body: "Offset pagination scans the whole table past page 200. Switch `/v2/invoices` to keyset cursors.", created_at: ago(2 * D), updated_at: ago(11) }),
  wi({ id: "wi-88", source: "github", kind: "pr", title: "Dark mode tokens for the settings pages", url: "https://github.com/acme/console/pull/88", repo: "acme/console", number: 88, status: "open", created_at: ago(5 * D), updated_at: ago(2 * H) }),
  wi({ id: "wi-97", source: "github", kind: "issue", title: "CSV export times out past 50k rows", url: "https://github.com/acme/console/issues/97", repo: "acme/console", number: 97, status: "open", created_at: ago(6 * H), updated_at: ago(6 * H) }),
  wi({ id: "wi-m1", source: "manual", kind: null, title: "Draft the Q1 on-call handbook", url: null, repo: null, number: null, status: "open", created_at: ago(4 * D), updated_at: ago(26 * H) }),
  wi({ id: "wi-405", source: "github", changed_since_seen: true, kind: "pr", title: "Drop the legacy webhooks table", url: "https://github.com/acme/ledger-api/pull/405", repo: "acme/ledger-api", number: 405, status: "merged", created_at: ago(9 * D), updated_at: ago(2 * D) }),
];

export const workspaces: Workspace[] = [
  { id: "ws-412", kind: "worktree", path: "~/code/ledger-api.wt/412-retry-queue", repo: "acme/ledger-api", branch: "fix/412-retry-queue", work_item_id: "wi-412", created_at: ago(3 * D) },
  { id: "ws-431", kind: "worktree", path: "~/code/ledger-api.wt/431-keyset", repo: "acme/ledger-api", branch: "feat/keyset-invoices", work_item_id: "wi-431", created_at: ago(2 * D) },
  { id: "ws-88", kind: "worktree", path: "~/code/console.wt/88-dark-tokens", repo: "acme/console", branch: "feat/dark-tokens", work_item_id: "wi-88", created_at: ago(5 * D) },
  { id: "ws-scratch", kind: "folder", path: "~/code/scratch/bench", repo: null, branch: null, work_item_id: null, created_at: ago(2 * D) },
];

const s = (p: Partial<Session> & Pick<Session, "id" | "state">): Session => ({
  title: null,
  harness: "claude_code", origin: "app", cwd: null, repo: null, branch: null, model: "claude-sonnet-4-5", transcript_path: null,
  work_item_id: null, workspace_id: null, summary: null, started_at: ago(3 * H), updated_at: ago(5), ended_at: null, changed_since_seen: false, ...p,
});

export const sessions: Session[] = [
  s({ id: "ses-retry", state: "waiting", title: "Fix retry queue reconnect", work_item_id: "wi-412", workspace_id: "ws-412", cwd: "~/code/ledger-api.wt/412-retry-queue", repo: "acme/ledger-api", branch: "fix/412-retry-queue", started_at: ago(96), updated_at: ago(4) }),
  s({ id: "ses-keyset", state: "waiting", title: "Keyset pagination for invoices", work_item_id: "wi-431", workspace_id: "ws-431", cwd: "~/code/ledger-api.wt/431-keyset", repo: "acme/ledger-api", branch: "feat/keyset-invoices", started_at: ago(5 * H), updated_at: ago(11) }),
  s({ id: "ses-keyset-fork", state: "idle", title: "Try offset fallback for old clients", work_item_id: "wi-431", workspace_id: "ws-431", cwd: "~/code/ledger-api.wt/431-keyset", repo: "acme/ledger-api", branch: "feat/keyset-invoices", started_at: ago(3 * H), updated_at: ago(70) }),
  s({ id: "ses-keyset-tests", state: "done", work_item_id: "wi-431", workspace_id: "ws-431", cwd: "~/code/ledger-api.wt/431-keyset", repo: "acme/ledger-api", branch: "feat/keyset-invoices", started_at: ago(4 * H), updated_at: ago(2 * H), ended_at: ago(2 * H) }),
  s({ id: "ses-dark", state: "working", title: "Dark mode tokens", work_item_id: "wi-88", workspace_id: "ws-88", cwd: "~/code/console.wt/88-dark-tokens", repo: "acme/console", branch: "feat/dark-tokens", started_at: ago(42), updated_at: ago(0) }),
  s({ id: "ses-bench", state: "working", title: "Benchmark JSON parsers", harness: "opencode", model: "opencode-go/qwen3-coder", workspace_id: "ws-scratch", cwd: "~/code/scratch/bench", started_at: ago(18), updated_at: ago(1) }),
  s({ id: "ses-feedback", state: "working", title: "workflow: pr-feedback", origin: "workflow", work_item_id: "wi-88", workspace_id: "ws-88", cwd: "~/code/console.wt/88-dark-tokens", repo: "acme/console", branch: "feat/dark-tokens", started_at: ago(3), updated_at: ago(0) }),
  s({ id: "ses-term", state: "idle", title: "Rebase onto main", origin: "terminal", cwd: "~/code/ledger-api", repo: "acme/ledger-api", branch: "main", started_at: ago(7 * H), updated_at: ago(52) }),
  s({ id: "ses-regex", state: "idle", changed_since_seen: true, cwd: null, started_at: ago(26 * H), updated_at: ago(25 * H) }),
  s({ id: "ses-handbook", state: "idle", changed_since_seen: true, title: "On-call handbook outline", work_item_id: "wi-m1", cwd: "~/notes", started_at: ago(27 * H), updated_at: ago(26 * H) }),
  s({ id: "ses-webhooks", state: "done", title: "Drop legacy webhooks table", work_item_id: "wi-405", repo: "acme/ledger-api", branch: "chore/drop-webhooks", started_at: ago(3 * D), updated_at: ago(2 * D), ended_at: ago(2 * D), summary: "Removed the table, its model and two dead endpoints; migration verified on a staging copy." }),
  s({ id: "ses-flaky", state: "failed", title: "Bisect flaky upload test", cwd: "~/code/console", repo: "acme/console", branch: "main", started_at: ago(30 * H), updated_at: ago(29 * H), ended_at: ago(29 * H), summary: "Hit the usage limit after 14 of 22 bisect steps." }),
  s({ id: "ses-deps", state: "done", title: "Weekly dependency bump", origin: "workflow", harness: "opencode", model: "opencode-go/qwen3-coder", repo: "acme/console", branch: "chore/deps-w49", started_at: ago(4 * D), updated_at: ago(4 * D), ended_at: ago(4 * D), summary: "Bumped 9 packages; CI green." }),
];

/** Which session a fork came from (the backend keeps this as `sessions.parent_session_id`). */
export const forkOf: Record<string, string> = { "ses-keyset-fork": "ses-keyset" };
/** Pull request → the project whose session branch it was opened from. */
export const prOf: Record<string, string> = { "wi-405": "wi-412" };
/** First prompts of the sessions above that have no title of their own. */
export const prompts: Record<string, string> = {
  "ses-keyset-tests": "Cover the cursor edge cases: empty page, ties on created_at, deleted rows",
  "ses-feedback": "Address the review comments on the dark tokens pull request",
  "ses-regex": "Explain this lookbehind regex and why it backtracks",
};
export const checks: Record<string, Check[]> = {
  "wi-431": [
    { work_item_id: "wi-431", number: 431, name: "lint", status: "completed", conclusion: "success", failed: false, url: "https://github.com/acme/ledger-api/actions/runs/1", completed_at: ago(40) },
    { work_item_id: "wi-431", number: 431, name: "test", status: "completed", conclusion: "failure", failed: true, url: "https://github.com/acme/ledger-api/actions/runs/2", completed_at: ago(38) },
  ],
  "wi-88": [{ work_item_id: "wi-88", number: 88, name: "build", status: "completed", conclusion: "success", failed: false, url: null, completed_at: ago(3 * H) }],
  "wi-405": [{ work_item_id: "wi-405", number: 405, name: "test", status: "completed", conclusion: "success", failed: false, url: null, completed_at: ago(2 * D) }],
};

const inbox = (p: Partial<InboxItem> & Pick<InboxItem, "id" | "kind" | "title">): InboxItem => ({
  state: "open", session_id: null, work_item_id: null, body: "", payload: {}, answer: null, notified_at: ago(1), created_at: ago(5), answered_at: null, ...p,
});

export const inboxItems: InboxItem[] = [
  inbox({ id: "in-1", kind: "question", session_id: "ses-retry", work_item_id: "wi-412", title: "Which reconnect behaviour should the retry queue use?", body: "On reconnect the worker currently discards its in-flight batch. I can make it safe three ways; they differ in how much duplicate work a consumer may see.", payload: { source: "adapter", answerable: true, questions: [{ key: "Which reconnect behaviour should the retry queue use?", question: "Which reconnect behaviour should the retry queue use?", header: "Reconnect", options: ["Re-enqueue the batch (at-least-once)", "Persist a cursor and resume", "Keep dropping, but log and alert"].map((label) => ({ label, description: null, value: null })), multi_select: false, allow_custom: true, value_type: "string", required: true }] }, created_at: ago(4) }),
  inbox({ id: "in-2", kind: "permission", session_id: "ses-keyset", work_item_id: "wi-431", title: "Run a database migration", body: "Adds a composite index needed by the keyset query. Runs against the local dev database only.", payload: { source: "adapter", answerable: true, tool_name: "Bash", can_always_allow: true, input: { command: "bun run migrate -- --name add_invoices_created_id_idx" } }, created_at: ago(11) }),
  inbox({ id: "in-3", kind: "decision", session_id: "ses-feedback", work_item_id: "wi-88", title: "Two reviewers disagree about the border token", body: "Priya wants `--border-subtle` reused; Tomás asked for a new `--border-input`. The workflow is set to check in on decisions.", payload: { options: ["Reuse --border-subtle", "Add --border-input"] }, created_at: ago(2) }),
  inbox({ id: "in-6", kind: "question", state: "answered", session_id: "ses-webhooks", work_item_id: "wi-405", title: "Keep the webhooks audit rows?", answer: { type: "answers", answers: { "Keep the webhooks audit rows?": "Archive to S3" } }, created_at: ago(3 * D), answered_at: ago(3 * D - 6) }),
];

const change = (c: Pick<LearnChange, "id" | "title" | "quote" | "diff" | "target" | "target_path" | "at"> & Partial<LearnChange>): LearnChange => ({ rationale: null, tier: "delta", error: null, branch: null, ...c });

export const learnings: Learnings = {
  waiting: [
    change({
      id: "lp-3", tier: "structural", title: "Rewrite review-pr", target: "review-pr", target_path: "~/.claude/skills/review-pr/SKILL.md", at: ago(2 * D),
      quote: "why did it run the review skill again, I only asked it to fix the comments",
      rationale: "review-pr drew 6 corrections in 5 sessions over 14 invocations (rate 43%, threshold 30%)",
      diff: "@@ -1,7 +1,10 @@\n ---\n name: review-pr\n-description: Review a pull request for correctness.\n+description: Review a pull request, or address its review comments.\n ---\n \n+## When the PR already has review comments\n+1. Read every unresolved thread before touching code.\n+2. Fix, reply on the thread, and never re-review the whole diff.\n+\n ## Reviewing\n 1. Read the description, then the diff.\n",
    }),
    change({
      id: "lp-5", tier: "structural", title: "Hook: Never run yarn in console; the repo uses bun", target: "never-run-yarn-in-console", target_path: "~/code/console/.claude/hookify.never-run-yarn-in-console.local.md", at: ago(3 * D),
      quote: "bun, not yarn. again.",
      rationale: "the rule \"Never run yarn in console; the repo uses bun\" was repeated as a correction 4 times in 4 sessions after it was written; prose is not enforcing it",
      diff: "@@ -0,0 +1,9 @@\n+---\n+name: never-run-yarn-in-console\n+enabled: true\n+event: bash\n+pattern: \\byarn\\b\n+action: block\n+---\n+\n+**Never run yarn in console; the repo uses bun**\n",
    }),
  ],
  applied: [
    change({
      id: "lp-1", title: "Return early on the failure path; keep the happy path unindented.", target: "profile.md", target_path: "~/.agent-profile/profile.md", at: ago(40),
      quote: "flatten this, I don't want to read four levels of if. return early.",
      diff: "@@ -5,4 +5,5 @@\n ## Code\n \n - Name booleans as questions (`isReady`, `hasCursor`).\n+- Return early on the failure path; keep the happy path unindented. (why: nested conditionals hide the main flow)\n \n ## Explanations\n",
    }),
    change({
      id: "lp-2", title: "Start with what the code does today; history comes after, and only when it changes a decision.", target: "profile.md", target_path: "~/.agent-profile/profile.md", at: ago(26 * H),
      quote: "skip the backstory. tell me what the code does now, then why it was like that.",
      diff: "@@ -9,5 +9,5 @@\n ## Explanations\n \n-- Start with background and how the code got here.\n+- Start with what the code does today; history comes after, and only when it changes a decision.\n - Use one worked example per concept.\n",
    }),
    change({
      id: "lp-6", title: "Run the smoke test after deploying", target: "deploy", target_path: "~/.claude/skills/deploy/SKILL.md", at: ago(2 * D),
      quote: "you forgot the smoke test",
      diff: "@@ -12,3 +12,7 @@\n 3. Run `./deploy.sh production`.\n 4. Post the release link in the channel.\n+\n+## Learned corrections\n+\n+- Run the smoke test after deploying (why: a deploy without it shipped a broken login in November)\n",
    }),
    change({
      id: "lp-4", title: "Remove: Install with `yarn workspaces focus`.", target: "AGENTS.md", target_path: "~/code/console/AGENTS.md", at: ago(3 * D),
      quote: "we don't use yarn here anymore", rationale: "contradicted by a later correction",
      diff: "@@ -3,5 +3,4 @@\n ## Tooling\n \n-- Install with `yarn workspaces focus`.\n - Run `bun test` before pushing.\n",
    }),
    change({
      id: "lp-7", title: "Run the tests before reporting done", target: "lessons", target_path: "lessons:global", at: ago(5 * D),
      quote: "you said done and the suite was red",
      diff: "@@ lessons store @@\n+- Run the tests before reporting done (why: a red suite was reported as finished)\n",
    }),
  ],
};

const stat = (skill: string, uses: number, uses_per_week: number, last_used: string, correction_rate: number, p: Partial<SkillsReport["skills"][number]> = {}): SkillsReport["skills"][number] => ({
  skill, source: "user", uses, uses_per_week, last_used, correction_rate, failure_rate: 0.05, thumbs_up: 0, thumbs_down: 0, pr_merged: 0, trend: null, ...p,
});
export const skillsReport: SkillsReport = {
  generated_at: ago(12),
  skills: [
    stat("review-pr", 82, 12.3, ago(50), 0.12, { thumbs_up: 4, thumbs_down: 1, pr_merged: 9, trend: { version: "git:4be1c02", changed_at: ago(12 * D), uses_per_week_before: 9.5, uses_per_week_after: 13.1, correction_rate_before: 0.18, correction_rate_after: 0.12 } }),
    stat("address-comments", 46, 7.0, ago(3 * H), 0.43, { failure_rate: 0.11, thumbs_down: 3, trend: { version: "git:91aa3f7", changed_at: ago(20 * D), uses_per_week_before: 5.0, uses_per_week_after: 7.2, correction_rate_before: 0.31, correction_rate_after: 0.43 } }),
    stat("explain", 47, 8.5, ago(42), 0.09, { thumbs_up: 6 }),
    stat("learn", 29, 5.3, ago(40), 0, { failure_rate: 0 }),
    stat("investigate", 30, 3.5, ago(29 * H), 0.2, { thumbs_up: 1 }),
    stat("fast-commit", 102, 12.5, ago(2 * H), 0.04, { source: "synced", pr_merged: 21 }),
    stat("verify-pr", 14, 2.5, ago(26 * H), 0.14, { source: "project" }),
    stat("spec-first", 8, 0.8, ago(4 * D), 0.33),
    stat("dataviz", 4, 0.8, ago(9 * D), 0, { source: "plugin", failure_rate: null }),
    stat("human-voice", 10, 1.5, ago(2 * D), 0.17),
  ],
  unused_30_days: ["setup-deploy", "framer", "berkeleytime", "connect-chrome", "context-restore", "pptx-notes", "release-notes"],
  installed: 31,
  tokens: { sessions: 214, input: 18_400_000, output: 2_900_000, cache_read: 412_000_000, cache_write: 36_000_000, subagent: 61_000_000 },
  notes: ["14 synced/plugin skills were also unused for 30 days (see `cockpit skills inventory`)."],
};
export const skillInvocations: SkillInvocation[] = skillsReport.skills.flatMap((s, n) =>
  [0, 1, 2].map<SkillInvocation>((k) => ({
    id: `inv-${n}-${k}`, skill: s.skill, skill_version: s.trend?.version ?? null, trigger: k === 1 ? "slash" : "model", source: "hook", session_id: sessions[(n + k) % sessions.length]?.id ?? "ses-retry", repo: null,
    model: "claude-sonnet-4-5", subagent: false, started_at: ago((k * 26 + n) * H + 42), duration_ms: 41_000, success: true, signals: k === 2 && (s.correction_rate ?? 0) > 0.15 ? ["correction"] : [],
  })),
);

const brag = (p: Pick<BragEntry, "id" | "date" | "title" | "problem" | "action" | "result"> & Partial<BragEntry>): BragEntry => ({
  source_ref: `mock:${p.id}`, source: "session", links: [], tags: [], repo: null, confidence: 0.7, credited: "own", status: "approved", session_id: null, created_at: `${p.date}T17:00:00Z`, updated_at: `${p.date}T17:00:00Z`, ...p,
});
export const bragEntries: BragEntry[] = [
  brag({ id: "br-1", date: day(0), title: "Keyset pagination for /v2/invoices", problem: "Offset paging scanned the whole table on deep pages.", action: "Replaced it with a keyset cursor over (created_at, id).", result: "The PR is open with a benchmark attached.", links: ["https://github.com/acme/ledger-api/pull/431"], tags: ["perf", "feature"], repo: "acme/ledger-api", confidence: 0.8, session_id: "ses-keyset" }),
  brag({ id: "br-2", date: day(2), title: "Removed the legacy webhooks table", problem: "Nothing had written to the table since the v2 migration.", action: "Dropped it with its model and two dead endpoints.", result: "Merged after the migration ran clean on a staging copy.", source: "github_pr", source_ref: "pr:acme/ledger-api#405", links: ["https://github.com/acme/ledger-api/pull/405"], tags: ["infra"], repo: "acme/ledger-api", confidence: 0.9, status: "approved", session_id: "ses-webhooks" }),
  brag({ id: "br-3", date: day(1), title: "Reviewed 6 pull requests", problem: "", action: "Reviewed 6 pull requests, 2 with substantive comments.", result: "Caught a missing index on console#84 and an unbounded retry on ledger-api#428.", source: "github_review", links: ["https://github.com/acme/console/pull/84", "https://github.com/acme/ledger-api/pull/428"], tags: ["review"] }),
  brag({ id: "br-4", date: day(4), title: "Weekly dependency bump", problem: "", action: "The deps workflow bumped 9 packages in console and opened the PR.", result: "CI passed on the first run.", links: ["https://github.com/acme/console/pull/86"], tags: ["infra"], repo: "acme/console", confidence: 0.9, credited: "delegated", status: "approved", session_id: "ses-deps" }),
  brag({ id: "br-5", date: day(3), title: "Merged two overlapping review skills", problem: "review-pr and address-comments fired on the same prompts.", action: "Drafted a merge proposal from telemetry.", result: "", tags: ["mentoring"], confidence: 0.5 }),
  brag({ id: "br-6", date: day(6), title: "Tracked down the retry queue data loss", problem: "Jobs disappeared whenever Redis reconnected.", action: "Found that the worker discards its in-flight batch on reconnect.", result: "Root cause written up on the issue; fix in progress.", links: ["https://github.com/acme/ledger-api/issues/412"], tags: ["reliability"], repo: "acme/ledger-api", confidence: 0.75, status: "approved", session_id: "ses-retry" }),
  brag({ id: "br-7", date: day(12), title: "On-call handbook outline", problem: "", action: "Outlined the handbook from the last four incident reviews.", result: "Six sections, two drafted.", source: "manual", tags: ["docs", "mentoring"], confidence: 1, status: "approved" }),
  brag({ id: "br-8", date: day(19), title: "Console settings: dark mode audit", problem: "", action: "Listed every hard-coded colour in the settings pages (37 of them).", result: "The list is the input for the token work.", links: ["https://github.com/acme/console/pull/88"], tags: ["feature"], repo: "acme/console", status: "approved" }),
  brag({ id: "br-9", date: day(40), title: "Cut CI time on ledger-api", problem: "", action: "Split the integration suite across four runners.", result: "", tags: ["infra", "perf"], repo: "acme/ledger-api", confidence: 0.4, status: "hidden" }),
];

const run = (id: string, workflow: string, status: WorkflowRun["status"], startedMin: number, lengthMin: number | null, output: string, session_id: string | null = null): WorkflowRun => ({
  id, workflow, reason: { type: "scheduled", at: ago(startedMin) }, status, pid: null, session_id, event_id: null, cwd: null,
  output_tail: status === "failed" ? "" : output, error: status === "failed" ? output : null,
  started_at: ago(startedMin), finished_at: lengthMin === null ? null : ago(startedMin - lengthMin),
});

export const workflowRuns: WorkflowRun[] = [
  run("r-101", "pr-feedback", "running", 3, null, "Addressing 2 new review comments on console#88", "ses-feedback"),
  run("r-100", "pr-feedback", "succeeded", 8, 1, "No new comments"),
  run("r-099", "pr-feedback", "succeeded", 13, 1, "No new comments"),
  run("r-098", "pr-feedback", "succeeded", 48, 6, "Asked for a decision on the border token", "ses-feedback"),
  run("r-097", "pr-feedback", "succeeded", 53, 1, "No new comments"),
  run("r-096", "pr-feedback", "failed", 3 * H, 2, "gh: HTTP 502 from api.github.com"),
  run("r-095", "pr-feedback", "succeeded", 3 * H + 5, 1, "No new comments"),
  run("r-090", "morning-triage", "failed", 7 * H, 4, "gh: could not resolve host api.github.com"),
  run("r-080", "morning-triage", "succeeded", 31 * H, 5, "No new issues"),
  run("r-060", "weekly-deps", "succeeded", 4 * D, 12, "Bumped 9 packages; CI green", "ses-deps"),
  run("r-050", "weekly-deps", "failed", 11 * D, 7, "Type errors after bumping typescript"),
  run("r-040", "learn-prune", "succeeded", 2 * D, 3, "Flagged 2 duplicate rules, 1 contradicted rule"),
  run("r-030", "brag-digest", "succeeded", 20 * H, 2, "5 entries this week, 1 of them delegated"),
];

const lastRun = (name: string) => workflowRuns.find((r) => r.workflow === name) ?? null;
const wf = (name: string, trigger: Workflow["trigger"], agent: Workflow["agent"], checkin: Workflow["checkin"], nextMin: number | null, enabled = true): WorkflowEntry => {
  const last_run = lastRun(name);
  return {
    path: `~/.cockpit/workflows/${name}.yaml`,
    workflow: { name, description: "", trigger, missed: "run_once", agent, model: null, workspace: "none", folder: null, step: { type: "agent", prompt: "(mock)" }, checkin, permission_mode: "auto", timeout_seconds: 1800, enabled },
    error: null,
    state: { name, next_run: nextMin === null ? null : ahead(nextMin), event_cursor: 0, trigger_sig: null, running_run_id: last_run?.status === "running" ? last_run.id : null },
    last_run,
  };
};
export const workflows: WorkflowEntry[] = [
  wf("pr-feedback", { type: "every", seconds: 300 }, "claude_code", "on_decision", 2),
  wf("morning-triage", { type: "at", hour: 9, minute: 0, days: ["mon", "tue", "wed", "thu", "fri"] }, "opencode", "never", 17 * H),
  wf("weekly-deps", { type: "at", hour: 10, minute: 0, days: ["mon"] }, "opencode", "before_push", 3 * D),
  wf("learn-prune", { type: "at", hour: 16, minute: 0, days: ["fri"] }, "claude_code", "always", 5 * D),
  wf("brag-digest", { type: "at", hour: 17, minute: 0, days: ["fri"] }, "claude_code", "never", 5 * D + H),
  wf("ci-watch", { type: "github", kind: "ci_failed", repos: ["acme/*"] }, "opencode", "on_decision", null, false),
];

export const artifacts: Artifact[] = [
  { id: "ar-1", work_item_id: "wi-412", session_id: "ses-retry", title: "Why the retry queue drops jobs", kind: "markdown", path: "~/.cockpit/projects/artifacts/retry-queue.md", origin: "agent", created_at: ago(90), updated_at: ago(90) },
  { id: "ar-2", work_item_id: "wi-412", session_id: "ses-retry", title: "Files touched", kind: "markdown", path: "~/.cockpit/projects/artifacts/files.md", origin: "agent", created_at: ago(30), updated_at: ago(30) },
  { id: "ar-3", work_item_id: "wi-431", session_id: "ses-keyset", title: "Keyset cursor flow", kind: "mermaid", path: "~/.cockpit/projects/artifacts/keyset.mmd", origin: "agent", created_at: ago(4 * H), updated_at: ago(4 * H) },
  { id: "ar-4", work_item_id: null, session_id: "ses-keyset-fork", title: "Offset fallback: what breaks", kind: "markdown", path: "~/.cockpit/projects/artifacts/offset-fallback.md", origin: "agent", created_at: ago(80), updated_at: ago(80) },
];

export const artifactBodies: Record<string, string> = {
  "ar-4": `# Offset fallback: what breaks

Old mobile clients still send \`page\` and \`per_page\`. Keeping offset alive next to the cursor has three costs.

## 1. Two orderings
Offset pages sort by \`id\`; the cursor sorts by \`(created_at, id)\`. A client that switches mid-list sees rows twice.

## 2. The slow query stays
Past page 400 the offset scan is the same 1.8 s query the cursor was written to remove.

## 3. Recommendation
Serve offset for 90 days behind a \`Sunset\` header, capped at page 50, then return 410.
`,
  "ar-1": `# Why the retry queue drops jobs

**Problem.** When Redis reconnects, the worker throws away the batch it was holding. Those jobs are never retried.

## Mechanism

1. \`Worker.poll()\` pops up to 50 jobs with \`LMPOP\` and holds them in memory.
2. A reconnect fires \`onReady\`, which calls \`reset()\`.
3. \`reset()\` clears \`this.batch\` without re-enqueueing it.

\`\`\`mermaid
flowchart LR
  A[poll: LMPOP 50] --> B[batch in memory]
  B --> C{Redis reconnects?}
  C -- no --> D[process and ack]
  C -- yes --> E[reset]
  E --> F[batch cleared]
  F --> G[jobs lost]
\`\`\`

## Files touched

| File | Change |
|---|---|
| \`src/queue/worker.ts\` | re-enqueue the batch inside \`reset()\` |
| \`src/queue/worker.test.ts\` | reconnect test with a fake client |

## Open decisions

- At-least-once delivery means consumers must be idempotent. \`InvoiceMailer\` is not yet.
`,
  "ar-2": `# Files touched

- \`src/queue/worker.ts\`: \`reset()\` now returns the in-flight batch to the head of the list.
- \`src/queue/worker.test.ts\`: new test \`re-enqueues the batch on reconnect\`.
- \`src/mail/invoice-mailer.ts\`: **not changed yet**, waiting on the reconnect decision.
`,
  "ar-3": `sequenceDiagram
  participant C as Client
  participant A as API
  participant D as Postgres
  C->>A: GET /v2/invoices?limit=50
  A->>D: ORDER BY created_at, id LIMIT 51
  D-->>A: 51 rows
  A-->>C: 50 rows + cursor(created_at, id)
  C->>A: GET /v2/invoices?cursor=...
  A->>D: WHERE (created_at, id) > (cursor) LIMIT 51
  D-->>A: rows
  A-->>C: rows + next cursor
`,
};

// ───────── transcripts ─────────

type Step = { role: Message["role"] | "tool"; text?: string; tool?: [name: string, summary: string, output: string, ok?: boolean] };

const retryScript: Step[] = [
  { role: "user", text: "Jobs disappear from the retry queue whenever Redis blips. Issue #412 has a repro. Find out why and fix it." },
  { role: "assistant", text: "I'll read the worker and reproduce the reconnect first." },
  { role: "tool", tool: ["Read", "src/queue/worker.ts", "export class Worker {\n  private batch: Job[] = [];\n  async poll() { this.batch = await this.redis.lmpop(50); }\n  private reset() { this.batch = []; }\n}"] },
  { role: "tool", tool: ["Grep", "reset\\( in src/queue", "src/queue/worker.ts:41:    this.redis.on('ready', () => this.reset());\nsrc/queue/worker.ts:88:  private reset() {"] },
  { role: "assistant", text: "Found it. `reset()` runs on every `ready` event and clears `this.batch` **without** putting the jobs back:\n\n```ts\nprivate reset() {\n  this.batch = [];\n}\n```\n\nAnything popped by `LMPOP` and not yet acked is gone." },
  { role: "tool", tool: ["Bash", "bun test src/queue/worker.test.ts", "bun test v1.3.14\n\n src/queue/worker.test.ts:\n ✓ polls in batches of 50\n ✗ re-enqueues the batch on reconnect\n   expected 50 jobs, received 0\n\n 1 pass, 1 fail", false] },
  { role: "assistant", text: "The new test fails the way the issue describes: 50 jobs in, 0 after reconnect. There are three reasonable fixes and they differ in what consumers must tolerate, so I've put the choice in your inbox:\n\n1. Re-enqueue the batch (at-least-once)\n2. Persist a cursor and resume\n3. Keep dropping, but log and alert\n\nI'll wait for your answer before changing `reset()`." },
];

const generic: Step[] = [
  { role: "user", text: "Pick this up where the last run left off." },
  { role: "assistant", text: "Reading the workspace to see what changed." },
  { role: "tool", tool: ["Bash", "git status --short", " M src/index.ts\n?? notes.md"] },
  { role: "assistant", text: "Two files changed since the last commit. I'll continue from `src/index.ts`." },
];

const longTools: Array<[string, string, string]> = [
  ["Read", "src/theme/tokens.css", ":root {\n  --border-subtle: #e4e6eb;\n  --surface: #ffffff;\n}"],
  ["Grep", "#[0-9a-f]{6} in src/pages/settings", "src/pages/settings/Profile.tsx:18:  color: '#1b1f24'\nsrc/pages/settings/Billing.tsx:44:  background: '#f6f8fa'"],
  ["Edit", "src/pages/settings/Billing.tsx", "- background: '#f6f8fa'\n+ background: 'var(--surface-sunken)'"],
  ["Bash", "bun run typecheck", "$ tsc --noEmit\nDone in 4.1s"],
];

function longScript(turns: number): Step[] {
  const out: Step[] = [{ role: "user", text: "Replace every hard-coded colour in the settings pages with a token, and add dark values. Work in small steps." }];
  for (let i = 0; i < turns; i++) {
    const t = longTools[i % longTools.length]!;
    out.push({ role: "tool", tool: [t[0], t[1], t[2]] });
    if (i % 3 === 2) out.push({ role: "assistant", text: `Step ${Math.floor(i / 3) + 1} of ${Math.floor(turns / 3)} done. Replaced the literals with tokens and checked the dark values against the contrast table.` });
  }
  return out;
}

/** A scripted tool step becomes an assistant message holding the call and its result. */
function message(id: string, sessionId: string, timestamp: string, st: Step): Message {
  const blocks: Message["blocks"] = st.tool
    ? [
        { type: "tool_call", id: `${id}-call`, name: st.tool[0], input_summary: st.tool[1], input: {} },
        { type: "tool_result", tool_call_id: `${id}-call`, text: st.tool[2], is_error: st.tool[3] === false },
      ]
    : [{ type: "text", text: st.text ?? "" }];
  return { id, session_id: sessionId, role: st.role === "tool" ? "assistant" : st.role, blocks, timestamp };
}

function build(sessionId: string, steps: Step[], startMin: number): Message[] {
  const gap = startMin / Math.max(steps.length, 1);
  return steps.map((st, i) => message(`${sessionId}-m${i}`, sessionId, ago(Math.round(startMin - i * gap)), st));
}

export function transcriptFor(sessionId: string): Message[] {
  if (sessionId === "ses-retry") return build(sessionId, retryScript, 96);
  if (sessionId === "ses-dark") return build(sessionId, longScript(450), 42);
  return build(sessionId, generic, 30);
}

/** One more message for a session that is still working (mock follow). */
export function nextLiveMessage(sessionId: string, n: number): Message {
  const t = longTools[n % longTools.length]!;
  const step: Step = n % 4 === 3 ? { role: "assistant", text: "Still going. Moving to the next file." } : { role: "tool", tool: [t[0], t[1], t[2]] };
  return message(`${sessionId}-live${n}`, sessionId, new Date().toISOString(), step);
}
