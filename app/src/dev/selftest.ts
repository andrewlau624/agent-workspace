// DEV ONLY. Loaded by main.tsx when `VITE_COCKPIT_SELFTEST=<steps> bun tauri dev`; never in a build.
// Drives the real window through its own handlers (key events, clicks, typed input) and prints what
// the DOM shows, so the UI → Tauri → backend path can be checked from a terminal on a machine where
// the window cannot be screenshotted or scripted from outside.
// Reports go through the `dev_log` command, which prints `[selftest] SELFTEST …` lines to the `tauri dev` log.
//
//   VITE_COCKPIT_SELFTEST       comma-separated steps to run, in order: session,permission,terminal,learning,skills,brag,workflows,fork,canvas,project,question
//   VITE_COCKPIT_SELFTEST_ITEM  id of the seeded work item the `project` step opens
//   VITE_COCKPIT_SELFTEST_DIR   folder the test session starts in (an empty temp folder)
//   VITE_COCKPIT_SELFTEST_FLOW  name of the workflow "Run now" is clicked on
import { api } from "../api";

const env = import.meta.env as Record<string, string | undefined>;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const all = <T extends HTMLElement = HTMLElement>(sel: string) => [...document.querySelectorAll<T>(sel)];
const texts = (sel: string) => all(sel).map((e) => e.textContent?.trim().replace(/\s+/g, " ") ?? "");
const report = (step: string, data: unknown) => api.devLog(`SELFTEST ${step} ${JSON.stringify(data)}`);
const press = (key: string) => window.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));
const find = (sel: string, text: string) => all(sel).find((e) => e.textContent?.includes(text));
const click = (sel: string, text = "") => {
  const el = find(sel, text);
  el?.click();
  return Boolean(el);
};
/** Sets a controlled input the way typing does, so React's onChange runs. */
function type(el: HTMLInputElement | HTMLTextAreaElement | null | undefined, value: string) {
  if (!el) return false;
  const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
  Object.getOwnPropertyDescriptor(proto, "value")!.set!.call(el, value);
  el.dispatchEvent(new Event("input", { bubbles: true }));
  return true;
}
async function until(test: () => boolean, ms: number) {
  const start = Date.now();
  while (!test() && Date.now() - start < ms) await sleep(100);
  return test();
}
const go = async (hash: string) => {
  location.hash = hash;
  await sleep(400);
};
/** The open session's state as the session view carries it: working, waiting, idle, done or failed. */
const state = () => document.querySelector<HTMLElement>(".session")?.dataset.state ?? "";
const send = (text: string) => type(document.querySelector<HTMLTextAreaElement>(".composer-input"), text) && (document.querySelector<HTMLElement>(".send")?.click(), true);
const menu = async (scope: string, item: string) => {
  document.querySelector<HTMLElement>(`${scope} .menu > .icon-btn`)?.click();
  await sleep(150);
  return click(`${scope} .menu-item`, item);
};

/** Steps that need a session open go to the newest one when the test did not just create it. */
async function openSession() {
  const newest = (await api.sessionsList())[0];
  if (document.querySelector(".session")) return;
  if (newest) await go(`#/session/${encodeURIComponent(newest.id)}`);
  await until(() => Boolean(document.querySelector(".session")), 5000);
}

