// MOCK DATA. Not real. Served only through src/mock/index.ts, behind src/mock/flag.ts.
// Shapes are the assumed phase-2 contracts recorded in app/WIRING.md.
import type {
  Artifact,
  BragEntry,
  InboxItem,
  LearnProposal,
  Session,
  SkillsReport,
  TranscriptMessage,
  WorkItem,
  Workflow,
  WorkflowRun,
  Workspace,
} from "../types";

const NOW = Date.now();
export const ago = (minutes: number): string => new Date(NOW - minutes * 60_000).toISOString().replace(/\.\d+Z$/, "Z");
export const ahead = (minutes: number): string => ago(-minutes);
const day = (daysAgo: number): string => ago(daysAgo * 1440).slice(0, 10);
const H = 60;
const D = 1440;

export const workItems: WorkItem[] = [
  { id: "wi-412", source: "github", kind: "issue", title: "Retry queue drops jobs when Redis reconnects", url: "https://github.com/acme/ledger-api/issues/412", repo: "acme/ledger-api", number: 412, status: "open", created_at: ago(3 * D), updated_at: ago(4) },
  { id: "wi-431", source: "github", kind: "pr", title: "Paginate /v2/invoices with keyset cursors", url: "https://github.com/acme/ledger-api/pull/431", repo: "acme/ledger-api", number: 431, status: "open", created_at: ago(2 * D), updated_at: ago(11) },
  { id: "wi-88", source: "github", kind: "pr", title: "Dark mode tokens for the settings pages", url: "https://github.com/acme/console/pull/88", repo: "acme/console", number: 88, status: "open", created_at: ago(5 * D), updated_at: ago(2 * H) },
  { id: "wi-97", source: "github", kind: "issue", title: "CSV export times out past 50k rows", url: "https://github.com/acme/console/issues/97", repo: "acme/console", number: 97, status: "open", created_at: ago(6 * H), updated_at: ago(6 * H) },
  { id: "wi-m1", source: "manual", kind: null, title: "Draft the Q1 on-call handbook", url: null, repo: null, number: null, status: "open", created_at: ago(4 * D), updated_at: ago(26 * H) },
  { id: "wi-405", source: "github", kind: "pr", title: "Drop the legacy webhooks table", url: "https://github.com/acme/ledger-api/pull/405", repo: "acme/ledger-api", number: 405, status: "merged", created_at: ago(9 * D), updated_at: ago(2 * D) },
];

export const workspaces: Workspace[] = [
  { id: "ws-412", kind: "worktree", path: "~/code/ledger-api.wt/412-retry-queue", repo: "acme/ledger-api", branch: "fix/412-retry-queue", work_item_id: "wi-412", created_at: ago(3 * D) },
  { id: "ws-431", kind: "worktree", path: "~/code/ledger-api.wt/431-keyset", repo: "acme/ledger-api", branch: "feat/keyset-invoices", work_item_id: "wi-431", created_at: ago(2 * D) },
  { id: "ws-88", kind: "worktree", path: "~/code/console.wt/88-dark-tokens", repo: "acme/console", branch: "feat/dark-tokens", work_item_id: "wi-88", created_at: ago(5 * D) },
  { id: "ws-scratch", kind: "folder", path: "~/code/scratch/bench", repo: null, branch: null, work_item_id: null, created_at: ago(2 * D) },
];

const s = (p: Partial<Session> & Pick<Session, "id" | "state" | "title">): Session => ({
  harness: "claude_code", origin: "app", cwd: null, repo: null, branch: null, model: "claude-sonnet-4-5", transcript_path: null,
  work_item_id: null, workspace_id: null, summary: null, started_at: ago(3 * H), updated_at: ago(5), ended_at: null, ...p,
});

