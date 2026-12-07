// In-memory reviews, recordings and wiki for the browser preview (`bun run dev:mock`).
// Same contract as rrwReal; the sample screenshots are real ones from a verify run of a small counter page.
import type { RrwBackend } from "./api";
import type { Finding, PrDetails, Recording, RecordingProgress, RecordingSettings, RecordingStep, Review, VerifySettings, WikiPage, WikiProgress, WikiState } from "./types";

const delay = <T,>(value: T, ms = 60): Promise<T> => new Promise((r) => setTimeout(() => r(structuredClone(value)), ms));
const nowIso = () => new Date().toISOString().replace(/\.\d+Z$/, "Z");
const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString().replace(/\.\d+Z$/, "Z");
let seq = 0;
const id = (prefix: string) => `${prefix}-${Date.now().toString(36)}${(seq++).toString(36)}`;
function need<T>(v: T | undefined, what: string): T {
  if (v === undefined) throw new Error(`no ${what}`);
  return v;
}

function emitter<T>() {
  const listeners = new Set<(payload: T) => void>();
  return {
    on: (cb: (payload: T) => void) => {
      listeners.add(cb);
      return () => void listeners.delete(cb);
    },
    emit: (payload: T) => listeners.forEach((l) => l(structuredClone(payload))),
  };
}

// ───────── reviews ─────────

const PR_KEY = "pr:acme/ledger-api#431";
const DIR_KEY = "dir:~/code/console.wt/88-dark-tokens@88-dark-tokens";

const reviews: Review[] = [
  { id: "rev-431-2", target_key: PR_KEY, work_item_id: "wi-431", session_id: "ses-keyset", repo: "acme/ledger-api", pr_number: 431, folder: null, branch: "431-keyset", base_sha: "9c1e7a2f", head_sha: "4be09d13", incremental: true, status: "done", summary: "1 finding (1 P2), 1 confirmed by the second pass", error: null, cost_usd: 0.19, created_at: ago(35), finished_at: ago(33), finding_count: 1, validated_count: 1 },
  { id: "rev-431-1", target_key: PR_KEY, work_item_id: "wi-431", session_id: "ses-keyset", repo: "acme/ledger-api", pr_number: 431, folder: null, branch: "431-keyset", base_sha: "main", head_sha: "9c1e7a2f", incremental: false, status: "done", summary: "3 findings (1 P1, 1 P2, 1 P3), 2 confirmed by the second pass", error: null, cost_usd: 0.41, created_at: ago(190), finished_at: ago(187), finding_count: 3, validated_count: 2 },
  { id: "rev-88-1", target_key: DIR_KEY, work_item_id: "wi-88", session_id: "ses-dark", repo: null, pr_number: null, folder: "~/code/console.wt/88-dark-tokens", branch: "88-dark-tokens", base_sha: "71aa03c9", head_sha: "e2f4b6a0", incremental: false, status: "done", summary: "No findings", error: null, cost_usd: 0.12, created_at: ago(300), finished_at: ago(299), finding_count: 0, validated_count: 0 },
];

const finding = (f: Partial<Finding> & Pick<Finding, "id" | "review_id" | "file" | "line_start" | "severity" | "title" | "explanation">): Finding => ({
  target_key: PR_KEY, line_end: f.line_start, suggested_fix: null, validated: true, validation_note: null, state: "open", state_changed_at: null, sent_session_id: null, posted_url: null, created_at: ago(188), ...f,
});

const findings: Finding[] = [
  finding({ id: "f-1", review_id: "rev-431-1", file: "src/invoices/cursor.ts", line_start: 41, line_end: 47, severity: "p1", title: "Cursor skips rows that share a created_at", explanation: "The keyset compares `created_at > $1` only. Two invoices created in the same millisecond straddle a page boundary and the second one is never returned. The old offset query did not have this gap.", suggested_fix: "Order and compare on `(created_at, id)`: `WHERE (created_at, id) > ($1, $2) ORDER BY created_at, id`.", validation_note: "`decodeCursor` returns only `createdAt`; the query at line 44 has no tiebreaker.", state: "sent_to_agent", state_changed_at: ago(120), sent_session_id: "ses-keyset" }),
  finding({ id: "f-2", review_id: "rev-431-1", file: "src/invoices/routes.ts", line_start: 88, severity: "p2", title: "limit=0 returns every invoice", explanation: "`Number(req.query.limit) || undefined` turns 0 into undefined, and `listInvoices` treats undefined as no limit. A client asking for an empty page gets the full table.", suggested_fix: "Clamp: `const limit = Math.min(Math.max(Number(req.query.limit) || 50, 1), 200)`.", validation_note: "Confirmed: `listInvoices(undefined)` builds the query without LIMIT (store.ts:120)." }),
  finding({ id: "f-3", review_id: "rev-431-1", file: "src/invoices/cursor.ts", line_start: 12, severity: "p3", title: "Malformed cursor may throw a 500", explanation: "`Buffer.from(cursor, 'base64')` followed by `JSON.parse` has no try/catch, so a hand-edited cursor would surface as an internal error.", validated: false, validation_note: "Not confirmed: the route wraps `decodeCursor` in `asyncHandler`, which maps SyntaxError to 400 (middleware/errors.ts:31).", state: "dismissed", state_changed_at: ago(180) }),
  finding({ id: "f-4", review_id: "rev-431-2", file: "src/invoices/cursor.ts", line_start: 52, line_end: 53, severity: "p2", title: "next_cursor is set on the last page", explanation: "After the tiebreaker fix, `next_cursor` is built from the last row whenever `rows.length > 0`. On the final page clients get a cursor that returns an empty page, and the SDK's `for await` loop makes one extra request per listing.", suggested_fix: "Fetch `limit + 1` rows and set `next_cursor` only when the extra row exists.", validation_note: "Confirmed at cursor.ts:52; no `limit + 1` anywhere in the file.", created_at: ago(34) }),
];