const steps: Record<string, () => Promise<void>> = {
  /** 1. Start a real session through the open-folder handler (the native picker itself cannot be driven); it lands focused, streams its transcript and ends idle. */
  async session() {
    const startIn = (window as unknown as { cockpitStartSessionIn?: (cwd: string) => Promise<void> }).cockpitStartSessionIn;
    await startIn?.(env.VITE_COCKPIT_SELFTEST_DIR ?? "");
    const opened = await until(() => location.hash.startsWith("#/session/") && Boolean(document.querySelector(".composer-input")), 60_000);
    await sleep(300);
    await report("session started", { opened, hash: location.hash, state: state(), composerFocused: document.activeElement?.classList.contains("composer-input") ?? false, banner: texts(".banner-text") });
    send("reply with the single word ok");
    const running = await until(() => state() === "working", 30_000);
    const replied = await until(() => texts(".msg-assistant").length > 0, 120_000);
    const idle = await until(() => state() === "idle", 120_000);
    await report("session done", { running, replied, idle, state: state(), user: texts(".msg-user"), assistant: texts(".msg-assistant"), recent: texts(".recent-row").slice(0, 3) });
    press("Escape");
    (document.activeElement as HTMLElement | null)?.blur();
    // The palette offers the folder again as a one-click recent.
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "k", metaKey: true, bubbles: true }));
    await sleep(300);
    await report("palette", { newSession: texts(".palette-item").filter((t) => t.includes("ession")).slice(0, 6) });
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "k", metaKey: true, bubbles: true }));
  },

  /** 2. Ask for a file write; the permission lands in the inbox; Allow unblocks the agent. */
  async permission() {
    const session = location.hash;
    send("Use the Write tool to create a file named hello.txt in the current folder containing exactly: hi");
    const asked = await until(() => state() === "waiting" || texts(".nav-count").some((b) => b !== "" && b !== "0"), 120_000);
    await go("#/inbox");
    const listed = await until(() => texts(".inbox-list .row-meta").some((t) => t.startsWith("Permission")), 30_000);
    click(".inbox-list .row", "Permission");
    await sleep(300);
    await report("permission asked", { asked, listed, rows: texts(".inbox-list .row"), title: texts(".inbox-detail .detail-title"), tool: texts(".inbox-detail .code-head"), input: texts(".inbox-detail pre.code"), buttons: texts(".answer-row .btn") });
    click(".answer-row .btn", "Allow");
    const cleared = await until(() => !texts(".inbox-list .row-meta").some((t) => t.startsWith("Permission")), 10_000);
    await go(session);
    const idle = await until(() => state() === "idle" && texts(".tool-name").includes("Write"), 120_000);
    await report("permission allowed", { cleared, idle, state: state(), tools: texts(".tool-head"), lastAssistant: texts(".msg-assistant").slice(-1), banner: texts(".banner-text") });
  },

  /** 3. A terminal tab runs `echo`, the output streams back, and the PTY follows a resize of the panel. */
  async terminal() {
    await openSession();
    if (!document.querySelector(".side-panel .terminals")) press("t"); // opening the panel with no terminal starts one
    const shown = await until(() => Boolean(document.querySelector(".xterm canvas, .xterm-rows")), 10_000);
    await sleep(1500); // the shell prints its prompt
    const dir = env.VITE_COCKPIT_SELFTEST_DIR ?? null;
    const list = () => api.terminalsList(dir);
    const id = (await list()).slice(-1)[0]?.id ?? "";
    // The view draws with WebGL, so the screen is not in the DOM: a second subscription reads what the PTY sent
    // (the scrollback first, then live output), through the same attach call the view uses.
    let seen = "";
    const decoder = new TextDecoder();
    const detach = api.terminalAttach(id, (event) => event.type === "output" && (seen += decoder.decode(event.bytes, { stream: true })));
    const lines = () => seen.replace(/\x1b\[[0-9;?]*[a-zA-Z]/g, "").split(/\r?\n/).map((l) => l.trim()).filter(Boolean);
    await api.terminalWrite(id, "echo hi-$((40+2))\r"); // keystrokes go through the command xterm's onData calls
    const echoed = await until(() => lines().includes("hi-42"), 10_000);
    const before = (await list()).find((t) => t.id === id);
    await report("terminal echo", { shown, canvases: all(".xterm canvas").length, echoed, before, tail: lines().slice(-3) });
    // Resize the way a window resize does: the panel changes size, the fit addon recomputes, the PTY follows.
    const panel = document.querySelector<HTMLElement>(".term-host");
    if (panel) panel.style.width = "420px";
    await sleep(1200);
    await api.terminalWrite(id, "stty size\r");
    await sleep(1200);
    const after = (await list()).find((t) => t.id === id);
    await report("terminal resize", { after, sttySize: lines().slice(-2) });
    if (panel) panel.style.width = "";
    detach();
  },

  /**
   * 4. Learnings page. A one-rule change that `cockpit learn process` wrote (seeded, or made by the app's own
   * drain from a queued correction, hence the long wait) is listed as applied: open it for its diff, Undo takes it
   * back. A structural proposal waits: Apply writes it and it moves to the applied list.
   */
  async learning() {
    await go("#/learnings");
    const applied = () => texts(".learn-applied .learn-row .row-title");
    const waiting = () => texts(".learn-waiting .learn-row .row-title");
    const listed = await until(() => applied().length > 0, 100_000);
    const before = applied();
    click(".learn-applied .learn-row");
    await sleep(300);
    const target = document.querySelector<HTMLElement>(".learn-applied .lib-detail .lib-line span");
    await report("learning applied", { listed, heading: texts(".page-title"), applied: texts(".learn-applied .learn-row"), waiting: texts(".learn-waiting .learn-row"), target: target?.textContent, targetTooltip: target?.title, diff: texts(".learn-applied .diff-line").slice(0, 12) });
    const menuOpened = await menu(".learn-applied li", "Undo");
    const undone = await until(() => applied().length === before.length - 1, 30_000);
    await report("learning undone", { menuOpened, undone, applied: applied(), inbox: (await api.inboxList("open")).filter((i) => i.kind === "learning").length, banner: texts(".banner-text") });
    const proposed = waiting();
    click(".learn-waiting .learn-row");
    await sleep(300);
    const waitingDiff = texts(".learn-waiting .diff-line").slice(0, 12);
    const clicked = click(".learn-waiting .btn", "Apply");
    const moved = await until(() => waiting().length === proposed.length - 1 && applied().includes(proposed[0] ?? ""), 30_000);
    await report("learning structural applied", { proposed, buttons: [...new Set(texts(".learn-waiting .btn"))], waitingDiff, clicked, moved, waiting: waiting(), applied: applied(), banner: texts(".banner-text") });
  },

  /** 5a. Skills tab over real telemetry: the list, then the first skill opened on its runs. */
  async skills() {
    await go("#/skills");
    const loaded = await until(() => all(".skill-row").length > 0, 15_000);
    const rows = texts(".skill-row");
    all(".skill-row")[0]?.click();
    const opened = await until(() => all(".run-row").length > 0, 5000);
    await report("skills", { loaded, head: texts(".page-title"), rows: rows.slice(0, 8), rowCount: rows.length, opened, runs: texts(".run-row").slice(0, 4), unused: texts(".unused-row").slice(0, 5), banner: texts(".banner-text") });
  },

  /** 5b. Brag tab over real entries. */
  async brag() {
    await go("#/brag");
    const loaded = await until(() => all(".brag-row").length > 0, 15_000);
    all(".brag-row")[0]?.click();
    await sleep(300);
    await report("brag", { loaded, head: texts(".page-title"), count: all(".brag-row").length, titles: texts(".brag-title").slice(0, 8), meta: texts(".brag-meta").slice(0, 3), detail: texts(".lib-detail"), banner: texts(".banner-text") });
  },

  /** 6. Workflows tab lists the YAML files; a row opens on its runs, and "Run now" there on a shell-step workflow records a run. */
  async workflows() {
    await go("#/workflows");
    const loaded = await until(() => all(".workflow-row").length > 0, 15_000);
    const name = env.VITE_COCKPIT_SELFTEST_FLOW ?? "";
    await report("workflows listed", { loaded, names: texts(".workflow-row .row-title"), rows: texts(".workflow-row"), banner: texts(".banner-text") });
    all(".workflow-row").find((r) => r.querySelector(".row-title")?.textContent?.trim() === name)?.click();
    await until(() => Boolean(document.querySelector(`[aria-label="Run ${name} now"]`)), 3000);
    const ran = document.querySelector<HTMLElement>(`[aria-label="Run ${name} now"]`);
    ran?.click();
    await sleep(6000);
    await report("workflow run", { clicked: Boolean(ran), runs: await api.workflowRuns(name), shown: texts(".run-row").slice(0, 4), banner: texts(".banner-text") });
  },
};