export const sessions: Session[] = [
  s({ id: "ses-retry", state: "waiting", title: "Fix retry queue reconnect", work_item_id: "wi-412", workspace_id: "ws-412", cwd: "~/code/ledger-api.wt/412-retry-queue", repo: "acme/ledger-api", branch: "fix/412-retry-queue", started_at: ago(96), updated_at: ago(4) }),
  s({ id: "ses-keyset", state: "waiting", title: "Keyset pagination for invoices", work_item_id: "wi-431", workspace_id: "ws-431", cwd: "~/code/ledger-api.wt/431-keyset", repo: "acme/ledger-api", branch: "feat/keyset-invoices", started_at: ago(5 * H), updated_at: ago(11) }),
  s({ id: "ses-dark", state: "working", title: "Dark mode tokens", work_item_id: "wi-88", workspace_id: "ws-88", cwd: "~/code/console.wt/88-dark-tokens", repo: "acme/console", branch: "feat/dark-tokens", started_at: ago(42), updated_at: ago(0) }),
  s({ id: "ses-bench", state: "working", title: "Benchmark JSON parsers", harness: "opencode", model: "opencode-go/qwen3-coder", workspace_id: "ws-scratch", cwd: "~/code/scratch/bench", started_at: ago(18), updated_at: ago(1) }),
  s({ id: "ses-feedback", state: "working", title: "pr-feedback · console#88", origin: "workflow", work_item_id: "wi-88", workspace_id: "ws-88", cwd: "~/code/console.wt/88-dark-tokens", repo: "acme/console", branch: "feat/dark-tokens", started_at: ago(3), updated_at: ago(0) }),
  s({ id: "ses-term", state: "idle", title: "Rebase onto main", origin: "terminal", cwd: "~/code/ledger-api", repo: "acme/ledger-api", branch: "main", started_at: ago(7 * H), updated_at: ago(52) }),
  s({ id: "ses-regex", state: "idle", title: "Explain this lookbehind regex", cwd: null, started_at: ago(26 * H), updated_at: ago(25 * H) }),
  s({ id: "ses-handbook", state: "idle", title: "On-call handbook outline", work_item_id: "wi-m1", cwd: "~/notes", started_at: ago(27 * H), updated_at: ago(26 * H) }),
  s({ id: "ses-webhooks", state: "done", title: "Drop legacy webhooks table", work_item_id: "wi-405", repo: "acme/ledger-api", branch: "chore/drop-webhooks", started_at: ago(3 * D), updated_at: ago(2 * D), ended_at: ago(2 * D), summary: "Removed the table, its model and two dead endpoints; migration verified on a staging copy." }),
  s({ id: "ses-flaky", state: "failed", title: "Bisect flaky upload test", cwd: "~/code/console", repo: "acme/console", branch: "main", started_at: ago(30 * H), updated_at: ago(29 * H), ended_at: ago(29 * H), summary: "Hit the usage limit after 14 of 22 bisect steps." }),
  s({ id: "ses-deps", state: "done", title: "Weekly dependency bump", origin: "workflow", harness: "opencode", model: "opencode-go/qwen3-coder", repo: "acme/console", branch: "chore/deps-w49", started_at: ago(4 * D), updated_at: ago(4 * D), ended_at: ago(4 * D), summary: "Bumped 9 packages; CI green." }),
];

const inbox = (p: Partial<InboxItem> & Pick<InboxItem, "id" | "kind" | "title">): InboxItem => ({
  state: "open", session_id: null, work_item_id: null, body: "", payload: {}, answer: null, notified_at: ago(1), created_at: ago(5), answered_at: null, ...p,
});

