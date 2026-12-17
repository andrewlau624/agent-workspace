// Wiki: the part of `Backend` (src/api.ts) that src-tauri/src/rrw.rs serves.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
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
  /** Removes the project's wiki: pages and their artifacts. */
  wikiDelete(projectId: string): Promise<void>;
  onWikiProgress(callback: (progress: WikiProgress) => void): Unsubscribe;
}

export const WIKI_PROGRESS = "cockpit://wiki-progress";

function on<T>(event: string, callback: (payload: T) => void): Unsubscribe {
  const pending = listen<T>(event, (e) => callback(e.payload));
  return () => void pending.then((off) => off());
}

export const rrwReal: RrwBackend = {
  wikiGenerate: (request) => invoke("wiki_generate", { request }),
  wikiStatus: (workItemId) => invoke("wiki_status", { workItemId }),
  wikiList: () => invoke("wiki_list"),
  wikiTree: (workItemId) => invoke("wiki_tree", { workItemId }),
  wikiPage: (workItemId, slug) => invoke("wiki_page", { workItemId, slug }),
  wikiSearch: (workItemId, query, limit) => invoke("wiki_search", { workItemId, query, limit: limit ?? null }),
  wikiAsk: (workItemId, question) => invoke("wiki_ask", { workItemId, question }),
  wikiDelete: (workItemId) => invoke("wiki_delete", { workItemId }),
  onWikiProgress: (callback) => on(WIKI_PROGRESS, callback),
};