const analyses = new Map<string, PrDetails["analysis"]>();
const reviewFinished = emitter<Review>();

function prSample(repo: string, number: number): PrDetails {
  const head = reviews.find((r) => r.repo === repo && r.pr_number === number)?.head_sha ?? "4be09d13";
  return {
    repo, number, title: number === 431 ? "Paginate /v2/invoices with keyset cursors" : `Pull request #${number}`, state: "OPEN", is_draft: false, author: "mona-acme", base_ref: "main", head_ref: number === 431 ? "431-keyset" : `feature-${number}`, head_sha: head, url: `https://github.com/${repo}/pull/${number}`,
    changed_files: 4, additions: 212, deletions: 67,
    files: [
      { path: "src/invoices/cursor.ts", additions: 96, deletions: 0 },
      { path: "src/invoices/routes.ts", additions: 41, deletions: 38 },
      { path: "src/invoices/store.ts", additions: 22, deletions: 29 },
      { path: "test/invoices/pagination.test.ts", additions: 53, deletions: 0 },
    ],
    checks: [
      { name: "test", status: "completed", conclusion: "success", url: `https://github.com/${repo}/actions/runs/901/job/1` },
      { name: "lint", status: "completed", conclusion: "success", url: `https://github.com/${repo}/actions/runs/901/job/2` },
      { name: "integration (postgres 16)", status: "in_progress", conclusion: null, url: `https://github.com/${repo}/actions/runs/901/job/3` },
    ],
    analysis: analyses.get(`${repo}#${number}@${head}`) ?? null,
  };
}
analyses.set("acme/ledger-api#431@4be09d13", {
  head_sha: "4be09d13",
  summary: "Replaces offset pagination on GET /v2/invoices with keyset cursors over (created_at, id). The route now returns `next_cursor` instead of `page`, and the store query drops OFFSET. Old `page` parameters are still accepted and served by the previous code path.",
  risk: "medium",
  risk_reason: "Every invoice listing in the dashboard and the public SDK goes through this route; a wrong cursor silently skips or repeats rows rather than failing.",
  what_to_check: [
    "src/invoices/cursor.ts: rows with identical created_at across a page boundary are neither skipped nor repeated.",
    "src/invoices/routes.ts: `limit` is clamped, and `limit=0` or a negative value cannot return the whole table.",
    "src/invoices/store.ts: the new ORDER BY matches the composite index from migration 0042.",
    "test/invoices/pagination.test.ts covers the last page (no dangling next_cursor).",
  ],
  cost_usd: 0.01,
  created_at: ago(34),
});

// ───────── recordings ─────────

const shot = (name: string) => new URL(`./sample/${name}`, import.meta.url).href;
const SHOTS = ["step-01-passed.jpeg", "step-02-passed.jpeg", "step-03-passed.jpeg", "step-04-passed.jpeg", "step-05-failed.jpeg"].map(shot);

const PLAN: Array<Pick<RecordingStep, "title" | "instruction" | "note"> & { fails?: boolean }> = [
  { title: "Open the app", instruction: "Open the app. The heading 'Counter demo' and 'Clicks: 0' are visible.", note: "Heading 'Counter demo' and 'Clicks: 0' visible." },
  { title: "Add one", instruction: "Click 'Add one' once. The counter shows 1.", note: "After one click on 'Add one', the counter showed 'Clicks: 1'." },
  { title: "Reach three", instruction: "Click 'Add one' two more times. The message 'You reached three!' appears.", note: "After two more clicks the page showed 'Clicks: 3' and 'You reached three!'." },
  { title: "Reset", instruction: "Click 'Reset'. The counter shows 0 and the message is gone.", note: "After 'Reset' the page showed 'Clicks: 0' and the message was gone." },
  { title: "Dark mode toggle", instruction: "The page shows a 'Dark mode' toggle.", note: "No 'Dark mode' toggle on the page: only the heading, the counter and the 'Add one' and 'Reset' buttons.", fails: true },
];