export const inboxItems: InboxItem[] = [
  inbox({ id: "in-1", kind: "question", session_id: "ses-retry", work_item_id: "wi-412", title: "Which reconnect behaviour should the retry queue use?", body: "On reconnect the worker currently discards its in-flight batch. I can make it safe three ways; they differ in how much duplicate work a consumer may see.", payload: { options: ["Re-enqueue the batch (at-least-once)", "Persist a cursor and resume", "Keep dropping, but log and alert"], allow_text: true }, created_at: ago(4) }),
  inbox({ id: "in-2", kind: "permission", session_id: "ses-keyset", work_item_id: "wi-431", title: "Run a database migration", body: "Adds a composite index needed by the keyset query. Runs against the local dev database only.", payload: { tool: "Bash", input: { command: "bun run migrate -- --name add_invoices_created_id_idx" } }, created_at: ago(11) }),
  inbox({ id: "in-3", kind: "decision", session_id: "ses-feedback", work_item_id: "wi-88", title: "Two reviewers disagree about the border token", body: "Priya wants `--border-subtle` reused; Tomás asked for a new `--border-input`. The workflow is set to check in on decisions.", payload: { options: ["Reuse --border-subtle", "Add --border-input"] }, created_at: ago(2) }),
  inbox({ id: "in-4", kind: "notice", session_id: "ses-flaky", title: "Bisect stopped: usage limit reached", body: "14 of 22 steps finished. The remaining range is `a41f9c2..e07b113`. Resume when the limit resets at 18:00.", created_at: ago(29 * H) }),
  inbox({ id: "in-5", kind: "digest", title: "Weekly brag digest is ready", body: "5 entries from this week, 1 of them delegated. Approve to add them to the sheet.", payload: { markdown: "- Shipped keyset pagination for invoices (ledger-api#431)\n- Removed the legacy webhooks table (ledger-api#405)\n- Reviewed 6 PRs, 2 with substantive changes" }, created_at: ago(20 * H) }),
  inbox({ id: "in-6", kind: "question", state: "answered", session_id: "ses-webhooks", work_item_id: "wi-405", title: "Keep the webhooks audit rows?", payload: { options: ["Archive to S3", "Delete"] }, answer: { choice: "Archive to S3" }, created_at: ago(3 * D), answered_at: ago(3 * D - 6) }),
  inbox({ id: "in-7", kind: "notice", state: "dismissed", title: "GitHub sync skipped: rate limit", created_at: ago(2 * D), answered_at: ago(2 * D - 30) }),
];

export const proposals: LearnProposal[] = [
  {
    id: "lp-1", tier: "delta", op: "add", category: "code_style", target: "~/.agent-profile/profile.md", title: "Prefer early returns over nested conditionals",
    why: "You asked for the same restructuring in three reviews this week.", quote: "flatten this, I don't want to read four levels of if. return early.", quote_session_id: "ses-keyset",
    diff: " ## Code style\n - Name booleans as questions (`isReady`, `hasCursor`).\n+- Return early on the failure path; keep the happy path unindented.\n+  Why: nested conditionals hide the main flow.\n - No abbreviations in exported names.",
    evidence_count: 3, state: "pending", created_at: ago(40),
  },
  {
    id: "lp-2", tier: "delta", op: "edit", category: "explanation_style", target: "~/.agent-profile/profile.md", title: "Lead explanations with the mechanism, not the history",
    why: "The existing rule says to give context first; your last two corrections say the opposite.", quote: "skip the backstory. tell me what the code does now, then why it was like that.", quote_session_id: "ses-regex",
    diff: " ## Explanations\n-- Start with background and how the code got here.\n+- Start with what the code does today, in one paragraph.\n+- History comes after, and only when it changes a decision.\n - Use one worked example per concept.",
    evidence_count: 2, state: "pending", created_at: ago(26 * H),
  },
  {
    id: "lp-3", tier: "structural", op: "merge", category: "workflow", target: "~/.claude/skills/review-pr/SKILL.md", title: "Merge review-pr and address-comments into one skill",
    why: "Both fire on the same prompts (11 of 14 overlaps in 30 days) and `address-comments` has a 43% correction rate.", quote: "why did it run the review skill again, I only asked it to fix the comments", quote_session_id: "ses-feedback",
    diff: " ---\n name: review-pr\n-description: Review a pull request for correctness.\n+description: Review a pull request, or address its review comments.\n ---\n+## When the PR already has review comments\n+1. Read every unresolved thread before touching code.\n+2. Fix, reply on the thread, and never re-review the whole diff.\n-See also: address-comments (separate skill).",
    evidence_count: 11, state: "pending", created_at: ago(2 * D),
  },
  {
    id: "lp-4", tier: "delta", op: "delete", category: "project_convention", target: "acme/console · AGENTS.md", title: "Remove the rule about yarn workspaces",
    why: "The repo moved to bun in November; the rule was contradicted in 4 later sessions.", quote: "we don't use yarn here anymore", quote_session_id: "ses-dark",
    diff: " ## Tooling\n-- Install with `yarn workspaces focus`.\n - Run `bun test` before pushing.",
    evidence_count: 4, state: "pending", created_at: ago(3 * D),
  },
];

