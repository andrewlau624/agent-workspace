// Wiki: mirrors of the Rust structs in
// crates/ops/src/wiki/types.rs. Contract: app/WIRING.md, "Wiki".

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
  /** The artifact (kind "wiki") holding the page: in the project's artifact list, opens like one. */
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