const steps = (finished: number, startedMinutesAgo: number): RecordingStep[] =>
  PLAN.map((p, i) => {
    const done = i < finished;
    return { index: i + 1, title: p.title, instruction: p.instruction, status: done ? (p.fails ? "failed" : "passed") : "pending", started_at: done ? ago(startedMinutesAgo) : null, duration_ms: done ? ([11090, 4807, 5124, 4650, 2469][i] ?? 3000) : null, image: done ? `/mock/recordings/step-${i + 1}.jpeg` : null, note: done ? p.note : null };
  });

const recordings: Recording[] = [
  { id: "rec-88-2", work_item_id: "wi-88", session_id: "ses-dark", folder: "~/code/console.wt/88-dark-tokens", title: "Counter and dark mode toggle", status: "failed", trigger: "pr_opened", plan_source: "diff", run_command: "bun run dev", url: "http://localhost:5173", head_sha: "e2f4b6a0", summary: "Steps 1–4 passed; step 5 failed because the page has no 'Dark mode' toggle.", error: null, cost_usd: 0.17, dir: "~/.cockpit/projects/wi-88/artifacts/recordings/rec-88-2", started_at: ago(52), finished_at: ago(51), steps: steps(5, 52) },
  { id: "rec-88-1", work_item_id: "wi-88", session_id: "ses-dark", folder: "~/code/console.wt/88-dark-tokens", title: "Counter basics", status: "passed", trigger: "manual", plan_source: "user", run_command: "bun run dev", url: "http://localhost:5173", head_sha: "71aa03c9", summary: "All four steps passed.", error: null, cost_usd: 0.13, dir: "~/.cockpit/projects/wi-88/artifacts/recordings/rec-88-1", started_at: ago(26 * 60), finished_at: ago(26 * 60 - 1), steps: steps(4, 26 * 60).slice(0, 4) },
];
const verifySettings = new Map<string, VerifySettings>([["wi-88", { work_item_id: "wi-88", run_command: "bun run dev", url: "http://localhost:5173" }]]);
let recordingSettings: RecordingSettings = { auto_run: "after_pr_with_run_command", keep_recordings: 10 };
let active: { id: string; timer: ReturnType<typeof setInterval> } | null = null;
const recordingProgress = emitter<RecordingProgress>();
const recordingOf = (rid: string) => need(recordings.find((r) => r.id === rid), `recording ${rid}`);

function progress(r: Recording, phase: RecordingProgress["phase"], label: string, step: RecordingStep | null = null) {
  recordingProgress.emit({ recording_id: r.id, work_item_id: r.work_item_id, session_id: r.session_id, status: r.status, phase, label, done: r.steps.filter((s) => s.status === "passed" || s.status === "failed").length, total: r.steps.length, step });
}

function finish(r: Recording, status: Recording["status"]) {
  if (active?.id === r.id) clearInterval(active.timer);
  active = null;
  r.status = status;
  r.finished_at = nowIso();
  r.steps.forEach((s) => s.status === "running" && (s.status = "pending"));
  const passed = r.steps.filter((s) => s.status === "passed").length;
  r.summary = status === "stopped" ? null : `${passed} of ${r.steps.length} steps passed.`;
  progress(r, "finished", status === "stopped" ? "Stopped" : `Tested: ${passed} of ${r.steps.length} passed`);
}

// ───────── wiki ─────────