Object.assign(steps, {
  /** Fork the open session from its button; the fork has its own row, names its parent, and shows the same transcript. */
  async fork() {
    await openSession();
    const parent = location.hash;
    await menu(".session-top", "Fork");
    const forked = await until(() => location.hash.includes("ession") && location.hash !== parent && Boolean(document.querySelector(".session")), 30_000);
    const shown = await until(() => texts(".msg-assistant").length > 0, 15_000);
    const row = await api.sessionsGet(decodeURIComponent(location.hash).split(/\/session\/|\/s:/).pop() ?? "");
    await report("fork", { forked, parent, fork: location.hash, shown, row, messages: texts(".msg").length, banner: texts(".banner-text") });
  },

  /** Make the open session a project, then exercise the canvas commands on it directly (the `project` step drives the canvas view). */
  async canvas() {
    await openSession();
    await menu(".session-top", "Make it a project");
    await until(() => Boolean(document.querySelector("[data-modal]")), 3000);
    click("[data-modal] .btn", "Create");
    const promoted = await until(() => location.hash.startsWith("#/item/"), 10_000);
    const itemId = decodeURIComponent(location.hash.replace("#/item/", ""));
    await sleep(500);
    const first = await api.canvasLoad(itemId);
    const note = await api.canvasAdd(itemId, "note", "check the retry path", 40, 400);
    await api.canvasSetText(note, "check the retry path first");
    await api.canvasPlace(note, 60, 420, 280, 120);
    const edge = await api.canvasConnect(first.nodes[0]!.id, note);
    const withNote = await api.canvasLoad(itemId);
    await api.canvasDisconnect(edge);
    await api.canvasRemove(note);
    const after = await api.canvasLoad(itemId);
    const brief = (c: typeof first) => ({ nodes: c.nodes.map((n) => `${n.kind}@${n.x},${n.y} ${n.w}x${n.h} ${n.text}`.trim()), edges: c.edges.map((e) => e.origin) });
    await report("canvas", { promoted, hash: location.hash, title: texts(".page-title"), workItems: (await api.workItemsList()).map((i) => `${i.source}:${i.title}`), first: brief(first), withNote: brief(withNote), after: brief(after), banner: texts(".banner-text") });
  },
});

