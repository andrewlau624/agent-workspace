// DEV ONLY. Loaded by main.tsx when `VITE_COCKPIT_SELFTEST=<steps> bun tauri dev`; never in a build.
// Drives the real window through its own handlers (key events, clicks, typed input) and prints what
// the DOM shows, so the UI → Tauri → backend path can be checked from a terminal on a machine where
// the window cannot be screenshotted or scripted from outside.
// Reports go through the `dev_log` command, which prints `[selftest] SELFTEST …` lines to the `tauri dev` log.
//
//   VITE_COCKPIT_SELFTEST       comma-separated steps to run, in order: session,permission,terminal,learning,skills,brag,workflows,fork,canvas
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
const chip = () => texts(".view-head .chip")[0] ?? "";

/** Steps that need a session open go to the newest one when the test did not just create it. */
async function openSession() {
  if (location.hash.startsWith("#/session/")) return;
  const newest = (await api.sessionsList())[0];
  if (newest) await go(`#/session/${encodeURIComponent(newest.id)}`);
  await until(() => Boolean(document.querySelector(".tabbar")), 5000);
}

const steps: Record<string, () => Promise<void>> = {
  /** 1. Start a real session through the open-folder handler (the native picker itself cannot be driven); it lands focused, streams its transcript and ends idle. */
  async session() {
    const startIn = (window as unknown as { cockpitStartSessionIn?: (cwd: string) => Promise<void> }).cockpitStartSessionIn;
    await startIn?.(env.VITE_COCKPIT_SELFTEST_DIR ?? "");
    const opened = await until(() => location.hash.startsWith("#/session/") && Boolean(document.querySelector(".composer-input")), 60_000);
    await sleep(300);
    await report("session started", { opened, hash: location.hash, chip: chip(), composerFocused: document.activeElement?.classList.contains("composer-input") ?? false, place: texts(".meta-path"), banner: texts(".banner-text") });
    type(document.querySelector<HTMLTextAreaElement>(".composer-input"), "reply with the single word ok");
    await sleep(100);
    click(".composer .btn", "Send");
    const running = await until(() => chip() === "Running", 30_000);
    const replied = await until(() => texts(".msg-assistant").length > 0, 120_000);
    const idle = await until(() => chip() === "Idle", 120_000);
    await report("session done", { running, replied, idle, chip: chip(), user: texts(".msg-user"), assistant: texts(".msg-assistant"), strip: texts(".panel-strip") });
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
    type(document.querySelector<HTMLTextAreaElement>(".composer-input"), "Use the Write tool to create a file named hello.txt in the current folder containing exactly: hi");
    await sleep(100);
    click(".composer .btn", "Send");
    const asked = await until(() => chip() === "Needs you" || texts(".nav-row .badge").some((b) => b !== "" && b !== "0"), 120_000);
    await go("#/inbox");
    const listed = await until(() => texts(".split-list .row-sub").some((t) => t.startsWith("Permission")), 30_000);
    click(".split-list .row", "Permission");
    await sleep(300);
    await report("permission asked", { asked, listed, rows: texts(".split-list .row"), title: texts(".detail-title"), tool: texts(".code-head"), input: texts(".code-block pre"), buttons: texts(".answer-row .btn") });
    click(".answer-row .btn", "Allow");
    const cleared = await until(() => !texts(".split-list .row-sub").some((t) => t.startsWith("Permission")), 10_000);
    await go(session);
    const idle = await until(() => chip() === "Idle" && texts(".tool-name").includes("Write"), 120_000);
    await report("permission allowed", { cleared, idle, chip: chip(), tools: texts(".tool-head"), lastAssistant: texts(".msg-assistant").slice(-1), banner: texts(".banner-text") });
  },

  /** 3. A terminal tab runs `echo`, the output streams back, and the PTY follows a resize of the panel. */
  async terminal() {
    await openSession();
    press("2");
    await sleep(500);
    if (!document.querySelector(".xterm")) click(".terminals .btn");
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

  /** 4. A learn proposal made by the CLI shows in the Learnings lane; Approve writes the profile. */
  async learning() {
    await go("#/inbox");
    press("l");
    const listed = await until(() => all(".split-list .row").length > 0, 15_000);
    await sleep(300);
    await report("learning listed", { listed, lane: texts(".seg [aria-pressed='true'], .seg [aria-checked='true'], .seg .is-active"), rows: texts(".split-list .row"), title: texts(".detail-title"), target: texts(".code-head"), diff: texts(".diff-line").slice(0, 12), buttons: texts(".answer-row .btn") });
    click(".answer-row .btn", "Approve");
    const cleared = await until(() => all(".split-list .row").length === 0, 30_000);
    await report("learning approved", { cleared, rows: texts(".split-list .row"), empty: texts(".empty-title"), banner: texts(".banner-text") });
  },

  /** 5a. Skills tab over real telemetry. */
  async skills() {
    await go("#/skills");
    const loaded = await until(() => all(".table tbody tr").length > 0, 15_000);
    await report("skills", { loaded, head: texts(".view-head"), columns: texts(".table th"), rows: texts(".table tbody tr").slice(0, 8), rowCount: all(".table tbody tr").length, unused: texts(".rows-plain .row").slice(0, 5), banner: texts(".banner-text") });
  },

  /** 5b. Brag tab over real entries. */
  async brag() {
    await go("#/brag");
    const loaded = await until(() => all(".brag").length > 0, 15_000);
    await report("brag", { loaded, head: texts(".view-head"), count: all(".brag").length, titles: texts(".brag-title").slice(0, 8), meta: texts(".brag-meta").slice(0, 3), banner: texts(".banner-text") });
  },

  /** 6. Workflows tab lists the YAML files; "Run now" on a shell-step workflow records a run. */
  async workflows() {
    await go("#/workflows");
    const loaded = await until(() => all(".table tbody tr").length > 0, 15_000);
    const name = env.VITE_COCKPIT_SELFTEST_FLOW ?? "";
    await report("workflows listed", { loaded, names: texts(".cell-title"), rows: texts(".table tbody tr"), banner: texts(".banner-text") });
    find("tr", name)?.click();
    const ran = document.querySelector<HTMLElement>(`[aria-label="Run ${name} now"]`);
    ran?.click();
    await sleep(6000);
    await report("workflow run", { clicked: Boolean(ran), runs: await api.workflowRuns(name), shown: texts(".rows-plain .row").slice(0, 4), banner: texts(".banner-text") });
  },
};

Object.assign(steps, {
  /** Fork the open session from its button; the fork has its own row, names its parent, and shows the same transcript. */
  async fork() {
    await openSession();
    const parent = location.hash;
    click(".view-head .btn", "Fork");
    const forked = await until(() => location.hash.startsWith("#/session/") && location.hash !== parent, 30_000);
    const shown = await until(() => texts(".msg-assistant").length > 0, 15_000);
    const row = await api.sessionsGet(decodeURIComponent(location.hash.replace("#/session/", "")));
    await report("fork", { forked, parent, fork: location.hash, shown, title: texts(".view-title"), row, messages: texts(".panel-strip"), banner: texts(".banner-text") });
  },

  /** Promote the open session to a work item, then exercise the canvas commands on that item (no view uses them yet). */
  async canvas() {
    await openSession();
    click(".view-head .btn", "Promote");
    await until(() => Boolean(document.querySelector("[data-modal]")), 3000);
    click("[data-modal] .btn", "Promote");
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
    await report("canvas", { promoted, hash: location.hash, title: texts(".view-title"), workItems: (await api.workItemsList()).map((i) => `${i.source}:${i.title}`), first: brief(first), withNote: brief(withNote), after: brief(after), banner: texts(".banner-text") });
  },
});

async function run() {
  await until(() => Boolean(document.querySelector(".sidebar, .side, nav")), 8000);
  await sleep(500);
  await report("start", await api.appInfo());
  for (const name of (env.VITE_COCKPIT_SELFTEST ?? "").split(",").map((s) => s.trim())) {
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
