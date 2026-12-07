// Agent profiles (the adoption spec under docs/audit, WS2). Placeholder shapes for the coming backend: named presets
// stored in the app's own database. A session records which profile started it.
import type { Effort, Harness, PermissionMode } from "../types";

export interface AgentProfile {
  id: string;
  name: string;
  /** Generated, never an image: one of eight tints and one of twelve line icons. */
  avatar: { tint: number; icon: number };
  /** Appended to the system prompt. */
  instructions: string;
  model: string | null;
  effort: Effort | null;
  permission_mode: PermissionMode | null;
  harness: Harness;
  tools: string[];
  connectors: string[];
  skills: string[];
  /** The profile its child sessions start as, if it may start any. */
  child_profile_id: string | null;
  uses: number;
  last_used_at: string | null;
  /** The last thing the agent wrote in its latest session: the row's quiet line. */
  last_message: string | null;
}
export type AgentProfileEdit = Partial<Omit<AgentProfile, "id" | "uses" | "last_used_at" | "last_message">>;