const RESUME = "cockpit.selftest.resume";
const startIn = (cwd: string, workItemId?: string) => (window as unknown as { cockpitStartSessionIn?: (cwd: string, workItemId?: string) => Promise<void> }).cockpitStartSessionIn?.(cwd, workItemId);
const pointer = (el: Element, kind: string, x: number, y: number) => el.dispatchEvent(new PointerEvent(kind, { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0, pointerId: 1, isPrimary: true }));
const centre = (el: Element) => {
  const r = el.getBoundingClientRect();
  return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
};
/** A drag the way a pointer does it: down on `from`, a few moves across the canvas, up at the end point. */
async function drag(from: Element, to: { x: number; y: number }) {
  const canvas = document.querySelector(".canvas")!;
  const start = centre(from);
  pointer(from, "pointerdown", start.x, start.y);
  for (const t of [0.3, 0.7, 1]) {
    pointer(canvas, "pointermove", start.x + (to.x - start.x) * t, start.y + (to.y - start.y) * t);
    await sleep(60);
  }
  pointer(canvas, "pointerup", to.x, to.y);
  await sleep(500);
}
const boxes = () => all(".node").map((n) => `${n.className.replace("node ", "")}@${n.style.left},${n.style.top} ${(n.textContent ?? "").trim().replace(/\s+/g, " ").slice(0, 50)}`);
const tabs = () => texts(".tabstrip .tab");