// The wiki of the mock project wi-431 (repo ledger-api plus one note). Its pages carry artifact ids
// `wiki-<slug>`; the main mock's artifact list and canvas do not know them.
const WIKI_KEY = "wi-431";
const WIKI_VERSIONS: Record<string, string> = { "repo:ledger-api": "9c1e7a2f", "note:keyset-cursor-flow": "2026-01-10T09:00:00Z", prs: "5f1d0c2a9b3e4d17", sessions: "a81c33e0f2b9d456" };
const wikiPages: WikiPage[] = [
  { slug: "overview", title: "Overview", parent_slug: null, sources: ["README.md", "package.json"], purpose: "What ledger-api is and how its parts fit.", markdown: "# Overview\n\n`ledger-api` is the billing backend behind the Acme console: it stores invoices and payments, exposes them over a versioned REST API, and runs the background jobs that retry failed charges.\n\n```mermaid\nflowchart LR\n  C[Console and SDK] --> A[HTTP API]\n  A --> S[Store]\n  A --> Q[Retry queue]\n  Q --> R[Redis]\n  S --> P[Postgres]\n```\n\n## Parts\n\n- **HTTP API** (`src/routes/`, `src/invoices/`): Express routers per resource. See [[architecture]].\n- **Store** (`src/store/`): every SQL statement lives here. See [[data-model]].\n- **Retry queue** (`src/queue/`): re-runs failed charges with backoff. See [[retry-queue]].\n\nStart with [[how-to-run-and-test]] to get it running locally." },
  { slug: "architecture", title: "Architecture", parent_slug: null, sources: ["src/server.ts", "src/routes/"], purpose: "How a request flows through the layers.", markdown: "# Architecture\n\nA request passes three layers: a router in `src/routes/` validates input, a service function decides what to do, and `src/store/` runs the SQL. Nothing above the store builds a query.\n\n```mermaid\nsequenceDiagram\n  participant Client\n  participant Router\n  participant Service\n  participant Store\n  Client->>Router: GET /v2/invoices\n  Router->>Service: listInvoices\n  Service->>Store: page of rows\n  Store-->>Client: rows and next_cursor\n```\n\nErrors are thrown as typed errors and mapped to status codes in `src/middleware/errors.ts`.\n\nModules: [[invoices-module]], [[retry-queue]]." },
  { slug: "invoices-module", title: "Invoices module", parent_slug: "architecture", sources: ["src/invoices/"], purpose: "Listing, pagination and totals of invoices.", markdown: "# Invoices module\n\n`src/invoices/` serves `GET /v2/invoices` and `GET /v2/invoices/:id`.\n\nPagination is offset based: `routes.ts` reads `page` and `limit`, and `store.ts` adds `LIMIT/OFFSET`. Totals are computed in SQL (`store.ts`, `invoiceTotals`) so they match the ledger.\n\n> This page predates the keyset cursor work on branch `431-keyset`." },
  { slug: "retry-queue", title: "Retry queue", parent_slug: "architecture", sources: ["src/queue/"], purpose: "How failed charges are retried.", markdown: "# Retry queue\n\nFailed charges are pushed to a Redis list by `src/queue/enqueue.ts` and drained by the worker in `src/queue/worker.ts`.\n\n```mermaid\nstateDiagram-v2\n  [*] --> Queued\n  Queued --> Running\n  Running --> Done\n  Running --> Queued: failed, attempts under 5\n  Running --> Dead: attempts reached 5\n```\n\nBackoff doubles from 30 seconds. A job that reaches five attempts moves to the dead list and pages on-call." },
  { slug: "how-to-run-and-test", title: "How to run and test", parent_slug: null, sources: ["README.md", "package.json", "docker-compose.yml"], purpose: "Local setup, running, tests.", markdown: "# How to run and test\n\n1. `docker compose up -d` starts Postgres 16 and Redis.\n2. `bun install`, then `bun run migrate`.\n3. `bun run dev` serves the API on port 4000.\n\nTests: `bun test` runs unit tests; `bun run test:integration` needs the compose services. CI runs both plus `bun run lint` (see `.github/workflows/ci.yml`)." },
  { slug: "data-model", title: "Data model", parent_slug: null, sources: ["migrations/"], purpose: "Tables and how they relate.", markdown: "# Data model\n\n```mermaid\nerDiagram\n  CUSTOMER ||--o{ INVOICE : has\n  INVOICE ||--o{ LINE_ITEM : contains\n  INVOICE ||--o{ PAYMENT : paid_by\n```\n\n- `invoices`: one row per invoice; `status` is `draft`, `open`, `paid` or `void`.\n- `line_items`: amount in cents, never floats.\n- `payments`: one row per attempt; the retry queue reads `status = 'failed'`.\n\nMigrations live in `migrations/` and run in file-name order." },
  { slug: "glossary", title: "Glossary", parent_slug: null, sources: ["README.md", "docs/"], purpose: "Terms used in the code.", markdown: "# Glossary\n\n**Ledger**: the append-only record of money movements; invoices are derived from it.\n\n**Dead list**: the Redis list a job lands on after five failed attempts. See [[retry-queue]].\n\n**Keyset cursor**: pagination by the last row's sort key instead of an offset." },
  { slug: "current-work", title: "Current work", parent_slug: null, sources: ["prs", "sessions", "note:keyset-cursor-flow"], purpose: "What is open and in progress.", markdown: "# Current work\n\n- **Keyset cursors for /v2/invoices** (pull request open): replaces offset pagination; the design is in the note *Keyset cursor flow*. Touches [[invoices-module]].\n- One session is exploring the offset fallback for old clients.\n\nNothing else is in flight." },
].map((p, i) => {
  // Repo files are named `<repo label>/<path>`; notes, sessions and pull requests by their key.
  const sources = p.sources.map((s) => (/^(note:|prs$|sessions$)/.test(s) ? s : `ledger-api/${s}`));
  const keys = [...new Set(sources.map((s) => (s.startsWith("ledger-api/") ? "repo:ledger-api" : s)))];
  return { ...p, work_item_id: WIKI_KEY, position: i, sources, source_state: Object.fromEntries(keys.map((k) => [k, WIKI_VERSIONS[k] ?? ""])), artifact_id: `wiki-${p.slug}`, updated_at: ago(3 * 24 * 60), stale: p.slug === "invoices-module" };
});
let wikiState: Pick<WikiState, "status" | "synced_at" | "cost_usd" | "error"> = { status: "ready", synced_at: ago(3 * 24 * 60), cost_usd: 0.31, error: null };
const WIKI_HEAD = "4be09d13";
const wikiSources = (): WikiState["sources"] => [
  { key: "repo:ledger-api", kind: "repo", label: "ledger-api", path: "~/code/ledger-api", version: WIKI_HEAD, covered: true },
  { key: "note:keyset-cursor-flow", kind: "note", label: "Keyset cursor flow", path: "~/.cockpit/projects/wi-431/artifacts/keyset-cursor-flow.md", version: WIKI_VERSIONS["note:keyset-cursor-flow"] ?? "", covered: true },
  { key: "sessions", kind: "sessions", label: "Sessions", path: null, version: WIKI_VERSIONS.sessions ?? "", covered: true },
  { key: "prs", kind: "prs", label: "Pull requests", path: null, version: WIKI_VERSIONS.prs ?? "", covered: true },
];
const wikiProgress = emitter<WikiProgress>();
const hasWiki = (projectId: string) => projectId === WIKI_KEY && wikiState.status !== "empty";
const pagesOf = (projectId: string) => (hasWiki(projectId) ? wikiPages : []);

