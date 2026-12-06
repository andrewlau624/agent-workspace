// DEV ONLY. Loaded by main.tsx when `VITE_COCKPIT_SELFTEST=1 bun tauri dev`; never in a build.
// Drives the real window through its own handlers (key events, clicks) and prints what the
// DOM shows, so the UI → Tauri → SQLite path can be checked from a terminal on a machine
// where the window cannot be screenshotted or scripted from outside.
// Reports go through the `notify` stub, which prints them to the `tauri dev` log.
import { api } from "../api";

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const texts = (sel: string) => [...document.querySelectorAll(sel)].map((e) => e.textContent?.trim() ?? "");
const report = (step: string, data: unknown) => api.notify({ item_id: null, title: `SELFTEST ${step}`, body: JSON.stringify(data) });
const press = (key: string) => window.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));
const click = (sel: string, text: string) => [...document.querySelectorAll<HTMLElement>(sel)].find((e) => e.textContent?.includes(text))?.click();
async function until(test: () => boolean, ms: number) {
  const start = Date.now();
  while (!test() && Date.now() - start < ms) await sleep(50);
  return test();
}
const sidebar = () => Object.fromEntries([...document.querySelectorAll(".side-group")].map((g) => [g.getAttribute("aria-label"), [...g.querySelectorAll(".side-row-title")].map((e) => e.textContent)]));

async function run() {
  await until(() => document.querySelectorAll(".side-row").length > 0, 8000);
  await report("1 sidebar", { groups: sidebar(), inboxBadge: texts(".nav-row .badge"), footer: texts(".side-foot-text"), workRows: texts(".table .cell-title") });

  location.hash = "#/inbox";
  await until(() => document.querySelectorAll(".split-list .row").length > 0, 3000);
  await report("2 inbox", { rows: texts(".split-list .row-title"), detail: texts(".detail-title"), options: texts(".option") });

  click(".split-list .row", "Which database");
  await sleep(200);
  press("2"); // single-key answer: second option
  const answered = await until(() => !texts(".split-list .row-title").some((t) => t.includes("Which database")), 3000);
  await report("3 after key 2", { answeredRowGone: answered, rows: texts(".split-list .row-title") });

  click(".answer-row .btn", "Allow");
  const allowed = await until(() => document.querySelectorAll(".split-list .row").length === 0, 3000);
  await report("4 after click Allow", { listEmpty: allowed, empty: texts(".split-list .empty-title"), inboxBadge: texts(".nav-row .badge"), groups: sidebar() });

  press("g");
  press("w"); // key navigation back to Work
  await sleep(300);
  await report("5 after g w", { hash: location.hash, title: texts(".view-title") });

  // Live refresh: wait for a session created from outside (cwd ends in "live-refresh-check").
  const seen = await until(() => texts(".side-row-title").some((t) => t.includes("live-refresh-check")), 120_000);
  await report("6 live refresh", { seen, at: new Date().toISOString() });
}

void run().catch((e) => report("FAILED", String(e)));
