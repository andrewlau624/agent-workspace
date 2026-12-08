import { describe, expect, test } from "bun:test";
import { reads } from "./topics";

describe("reads", () => {
  test("a query that declares its tables reloads only when one of them changed", () => {
    expect(reads(["inbox_items"], ["inbox_items", "errors"])).toBe(true);
    expect(reads(["inbox_items"], ["github_cache", "kv"])).toBe(false);
    expect(reads(["sessions", "work_items"], ["work_items"])).toBe(true);
  });

  test("a query that declares nothing reloads on every change", () => {
    expect(reads(undefined, ["github_cache"])).toBe(true);
  });
});