function stateOf(projectId: string): WikiState {
  const pages = pagesOf(projectId);
  const stale = pages.filter((p) => p.stale).map((p) => p.slug);
  if (!hasWiki(projectId)) return { work_item_id: projectId, status: "empty", synced_at: null, stale: false, stale_pages: [], sources: projectId === WIKI_KEY ? wikiSources().map((s) => ({ ...s, covered: false })) : [], page_count: 0, error: null, cost_usd: 0 };
  return { work_item_id: WIKI_KEY, stale: stale.length > 0, stale_pages: stale, sources: wikiSources(), page_count: pages.length, ...wikiState };
}

const words = (q: string) => q.toLowerCase().split(/[^a-z0-9_]+/).filter((w) => w.length > 2 && !["the", "and", "how", "what", "does", "for", "are"].includes(w));

/** The wiki's pages as the project's artifacts (kind "wiki"), the way the backend lists them. */
export const wikiArtifacts = (workItemId: string) =>
  workItemId !== WIKI_KEY || wikiPages.every((p) => !p.markdown)
    ? []
    : wikiPages.map((p) => ({ id: `wiki-${p.slug}`, work_item_id: WIKI_KEY, session_id: null, title: p.title, kind: "wiki" as const, path: `~/.cockpit/projects/${WIKI_KEY}/wiki/${p.slug}.md`, origin: "agent" as const, created_at: "2026-01-10T09:00:00Z", updated_at: "2026-01-10T09:00:00Z" }));
export const wikiArtifactBody = (id: string) => wikiPages.find((p) => `wiki-${p.slug}` === id) ?? null;

