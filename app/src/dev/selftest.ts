// DEV ONLY. Loaded by main.tsx when `VITE_COCKPIT_SELFTEST=<steps> bun tauri dev`; never in a build.
// Drives the real window through its own handlers (key events, clicks, typed input) and prints what
// the DOM shows, so the UI → Tauri → backend path can be checked from a terminal on a machine where
// the window cannot be screenshotted or scripted from outside.
// Reports go through the `dev_log` command, which prints `[selftest] SELFTEST …` lines to the `tauri dev` log.
//
//   VITE_COCKPIT_SELFTEST       comma-separated steps to run, in order: session,permission,terminal,learning,skills,brag,workflows,fork,canvas,project,question
//   VITE_COCKPIT_SELFTEST_ITEM  id of the seeded work item the `project` step opens
//   Audit-round walks: chat, again (after a restart), walkb, walkc, walkd, walkf, model
//   VITE_COCKPIT_SELFTEST_REPO  a throwaway clone for walkc; VITE_COCKPIT_SELFTEST_TICKET text of the ticket to start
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
  /** The whole shell on the real backend: Home, a project with a folder, a session started from it, tabs, the panel, Work, the sidebar, a kept draft, an optimistic rename, then wiki, review and one recording. `SHOT <name>` lines pause so the window can be captured from outside. */
  async walk11() {
    const shot = async (name: string) => (await sleep(500), await report(`SHOT ${name}`, {}), await sleep(2600));
    const dir = env.VITE_COCKPIT_SELFTEST_DIR ?? "";
    localStorage.setItem("cockpit.default.model", "haiku");
    await go("#/home");
    await sleep(800);
    await report("11 home", { sections: all("[data-home]").map((e) => e.dataset.home), composer: Boolean(document.querySelector("[data-start] textarea")), rail: all(".rail [data-rail]").map((e) => e.dataset.rail) });
    await shot("r01-home");
    // Resume: a project of an earlier run that has a wiki and a session is walked again without new agent turns for them.
    const sessionsNow = await api.sessionsList();
    const resume = (await api.wikiList()).flatMap((w) => { const s = w.status === "ready" ? sessionsNow.find((x) => x.work_item_id === w.work_item_id) : undefined; return s ? [{ id: w.work_item_id, sid: s.id }] : []; })[0];
    let id = resume?.id ?? "";
    let created = Boolean(resume);
    if (!resume) {
      document.querySelector<HTMLElement>('.rail [aria-label="New project"]')?.click();
      await until(() => Boolean(document.querySelector("[data-new-project] input")), 3000);
      typeInto("[data-new-project] input", "Walk project");
      enter("[data-new-project] input");
      document.querySelector<HTMLInputElement>("[data-new-project] input")?.blur();
      // The project is on screen at once under a placeholder id; the real one follows.
      created = await until(() => location.hash.startsWith("#/item/") && !decodeURIComponent(location.hash).includes("/new:"), 10_000);
      id = decodeURIComponent(location.hash.split("/")[2] ?? "");
      await api.projectResourceAdd(id, "folder", dir);
    } else await go(`#/item/${encodeURIComponent(id)}`);
    await sleep(1500);
    await report("11 project", { created, id, tabs: all(".tabstrip [data-tab]").map((e) => e.dataset.tab), main: document.querySelector(".main")?.textContent?.replace(/\s+/g, " ").slice(0, 300) });
    await shot("r02-project-overview");
    let sid = resume?.sid ?? "";
    let opened = Boolean(resume);
    if (!resume) {
      const box = () => document.querySelector<HTMLTextAreaElement>("[data-project-composer] textarea");
      type(box(), "Reply with the single word ok");
      await sleep(200);
      (document.querySelector<HTMLElement>("[data-project-composer] .send") ?? document.querySelector<HTMLElement>("[data-project-composer] button[aria-label*='Send']"))?.click();
      opened = await until(() => /s(%3A|:)/.test(location.hash) && !decodeURIComponent(location.hash).includes("s:new:"), 60_000);
      sid = decodeURIComponent(location.hash.split("/")[3] ?? "").replace(/^s:/, "");
    } else await go(`#/item/${encodeURIComponent(id)}/s:${encodeURIComponent(sid)}`);
    const answered = await until(() => all(".kept[data-kept=shown] .msg-assistant").length > 0, 120_000);
    await sleep(1500);
    const session = await api.sessionsGet(sid);
    await report("11 session", { opened, answered, sid, cwd: session?.cwd, inFolder: session?.cwd === dir, model: session?.model, said: texts(".kept[data-kept=shown] .msg-assistant").map((t) => t.slice(0, 60)), tabs: all(".tabstrip [data-tab]").map((e) => e.dataset.tab), errors: texts(".send-error, .toast") });
    await shot("r03-session-tab");
    const K = ".kept[data-kept=shown] ";
    if (!document.querySelector(K + "[data-panel]")) document.querySelector<HTMLElement>(`${K}[data-top="panel"], .tabstrip-session [data-top="panel"]`)?.click();
    await sleep(600);
    const panelTabs = all(K + "[data-panel-tab]").map((e) => e.dataset.panelTab);
    document.querySelector<HTMLElement>(K + '[data-panel-tab="changes"]')?.click();
    await sleep(800);
    const changesText = document.querySelector(K + "[data-panel]")?.textContent?.replace(/\s+/g, " ").slice(0, 200);
    await shot("r04-panel-changes");
    document.querySelector<HTMLElement>(K + '[data-panel-tab="terminal"]')?.click();
    const term = await until(() => Boolean(document.querySelector(K + ".xterm")), 10_000);
    await sleep(1500);
    await report("11 panel", { panelTabs, changesText, term });
    await shot("r05-panel-terminal");
    // A draft and the scroll stay with the session across tabs; the transcript is not read again.
    type(document.querySelector<HTMLTextAreaElement>(K + "textarea"), "half a thought");
    const calls = () => ((window as unknown as { __calls?: string[] }).__calls ?? []).length;
    document.querySelector<HTMLElement>('.tabstrip [data-tab="dashboard"]')?.click();
    await sleep(600);
    const before = calls();
    document.querySelector<HTMLElement>(`.tabstrip [data-tab="s:${sid}"]`)?.click();
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    const atOnce = all(K + ".msg-assistant").length;
    await sleep(500);
    const newCalls = ((window as unknown as { __calls?: string[] }).__calls ?? []).slice(before);
    await report("11 switch", { draft: document.querySelector<HTMLTextAreaElement>(K + "textarea")?.value, messagesInTwoFrames: atOnce, panelKept: Boolean(document.querySelector(K + "[data-panel]")), readsOnReturn: newCalls.filter((c) => /sessionFollow|sessionMessages|sessionsGet/.test(c)) });
    type(document.querySelector<HTMLTextAreaElement>(K + "textarea"), "");
    // An optimistic rename: the backend is held 1.5 s, the sidebar shows the new name at once.
    localStorage.setItem("cockpit.dev.delay", "1500");
    const item = (await api.workItemsList()).find((i) => i.id === id);
    const app = (window as unknown as { cockpit: { app: () => { updateProject: (item: unknown, edit: { title: string }) => unknown } } }).cockpit.app();
    const t0 = performance.now();
    void app.updateProject(item, { title: "Walk project renamed" });
    const shown = await until(() => hasText('.side-lists [data-pane-row^="project:"]', "Walk project renamed"), 1200);
    await report("11 rename", { shownWithin1200msWhileBackendHeld1500: shown, ms: Math.round(performance.now() - t0) });
    localStorage.removeItem("cockpit.dev.delay");
    await sleep(1800);
    await go("#/work");
    await sleep(600);
    click(".main button", "Board");
    await sleep(600);
    await report("11 work board", { lanes: texts(".lane-head"), cards: texts(".card-title") });
    await shot("r06-work-board");
    click(".main button", "Table");
    await sleep(500);
    await report("11 work table", { groups: texts(".work-group .pane-label"), text: document.querySelector(".main")?.textContent?.replace(/\s+/g, " ").slice(0, 200) });
    await shot("r07-work-table");
    document.querySelector<HTMLElement>('[data-titlebar="toggle"]')?.click();
    await sleep(600);
    await report("11 collapsed", { railWidth: document.querySelector(".rail")?.getBoundingClientRect().width, open: document.querySelector<HTMLElement>(".rail")?.dataset.open });
    await shot("r08-sidebar-collapsed");
    document.querySelector<HTMLElement>('[data-titlebar="toggle"]')?.click();
    // Wiki: generated small and cheap, then read in the tab.
    await go(`#/item/${encodeURIComponent(id)}/wiki`);
    await sleep(800);
    if (!resume) {
      await report("11 wiki empty", { text: document.querySelector("[data-wiki]")?.textContent?.replace(/\s+/g, " ").slice(0, 160) });
      await shot("r09-wiki-empty");
    }
    // A project that already has its wiki (an earlier run of this walk) is read, not written again.
    const gen = resume ? Promise.resolve({ resumed: true }) : api.wikiGenerate({ work_item_id: id, max_pages: 3, model: "haiku", max_cost: 0.4 }).then((r) => ({ written: r.written, failed: r.failed, cost: r.cost_usd, status: r.state.status, error: r.state.error }), (e) => ({ rejected: String(e) }));
    await sleep(resume ? 200 : 4000);
    const progressSeen = texts("[data-wiki] .wiki-status");
    const wiki = await gen;
    await go("#/home");
    await go(`#/item/${encodeURIComponent(id)}/wiki`);
    await until(() => all("[data-wiki] .wiki-page-row").length > 0, 8000);
    await sleep(2500);
    await report("11 wiki", { wiki, progressSeen, rows: texts("[data-wiki] .wiki-page-row"), diagrams: all("[data-wiki] .wiki-main svg").length, status: texts("[data-wiki] .wiki-status"), meta: texts("[data-wiki] .wiki-meta"), artifacts: (await api.artifactsList({ work_item_id: id })).map((a) => `${a.kind}:${a.title}`) });
    await shot("r10-wiki");
    click("[data-wiki] button", "Place on canvas");
    await sleep(1200);
    const placed = texts(".toast");
    const ask = document.querySelector<HTMLInputElement>("[data-wiki] .wiki-ask input");
    type(ask, "What does this project do?");
    enter("[data-wiki] .wiki-ask input");
    const answeredWiki = await until(() => Boolean(document.querySelector("[data-wiki] .wiki-answer")), 120_000);
    await report("11 wiki ask", { placed, answeredWiki, answer: texts("[data-wiki] .wiki-answer").map((t) => t.slice(0, 200)), cites: texts("[data-wiki] .wiki-cites") });
    await shot("r11-wiki-answer");
    // Review of the branch's diff.
    const review = await api.reviewRun({ folder: dir, session_id: sid, work_item_id: id, model: "haiku", validator: "haiku", max_cost: 0.4 }).then(async (r) => ({ status: r.status, error: r.error, findings: r.finding_count, validated: r.validated_count, cost: r.cost_usd, list: (await api.reviewFindings(r.id)).map((f) => `${f.severity} ${f.file}:${f.line_start} ${f.title}${f.validated ? " ✓" : ""}`) }), (e) => ({ rejected: String(e) }));
    await report("11 review", review);
    // One recording, watched live in the session's Recording tab.
    await go(`#/item/${encodeURIComponent(id)}/s:${encodeURIComponent(sid)}`);
    await sleep(800);
    if (!document.querySelector(K + "[data-panel]")) document.querySelector<HTMLElement>(`${K}[data-top="panel"], .tabstrip-session [data-top="panel"]`)?.click();
    await sleep(400);
    document.querySelector<HTMLElement>(K + '[data-panel-tab="recording"]')?.click();
    await sleep(800);
    await shot("r12-recording-empty");
    const rec = await api.verifyStart({ work_item_id: id, session_id: sid, folder: dir, url: env.VITE_COCKPIT_SELFTEST_URL ?? null, plan: ["Open the page: a heading 'Counter' and a count of 0 are shown", "Click 'Add one': the count shows 1"], model: "haiku", max_cost: 0.5 }).then((r) => ({ id: r.id }), (e) => ({ rejected: String(e) }));
    const labels: string[] = [];
    let midShot = false;
    const ended = await until(() => {
      const l = document.querySelector(K + ".rec-state")?.textContent?.trim() ?? "";
      if (l && labels[labels.length - 1] !== l) labels.push(l);
      return /Passed|Failed|Stopped|Error/.test(l) && labels.length > 1;
    }, 240_000);
    if (!midShot) midShot = true;
    await sleep(2500);
    const run = "id" in rec ? await api.recordingGet(rec.id) : null;
    await report("11 recording", { rec, ended, labels, status: run?.status, error: run?.error, cost: run?.cost_usd, steps: run?.steps.map((s) => `${s.index} ${s.status} ${s.duration_ms}ms img=${Boolean(s.image)} ${s.note ?? ""}`.slice(0, 140)), segments: all(K + ".rec-segment").length, img: Boolean(document.querySelector(K + ".rec-shot img")), imgWidth: document.querySelector<HTMLImageElement>(K + ".rec-shot img")?.naturalWidth });
    await shot("r13-recording");
    document.querySelector<HTMLElement>(K + '[aria-label="Previous step"]')?.click();
    await sleep(1200);
    await shot("r14-recording-step1");
    await go(`#/item/${encodeURIComponent(id)}`);
    await sleep(1200);
    await report("11 overview after", { text: document.querySelector(".main")?.textContent?.replace(/\s+/g, " ").slice(0, 700) });
    await shot("r15-overview-after");
    await go("#/agents");
    await sleep(800);
    await shot("r16-agents");
    await go("#/settings/new");
    await sleep(600);
    await shot("r17-settings");
    await go("#/settings/connectors");
    await sleep(4000);
    await report("11 connectors", { rows: texts(".main .row") });
    await shot("r18-settings-connectors");
    await go("#/home");
    await sleep(1000);
    await shot("r19-home-after");
  },
  /** 1. Start a real session through the open-folder handler (the native picker itself cannot be driven); it lands focused, streams its transcript and ends idle. */
  async session() {
    // What the folder picker leads to: the message box of a chat in that folder; its first message creates the session.
    await go(`#/new/${encodeURIComponent(env.VITE_COCKPIT_SELFTEST_DIR ?? "")}`);
    await until(() => Boolean(document.querySelector(".composer-input")), 5000);
    send("reply with the single word ok");
    const opened = await until(() => location.hash.startsWith("#/session/") && Boolean(document.querySelector(".composer-input")), 60_000);
    await sleep(300);
    await report("session started", { opened, hash: location.hash, state: state(), composerFocused: document.activeElement?.classList.contains("composer-input") ?? false, errors: texts(".send-error, .toast") });
    const running = await until(() => state() === "working" || texts(".msg-assistant").length > 0, 30_000);
    const replied = await until(() => texts(".msg-assistant").length > 0, 120_000);
    const idle = await until(() => state() === "idle", 120_000);
    await report("session done", { running, replied, idle, state: state(), user: texts(".msg-user"), assistant: texts(".msg-assistant"), recent: texts(".pane-row").slice(0, 3) });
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
    const asked = await until(() => state() === "waiting" || Boolean(document.querySelector(".rail-dot[data-dot=needs]")), 120_000);
    await go("#/inbox");
    const listed = await until(() => all("[data-pane-row^=inbox]").length > 0, 30_000);
    await sleep(300);
    await report("permission asked", { asked, listed, rows: texts("[data-pane-row^=inbox]"), title: texts(".main .ask-title"), input: texts(".main pre.code"), buttons: texts(".main .ask .btn") });
    click(".main .ask .btn", "Allow");
    const cleared = await until(() => all("[data-pane-row^=inbox]").length === 0, 10_000);
    await go(session);
    const idle = await until(() => state() === "idle" && texts(".tool-name").includes("Write"), 120_000);
    await report("permission allowed", { cleared, idle, state: state(), tools: texts(".tool-head"), lastAssistant: texts(".msg-assistant").slice(-1), toasts: texts(".toast") });
  },

  /** 3. A terminal tab runs `echo`, the output streams back, and the PTY follows a resize of the panel. */
  async terminal() {
    await openSession();
    if (!document.querySelector('.panel[data-tab="terminal"]')) press("t"); // opening the panel with no terminal starts one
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
    await report("learning undone", { menuOpened, undone, applied: applied(), inbox: (await api.inboxList("open")).filter((i) => i.kind === "learning").length, toasts: texts(".toast") });
    const proposed = waiting();
    click(".learn-waiting .learn-row");
    await sleep(300);
    const waitingDiff = texts(".learn-waiting .diff-line").slice(0, 12);
    const clicked = click(".learn-waiting .btn", "Apply");
    const moved = await until(() => waiting().length === proposed.length - 1 && applied().includes(proposed[0] ?? ""), 30_000);
    await report("learning structural applied", { proposed, buttons: [...new Set(texts(".learn-waiting .btn"))], waitingDiff, clicked, moved, waiting: waiting(), applied: applied(), toasts: texts(".toast") });
  },

  /** 5a. Skills tab over real telemetry: the list, then the first skill opened on its runs. */
  async skills() {
    await go("#/skills");
    const loaded = await until(() => all(".skill-row").length > 0, 15_000);
    const rows = texts(".skill-row");
    all(".skill-row")[0]?.click();
    const opened = await until(() => all(".run-row").length > 0, 5000);
    await report("skills", { loaded, head: texts(".page-title"), rows: rows.slice(0, 8), rowCount: rows.length, opened, runs: texts(".run-row").slice(0, 4), unused: texts(".unused-row").slice(0, 5), toasts: texts(".toast") });
  },

  /** 5b. Brag tab over real entries. */
  async brag() {
    await go("#/brag");
    const loaded = await until(() => all(".brag-row").length > 0, 15_000);
    all(".brag-row")[0]?.click();
    await sleep(300);
    await report("brag", { loaded, head: texts(".page-title"), count: all(".brag-row").length, titles: texts(".brag-title").slice(0, 8), meta: texts(".brag-meta").slice(0, 3), detail: texts(".lib-detail"), toasts: texts(".toast") });
  },

  /** 6. Workflows tab lists the YAML files; a row opens on its runs, and "Run now" there on a shell-step workflow records a run. */
  async workflows() {
    await go("#/workflows");
    const rowSel = '[data-pane-row^="automation:"]';
    const loaded = await until(() => all(rowSel).length > 0, 15_000);
    const name = env.VITE_COCKPIT_SELFTEST_FLOW ?? "";
    await report("workflows listed", { loaded, names: all(rowSel).map((r) => r.getAttribute("data-pane-row")?.slice("automation:".length) ?? ""), rows: texts(`${rowSel} .pane-row-title`), toasts: texts(".toast") });
    document.querySelector<HTMLElement>(`[data-pane-row="automation:${name}"]`)?.click();
    const runNow = '.main [aria-label^="Run "][aria-label$=" now"]';
    await until(() => Boolean(document.querySelector(runNow)), 3000);
    const ran = document.querySelector<HTMLElement>(runNow);
    ran?.click();
    await sleep(6000);
    await report("workflow run", { clicked: Boolean(ran), runs: await api.workflowRuns(name), shown: texts(".run-row").slice(0, 4), toasts: texts(".toast") });
  },
};

