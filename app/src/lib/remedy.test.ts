// The mark-seen rule (App.tsx): which place is on screen, as the attention feed names places. `bun test`.
import { expect, test } from "bun:test";
import { parseRoute, routeHash } from "./model";
import { remedyAction, shownSubject, subjectKey, subjectRoute } from "./remedy";

test("a session tab of a project is the session's place, never the project's", () => {
  expect(shownSubject({ view: "item", id: "p1", tab: "s:s1" })).toEqual({ kind: "session", id: "s1" });
  expect(shownSubject({ view: "session", id: "s1" })).toEqual({ kind: "session", id: "s1" });
});

test("a project's overview and its pull requests are the project's place; its wiki, notes and composer are no item's", () => {
  expect(shownSubject({ view: "item", id: "p1" })).toEqual({ kind: "project", id: "p1" });
  expect(shownSubject({ view: "item", id: "p1", tab: "p:pr7" })).toEqual({ kind: "project", id: "p1" });
  for (const tab of ["wiki", "new", "a:n1"]) expect(shownSubject({ view: "item", id: "p1", tab })).toBeNull();
});

test("automations, settings sections and Home are places of their own", () => {
  expect(shownSubject({ view: "automations", name: "nightly" })).toEqual({ kind: "automation", name: "nightly" });
  expect(shownSubject({ view: "automations" })).toBeNull();
  expect(shownSubject({ view: "settings", section: "connectors" })).toEqual({ kind: "settings", section: "connectors" });
  expect(shownSubject({ view: "settings", section: "about" })).toBeNull();
  expect(shownSubject({ view: "home" })).toEqual({ kind: "app" });
  expect(shownSubject({ view: "home", folder: "/x" })).toBeNull();
  expect(shownSubject({ view: "work" })).toBeNull();
});

test("subject keys are the backend's (Subject::key)", () => {
  expect([subjectKey({ kind: "session", id: "s1" }), subjectKey({ kind: "project", id: "p1" }), subjectKey({ kind: "automation", name: "n" }), subjectKey({ kind: "settings", section: "repositories" }), subjectKey({ kind: "app" })]).toEqual(["session:s1", "project:p1", "automation:n", "settings:repositories", "app"]);
});

test("an item opens its place: a session inside its project", () => {
  expect(subjectRoute({ kind: "session", id: "s1" }, () => "p1")).toEqual({ view: "item", id: "p1", tab: "s:s1" });
  expect(subjectRoute({ kind: "session", id: "s1" }, () => null)).toEqual({ view: "session", id: "s1" });
  expect(subjectRoute({ kind: "app" }, () => null)).toBeNull();
});

test("Link repository opens Settings → Repositories with the repository named", () => {
  const loc = { hash: "" };
  (globalThis as unknown as { location: typeof loc }).location = loc;
  const action = remedyAction({ action: "link_repository", repo: "acme/web" }, (e) => {
    throw e;
  });
  action.run();
  expect(action.label).toBe("Link repository");
  expect(parseRoute(loc.hash)).toEqual({ view: "settings", section: "repositories", repo: "acme/web" });
  expect(routeHash({ view: "settings", section: "repositories" })).toBe("#/settings/repositories");
});

test("Open connectors opens Settings → Connectors", () => {
  const loc = { hash: "" };
  (globalThis as unknown as { location: typeof loc }).location = loc;
  const action = remedyAction({ action: "open_connectors" }, (e) => {
    throw e;
  });
  action.run();
  expect(action.label).toBe("Open connectors");
  expect(parseRoute(loc.hash)).toEqual({ view: "settings", section: "connectors" });
});

test("A failed worktree setup offers to run it again", () => {
  const action = remedyAction({ action: "retry_setup", workspace_id: "ws1" }, (e) => {
    throw e;
  });
  expect(action.label).toBe("Retry setup");
});