const wk = (uses: number[]) => uses;
export const skillsReport: SkillsReport = {
  generated_at: ago(12),
  skills: [
    { skill: "review-pr", weekly_uses: wk([6, 9, 7, 11, 10, 12, 14, 13]), correction_rate: 0.12, prev_correction_rate: 0.18, harnesses: ["claude_code", "opencode"], last_used_at: ago(50) },
    { skill: "address-comments", weekly_uses: wk([3, 4, 6, 5, 7, 6, 8, 7]), correction_rate: 0.43, prev_correction_rate: 0.31, harnesses: ["claude_code"], last_used_at: ago(3 * H) },
    { skill: "explain", weekly_uses: wk([2, 2, 5, 4, 6, 9, 8, 11]), correction_rate: 0.09, prev_correction_rate: 0.22, harnesses: ["claude_code"], last_used_at: ago(42) },
    { skill: "learn", weekly_uses: wk([0, 1, 3, 4, 4, 6, 5, 6]), correction_rate: 0.0, prev_correction_rate: 0.05, harnesses: ["claude_code", "opencode"], last_used_at: ago(40) },
    { skill: "investigate", weekly_uses: wk([5, 4, 4, 3, 5, 2, 3, 4]), correction_rate: 0.2, prev_correction_rate: 0.19, harnesses: ["claude_code"], last_used_at: ago(29 * H) },
    { skill: "fast-commit", weekly_uses: wk([12, 14, 11, 15, 13, 16, 12, 9]), correction_rate: 0.04, prev_correction_rate: 0.04, harnesses: ["claude_code", "opencode"], last_used_at: ago(2 * H) },
    { skill: "verify-pr", weekly_uses: wk([1, 0, 2, 1, 3, 2, 2, 3]), correction_rate: 0.14, prev_correction_rate: 0.25, harnesses: ["claude_code"], last_used_at: ago(26 * H) },
    { skill: "spec-first", weekly_uses: wk([2, 1, 0, 2, 1, 1, 0, 1]), correction_rate: 0.33, prev_correction_rate: 0.25, harnesses: ["claude_code"], last_used_at: ago(4 * D) },
    { skill: "dataviz", weekly_uses: wk([0, 0, 1, 0, 2, 0, 1, 0]), correction_rate: 0.0, prev_correction_rate: 0.5, harnesses: ["claude_code"], last_used_at: ago(9 * D) },
    { skill: "human-voice", weekly_uses: wk([1, 2, 1, 1, 0, 2, 1, 2]), correction_rate: 0.17, prev_correction_rate: 0.2, harnesses: ["claude_code"], last_used_at: ago(2 * D) },
  ],
  unused_30d: [
    { skill: "setup-deploy", last_used_at: ago(61 * D) },
    { skill: "framer", last_used_at: ago(48 * D) },
    { skill: "berkeleytime", last_used_at: ago(44 * D) },
    { skill: "connect-chrome", last_used_at: ago(39 * D) },
    { skill: "context-restore", last_used_at: ago(33 * D) },
    { skill: "pptx-notes", last_used_at: null },
    { skill: "release-notes", last_used_at: null },
  ],
};

