// A session's pull requests (the backend's `session_pull_requests`) as the screens show them. No React, no backend calls.
import type { SessionPullRequests, WorkItem } from "../types";
import { prTone, type PrTone } from "./model";

/** Which tone a session with several pull requests is marked with: the one that wants the user most.
 *  One that needs them, then ones still in flight, then a closed one, then a merged one. */
const PRESSING: PrTone[] = ["attention", "open", "draft", "failed", "merged"];

/** The tone of a session's pull requests together; `undefined` when it has none. One pull request keeps its own tone. */
export function prsTone(prs: readonly WorkItem[]): PrTone | undefined {
  const tones = new Set(prs.map(prTone));
  return PRESSING.find((t) => tones.has(t));
}

/** The header chip: nothing, the one pull request, or a count over a menu of all of them. */
export type PrChip = { kind: "one"; pr: WorkItem } | { kind: "many"; prs: readonly WorkItem[]; tone: PrTone };
export function prChip(prs: readonly WorkItem[]): PrChip | null {
  if (prs.length === 0) return null;
  if (prs.length === 1) return { kind: "one", pr: prs[0]! };
  return { kind: "many", prs, tone: prsTone(prs)! };
}

/** Each session's pull requests by session id, as items of `items` (in the backend's order). An id not among `items` (archived) is left out. */
export function prsBySession(lists: readonly SessionPullRequests[], items: readonly WorkItem[]): Map<string, WorkItem[]> {
  const byId = new Map(items.map((i) => [i.id, i]));
  return new Map(lists.map((l) => [l.session_id, l.pull_request_ids.flatMap((id) => byId.get(id) ?? [])]));
}

/** The one the PR tab shows: the one asked for, else the first (the one on the session's own folder). */
export const shownPr = (prs: readonly WorkItem[], focus: string | null): WorkItem | undefined => prs.find((p) => p.id === focus) ?? prs[0];