Object.assign(steps, {
  /** The main path on a seeded project: board → project → dashboard → session tabs → a real prompt → canvas edits → page reload. */
  async project() {
    const itemId = env.VITE_COCKPIT_SELFTEST_ITEM ?? "";
    const dir = env.VITE_COCKPIT_SELFTEST_DIR ?? "";
    let item = (await api.workItemsList()).find((i) => i.id === itemId);
    for (let n = 0; n < 120 && !item; n++, await sleep(500)) item = (await api.workItemsList()).find((i) => i.id === itemId); // the run script seeds it after the app made the database
    await go("#/work");
    await until(() => texts(".card").some((t) => t.includes(item?.title ?? "\0")), 10_000);
    await until(() => all(".card").length > 0, 10_000);
    await report("board", { lanes: all(".lane").map((l) => ({ head: texts(`.lane-${l.className.split("lane-")[1]} .lane-head`)[0], cards: [...l.querySelectorAll(".card")].map((c) => c.textContent?.trim().replace(/\s+/g, " ")) })), recent: texts(".recent-row"), heading: texts("h1") });
    click(".card", item?.title ?? "");
    const opened = await until(() => location.hash.startsWith("#/item/") && Boolean(document.querySelector(".tabstrip")), 5000);
    await sleep(500);
    await report("project opened", { opened, hash: location.hash, heading: texts("h1"), tabs: tabs(), lists: texts(".dash-section .label"), waiting: texts(".dash-section .row").slice(0, 1), pr: texts(".dash-pr") });

    // "+" feeds the native folder picker; this is the handler the picker calls, with the folder.
    await startIn(dir, itemId);
    const first = await until(() => location.hash.includes("/s%3A") && Boolean(document.querySelector(".composer-input")), 60_000);
    const one = location.hash;
    send("reply with the single word ok");
    const replied = await until(() => texts(".msg-assistant").length > 0, 120_000);
    const idle = await until(() => state() === "idle", 120_000);
    await report("project session", { first, replied, idle, tabs: tabs(), user: texts(".msg-user"), assistant: texts(".msg-assistant") });
    await menu(".session-top", "Fork");
    const forked = await until(() => location.hash.includes("/s%3A") && location.hash !== one && texts(".msg-assistant").length > 0, 30_000);
    const two = location.hash;
    await startIn(dir, itemId);
    const third = await until(() => location.hash.includes("/s%3A") && location.hash !== one && location.hash !== two, 60_000);
    await sleep(800);
    await report("three sessions", { forked, third, tabs: tabs() });

    // The run script adds two artifact rows once the project has sessions (agents publish them through MCP).
    let artifacts = 0;
    for (let n = 0; n < 150 && artifacts < 2; n++, await sleep(200)) artifacts = (await api.artifactsList({ work_item_id: itemId })).length;
    all(".tabstrip .tab-close").forEach((b) => b.click());
    await sleep(300);
    click(".tabstrip .tab", "Dashboard");
    await until(() => all(".dash-artifact").length >= 2, 5000);
    await report("dashboard", { tabsAfterClosing: tabs(), lists: texts(".dash-section .label"), sessions: texts(".dash-session"), artifacts: texts(".dash-artifact"), pr: texts(".dash-pr"), waiting: texts(".dash-section:first-child .row") });
    for (const n of [0, 1]) {
      click(".tabstrip .tab", "Dashboard");
      await sleep(300);
      all(".dash-session")[n]?.click();
      await until(() => Boolean(document.querySelector(".session")), 5000);
    }
    await sleep(500);
    await report("two session tabs", { tabs: tabs(), hash: location.hash, stored: localStorage.getItem(`cockpit.tabs.${itemId}`) });

    click(".tabstrip .tab", "Canvas");
    await until(() => all(".node").length >= 6, 10_000);
    await sleep(1200);
    await report("canvas shown", { boxes: boxes(), lines: all(".canvas-edges .edge").length, previews: texts(".node-session .node-body, .node-artifact .node-body").map((t) => t.slice(0, 40)) });
    const box = document.querySelector<HTMLElement>(".node-session")!;
    const at = centre(box);
    await drag(box, { x: at.x - 90, y: at.y + 70 });
    document.querySelector<HTMLElement>('[aria-label="Add a note"]')?.click();
    await until(() => Boolean(document.querySelector(".node-edit")), 5000);
    const edit = document.querySelector<HTMLTextAreaElement>(".node-edit")!;
    edit.value = "check the retry path first";
    edit.blur();
    await until(() => texts(".node-note").some((t) => t.includes("retry path")), 5000);
    const linesBefore = all(".canvas-edges .edge").length;
    const note = document.querySelector<HTMLElement>(".node-note")!;
    await drag(note.querySelector(".node-handle")!, centre(document.querySelector(".node-artifact")!));
    const drawn = await until(() => all(".canvas-edges .edge").length === linesBefore + 1, 5000);
    const saved = await api.canvasLoad(itemId);
    const moved = saved.nodes.find((n) => n.id === box.dataset.node);
    await report("canvas edited", { drawn, boxes: boxes(), lines: all(".canvas-edges .edge").length, saved: { moved: moved && [moved.x, moved.y], notes: saved.nodes.filter((n) => n.kind === "note").map((n) => n.text), userLines: saved.edges.filter((e) => e.origin === "user").length } });
    // A real page reload: the steps after this one run from the reloaded page (see run()).
    sessionStorage.setItem(RESUME, JSON.stringify({ moved: box.dataset.node, left: document.querySelector<HTMLElement>(`[data-node="${box.dataset.node}"]`)?.style.left, top: document.querySelector<HTMLElement>(`[data-node="${box.dataset.node}"]`)?.style.top, lines: all(".canvas-edges .edge").length }));
    location.reload();
    await sleep(60_000);
  },

  /** Answer the seeded inbox question with its first option. */
  async question() {
    await go("#/inbox");
    const listed = await until(() => texts(".inbox-list .row-meta").some((t) => t.startsWith("Question")), 15_000);
    click(".inbox-list .row", "Question");
    await sleep(300);
    const shown = { title: texts(".inbox-detail .detail-title"), options: texts(".inbox-detail .option") };
    const before = (await api.inboxList("answered")).length;
    document.querySelector<HTMLElement>(".inbox-detail .option")?.click();
    const cleared = await until(() => !texts(".inbox-list .row-meta").some((t) => t.startsWith("Question")), 10_000);
    const answered = (await api.inboxList("answered")).filter((i) => i.kind === "question");
    await report("question answered", { listed, ...shown, cleared, answeredBefore: before, answer: answered.map((i) => i.answer), count: texts(".nav-count"), banner: texts(".banner-text") });
  },
});

