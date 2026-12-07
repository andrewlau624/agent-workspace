// Where a backend NavTarget lands in this app: a route, or a link that leaves it.
import type { Route } from "./model";
import type { NavTarget } from "../types";

const sessionOr = (sessionId: string, workItemId: string | null): Route => (workItemId ? { view: "item", id: workItemId, tab: `s:${sessionId}` } : { view: "session", id: sessionId });

export function navRoute(t: NavTarget): Route | { url: string } {
  switch (t.type) {
    case "project":
      return { view: "item", id: t.work_item_id };
    case "session":
      return sessionOr(t.session_id, t.work_item_id);
    case "artifact":
      if (t.work_item_id) return { view: "item", id: t.work_item_id, tab: `a:${t.artifact_id}` };
      return t.session_id ? { view: "session", id: t.session_id } : { view: "work" };
    case "canvas":
      return { view: "item", id: t.work_item_id, tab: "canvas" };
    case "inbox":
      return { view: "inbox", item: t.inbox_item_id };
    case "workflow_run":
      return { view: "workflows" };
    case "learnings":
      return { view: "learnings" };
    case "url":
      return { url: t.url };
  }
}

export function openTarget(app: { go: (r: Route) => void }, t: NavTarget) {
  const to = navRoute(t);
  if ("url" in to) window.open(to.url, "_blank", "noreferrer");
  else app.go(to);
}
