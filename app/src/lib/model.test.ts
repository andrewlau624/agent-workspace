import { expect, test } from "bun:test";
import type { ChildSession } from "../agentsApi";
import { keptWorktree } from "./model";

test("a kept worktree is a started child whose removal was refused; a failed start or a removed one is not", () => {
  const child = { id: "c1", state: "started", workspace_id: "w1", worktree_removed: false, error: "worktree has uncommitted changes" } as ChildSession;
  expect(keptWorktree(child)).toBe(true);
  expect(keptWorktree({ ...child, worktree_removed: true })).toBe(false);
  expect(keptWorktree({ ...child, error: null })).toBe(false);
  expect(keptWorktree({ ...child, state: "failed" })).toBe(false);
  expect(keptWorktree({ ...child, workspace_id: null })).toBe(false);
});
