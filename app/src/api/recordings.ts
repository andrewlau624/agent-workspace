// Recordings. No backend yet: WS3 replaces these bodies with its Tauri commands and adds `mock/recordings.ts`.
import type { Recording } from "../types/recordings";

export const recordingsApi = {
  /** A session's recordings, newest first: the panel's Recording tab. */
  list: async (_sessionId: string): Promise<Recording[]> => [],
  /** A project's recordings: its Overview. */
  forProject: async (_projectId: string): Promise<Recording[]> => [],
};
