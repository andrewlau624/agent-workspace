// Agent profiles. No backend yet: WS2 replaces these bodies with its Tauri commands (`app/src-tauri/src/profiles.rs`)
// and adds `mock/profiles.ts`. Until then the list is empty and the Agents screen says so.
import type { AgentProfile, AgentProfileEdit } from "../types/profiles";

const notYet = () => Promise.reject(new Error("Agent profiles are not available yet"));
export const profilesApi = {
  list: async (): Promise<AgentProfile[]> => [],
  create: (_edit: AgentProfileEdit): Promise<AgentProfile> => notYet(),
  update: (_id: string, _edit: AgentProfileEdit): Promise<AgentProfile> => notYet(),
  remove: (_id: string): Promise<void> => notYet(),
};
