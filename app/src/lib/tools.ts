/**
 * The agent tool vocabulary: Claude Code's built-in tools by their current name, the older names
 * they still arrive under, and what each can do. Twin of `cockpit_core::tools`
 * (crates/core/src/tools.rs); keep the two in step. Views decide by capability, not by tool name.
 */
export type Capability = "reads" | "searches" | "edits" | "runs" | "web" | "spawns" | "tracks" | "plans" | "skills";

interface Builtin {
  capability: Capability;
  /** Older names of the same tool. */
  aliases?: string[];
  /** What the user calls it, when that is not its name. */
  label?: string;
  /** Its input names one file (`file_path` / `notebook_path`). */
  onFile?: boolean;
}

const BUILTINS: Record<string, Builtin> = {
  Read: { capability: "reads", aliases: ["NotebookRead"], onFile: true },
  Grep: { capability: "searches" },
  Glob: { capability: "searches", aliases: ["LS"] },
  Edit: { capability: "edits", aliases: ["MultiEdit"], onFile: true },
  Write: { capability: "edits", onFile: true },
  NotebookEdit: { capability: "edits", onFile: true },
  Bash: { capability: "runs" },
  BashOutput: { capability: "runs" },
  KillShell: { capability: "runs" },
  WebFetch: { capability: "web" },
  WebSearch: { capability: "web" },
  Agent: { capability: "spawns", aliases: ["Task"] },
  TodoWrite: { capability: "tracks", label: "Checklist" },
  TaskCreate: { capability: "tracks", label: "Checklist" },
  TaskUpdate: { capability: "tracks", label: "Checklist" },
  ExitPlanMode: { capability: "plans", label: "Plan" },
  Skill: { capability: "skills" },
};

const CURRENT: ReadonlyMap<string, string> = new Map(Object.entries(BUILTINS).flatMap(([name, b]) => [[name, name] as const, ...(b.aliases ?? []).map((a) => [a, name] as const)]));

/** The current name of a built-in tool (`Task` → `Agent`); any other name as given. */
export const toolName = (name: string) => CURRENT.get(name) ?? name;
const builtin = (name: string): Builtin | undefined => BUILTINS[toolName(name)];

/** What a built-in tool can do; `null` for MCP and unknown tools. */
export const toolCapability = (name: string): Capability | null => builtin(name)?.capability ?? null;
/** Its input names one file. */
export const onFile = (name: string) => builtin(name)?.onFile === true;

/** `mcp__<server>__<tool>` split; `null` for any other name. */
export function mcpTool(name: string): { server: string; tool: string } | null {
  const m = /^mcp__(.+?)__(.+)$/.exec(name);
  return m ? { server: m[1]!, tool: m[2]! } : null;
}

/** What the user calls a tool: `Agent`, `Edit`, `Plan`, `Checklist`, `server · tool`. */
export function toolLabel(name: string): string {
  const mcp = mcpTool(name);
  if (mcp) return `${mcp.server} · ${mcp.tool}`;
  return builtin(name)?.label ?? toolName(name);
}

/** Every name (current and older) of the built-in tools with these capabilities, for a tool list. */
export const toolsWith = (capabilities: Capability[]) => Object.entries(BUILTINS).filter(([, b]) => capabilities.includes(b.capability)).flatMap(([name, b]) => [name, ...(b.aliases ?? [])]);