const rowMenu = async (row: Element | undefined, item: string) => {
  row?.querySelector<HTMLElement>(".menu > .icon-btn")?.click();
  await sleep(150);
  const found = [...(row?.querySelectorAll<HTMLElement>(".menu-item") ?? [])].find((b) => b.textContent?.trim() === item);
  found?.click();
  await sleep(600);
  return Boolean(found);
};
const recentRow = (title: string) => all(".recent-row").find((r) => r.textContent?.includes(title));
const cards = () => texts(".card .card-title");

Object.assign(steps, {
  /** Archive and restore a loose session and a project, remove a row from Recent, and close project tabs. Uses the seeded rows. */
  async archive() {
    const itemId = env.VITE_COCKPIT_SELFTEST_ITEM ?? "";
    const project = (await api.workItemsList()).find((i) => i.id === itemId)?.title ?? "";
    await go("#/work");
    await until(() => cards().length > 0, 10_000);
    const before = { recent: texts(".recent-title"), cards: cards() };

    const archivedSession = await rowMenu(recentRow("Rebase onto main"), "Archive");
    const sessionGone = await until(() => !recentRow("Rebase onto main") && !cards().includes("Rebase onto main"), 5000);
    const removed = await rowMenu(recentRow("Bisect flaky upload test"), "Remove from recents");
    const hiddenOnly = await until(() => !recentRow("Bisect flaky upload test"), 5000) && cards().includes("Bisect flaky upload test");
    const archivedProject = await rowMenu(recentRow(project), "Archive");
    const projectGone = await until(() => !recentRow(project) && !cards().includes(project), 5000);
    await report("archived", { before, archivedSession, sessionGone, removed, hiddenOnly, hidden: Object.keys(await api.recentsHidden()), archivedProject, projectGone, recent: texts(".recent-title"), cards: cards(), sessionsListed: (await api.sessionsList()).length });

    await go("#/archived");
    await until(() => all(".archived-row").length >= 2, 5000);
    const listed = texts(".archived-row .row-title");
    for (const title of [project, "Rebase onto main"]) await rowMenu(all(".archived-row").find((r) => r.textContent?.includes(title)), "Restore");
    const emptied = await until(() => all(".archived-row").length === 0, 5000);
    await go("#/work");
    const back = await until(() => cards().includes(project) && cards().includes("Rebase onto main"), 5000);
    await report("restored", { heading: texts("h1"), listed, emptied, back, recent: texts(".recent-title"), stillHidden: !recentRow("Bisect flaky upload test"), banner: texts(".banner-text") });

    // Tabs: open two sessions of the project, close the current one, then the other.
    await go(`#/item/${encodeURIComponent(itemId)}`);
    await until(() => all(".dash-session").length >= 2, 10_000);
    for (const n of [0, 1]) {
      click(".tabstrip .tab", "Dashboard");
      await sleep(300);
      all(".dash-session")[n]?.click();
      await until(() => Boolean(document.querySelector(".session")), 5000);
    }
    await sleep(400);
    const open = { tabs: tabs(), hash: location.hash };
    document.querySelector<HTMLElement>('.tabstrip .tab[aria-selected="true"] .tab-close')?.click();
    await sleep(600);
    const one = { tabs: tabs(), hash: location.hash, stored: localStorage.getItem(`cockpit.tabs.${itemId}`) };
    document.querySelector<HTMLElement>(".tabstrip .tab-close")?.click();
    await sleep(600);
    await report("tabs closed", { open, afterClosingCurrent: one, afterClosingBoth: { tabs: tabs(), hash: location.hash, stored: localStorage.getItem(`cockpit.tabs.${itemId}`) } });
  },
});

