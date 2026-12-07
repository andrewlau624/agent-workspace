// Where a backend NavTarget lands in this app: a route, or a link that leaves it.
import type { Route } from "./model";
import type { NavTarget } from "../types";

export function navRoute(t: NavTarget): Route | { url: string } {
  switch (t.type) {
    case "project":
      return { view: "item", id: t.work_item_id };
    case "session":
      return { view: "session", id: t.session_id };
    case "artifact":
      if (t.work_item_id) return { view: "item", id: t.work_item_id, tab: `a:${t.artifact_id}` };
      return t.session_id ? { view: "session", id: t.session_id } : { view: "home" };
    case "canvas":
      return { view: "item", id: t.work_item_id, tab: "canvas" };
    case "inbox":
      return { view: "home" };
    case "workflow_run":
      return { view: "automations" };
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