export const bragEntries: BragEntry[] = [
  { id: "br-1", date: day(0), title: "Keyset pagination for /v2/invoices", impact: "Offset paging scanned the whole table on deep pages. Replaced it with a keyset cursor over (created_at, id); the PR is open with a benchmark attached.", links: [{ label: "ledger-api#431", url: "https://github.com/acme/ledger-api/pull/431" }], tags: ["perf", "feature"], repo: "acme/ledger-api", confidence: 0.8, credit: "me", state: "candidate", session_id: "ses-keyset" },
  { id: "br-2", date: day(2), title: "Removed the legacy webhooks table", impact: "Dropped a table nothing had written to since the v2 migration, plus its model and two dead endpoints. Merged after the migration ran clean on a staging copy.", links: [{ label: "ledger-api#405", url: "https://github.com/acme/ledger-api/pull/405" }], tags: ["infra"], repo: "acme/ledger-api", confidence: 0.9, credit: "me", state: "approved", session_id: "ses-webhooks" },
  { id: "br-3", date: day(1), title: "Reviewed 6 pull requests", impact: "Two reviews changed the outcome: caught a missing index on console#84 and an unbounded retry on ledger-api#428.", links: [{ label: "console#84", url: "https://github.com/acme/console/pull/84" }, { label: "ledger-api#428", url: "https://github.com/acme/ledger-api/pull/428" }], tags: ["review"], repo: null, confidence: 0.7, credit: "me", state: "candidate", session_id: null },
  { id: "br-4", date: day(4), title: "Weekly dependency bump", impact: "The deps workflow bumped 9 packages in console and opened the PR; CI passed on the first run.", links: [{ label: "console#86", url: "https://github.com/acme/console/pull/86" }], tags: ["infra"], repo: "acme/console", confidence: 0.9, credit: "delegated", state: "approved", session_id: "ses-deps" },
  { id: "br-5", date: day(3), title: "Merged two overlapping review skills", impact: "review-pr and address-comments fired on the same prompts. Proposal drafted from telemetry; pending my approval.", links: [], tags: ["mentoring"], repo: null, confidence: 0.5, credit: "me", state: "candidate", session_id: null },
  { id: "br-6", date: day(6), title: "Tracked down the retry queue data loss", impact: "Found that the worker discards its in-flight batch when Redis reconnects. Root cause written up on the issue; fix in progress.", links: [{ label: "ledger-api#412", url: "https://github.com/acme/ledger-api/issues/412" }], tags: ["reliability"], repo: "acme/ledger-api", confidence: 0.75, credit: "me", state: "approved", session_id: "ses-retry" },
  { id: "br-7", date: day(12), title: "On-call handbook outline", impact: "Outlined the handbook from the last four incident reviews; six sections, two drafted.", links: [], tags: ["mentoring"], repo: null, confidence: 0.6, credit: "me", state: "approved", session_id: "ses-handbook" },
  { id: "br-8", date: day(19), title: "Console settings: dark mode audit", impact: "Listed every hard-coded colour in the settings pages (37 of them) as the input for the token work.", links: [{ label: "console#88", url: "https://github.com/acme/console/pull/88" }], tags: ["feature"], repo: "acme/console", confidence: 0.7, credit: "me", state: "approved", session_id: null },
  { id: "br-9", date: day(40), title: "Cut CI time on ledger-api", impact: "Split the integration suite across four runners.", links: [], tags: ["infra", "perf"], repo: "acme/ledger-api", confidence: 0.4, credit: "me", state: "hidden", session_id: null },
];

const run = (id: string, workflow: string, status: WorkflowRun["status"], startedMin: number, lengthMin: number | null, summary: string, session_id: string | null = null): WorkflowRun => ({
  id, workflow, status, started_at: ago(startedMin), ended_at: lengthMin === null ? null : ago(startedMin - lengthMin), session_id, summary,
});

export const workflowRuns: WorkflowRun[] = [
  run("r-101", "pr-feedback", "running", 3, null, "Addressing 2 new review comments on console#88", "ses-feedback"),
  run("r-100", "pr-feedback", "ok", 8, 1, "No new comments"),
  run("r-099", "pr-feedback", "ok", 13, 1, "No new comments"),
  run("r-098", "pr-feedback", "waiting", 48, 6, "Asked for a decision on the border token", "ses-feedback"),
  run("r-097", "pr-feedback", "ok", 53, 1, "No new comments"),
  run("r-096", "pr-feedback", "failed", 3 * H, 2, "gh: HTTP 502 from api.github.com"),
  run("r-095", "pr-feedback", "ok", 3 * H + 5, 1, "No new comments"),
  run("r-090", "morning-triage", "ok", 7 * H, 4, "3 issues labelled, 1 assigned to you"),
  run("r-080", "morning-triage", "ok", 31 * H, 5, "No new issues"),
  run("r-070", "morning-triage", "skipped", 55 * H, 0, "Mac was asleep; missed policy is skip"),
  run("r-060", "weekly-deps", "ok", 4 * D, 12, "Bumped 9 packages; CI green", "ses-deps"),
  run("r-050", "weekly-deps", "failed", 11 * D, 7, "Type errors after bumping typescript"),
  run("r-040", "learn-prune", "ok", 2 * D, 3, "Flagged 2 duplicate rules, 1 contradicted rule"),
  run("r-030", "brag-digest", "ok", 20 * H, 2, "5 entries, sent to inbox"),
];

