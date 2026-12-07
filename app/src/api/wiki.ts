// A project's wiki. No backend yet: WS4 replaces these bodies with its Tauri commands (every one takes the project's
// id) and adds `mock/wiki.ts`. Wiki pages are project artifacts: the backend also lists them in `artifactsList` for
// the project, so they show under Artifacts on the overview and can be placed on the canvas.
import type { WikiAnswer, WikiPage, WikiPageRef, WikiStatus } from "../types/wiki";

export const wikiApi = {
  status: async (_projectId: string): Promise<WikiStatus> => ({ generated_at: null, commits_behind: 0, generating: false }),
  pages: async (_projectId: string): Promise<WikiPageRef[]> => [],
  page: async (_projectId: string, _pageId: string): Promise<WikiPage | null> => null,
  /** Writes the wiki from the project's repositories (first time), or brings it up to date. */
  generate: async (_projectId: string): Promise<void> => {
    throw new Error("The wiki is not available yet");
  },
  ask: async (_projectId: string, _question: string): Promise<WikiAnswer> => {
    throw new Error("The wiki is not available yet");
  },
};
