// Reviews, recordings and wiki: the part of `Backend` (src/api.ts) that src-tauri/src/rrw.rs serves.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  AddressRequest,
  Finding,
  PostOutcome,
  PrDetails,
  Recording,
  RecordingProgress,
  RecordingSettings,
  Review,
  ReviewFilter,
  ReviewRequest,
  VerifyRequest,
  VerifySettings,
  WikiAnswer,
  WikiHit,
  WikiNode,
  WikiPage,
  WikiProgress,
  WikiReport,
  WikiRequest,
  WikiState,
} from "./types";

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
  /** A review run ended (the same `Review` `reviewRun` resolves with). */
  onReviewFinished(callback: (review: Review) => void): Unsubscribe;

  // ── recordings ──
  /** Starts a verify run in the background and resolves with its recording (status `running`). Rejects when another run is in progress or there is nothing to test against. */
  verifyStart(request: VerifyRequest): Promise<Recording>;
  /** Stops the run; it ends as `stopped`. false: that run is not the one in progress. */
  verifyStop(recordingId: string): Promise<boolean>;
  /** The run in progress, if any (one at a time, app-wide). */
  verifyActive(): Promise<string | null>;
  /** Newest first, steps included. */
  recordingsList(filter?: { workItemId?: string; sessionId?: string; limit?: number }): Promise<Recording[]>;
  recordingGet(id: string): Promise<Recording>;
  /** A URL for `<img src>` (a blob URL in the app: revoke it when the image is dropped). Rejects when the step has no screenshot. */
  recordingStepImage(id: string, index: number): Promise<string>;
  /** Absolute path of the screenshot file. */
  recordingStepImagePath(id: string, index: number): Promise<string>;
  recordingDelete(id: string): Promise<void>;
  verifySettingsGet(workItemId: string): Promise<VerifySettings>;
  verifySettingsSet(settings: VerifySettings): Promise<VerifySettings>;
  recordingSettingsGet(): Promise<RecordingSettings>;
  recordingSettingsSet(settings: RecordingSettings): Promise<RecordingSettings>;
  /** Every move of a verify run: phase changes and each step as it starts and finishes. */
  onRecordingProgress(callback: (progress: RecordingProgress) => void): Unsubscribe;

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
export const RECORDING_PROGRESS = "cockpit://recording-progress";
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
  onReviewFinished: (callback) => on(REVIEW_FINISHED, callback),

  verifyStart: (request) => invoke("verify_start", { request }),
  verifyStop: (recordingId) => invoke("verify_stop", { recordingId }),
  verifyActive: () => invoke("verify_active"),
  recordingsList: (filter) => invoke("recordings_list", { workItemId: filter?.workItemId ?? null, sessionId: filter?.sessionId ?? null, limit: filter?.limit ?? null }),
  recordingGet: (id) => invoke("recording_get", { id }),
  recordingStepImage: async (id, index) => {
    const bytes = await invoke<ArrayBuffer>("recording_step_image", { id, index });
    return URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }));
  },
  recordingStepImagePath: (id, index) => invoke("recording_step_image_path", { id, index }),
  recordingDelete: async (id) => void (await invoke("recording_delete", { id })),
  verifySettingsGet: (workItemId) => invoke("verify_settings_get", { workItemId }),
  verifySettingsSet: (settings) => invoke("verify_settings_set", { settings }),
  recordingSettingsGet: () => invoke("recording_settings_get"),
  recordingSettingsSet: (settings) => invoke("recording_settings_set", { settings }),
  onRecordingProgress: (callback) => on(RECORDING_PROGRESS, callback),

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