async function run() {
  await until(() => Boolean(document.querySelector(".sidebar, .side-open")), 8000);
  await sleep(500);
  let names = (env.VITE_COCKPIT_SELFTEST ?? "").split(",").map((s) => s.trim());
  const resume = sessionStorage.getItem(RESUME);
  if (resume) {
    // The page was reloaded by the `project` step: what the canvas shows now came from the database.
    sessionStorage.removeItem(RESUME);
    const was = JSON.parse(resume) as { moved: string; left: string; top: string; lines: number };
    await until(() => all(".node").length >= 6, 10_000);
    await sleep(800);
    const box = document.querySelector<HTMLElement>(`[data-node="${was.moved}"]`);
    await report("canvas after reload", { hash: location.hash, tabs: tabs(), samePlace: box?.style.left === was.left && box?.style.top === was.top, place: [box?.style.left, box?.style.top], was: [was.left, was.top], note: texts(".node-note"), lines: all(".canvas-edges .edge").length, linesWas: was.lines });
    names = names.slice(names.indexOf("project") + 1);
  } else await report("start", await api.appInfo());
  for (const name of names) {
    const step = steps[name];
    if (!step) continue;
    try {
      await step();
    } catch (e) {
      await report(`${name} FAILED`, String(e));
    }
  }
  await report("end", {});
}

void run().catch((e) => report("FAILED", String(e)));
