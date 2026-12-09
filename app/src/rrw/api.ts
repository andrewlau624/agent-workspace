// Reviews and wiki: the part of `Backend` (src/api.ts) that src-tauri/src/rrw.rs serves.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  AddressRequest,
  Finding,
  PostOutcome,
  PrDetails,
  Review,
  MergeMethod,
  PrChange,
  ReviewEvent,
  ReviewFilter,
  ReviewRequest,
  WikiAnswer,
  WikiHit,
  WikiNode,
  WikiPage,
  WikiProgress,
  WikiReport,
  WikiRequest,
  WikiState,
} from "./types";
import type { FileChange } from "../liveTypes";

type Unsubscribe = () => void;

export interface RrwBackend {
  // ── reviews ──
  /** Runs a two-pass review to its end (minutes) and resolves with it. Never posts to GitHub. A model or `gh` failure resolves with status `failed`; only a request naming nothing reviewable rejects. */
  reviewRun(request: ReviewRequest): Promise<Review>;
  /** Newest first. */
  reviewsList(filter?: ReviewFilter): Promise<Review[]>;
  /** Findings of one review run; `wholeTarget` returns everything ever raised on the same pull request or branch. */
  reviewFindings(reviewId: string, wholeTarget?: boolean): Promise<Finding[]>;
  reviewDismiss(findingIds: string[]): Promise<Finding[]>;
  reviewReopen(findingIds: string[]): Promise<Finding[]>;
  /** "Have the agent address these": one message into the owning session (or `sessionId`), then the findings become `sent_to_agent`. */
  reviewSendToAgent(findingIds: string[], sessionId?: string): Promise<AddressRequest>;
  /** Posts the findings to their pull request as one review with line comments. The only call that writes to GitHub: wire it to an explicit button only. */
  reviewPost(findingIds: string[]): Promise<PostOutcome>;
  /** Pull request details; `analyze` generates the analysis when none is cached for the head commit (one cheap model call). */
  prDetails(repo: string, number: number, analyze?: boolean): Promise<PrDetails>;
  /** The pull request's diff (`gh pr diff`), one entry per file with its hunks. */
  prDiff(repo: string, number: number): Promise<FileChange[]>;
  /** Submits the user's review through `gh pr review`. Writes to GitHub: call it only after a confirmation naming the pull request. A comment or request for changes needs a body. */
  prReview(repo: string, number: number, event: ReviewEvent, body: string): Promise<void>;
  /** Re-runs the failed jobs of the failed GitHub Actions runs on the head commit (`gh run rerun --failed`); resolves with how many runs. Rejects when there is none. Call after a confirmation. */
  prRerunFailed(repo: string, number: number): Promise<number>;
  /** Merges (`gh pr merge --squash|--merge|--rebase`, `auto`: once requirements are met) as of `headSha`, which GitHub checks. Call after a confirmation. */
  prMerge(repo: string, number: number, method: MergeMethod, auto: boolean, headSha: string): Promise<void>;
  /** `gh pr update-branch | ready | close | reopen`. Call after a confirmation. */
  prChange(repo: string, number: number, change: PrChange): Promise<void>;
  /** A review run ended (the same `Review` `reviewRun` resolves with). */
  onReviewFinished(callback: (review: Review) => void): Unsubscribe;


  // ── wiki ──
  /** Generates the project's wiki, or rewrites only the pages whose sources changed. Resolves with the report when done. */
  wikiGenerate(request: WikiRequest): Promise<WikiReport>;
  wikiStatus(projectId: string): Promise<WikiState>;
  /** Every project that has a wiki. */
  wikiList(): Promise<WikiState[]>;
  wikiTree(projectId: string): Promise<WikiNode[]>;
  wikiPage(projectId: string, slug: string): Promise<WikiPage>;
  /** Word match over the stored pages; no model call. */
  wikiSearch(projectId: string, query: string, limit?: number): Promise<WikiHit[]>;
  /** One cheap model call; the answer cites pages and files. */
  wikiAsk(projectId: string, question: string): Promise<WikiAnswer>;
  /** Puts a written page on the project's canvas (an artifact node); resolves with the canvas node id. `canvasRemove` takes it off. */
  wikiPlace(projectId: string, slug: string, x: number, y: number): Promise<string>;
  /** Removes the project's wiki: pages, their artifacts and canvas boxes. */
  wikiDelete(projectId: string): Promise<void>;
  onWikiProgress(callback: (progress: WikiProgress) => void): Unsubscribe;
}

export const REVIEW_FINISHED = "cockpit://review-finished";
export const WIKI_PROGRESS = "cockpit://wiki-progress";

function on<T>(event: string, callback: (payload: T) => void): Unsubscribe {
  const pending = listen<T>(event, (e) => callback(e.payload));
  return () => void pending.then((off) => off());
}

export const rrwReal: RrwBackend = {
  reviewRun: (request) => invoke("review_run", { request }),
  reviewsList: (filter) => invoke("reviews_list", { filter: filter ?? null }),
  reviewFindings: (reviewId, wholeTarget) => invoke("review_findings", { reviewId, wholeTarget: wholeTarget ?? null }),
  reviewDismiss: (findingIds) => invoke("review_dismiss", { findingIds }),
  reviewReopen: (findingIds) => invoke("review_reopen", { findingIds }),
  reviewSendToAgent: (findingIds, sessionId) => invoke("review_send_to_agent", { findingIds, sessionId: sessionId ?? null }),
  reviewPost: (findingIds) => invoke("review_post", { findingIds }),
  prDetails: (repo, number, analyze) => invoke("pr_details", { repo, number, analyze: analyze ?? null }),
  prDiff: (repo, number) => invoke("pr_diff", { repo, number }),
  prReview: (repo, number, event, body) => invoke("pr_review", { repo, number, event, body }),
  prRerunFailed: (repo, number) => invoke("pr_rerun_failed", { repo, number }),
  prMerge: (repo, number, method, auto, headSha) => invoke("pr_merge", { repo, number, method, auto, headSha }),
  prChange: (repo, number, change) => invoke("pr_change", { repo, number, change }),
  onReviewFinished: (callback) => on(REVIEW_FINISHED, callback),


  wikiGenerate: (request) => invoke("wiki_generate", { request }),
  wikiStatus: (workItemId) => invoke("wiki_status", { workItemId }),
  wikiList: () => invoke("wiki_list"),
  wikiTree: (workItemId) => invoke("wiki_tree", { workItemId }),
  wikiPage: (workItemId, slug) => invoke("wiki_page", { workItemId, slug }),
  wikiSearch: (workItemId, query, limit) => invoke("wiki_search", { workItemId, query, limit: limit ?? null }),
  wikiAsk: (workItemId, question) => invoke("wiki_ask", { workItemId, question }),
  wikiPlace: (workItemId, slug, x, y) => invoke("wiki_place", { workItemId, slug, x, y }),
  wikiDelete: (workItemId) => invoke("wiki_delete", { workItemId }),
  onWikiProgress: (callback) => on(WIKI_PROGRESS, callback),
};
