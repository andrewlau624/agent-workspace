// What a remedy (`cockpit_core::remedy::Remedy`) does when the user takes it: one button, one place.
import { api } from "../api";
import type { AttentionItem, Remedy, Subject } from "../types";
import { signInConnector } from "./connectorSignIn";
import { routeHash, type Route } from "./model";

export interface RemedyAction {
  label: string;
  run: () => void;
}

const open = (route: Route) => () => void (location.hash = routeHash(route));

/** `fail`: where a remedy that calls the backend reports its failure (the answer to the user's click). */
export function remedyAction(remedy: Remedy, fail: (error: unknown) => void): RemedyAction {
  switch (remedy.action) {
    case "link_repository":
      return { label: "Link repository", run: open({ view: "settings", section: "repositories", repo: remedy.repo }) };
    case "pause_connector": {
      const name = remedy.name;
      return { label: `Turn off ${name}`, run: () => void api.connectorPause(name, true).catch(fail) };
    }
    case "sign_in_connector": {
      // The browser opens for the sign-in; Settings → Connectors shows the connector while it runs.
      const name = remedy.name;
      return { label: "Sign in", run: () => (open({ view: "settings", section: "connectors" })(), void signInConnector(api, name).catch(fail)) };
    }
    case "open_connectors":
      return { label: "Open connectors", run: open({ view: "settings", section: "connectors" }) };
    case "retry_setup": {
      const id = remedy.workspace_id;
      return { label: "Retry setup", run: () => void api.worktreeSetupRetry(id).catch(fail) };
    }
    default: {
      const unknown: never = remedy;
      throw new Error(`no action for remedy ${String(unknown)}`);
    }
  }
}

/** Where an attention item's place is. `null` for the app itself: the feed on Home is its place. */
export function subjectRoute(subject: Subject, sessionProject: (id: string) => string | null): Route | null {
  switch (subject.kind) {
    case "session": {
      const project = sessionProject(subject.id);
      return project ? { view: "item", id: project, tab: `s:${subject.id}` } : { view: "session", id: subject.id };
    }
    case "project":
      return { view: "item", id: subject.id };
    case "automation":
      return { view: "automations", name: subject.name };
    case "settings":
      return { view: "settings", section: subject.section };
    case "app":
      return null;
    default: {
      const unknown: never = subject;
      throw new Error(`no place for subject ${JSON.stringify(unknown)}`);
    }
  }
}

/** The place on screen, as the feed names it: a session, a project's overview or one of its pull requests, an automation, a settings section, Home. Anything else (a project's wiki or note) is no item's place. */
export function shownSubject(route: Route): Subject | null {
  if (route.view === "session") return { kind: "session", id: route.id };
  if (route.view === "item") {
    if (route.tab?.startsWith("s:")) return { kind: "session", id: route.tab.slice(2) };
    if (route.tab === undefined || route.tab.startsWith("p:")) return { kind: "project", id: route.id };
    return null;
  }
  if (route.view === "automations") return route.name ? { kind: "automation", name: route.name } : null;
  if (route.view === "settings") return route.section === "repositories" || route.section === "connectors" ? { kind: "settings", section: route.section } : null;
  if (route.view === "home") return route.folder || route.project ? null : { kind: "app" };
  return null;
}

/** The same key as `Subject::key()` in cockpit_core::attention. */
export function subjectKey(s: Subject): string {
  switch (s.kind) {
    case "session":
    case "project":
      return `${s.kind}:${s.id}`;
    case "automation":
      return `automation:${s.name}`;
    case "settings":
      return `settings:${s.section}`;
    case "app":
      return "app";
    default: {
      const unknown: never = s;
      throw new Error(`unknown subject ${JSON.stringify(unknown)}`);
    }
  }
}

export const sameSubject = (a: Subject, b: Subject): boolean => subjectKey(a) === subjectKey(b);

/** The items whose place this is, that the user has not seen there yet. */
export const unseenAt = (items: AttentionItem[], subject: Subject): AttentionItem[] => items.filter((i) => i.seen_at === null && sameSubject(i.subject, subject));
