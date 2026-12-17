// A session's pull requests (the backend's `session_pull_requests`) as the screens show them. No React, no backend calls.
import type { LinkRow } from "../components/LinkList";
import type { Session, SessionPullRequests, SessionTicket, Topic, WorkItem } from "../types";
import { refUrl } from "./refs";
import { prTone, type PrTone } from "./model";

/** The tables besides `sessions` that sessions' pull requests and Home's rows are read from (`PlaceService::pull_requests`,
 *  `WorkGraphService::rows`): what `sessions_pull_requests` and `work_rows` reload on. */
export const PR_PLACE_TOPICS: readonly Topic[] = ["work_items", "workspaces", "project_resources", "session_pr_links", "session_tickets", "github_repos"];

/** What of the sessions decides their pull requests and rows: which sessions, their folder, branch, project, worktree and
 *  parent; by id, so a working chat (its state and time, the list's order) rewriting `sessions` several times a second
 *  does not read them all again. Its change is what those queries reload on for `sessions`. */
export function placesKey(sessions: readonly Session[]): string {
  return sessions
    .map((s) => [s.id, s.cwd, s.branch, s.work_item_id, s.workspace_id, s.parent_session_id].map((v) => v ?? "").join("\u0001"))
    .sort()
    .join("\n");
}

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

/** A session's pull requests and Linear tickets as plain links, pull requests first. */
export function sessionLinks(prs: readonly WorkItem[], tickets: readonly SessionTicket[]): LinkRow[] {
  const pulls = prs.map((p): LinkRow => {
    if (!p.repo || !p.number) throw new Error(`pull request ${p.id} has no repository or number`);
    return { key: p.id, url: refUrl({ kind: "github_pr", repo: p.repo, number: p.number }), label: null, note: p.upstream_state === "merged" ? "Merged" : p.upstream_state === "closed" ? "Closed" : null };
  });
  return [...pulls, ...tickets.map((t): LinkRow => ({ key: t.url, url: t.url, label: t.identifier, note: t.state }))];
}
