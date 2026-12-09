import { describe, expect, test } from "bun:test";
import type { Place, Session, WorkItem } from "../types";
import { commandKey, sessionActions, startFolder, terminalChoices, terminalFolders } from "./places";

const place = (path: string, over: Partial<Place> = {}): Place => ({ path, repo: "o/app", branch: null, label: path.split("/").pop()!, workspace_id: null, is_cwd: false, kind: "folder", pull_request: null, ...over });
const session = (over: Partial<Session> = {}): Session =>
  ({ id: "s1", harness: "claude_code", origin: "app", state: "idle", cwd: "/r/app", repo: null, branch: null, title: null, model: null, transcript_path: null, work_item_id: null, workspace_id: null, summary: null, started_at: "", updated_at: "", ended_at: null, changed_since_seen: false, ...over }) as Session;
const project = (id: string, title: string) => ({ id, title }) as WorkItem;

describe("startFolder", () => {
  const places = [place("/wt/a", { workspace_id: "ws-a" }), place("/r/app")];
  test("not chosen sends no folder, so the backend uses the project's place", () => {
    expect(startFolder(undefined, places)).toEqual({ cwd: null, folder: "auto" });
  });
  test('"No folder" is told apart from not chosen', () => {
    expect(startFolder(null, places)).toEqual({ cwd: null, folder: "scratch" });
  });
  test("a picked place sends its folder and the worktree row it has", () => {
    expect(startFolder("/wt/a", places)).toEqual({ cwd: "/wt/a", workspaceId: "ws-a", folder: "auto" });
    expect(startFolder("/elsewhere", places)).toEqual({ cwd: "/elsewhere", workspaceId: undefined, folder: "auto" });
  });
});

describe("terminalFolders", () => {
  test("the session's own folder first, under its place's label, then each other place once", () => {
    const places = [place("/r/app", { is_cwd: true, label: "app · main" }), place("/wt/agent-fix", { label: "app · agent/fix" }), place("/r/app")];
    expect(terminalFolders("/r/app", places)).toEqual([
      { label: "app · main", path: "/r/app", title: "/r/app" },
      { label: "app · agent/fix", path: "/wt/agent-fix", title: "/wt/agent-fix" },
    ]);
  });
  test("a session without a folder opens in Home", () => {
    expect(terminalFolders(null, [])).toEqual([{ label: "Home", path: null, title: undefined }]);
  });
});

describe("sessionActions", () => {
  const calls: string[] = [];
  const on = { promote: () => calls.push("promote"), move: (_: Session, to: string | null) => calls.push(`move:${to}`), archive: () => calls.push("archive"), terminal: (p: string | null) => calls.push(`terminal:${p}`) };
  const projects = [project("p1", "Login"), project("p2", "Billing")];

  test("a loose session can be made a project, moved, archived, and opened in a terminal in each of its worktrees", () => {
    const places = [place("/r/app", { is_cwd: true, label: "app · main" }), place("/wt/fix", { label: "app · fix" })];
    const items = sessionActions(session(), projects, places, { ...on, rename: () => calls.push("rename") });
    expect(items.map((i) => [i.section ?? "", i.label])).toEqual([
      ["", "Rename"],
      ["", "Make a project"],
      ["", "Archive"],
      ["Move to", "Login"],
      ["", "Billing"],
      ["Open terminal in", "app · main"],
      ["", "app · fix"],
    ]);
    calls.length = 0;
    items.forEach((i) => i.onSelect());
    expect(calls).toEqual(["rename", "promote", "archive", "move:p1", "move:p2", "terminal:/r/app", "terminal:/wt/fix"]);
  });

  test("a project's session can leave it, is not offered its own project, and waits for its places", () => {
    const items = sessionActions(session({ work_item_id: "p1" }), projects, undefined, on);
    expect(items.map((i) => i.label)).toEqual(["Move out of project", "Archive", "Billing", "Finding its folders…"]);
    expect(items.at(-1)?.disabled).toBe(true);
  });
});

describe("terminalChoices", () => {
  const server = place("/wt/server-fix", { repo: "o/server", branch: "fix/api", label: "server · fix/api", is_cwd: true, pull_request: { id: "pr1", number: 1 } });
  const sitePr = place("/wt/site-fix", { repo: "o/site", branch: "fix/page", label: "site · fix/page", kind: "worktree", pull_request: { id: "pr2", number: 2 } });
  const serverMain = place("/r/server", { repo: "o/server", branch: "main", label: "server · main", kind: "clone" });
  const siteOther = place("/wt/site-other", { repo: "o/site", branch: "other", label: "site · other", kind: "worktree" });
  const places = [server, sitePr, serverMain, siteOther];
  const shown = (cs: ReturnType<typeof terminalChoices>) => cs.map((c) => [c.section, c.label, c.hint ?? null]);

  test("own folder, then its pull requests' worktrees in any repo, its folders, then the other worktrees by repo", () => {
    expect(shown(terminalChoices("/wt/server-fix", places, undefined))).toEqual([
      ["This chat", "server · fix/api", "#1"],
      ["Pull requests", "site · fix/page", "#2"],
      ["Folders", "server · main", null],
      ["site worktrees", "site · other", null],
    ]);
  });

  test("every worktree of the linked repos once loaded, each place once", () => {
    const linked = [
      { repo: "o/server", places: [serverMain, place("/wt/server-spike", { repo: "o/server", branch: "spike", label: "server · spike", kind: "worktree" })] },
      { repo: "o/site", places: [place("/r/site", { repo: "o/site", branch: "main", label: "site · main", kind: "clone" }), sitePr, siteOther] },
    ];
    expect(shown(terminalChoices("/wt/server-fix", places, linked)).slice(3)).toEqual([
      // Grouped by repo, so each heading is shown once.
      ["site worktrees", "site · other", null],
      ["site worktrees", "site · main", null],
      ["server worktrees", "server · spike", null],
    ]);
  });

  test("a command is remembered per repo, or per folder outside git", () => {
    expect(commandKey(sitePr)).toBe("o/site");
    expect(commandKey(place("/notes", { repo: null }))).toBe("/notes");
  });
});