const lastRun = (name: string) => workflowRuns.find((r) => r.workflow === name) ?? null;
export const workflows: Workflow[] = [
  { name: "pr-feedback", trigger: { every: "5m" }, agent: "claude_code", checkin: "on_decision", enabled: true, next_run: ahead(2), last_run: lastRun("pr-feedback") },
  { name: "morning-triage", trigger: { at: "09:00", days: "weekdays" }, agent: "opencode", checkin: "never", enabled: true, next_run: ahead(17 * H), last_run: lastRun("morning-triage") },
  { name: "weekly-deps", trigger: { at: "10:00", days: "mon" }, agent: "opencode", checkin: "before_push", enabled: true, next_run: ahead(3 * D), last_run: lastRun("weekly-deps") },
  { name: "learn-prune", trigger: { at: "16:00", days: "fri" }, agent: "claude_code", checkin: "always", enabled: true, next_run: ahead(5 * D), last_run: lastRun("learn-prune") },
  { name: "brag-digest", trigger: { at: "17:00", days: "fri" }, agent: "claude_code", checkin: "never", enabled: true, next_run: ahead(5 * D + H), last_run: lastRun("brag-digest") },
  { name: "ci-watch", trigger: { github: "check_run", repos: ["acme/*"] }, agent: "opencode", checkin: "on_decision", enabled: false, next_run: null, last_run: null },
];

export const artifacts: Artifact[] = [
  { id: "ar-1", work_item_id: "wi-412", session_id: "ses-retry", title: "Why the retry queue drops jobs", kind: "markdown", path: ".cockpit/artifacts/retry-queue.md", created_at: ago(90) },
  { id: "ar-2", work_item_id: "wi-412", session_id: "ses-retry", title: "Files touched", kind: "markdown", path: ".cockpit/artifacts/files.md", created_at: ago(30) },
  { id: "ar-3", work_item_id: "wi-431", session_id: "ses-keyset", title: "Keyset cursor flow", kind: "mermaid", path: ".cockpit/artifacts/keyset.mmd", created_at: ago(4 * H) },
];

export const artifactBodies: Record<string, string> = {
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

type Step = { role: TranscriptMessage["role"]; text?: string; tool?: [name: string, summary: string, output: string, ok?: boolean] };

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

function build(sessionId: string, steps: Step[], startMin: number): TranscriptMessage[] {
  const gap = startMin / Math.max(steps.length, 1);
  return steps.map((st, i) => ({
    id: `${sessionId}-m${i}`,
    session_id: sessionId,
    role: st.role,
    ts: ago(Math.round(startMin - i * gap)),
    text: st.text ?? "",
    tool: st.tool ? { name: st.tool[0], summary: st.tool[1], input: st.tool[1], output: st.tool[2], status: st.tool[3] === false ? "error" : "ok", duration_ms: 120 + ((i * 97) % 2400) } : null,
  }));
}

export function transcriptFor(sessionId: string): TranscriptMessage[] {
  if (sessionId === "ses-retry") return build(sessionId, retryScript, 96);
  if (sessionId === "ses-dark") return build(sessionId, longScript(450), 42);
  return build(sessionId, generic, 30);
}

/** One more message for a session that is still working (mock follow). */
export function nextLiveMessage(sessionId: string, n: number): TranscriptMessage {
  const t = longTools[n % longTools.length]!;
  const isText = n % 4 === 3;
  return {
    id: `${sessionId}-live${n}`,
    session_id: sessionId,
    role: isText ? "assistant" : "tool",
    ts: new Date().toISOString(),
    text: isText ? "Still going. Moving to the next file." : "",
    tool: isText ? null : { name: t[0], summary: t[1], input: t[1], output: t[2], status: "ok", duration_ms: 300 + n * 13 },
  };
}
