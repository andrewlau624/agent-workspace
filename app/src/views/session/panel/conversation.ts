import type { ActivityItem } from "../../../types";

/** One entry of a pull request's conversation: a review or comment on its own, or the line comments on one
 *  `path:line` gathered as a thread (first said first). */
export type ConversationEntry = { kind: "said"; item: ActivityItem } | { kind: "thread"; path: string; line: number | null; items: ActivityItem[] };

/** What reviewers said, oldest first as GitHub's conversation reads; a thread sits where its first comment was made. */
export function conversation(said: ActivityItem[]): ConversationEntry[] {
  const out: ConversationEntry[] = [];
  const threads = new Map<string, Extract<ConversationEntry, { kind: "thread" }>>();
  for (const a of [...said].sort((x, y) => x.occurred_at.localeCompare(y.occurred_at))) {
    if (a.kind !== "review_comment" || !a.path) {
      out.push({ kind: "said", item: a });
      continue;
    }
    const key = `${a.path}:${a.line ?? ""}`;
    const thread = threads.get(key);
    if (thread) thread.items.push(a);
    else {
      const next = { kind: "thread" as const, path: a.path, line: a.line, items: [a] };
      threads.set(key, next);
      out.push(next);
    }
  }
  return out;
}
