// In-memory wiki for the browser preview (`bun run dev:mock`). Same contract as rrwReal.
import type { RrwBackend } from "./api";
import type { WikiHit, WikiPage, WikiProgress, WikiState } from "./types";

const delay = <T,>(value: T, ms = 60): Promise<T> => new Promise((r) => setTimeout(() => r(structuredClone(value)), ms));
const nowIso = () => new Date().toISOString().replace(/\.\d+Z$/, "Z");
const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString().replace(/\.\d+Z$/, "Z");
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

// ───────── wiki ─────────

// The wiki of the mock project wi-431 (repo ledger-api plus one note). Its pages carry artifact ids
// `wiki-<slug>`; the main mock's artifact list does not know them.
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

const searchPages = (projectId: string, query: string, limit: number): Promise<WikiHit[]> => {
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
  return delay(hits.slice(0, limit));
};

export const rrwMock: RrwBackend = {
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
  wikiAsk: async (projectId, question) => {
    if (!question.trim()) throw new Error("the question is empty");
    if (!hasWiki(projectId)) throw new Error("this project has no wiki yet; generate it first");
    const hits = await searchPages(projectId, question, 2);
    const first = wikiPages.find((p) => p.slug === hits[0]?.slug);
    await delay(null, 900);
    if (!first) return { answer: "Neither the wiki nor the code I read answers that.", citations: [], cost_usd: 0.01 };
    return {
      answer: `From the wiki: ${first.markdown.split("\n\n")[1] ?? first.purpose}`,
      citations: [...hits.map((h) => ({ page: h.slug, title: h.title, file: null })), { page: null, title: null, file: first.sources[0] ?? "ledger-api/README.md" }],
      cost_usd: 0.01,
    };
  },
  wikiDelete: async (projectId) => {
    if (projectId === WIKI_KEY) wikiState = { status: "empty", synced_at: null, cost_usd: 0, error: null };
  },
  onWikiProgress: wikiProgress.on,
};
