// Where a session runs or opens a terminal, and the actions every list of sessions offers. No React, no backend calls.
import type { FolderChoice, Place, RepoPlaces, Session, WorkItem } from "../types";
import type { MenuItem } from "../components/ui";
import { baseName } from "./model";

/** What the composer's folder chip holds. undefined: not chosen (the project's place, else scratch). null: "No folder", on purpose. */
export type PickedFolder = string | null | undefined;

/** What `session_start` is sent for the chip: a folder only when one was picked, and "scratch" only when "No folder" was. */
export function startFolder(picked: PickedFolder, places: Place[]): { cwd: string | null; workspaceId?: string; folder: FolderChoice } {
  if (picked === undefined) return { cwd: null, folder: "auto" };
  if (picked === null) return { cwd: null, folder: "scratch" };
  return { cwd: picked, workspaceId: places.find((p) => p.path === picked)?.workspace_id ?? undefined, folder: "auto" };
}

/** Where a new terminal of the session can open: its own folder first ("Home" when it has none), then every other place once. */
export function terminalFolders(cwd: string | null, places: Place[]): { label: string; path: string | null; title?: string }[] {
  const own = places.find((p) => p.is_cwd || p.path === cwd);
  const first = { label: own?.label ?? (cwd ? baseName(cwd) : "Home"), path: cwd, title: cwd ?? undefined };
  return [first, ...places.filter((p) => p.path !== cwd && !p.is_cwd).map((p) => ({ label: p.label, path: p.path, title: p.path }))];
}

/** One place a terminal can open in, under the heading of its set. */
export interface TerminalChoice {
  /** The set it is in: "This chat", "Pull requests", "Folders", or "<repo> worktrees". */
  section: string;
  label: string;
  /** null: the session's own folder when it has none (home). */
  path: string | null;
  title?: string;
  /** "#431" for a place on one of the session's pull requests. */
  hint?: string;
  place?: Place;
}

/** `owner/name` → `name`. */
export const shortRepo = (repo: string) => repo.split("/").pop() ?? repo;

/**
 * Where a new terminal of the session can open, in sets: its own folder; the places of its pull requests (any linked
 * repo); its other folders and main checkouts; then every other worktree, by repo: the ones git lists beside its
 * folders and, once `linked` is loaded, every worktree of each linked repo. Each place once, in the first set it is in.
 */
export function terminalChoices(cwd: string | null, places: Place[], linked: RepoPlaces[] | undefined): TerminalChoice[] {
  const [own, ...rest] = terminalFolders(cwd, places);
  const ownPlace = places.find((p) => p.path === own!.path);
  const out: TerminalChoice[] = [{ ...own!, section: "This chat", hint: ownPlace?.pull_request ? `#${ownPlace.pull_request.number}` : undefined, place: ownPlace }];
  const listed = new Set<string | null>([own!.path]);
  const add = (section: string, p: Place) => {
    if (listed.has(p.path)) return;
    listed.add(p.path);
    out.push({ section, label: p.label, path: p.path, title: p.path, hint: p.pull_request ? `#${p.pull_request.number}` : undefined, place: p });
  };
  const others = rest.map((f) => places.find((p) => p.path === f.path)).filter((p): p is Place => !!p);
  others.filter((p) => p.pull_request).forEach((p) => add("Pull requests", p));
  others.filter((p) => p.kind !== "worktree").forEach((p) => add("Folders", p));
  const byRepo = new Map<string, Place[]>();
  for (const p of [...others.filter((o) => o.kind === "worktree"), ...(linked ?? []).flatMap((r) => r.places)]) {
    const key = p.repo ?? p.path;
    byRepo.set(key, [...(byRepo.get(key) ?? []), p]);
  }
  for (const [repo, list] of byRepo) list.forEach((p) => add(`${shortRepo(repo)} worktrees`, p));
  return out;
}

/** Whose command "Run…" remembers for a place: its repo's, or the folder's own outside git. */
export const commandKey = (p: Place) => p.repo ?? p.path;

/** What the session menu needs from the app. */
export interface SessionActionHandlers {
  /** Absent where the session cannot be renamed in place. */
  rename?: () => void;
  promote: (session: Session) => void;
  move: (session: Session, workItemId: string | null) => void;
  archive: (session: Session) => void;
  /** Opens the session with a terminal in `path` (null: its own folder). */
  terminal: (path: string | null) => void;
}

/**
 * The actions on a session, the same in the sidebar row, the session's header and Home: Rename, Make a project, Move to a
 * project, Archive, Open terminal in each of its places. `places` is undefined until they are loaded.
 */
export function sessionActions(session: Session, projects: WorkItem[], places: Place[] | undefined, on: SessionActionHandlers): MenuItem[] {
  const terminals: MenuItem[] =
    places === undefined
      ? [{ label: "Finding its folders…", icon: "terminal", section: "Open terminal in", disabled: true, onSelect: () => {} }]
      : terminalFolders(session.cwd, places).map((f, n) => ({ label: f.label, title: f.title, icon: "terminal" as const, section: n === 0 ? "Open terminal in" : undefined, onSelect: () => on.terminal(f.path) }));
  const items: (MenuItem | false | undefined)[] = [
    on.rename && { label: "Rename", icon: "edit", onSelect: on.rename },
    !session.work_item_id && { label: "Make a project", icon: "layout", onSelect: () => on.promote(session) },
    !!session.work_item_id && { label: "Move out of project", icon: "move", onSelect: () => on.move(session, null) },
    { label: "Archive", icon: "archive", onSelect: () => on.archive(session) },
    // The sets with a heading come last, so nothing above reads as part of them.
    ...projects.filter((p) => p.id !== session.work_item_id).map((p, n) => ({ label: p.title, icon: "layout" as const, section: n === 0 ? "Move to" : undefined, onSelect: () => on.move(session, p.id) })),
    ...terminals,
  ];
  return items.filter((i): i is MenuItem => !!i);
}
