import { expect, test } from "bun:test";
import type { ActivityItem } from "../../../types";
import { conversation } from "./conversation";

const said = (id: string, kind: ActivityItem["kind"], at: string, path: string | null = null, line: number | null = null): ActivityItem => ({
  id, kind, work_item_id: "pr", repo: "acme/api", number: 7, item_title: "t", item_kind: "pr", author: "ann", body: id, state: null, name: null, path, line, url: null, occurred_at: at, needs_attention: false, event_id: null, intent: null,
});

test("line comments on one path:line become one thread, placed at its first comment, oldest first", () => {
  const out = conversation([
    said("reply", "review_comment", "2026-01-03", "src/a.ts", 4),
    said("review", "review", "2026-01-02"),
    said("first", "review_comment", "2026-01-01", "src/a.ts", 4),
    said("other line", "review_comment", "2026-01-04", "src/a.ts", 9),
  ]);
  expect(out.map((e) => (e.kind === "thread" ? `${e.path}:${e.line} ${e.items.map((i) => i.id).join(",")}` : e.item.id))).toEqual(["src/a.ts:4 first,reply", "review", "src/a.ts:9 other line"]);
});
