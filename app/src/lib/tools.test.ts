import { expect, test } from "bun:test";
import { mcpTool, onFile, toolCapability, toolLabel, toolName, toolsWith } from "./tools";

test("an older name is the same tool", () => {
  expect([toolName("Task"), toolName("MultiEdit"), toolName("NotebookRead"), toolName("LS"), toolName("Monitor")]).toEqual(["Agent", "Edit", "Read", "Glob", "Monitor"]);
  expect([toolCapability("Task"), toolCapability("MultiEdit"), toolCapability("Grep"), toolCapability("mcp__linear__list_issues"), toolCapability("Monitor")]).toEqual(["spawns", "edits", "searches", null, null]);
  expect([onFile("MultiEdit"), onFile("Read"), onFile("Grep")]).toEqual([true, true, false]);
});

test("tools are shown by the name the user knows them by", () => {
  expect(["Task", "MultiEdit", "ExitPlanMode", "TodoWrite", "TaskUpdate", "Bash", "mcp__claude_ai_Linear__list_issues", "Monitor"].map(toolLabel)).toEqual(["Agent", "Edit", "Plan", "Checklist", "Checklist", "Bash", "claude_ai_Linear · list_issues", "Monitor"]);
  expect([mcpTool("mcp__cockpit__notify"), mcpTool("mcp__broken"), mcpTool("Read")]).toEqual([{ server: "cockpit", tool: "notify" }, null, null]);
});

// The same lists as crates/core/src/tools.rs.
test("tool lists carry every name of each tool", () => {
  expect(toolsWith(["reads", "searches"])).toEqual(["Read", "NotebookRead", "Grep", "Glob", "LS"]);
  expect(toolsWith(["edits"])).toEqual(["Edit", "MultiEdit", "Write", "NotebookEdit"]);
});