export const rrwMock: RrwBackend = {
  // ── reviews ──
  reviewRun: async (request) => {
    const repo = request.repo ?? (request.work_item_id === "wi-431" ? "acme/ledger-api" : null);
    const number = request.pr_number ?? (repo ? 431 : null);
    const key = repo ? `pr:${repo}#${number}` : DIR_KEY;
    const last = reviews.find((r) => r.target_key === key && r.status === "done");
    const review: Review = { id: id("rev"), target_key: key, work_item_id: request.work_item_id ?? last?.work_item_id ?? null, session_id: request.session_id ?? last?.session_id ?? null, repo, pr_number: number, folder: repo ? null : (request.folder ?? "~/code/console.wt/88-dark-tokens"), branch: last?.branch ?? "feature", base_sha: last?.head_sha ?? "main", head_sha: last?.head_sha ?? "4be09d13", incremental: !!last && !request.full, status: "running", summary: null, error: null, cost_usd: 0, created_at: nowIso(), finished_at: null, finding_count: 0, validated_count: 0 };
    reviews.unshift(review);
    await delay(null, 1800);
    review.status = "done";
    review.finished_at = nowIso();
    if (review.incremental) {
      review.summary = "Nothing new since the last review";
    } else {
      // A full review raises one fresh finding, confirmed by the second pass.
      findings.push(finding({ id: id("f"), review_id: review.id, target_key: key, file: "src/invoices/store.ts", line_start: 118, line_end: 121, severity: "p2", title: "Totals query ignores voided invoices' credits", explanation: "`invoiceTotals` filters `status <> 'void'` before joining credits, so a credit issued against a voided invoice is dropped from the customer's balance.", suggested_fix: "Join credits before filtering on status, or sum credits in a separate CTE.", validation_note: "Confirmed at store.ts:118.", created_at: nowIso() }));
      Object.assign(review, { summary: "1 finding (1 P2), 1 confirmed by the second pass", cost_usd: 0.33, finding_count: 1, validated_count: 1 });
    }
    reviewFinished.emit(review);
    return structuredClone(review);
  },
  reviewsList: (filter) =>
    delay(reviews.filter((r) => (!filter?.work_item_id || r.work_item_id === filter.work_item_id) && (!filter?.session_id || r.session_id === filter.session_id) && (!filter?.repo || r.repo === filter.repo) && (!filter?.pr_number || r.pr_number === filter.pr_number)).slice(0, filter?.limit ?? 50)),
  reviewFindings: (reviewId, wholeTarget) => {
    const review = need(reviews.find((r) => r.id === reviewId), `review ${reviewId}`);
    return delay(findings.filter((f) => (wholeTarget ? f.target_key === review.target_key : f.review_id === reviewId)));
  },
  reviewDismiss: (ids) => delay(setState(ids, "dismissed")),
  reviewReopen: (ids) => delay(setState(ids, "open")),
  reviewSendToAgent: async (ids, sessionId) => {
    const picked = pick(ids);
    const session = sessionId ?? reviews.find((r) => r.id === picked[0]?.review_id)?.session_id;
    if (!session) throw new Error("no session owns this review; say which session should address the findings");
    picked.forEach((f) => Object.assign(f, { state: "sent_to_agent", state_changed_at: nowIso(), sent_session_id: session }));
    const text = `A code review of this work raised ${picked.length} finding${picked.length === 1 ? "" : "s"}. Address each one: fix it, or say briefly why it does not apply. Do not push or post anything.\n` + picked.map((f, i) => `\n${i + 1}. [${f.severity.toUpperCase()}] ${f.title} (${f.file}:${f.line_start})\n${f.explanation}\n${f.suggested_fix ? `Suggested fix: ${f.suggested_fix}\n` : ""}`).join("");
    return delay({ session_id: session, text, finding_ids: ids }, 300);
  },
  reviewPost: async (ids) => {
    const picked = pick(ids);
    const review = need(reviews.find((r) => r.id === picked[0]?.review_id), "review");
    if (!review.repo) throw new Error("this review is of a local branch, not a pull request; there is nowhere to post");
    const already = picked.find((f) => f.state === "posted");
    if (already) throw new Error(`"${already.title}" is already posted`);
    const url = `https://github.com/${review.repo}/pull/${review.pr_number}#pullrequestreview-${2_000_000 + seq++}`;
    picked.forEach((f) => Object.assign(f, { state: "posted", state_changed_at: nowIso(), posted_url: url }));
    return delay({ posted: ids, url, inline: true }, 600);
  },
  prDetails: async (repo, number, analyze) => {
    const pr = prSample(repo, number);
    if (!pr.analysis && analyze) {
      await delay(null, 1200);
      pr.analysis = { head_sha: pr.head_sha, summary: `Changes ${pr.changed_files} files on ${pr.head_ref}. The mock has no diff to read, so this summary is a placeholder.`, risk: "low", risk_reason: "Small, test-covered change.", what_to_check: ["The new tests cover the changed branches.", "No public API changed without a version bump."], cost_usd: 0.01, created_at: nowIso() };
      analyses.set(`${repo}#${number}@${pr.head_sha}`, pr.analysis);
    }
    return delay(pr);
  },
  onReviewFinished: reviewFinished.on,

  // ── recordings ──
  verifyStart: async (request) => {
    if (active) throw new Error(`another verify run is in progress (${active.id}); only one runs at a time`);
    const saved = request.work_item_id ? verifySettings.get(request.work_item_id) : undefined;
    const run_command = request.run_command ?? saved?.run_command ?? null;
    const url = request.url ?? saved?.url ?? null;
    if (!run_command && !url) throw new Error("nothing to test against: give a URL, or set the project's run command");
    const plan = request.plan?.filter((s) => s.trim()) ?? [];
    const recording: Recording = {
      id: id("rec"), work_item_id: request.work_item_id ?? null, session_id: request.session_id ?? null, folder: request.folder ?? "~/code/console.wt/88-dark-tokens", title: plan.length ? "Verify run" : "Counter and dark mode toggle", status: "running", trigger: "manual", plan_source: plan.length ? "user" : "diff", run_command, url: url ?? "http://localhost:5173", head_sha: "e2f4b6a0", summary: null, error: null, cost_usd: 0, dir: "~/.cockpit/notes/recordings/mock", started_at: nowIso(), finished_at: null,
      steps: plan.length ? plan.map((s, i) => ({ index: i + 1, title: (s.split("\n")[0] ?? s).slice(0, 80), instruction: s, status: "pending", started_at: null, duration_ms: null, image: null, note: null })) : steps(0, 0),
    };
    recordings.unshift(recording);
    progress(recording, "planning", "Planning");
    let tick = 0;
    const timer = setInterval(() => {
      tick++;
      if (tick === 1) return progress(recording, "starting", "Starting the app");
      const running = recording.steps.find((s) => s.status === "running");
      if (running) {
        const sample = need(PLAN[(running.index - 1) % PLAN.length], "sample step");
        Object.assign(running, { status: sample.fails ? "failed" : "passed", duration_ms: 900, image: `/mock/recordings/step-${((running.index - 1) % SHOTS.length) + 1}.jpeg`, note: sample.note });
        recording.cost_usd += 0.03;
        progress(recording, "testing", `Testing ${running.index}/${recording.steps.length}`, running);
      }
      const next = recording.steps.find((s) => s.status === "pending");
      if (!next) return finish(recording, recording.steps.some((s) => s.status === "failed") ? "failed" : "passed");
      Object.assign(next, { status: "running", started_at: nowIso() });
      progress(recording, "testing", `Testing ${next.index}/${recording.steps.length}`, next);
    }, 900);
    active = { id: recording.id, timer };
    return delay(recording);
  },
  verifyStop: async (recordingId) => {
    if (active?.id !== recordingId) return false;
    finish(recordingOf(recordingId), "stopped");
    return true;
  },
  verifyActive: () => delay(active?.id ?? null),
  recordingsList: (filter) => delay(recordings.filter((r) => (!filter?.workItemId || r.work_item_id === filter.workItemId) && (!filter?.sessionId || r.session_id === filter.sessionId)).slice(0, filter?.limit ?? 30)),
  recordingGet: (rid) => delay(recordingOf(rid)),
  recordingStepImage: async (rid, index) => {
    const step = need(recordingOf(rid).steps.find((s) => s.index === index), `step ${index}`);
    if (!step.image) throw new Error(`step ${index} has no screenshot (not taken, or removed by retention)`);
    return need(SHOTS[(index - 1) % SHOTS.length], "sample screenshot");
  },
  recordingStepImagePath: async (rid, index) => need(recordingOf(rid).steps.find((s) => s.index === index)?.image ?? undefined, `screenshot for step ${index}`),
  recordingDelete: async (rid) => {
    if (active?.id === rid) throw new Error("stop the run before deleting it");
    recordings.splice(recordings.indexOf(recordingOf(rid)), 1);
  },
  verifySettingsGet: (workItemId) => delay(verifySettings.get(workItemId) ?? { work_item_id: workItemId, run_command: null, url: null }),
  verifySettingsSet: (settings) => {
    const clean = { work_item_id: settings.work_item_id, run_command: settings.run_command?.trim() || null, url: settings.url?.trim() || null };
    verifySettings.set(settings.work_item_id, clean);
    return delay(clean);
  },
  recordingSettingsGet: () => delay(recordingSettings),
  recordingSettingsSet: (settings) => {
    if (settings.keep_recordings < 1) return Promise.reject(new Error("keep at least one recording's screenshots"));
    recordingSettings = { ...settings };
    return delay(recordingSettings);
  },
  onRecordingProgress: recordingProgress.on,

  // ── wiki ──
  wikiGenerate: async (request) => {
    if (request.work_item_id !== WIKI_KEY) throw new Error("there is nothing to write a wiki from yet: add a folder or a repo to the project, write a note, or run a session in it");
    if (wikiState.status === "empty") wikiPages.forEach((p) => (p.stale = true));
    const targets = wikiPages.filter((p) => request.full || p.stale);
    const kept = wikiPages.filter((p) => !targets.includes(p)).map((p) => p.slug);
    wikiState = { ...wikiState, status: "generating" };
    if (request.full) wikiProgress.emit({ work_item_id: WIKI_KEY, phase: "planning", label: "Planning", done: 0, total: 0, slug: null });
    for (const [i, page] of targets.entries()) {
      await delay(null, 700);
      Object.assign(page, { stale: false, updated_at: nowIso(), source_state: { ...page.source_state, "repo:ledger-api": WIKI_HEAD } });
      if (page.slug === "invoices-module") page.markdown = "# Invoices module\n\n`src/invoices/` serves `GET /v2/invoices` and `GET /v2/invoices/:id`.\n\nPagination uses keyset cursors: `cursor.ts` encodes the last row's `(created_at, id)` and `store.ts` selects rows after it. The old `page` parameter is still accepted.\n\n```mermaid\nflowchart LR\n  R[routes.ts] --> C[cursor.ts]\n  R --> S[store.ts]\n  C --> S\n```\n\nTotals are computed in SQL (`store.ts`, `invoiceTotals`).";
      wikiProgress.emit({ work_item_id: WIKI_KEY, phase: "writing", label: `Writing ${i + 1}/${targets.length}`, done: i + 1, total: targets.length, slug: page.slug });
    }
    const cost = targets.length * 0.01;
    wikiState = { status: "ready", synced_at: nowIso(), cost_usd: wikiState.cost_usd + cost, error: null };
    wikiProgress.emit({ work_item_id: WIKI_KEY, phase: "finished", label: targets.length ? `Wrote ${targets.length} of ${targets.length} page${targets.length === 1 ? "" : "s"}` : "Wiki up to date", done: targets.length, total: targets.length, slug: null });
    return structuredClone({ state: stateOf(WIKI_KEY), written: targets.map((p) => p.slug).sort(), kept, removed: [], failed: [], cost_usd: cost });
  },
  wikiStatus: (projectId) => delay(stateOf(projectId)),
  wikiList: () => delay(hasWiki(WIKI_KEY) ? [stateOf(WIKI_KEY)] : []),
  wikiTree: (projectId) => {
    const pages = pagesOf(projectId);
    const node = (p: WikiPage): import("./types").WikiNode => ({ slug: p.slug, title: p.title, artifact_id: p.artifact_id, stale: p.stale, updated_at: p.updated_at, children: pages.filter((c) => c.parent_slug === p.slug).map(node) });
    return delay(pages.filter((p) => !p.parent_slug).map(node));
  },
  wikiPage: (projectId, slug) => delay(need(pagesOf(projectId).find((p) => p.slug === slug), `page \`${slug}\``)),
  wikiSearch: (projectId, query, limit) => {
    const terms = words(query);
    const hits = pagesOf(projectId)
      .map((p) => {
        const body = p.markdown.toLowerCase();
        const score = terms.reduce((n, t) => n + (p.title.toLowerCase().includes(t) ? 6 : 0) + Math.min(body.split(t).length - 1, 8), 0);
        const at = Math.max(0, Math.min(...terms.map((t) => body.indexOf(t)).filter((i) => i >= 0), body.length) - 80);
        return { work_item_id: WIKI_KEY, slug: p.slug, title: p.title, artifact_id: p.artifact_id, excerpt: p.markdown.slice(at, at + 400).trim() + "…", score };
      })
      .filter((h) => h.score > 0)
      .sort((a, b) => b.score - a.score);
    return delay(hits.slice(0, limit ?? 5));
  },
  wikiAsk: async (projectId, question) => {
    if (!question.trim()) throw new Error("the question is empty");
    if (!hasWiki(projectId)) throw new Error("this project has no wiki yet; generate it first");
    const hits = await rrwMock.wikiSearch(projectId, question, 2);
    const first = wikiPages.find((p) => p.slug === hits[0]?.slug);
    await delay(null, 900);
    if (!first) return { answer: "Neither the wiki nor the code I read answers that.", citations: [], cost_usd: 0.01 };
    return {
      answer: `From the wiki: ${first.markdown.split("\n\n")[1] ?? first.purpose}`,
      citations: [...hits.map((h) => ({ page: h.slug, title: h.title, file: null })), { page: null, title: null, file: first.sources[0] ?? "ledger-api/README.md" }],
      cost_usd: 0.01,
    };
  },
  wikiPlace: (projectId, slug) => {
    need(pagesOf(projectId).find((p) => p.slug === slug), `page \`${slug}\``);
    return delay(`cn-wiki-${slug}`);
  },
  wikiDelete: async (projectId) => {
    if (projectId === WIKI_KEY) wikiState = { status: "empty", synced_at: null, cost_usd: 0, error: null };
  },
  onWikiProgress: wikiProgress.on,
};

function pick(ids: string[]): Finding[] {
  if (!ids.length) throw new Error("no findings were selected");
  return ids.map((fid) => need(findings.find((f) => f.id === fid), `finding ${fid}`));
}

function setState(ids: string[], state: Finding["state"]): Finding[] {
  const picked = pick(ids);
  const posted = picked.find((f) => f.state === "posted");
  if (posted) throw new Error(`"${posted.title}" is already posted to GitHub`);
  picked.forEach((f) => Object.assign(f, { state, state_changed_at: nowIso() }));
  return picked;
}
