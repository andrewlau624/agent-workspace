// MEASUREMENT ONLY. Bundled only when the app is built with `VITE_COCKPIT_MEMTEST=1` (see main.tsx),
// and inert unless the app runs with `COCKPIT_DEV_CONTROL=1`: it then runs the scripts an outside
// harness drops into `<cockpit home>/dev-control.js` (docs/audit/memory.md, "Method") so a release
// build can be driven through its real UI while its processes are measured.
//
// A script is the body of an async function with `api`, `invoke`, `go(hash)`, `sleep(ms)`, `until(fn)`,
// `$`/`$$` (querySelector/All) and `click(el)` in scope. Its return value is printed by `dev_log` as
// `[selftest] MEMTEST <json>`.
import { invoke } from "@tauri-apps/api/core";
import { api } from "../api";

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const go = async (hash: string) => {
  window.location.hash = hash;
  await sleep(300);
};
const until = async <T>(probe: () => T | null | undefined | false, timeoutMs = 60_000): Promise<T> => {
  const end = Date.now() + timeoutMs;
  for (;;) {
    const got = await probe();
    if (got) return got;
    if (Date.now() > end) throw new Error(`timed out waiting for ${probe}`);
    await sleep(200);
  }
};
const $ = (selector: string) => document.querySelector<HTMLElement>(selector);
const $$ = (selector: string) => [...document.querySelectorAll<HTMLElement>(selector)];
const click = (el: Element | null | undefined) => {
  if (!el) throw new Error("click: no element");
  el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
};
const say = (data: unknown) => api.devLog(`MEMTEST ${JSON.stringify(data)}`);

async function loop() {
  for (;;) {
    await sleep(500);
    let script: string | null = null;
    try {
      script = await invoke<string | null>("dev_control");
    } catch {
      return; // a build without the command
    }
    if (!script) continue;
    try {
      const run = new Function("api", "invoke", "go", "sleep", "until", "$", "$$", "click", `return (async () => {${script}\n})()`);
      await say({ ok: true, result: (await run(api, invoke, go, sleep, until, $, $$, click)) ?? null });
    } catch (e) {
      await say({ ok: false, error: String((e as Error)?.stack ?? e) });
    }
  }
}

void say({ boot: true });
void loop();