Object.assign(steps, {
  /** Fork the open session from its button; the fork has its own row, names its parent, and shows the same transcript. */
  async fork() {
    await openSession();
    const parent = location.hash;
    await menu(".crumb", "Fork");
    const forked = await until(() => location.hash.includes("ession") && location.hash !== parent && Boolean(document.querySelector(".session")), 30_000);
    const shown = await until(() => texts(".msg-assistant").length > 0, 15_000);
    const row = await api.sessionsGet(decodeURIComponent(location.hash).split(/\/session\/|\/s:/).pop() ?? "");
    await report("fork", { forked, parent, fork: location.hash, shown, row, messages: texts(".msg").length, toasts: texts(".toast") });
  },

  /** Make the open session a project, then exercise the canvas commands on it directly (the `project` step drives the canvas view). */
  async canvas() {
    await openSession();
    await menu(".crumb", "Make it a project");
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
    await report("canvas", { promoted, hash: location.hash, title: texts(".page-title"), workItems: (await api.workItemsList()).map((i) => `${i.source}:${i.title}`), first: brief(first), withNote: brief(withNote), after: brief(after), toasts: texts(".toast") });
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
    await report("board", { lanes: all(".lane").map((l) => ({ head: l.querySelector(".lane-head")?.textContent?.trim(), cards: [...l.querySelectorAll(".card")].map((c) => c.textContent?.trim().replace(/\s+/g, " ")) })), recent: texts(".pane-row"), heading: texts("h1") });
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
    await menu(".crumb", "Fork");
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
    click(".tabstrip [data-tab=dashboard]");
    await until(() => all(".dash-artifact").length >= 2, 5000);
    await report("dashboard", { tabsAfterClosing: tabs(), lists: texts(".dash-section .label"), sessions: texts(".dash-session"), artifacts: texts(".dash-artifact"), pr: texts(".dash-pr"), waiting: texts(".dash-section:first-child .row") });
    for (const n of [0, 1]) {
      click(".tabstrip [data-tab=dashboard]");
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
    const listed = await until(() => texts("[data-pane-row^=inbox]-meta").some((t) => t.startsWith("Question")), 15_000);
    click("[data-pane-row^=inbox]", "Question");
    await sleep(300);
    const shown = { title: texts(".main .ask-title"), options: texts(".main .ask-option") };
    const before = (await api.inboxList("answered")).length;
    document.querySelector<HTMLElement>(".main .ask-option")?.click();
    const cleared = await until(() => !texts("[data-pane-row^=inbox]-meta").some((t) => t.startsWith("Question")), 10_000);
    const answered = (await api.inboxList("answered")).filter((i) => i.kind === "question");
    await report("question answered", { listed, ...shown, cleared, answeredBefore: before, answer: answered.map((i) => i.answer), dot: Boolean(document.querySelector(".rail-dot[data-dot=needs]")), toasts: texts(".toast") });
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
const recentRow = (title: string) => all(".pane-row").find((r) => r.textContent?.includes(title));
const cards = () => texts(".card .card-title");

Object.assign(steps, {
  /** Archive and restore a loose session and a project, remove a row from Recent, and close project tabs. Uses the seeded rows. */
  async archive() {
    const itemId = env.VITE_COCKPIT_SELFTEST_ITEM ?? "";
    const project = (await api.workItemsList()).find((i) => i.id === itemId)?.title ?? "";
    await go("#/work");
    await until(() => cards().length > 0, 10_000);
    const before = { recent: texts(".pane-row-title"), cards: cards() };

    const archivedSession = await rowMenu(recentRow("Rebase onto main"), "Archive");
    const sessionGone = await until(() => !recentRow("Rebase onto main") && !cards().includes("Rebase onto main"), 5000);
    const removed = await rowMenu(recentRow("Bisect flaky upload test"), "Remove from recents");
    const hiddenOnly = await until(() => !recentRow("Bisect flaky upload test"), 5000) && cards().includes("Bisect flaky upload test");
    const archivedProject = await rowMenu(recentRow(project), "Archive");
    const projectGone = await until(() => !recentRow(project) && !cards().includes(project), 5000);
    await report("archived", { before, archivedSession, sessionGone, removed, hiddenOnly, hidden: Object.keys(await api.recentsHidden()), archivedProject, projectGone, recent: texts(".pane-row-title"), cards: cards(), sessionsListed: (await api.sessionsList()).length });

    await go("#/archived");
    await until(() => all(".archived-row").length >= 2, 5000);
    const listed = texts(".archived-row .row-title");
    for (const title of [project, "Rebase onto main"]) await rowMenu(all(".archived-row").find((r) => r.textContent?.includes(title)), "Restore");
    const emptied = await until(() => all(".archived-row").length === 0, 5000);
    await go("#/work");
    const back = await until(() => cards().includes(project) && cards().includes("Rebase onto main"), 5000);
    await report("restored", { heading: texts("h1"), listed, emptied, back, recent: texts(".pane-row-title"), stillHidden: !recentRow("Bisect flaky upload test"), toasts: texts(".toast") });

    // Tabs: open two sessions of the project, close the current one, then the other.
    await go(`#/item/${encodeURIComponent(itemId)}`);
    await until(() => all(".dash-session").length >= 2, 10_000);
    for (const n of [0, 1]) {
      click(".tabstrip [data-tab=dashboard]");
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

// ───────── audit-round walks: the daily paths, end to end, in the real window ─────────
const hasText = (sel: string, text: string) => texts(sel).some((t) => t.includes(text));
const key = (k: string, init: KeyboardEventInit = {}) => (document.activeElement ?? document.body).dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...init }));
const typeInto = (sel: string, value: string) => type(document.querySelector<HTMLInputElement | HTMLTextAreaElement>(sel), value);
const enter = (sel: string) => document.querySelector<HTMLElement>(sel)?.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
const sessionIdOfHash = () => decodeURIComponent(location.hash.match(/(?:session\/|s%3A|s:)([^/]+)$/)?.[1] ?? "");
const replied = (n: number, ms = 180_000) => until(() => texts(".msg-assistant").length >= n && state() !== "working", ms);
const WRITE = "Use the Write tool to create a file named hello.txt in the current folder containing exactly: hi";

Object.assign(steps, {
  /** (a) first half: a quick chat gets an answer. */
  async chat() {
    await go("#/new");
    await until(() => Boolean(document.querySelector(".composer-input")), 5000);
    send("reply with the single word ok");
    const opened = await until(() => /#\/session\//.test(location.hash), 60_000);
    const ok = await replied(1);
    await report("chat", { opened, ok, id: sessionIdOfHash(), assistant: texts(".msg-assistant"), errors: texts(".send-error, .toast"), sessions: (await api.sessionsList()).length, recent: texts(".pane-row-title") });
  },
  /** (a) second half, after quitting and reopening: the same session takes the next message; still one row. */
  async again() {
    const before = await api.sessionsList();
    const first = [...before].sort((a, b) => a.started_at.localeCompare(b.started_at))[0];
    await go(`#/session/${encodeURIComponent(first?.id ?? "")}`);
    await until(() => texts(".msg-assistant").length >= 1, 20_000);
    const had = texts(".msg-assistant").length;
    send("reply with the single word again");
    const ok = await replied(had + 1);
    const after = await api.sessionsList();
    await report("again", { ok, sameId: sessionIdOfHash() === first?.id, hash: location.hash, sessionsBefore: before.length, sessionsAfter: after.length, forkButton: hasText("button", "Fork"), composer: all(".composer-input").length, assistant: texts(".msg-assistant"), recent: texts(".pane-row-title"), errors: texts(".send-error, .toast") });
  },
  /** (b) New project → folder → new session opens in it → rename both → note → search finds the note's body. */
  async walkb() {
    await go("#/work");
    document.querySelector<HTMLElement>('.rail [aria-label="New project"]')?.click();
    await sleep(200);
    await until(() => Boolean(document.querySelector("[data-new-project] input")), 3000);
    typeInto("[data-new-project] input", "Walk project");
    document.querySelector<HTMLInputElement>("[data-new-project] input")?.blur();
    const created = await until(() => location.hash.startsWith("#/item/"), 10_000);
    const id = decodeURIComponent(location.hash.split("/")[2] ?? "");
    await report("b project created", { created, hash: location.hash, title: texts(".page-title") });
    // The native picker cannot be driven: this is the call it feeds.
    await api.projectResourceAdd(id, "folder", env.VITE_COCKPIT_SELFTEST_DIR ?? "");
    await until(() => all(".dash-section .row").length > 0, 5000);
    click(".quiet-add", "New session");
    await until(() => Boolean(document.querySelector(".composer-input")), 5000);
    const chooser = all(".quiet-pick").length;
    send("reply with the single word ok");
    const opened = await until(() => /s(%3A|:)/.test(location.hash), 60_000);
    const ok = await replied(1);
    const sid = sessionIdOfHash();
    const session = await api.sessionsGet(sid);
    await report("b session", { opened, ok, chooser, cwd: session?.cwd, inFolder: session?.cwd === env.VITE_COCKPIT_SELFTEST_DIR, project: session?.work_item_id === id, errors: texts(".send-error, .toast") });
    click(".tabstrip [data-tab=dashboard]");
    await sleep(400);
    document.querySelector<HTMLElement>(".page-title.inline-edit, .page-title .inline-edit, h1.inline-edit")?.click();
    await sleep(200);
    typeInto(".dash-head input, .page-head input", "Walk project renamed");
    document.querySelector<HTMLInputElement>(".dash-head input, .page-head input")?.blur();
    const renamed = await until(() => hasText(".page-title", "renamed") && hasText(".pane-row-title", "Walk project renamed"), 5000);
    const row = all(".dash-session")[0];
    row?.querySelector<HTMLElement>(".menu > .icon-btn")?.click();
    await sleep(200);
    click(".menu-item", "Rename");
    await sleep(200);
    typeInto(".dash-session input", "Named session");
    enter(".dash-session input");
    document.querySelector<HTMLInputElement>(".dash-session input")?.blur();
    const sessionRenamed = await until(() => hasText(".dash-session .row-title", "Named session"), 5000);
    await report("b renamed", { renamed, sessionRenamed, title: texts(".page-title"), sessions: texts(".dash-session .row-title"), tabs: texts(".tabstrip .tab"), toasts: texts(".toast") });
    click(".quiet-add", "New note");
    await until(() => Boolean(document.querySelector(".note-edit")), 3000);
    typeInto(".note-edit-title", "Walk note");
    typeInto(".note-edit-text", "The zanzibar marker lives in this body.");
    click(".note-edit .btn", "Save");
    const noteOpen = await until(() => /a(%3A|:)/.test(location.hash) || hasText(".dash-artifact", "Walk note"), 5000);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "k", metaKey: true, bubbles: true }));
    await until(() => Boolean(document.querySelector(".palette input")), 2000);
    typeInto(".palette input", "zanzibar");
    const found = await until(() => hasText(".palette-item", "Walk note"), 5000);
    const results = texts(".palette-item, .palette-group");
    find(".palette-item", "Walk note")?.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    await sleep(600);
    await report("b note and search", { noteOpen, found, results, hash: location.hash, note: texts(".note-title, .artifact").map((t) => t.slice(0, 80)), toasts: texts(".toast") });
  },
  /** (c) Add a repository → sync → the ticket waits in "To pick up" → Start → worktree and a session explaining it → PR status and feed. */
  async walkc() {
    await go("#/settings");
    const added = await api.repoAdd(env.VITE_COCKPIT_SELFTEST_REPO ?? "").then((r) => r.repo, (e) => `FAILED ${String(e)}`);
    const sync = await api.githubSync().then((r) => r, (e) => ({ failed: String(e) }));
    await sleep(800);
    await report("c repo", { added, sync, rows: texts(".page .row"), status: await api.githubStatus() });
    await go("#/work");
    const lane = await until(() => all('[data-lane="pickup"] .card').length > 0, 20_000);
    const cards = texts('[data-lane="pickup"] .card-title');
    await report("c pick up", { lane, cards, lanes: texts(".lane-pill") });
    const want = env.VITE_COCKPIT_SELFTEST_TICKET ?? "";
    const card = all('[data-lane="pickup"] .card').find((c) => c.textContent?.includes(want)) ?? all('[data-lane="pickup"] .card')[0];
    const title = card?.querySelector(".card-title")?.textContent;
    card?.querySelector<HTMLElement>(".btn")?.click();
    const landed = await until(() => /s(%3A|:)/.test(location.hash), 180_000);
    const itemId = decodeURIComponent(location.hash.split("/")[2] ?? "");
    const sid = sessionIdOfHash();
    const explained = await replied(1, 400_000);
    const session = await api.sessionsGet(sid);
    const spaces = (await api.workspacesList()).filter((w) => w.work_item_id === itemId);
    await report("c started", { title, landed, hash: location.hash, explained, user: texts(".msg-user").map((t) => t.slice(0, 120)), assistant: texts(".msg-assistant").map((t) => t.slice(0, 300)), cwd: session?.cwd, branch: session?.branch, worktrees: spaces.map((w) => [w.kind, w.path, w.branch]), errors: texts(".send-error, .toast, .turn-failed") });
    click(".tabstrip [data-tab=dashboard]");
    await sleep(1500);
    await report("c dashboard", { sections: texts(".dash-section .label"), rows: texts(".dash-section .row").map((t) => t.slice(0, 140)), resources: await api.projectResources(itemId), activity: (await api.projectActivity(itemId)).slice(0, 5).map((a) => [a.kind, a.author, a.occurred_at]) });
  },
  /** (c) after a restart: the started ticket's session shows what it was asked and what it waits for (nothing is answered here); the dashboard shows the pull request. */
  async walkc2() {
    const item = (await api.workItemsList()).find((i) => i.source === "github" && i.kind === "pr");
    const session = (await api.sessionsList()).find((s) => s.work_item_id === item?.id);
    await go(`#/item/${encodeURIComponent(item?.id ?? "")}/${encodeURIComponent(`s:${session?.id}`)}`);
    await until(() => texts(".msg-user").length > 0, 15_000);
    await sleep(1000);
    await report("c session", { user: texts(".msg-user").map((t) => t.slice(0, 200)), tab: texts('.tabstrip .tab[aria-selected="true"]'), state: state(), asks: texts(".session .ask-title"), evidence: texts(".session .ask pre").map((t) => t.slice(0, 200)), tools: texts(".tool-head").map((t) => t.slice(0, 80)) });
    click(".tabstrip [data-tab=dashboard]");
    await sleep(3000);
    await report("c dashboard", { sections: texts(".dash-section .label, .dash-section h2"), rows: texts(".dash-section li").map((t) => t.slice(0, 140)), quiet: texts(".dash-desc, .dash-section .row-meta"), errors: texts(".load-error, .inline-error") });
  },
  /** (d) A permission asked in a project is answered from the dashboard's card; the session goes on. */
  async walkd() {
    const item = await api.projectCreate({ title: "Permission walk", folder: env.VITE_COCKPIT_SELFTEST_DIR ?? null });
    await go(`#/item/${encodeURIComponent(item.id)}/new`);
    await until(() => Boolean(document.querySelector(".composer-input")), 5000);
    send(WRITE);
    await until(() => /s(%3A|:)/.test(location.hash), 60_000);
    const sid = sessionIdOfHash();
    const asked = await until(() => all(".session .ask").length > 0, 180_000);
    click(".tabstrip [data-tab=dashboard]");
    const card = await until(() => all(".dash .ask").length > 0, 5000);
    const shown = { title: texts(".dash .ask-title"), evidence: texts(".dash .ask pre").map((t) => t.slice(0, 160)), buttons: texts(".dash .ask .btn") };
    click(".dash .ask .btn", "Allow");
    const cleared = await until(() => all(".dash .ask").length === 0, 10_000);
    let final = await api.sessionsGet(sid);
    for (let n = 0; n < 240 && final && (final.state === "working" || final.state === "waiting"); n++) (await sleep(500), (final = await api.sessionsGet(sid)));
    await go(`#/item/${encodeURIComponent(item.id)}/${encodeURIComponent(`s:${sid}`)}`);
    await sleep(1500);
    await report("d permission", { asked, card, shown, cleared, state: final?.state, tools: texts(".tool-head").map((t) => t.slice(0, 80)), lastAssistant: texts(".msg-assistant").slice(-1), toasts: texts(".toast") });
  },
  /** (f) Typing in a session is only ever typing; a command that fails says so and keeps what was typed. */
  async walkf() {
    await openSession();
    await until(() => Boolean(document.querySelector(".composer-input")), 5000);
    const hash = location.hash;
    const box = () => document.querySelector<HTMLTextAreaElement>(".composer-input");
    (document.activeElement as HTMLElement | null)?.blur();
    const sessions = (await api.sessionsList()).length;
    const inbox = (await api.inboxList("open")).length;
    for (const k of ["e", "j", "k", "a", "d", "x", "t", "g", "i", "?", "1"]) (key(k), await sleep(40));
    await sleep(300);
    const afterBlur = { draft: box()?.value, focused: document.activeElement === box(), hash: location.hash === hash, modal: all("[data-modal]").length, panel: all(".side-panel").length };
    box()?.focus();
    for (const k of ["g", "a", "e", "?"]) (key(k), await sleep(40));
    await sleep(300);
    const afterFocus = { hash: location.hash === hash, modal: all("[data-modal]").length, sessions: (await api.sessionsList()).length === sessions, inbox: (await api.inboxList("open")).length === inbox };
    // A failing command, forced: the send is refused once.
    const real = api.sessionSend;
    (api as { sessionSend: typeof api.sessionSend }).sessionSend = () => Promise.reject(new Error("sidecar: connection refused at /Users/x/.cockpit/sock"));
    send("this draft must survive");
    const shown = await until(() => all(".send-error").length > 0, 5000);
    const failed = { shown, message: texts(".send-error"), draft: box()?.value, bubbles: texts(".msg-user").filter((t) => t.includes("must survive")).length };
    (api as { sessionSend: typeof api.sessionSend }).sessionSend = real;
    type(box(), "");
    await report("f keys and errors", { afterBlur, afterFocus, failed });
  },
  /** Permission modes: offered before the first message, ⇧Tab steps, every mode set on a live session, and what Auto, Plan and Bypass do with a write. */
  async modes() {
    await go("#/new");
    await until(() => Boolean(document.querySelector(".composer-input")), 5000);
    const trigger = () => texts(".tag-menu[data-mode] .menu-trigger");
    const pickMode = async (label: string) => {
      document.querySelector<HTMLElement>(".tag-menu[data-mode] .menu-trigger")?.click();
      await sleep(200);
      const ok = all(".tag-menu[data-mode] .menu-item").find((e) => e.textContent?.trim() === label);
      ok?.click();
      await sleep(300);
      // Bypass asks once.
      click(".toast button", "Turn on");
      await sleep(1500);
      return Boolean(ok);
    };
    document.querySelector<HTMLElement>(".tag-menu[data-mode] .menu-trigger")?.click();
    await sleep(200);
    const offered = texts(".tag-menu[data-mode] .menu-item");
    document.querySelector<HTMLElement>(".tag-menu[data-mode] .menu-trigger")?.click();
    const draft = { trigger: trigger(), offered };
    send("reply with the single word ok");
    await until(() => /#\/session\//.test(location.hash), 60_000);
    await replied(1);
    const sid = sessionIdOfHash();
    const box = document.querySelector<HTMLTextAreaElement>(".composer-input");
    box?.focus();
    box?.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", shiftKey: true, bubbles: true, cancelable: true }));
    await sleep(1500);
    const afterShiftTab = trigger();
    const raw: Record<string, unknown> = {};
    for (const m of ["default", "accept_edits", "plan", "dont_ask", "auto", "bypass_permissions", "default"] as const) raw[`${m}${m in raw ? " (back)" : ""}`] = await api.sessionSetPermissionMode(sid, m).then((c) => c, (e) => `FAILED ${String(e)}`);
    await report("modes set", { draft, started: (await api.sessionInspect(sid)).mode_changes, afterShiftTab, raw });
    const turn = async (label: string, file: string) => {
      const picked = await pickMode(label);
      const shown = trigger();
      const tint = document.querySelector<HTMLElement>(".tag-menu[data-mode]")?.dataset.mode;
      send(WRITE.replace("hello.txt", file));
      await until(() => state() === "working", 10_000);
      await until(() => state() !== "working" || all(".session .ask").length > 0, 240_000);
      await sleep(1500);
      const asks = texts(".session .ask-title");
      const inspection = await api.sessionInspect(sid);
      const out = { picked, shown, tint, asks, state: state(), mode: inspection.permission_mode, chosen: inspection.chosen_permission_mode, tools: texts(".tool-head").slice(-3).map((t) => t.slice(0, 70)), last: texts(".msg-assistant").slice(-1).map((t) => t.slice(0, 160)), toasts: texts(".toast") };
      // Anything left waiting is refused so the next mode starts from rest.
      if (asks.length) (click(".session .ask .btn", "Deny"), await until(() => state() !== "working" && all(".session .ask").length === 0, 120_000));
      return out;
    };
    const auto = await turn("Auto", "auto.txt");
    await report("modes auto", auto);
    const plan = await turn("Plan", "plan.txt");
    await report("modes plan", plan);
    const bypass = await turn("Bypass permissions", "bypass.txt");
    const end = await api.sessionInspect(sid);
    document.querySelector<HTMLElement>('[aria-label="Inspector"]')?.click();
    await sleep(600);
    click(".insp-head", "Permission mode");
    await sleep(300);
    await report("modes bypass", { ...bypass, cwd: (await api.sessionsGet(sid))?.cwd, changes: end.mode_changes.map((c) => c.mode), inspector: texts(".insp-head").slice(0, 2), lines: texts(".insp-line").slice(0, 6) });
  },
  /** (13) The model is changed on a real session, the next turn runs on it, and the inspector's numbers are the transcript's. */
  async model() {
    await openSession();
    // The session on screen's tags: in the tab strip inside a project, in the breadcrumb for a chat.
    const tags = ".tabstrip-session .crumb-tags, .kept[data-kept=shown] .crumb .crumb-tags";
    const trigger = tags.split(", ").map((t) => `${t} .menu-trigger`).join(", ");
    await until(() => Boolean(document.querySelector(trigger)), 15_000);
    const sid = sessionIdOfHash();
    const before = await api.sessionInspect(sid);
    const was = texts(trigger);
    document.querySelector<HTMLElement>(trigger)?.click();
    await sleep(300);
    const items = tags.split(", ").map((t) => `${t} .menu-item`).join(", ");
    const offered = texts(items);
    const picked = click(items, "Haiku");
    await sleep(800);
    const had = texts(".msg-assistant").length;
    send("reply with the single word model");
    const ok = await replied(had + 1);
    await sleep(2500);
    const after = await api.sessionInspect(sid);
    const last = after.usage.turns[after.usage.turns.length - 1];
    document.querySelector<HTMLElement>('[aria-label="Inspector"]')?.click();
    await sleep(600);
    for (const h of all(".insp-head")) if (h.getAttribute("aria-expanded") === "false") h.click();
    await sleep(400);
    const messages = await api.transcriptMessages(sid);
    const calls = messages.flatMap((m) => m.blocks).filter((b) => b.type === "tool_call").length;
    await report("model", { was, offered, picked, ok, now: texts(trigger),
 chosen: after.chosen_model, modelBefore: before.model, modelAfter: after.model, lastTurnModel: last?.model, turnsInspector: after.usage.turns.length, userMessages: texts(".msg-user").length, userTexts: texts(".msg-user").map((t) => t.slice(0, 40)), turnModels: after.usage.turns.map((t) => t.model), panel: texts(".side-panel-title"), inspectorButtons: all('[aria-label="Inspector"]').map((e) => e.tagName + "." + e.className), toolsInspector: after.tools.total_calls, toolCallsTranscript: calls, context: [after.context.used_tokens, after.context.window_tokens], meter: document.querySelector(".meter")?.getAttribute("aria-label"), heads: texts(".insp-head"), lines: texts(".insp-line").slice(0, 40), toasts: texts(".toast") });
  },
});

async function run() {
  await until(() => Boolean(document.querySelector(".rail")), 8000);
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
