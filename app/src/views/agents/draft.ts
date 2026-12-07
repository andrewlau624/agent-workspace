import type { ProfileInput } from "../../agentsApi";

/** The tint seeds the UI knows how to draw; any other seed falls back to the first. */
export const TINTS = ["slate", "amber", "teal", "violet", "rose", "green", "blue", "orange"];
export const DEFAULT_AVATAR = { emoji: "🧭", color: "slate" };

/** The editable fields of an agent that has not been made yet. */
export const emptyProfile = (): ProfileInput => ({
  name: "New agent",
  avatar: { ...DEFAULT_AVATAR },
  description: "",
  prompt_append: "",
  harness: "claude_code",
  model: null,
  effort: null,
  thinking: null,
  permission_mode: null,
  allowed_tools: [],
  disallowed_tools: [],
  mcp_servers: null,
  skills: [],
  folder: "project",
  read_only: false,
});

/** Arrays are edited as one comma-separated line. */
export const listText = (items: string[] | null) => (items ?? []).join(", ");
export const parseList = (text: string) => text.split(",").map((s) => s.trim()).filter(Boolean);
