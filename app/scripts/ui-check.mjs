// ui-check: drives the mock preview in WebKit (the engine of the app's window) and fails on layout defect classes the
// owner has hit: controls wrapping their label or chevron, content clipped without an ellipsis, a hover that hides a
// row's title or mark, icon and label off-centre, trailing badges off-centre, gradient fills on hover or selection, row
// heights off their token, page columns off-centre, clickable regions the keyboard cannot reach, a pending question
// floating over the transcript, and text fields with no visible focus. Run: `bun run ui-check` (add `--quick` for one size and theme).
// It starts its own Vite in mock mode on PORT and stops it at the end.
import { spawn } from "node:child_process";
import { webkit } from "playwright-core";

const PORT = 1599;
const QUICK = process.argv.includes("--quick");
// How long a click path waits for each element to appear before reporting it missing.
const STEP_WAIT_MS = 5000;
const SIZES = QUICK ? [[1440, 900]] : [[1280, 800], [1440, 900], [1728, 1117]];
const THEMES = QUICK ? ["light"] : ["light", "dark"];
const SCREENS = [
  ["home", "#/home"],
  ["work", "#/work"],
  ["overview", "#/item/wi-431"],
  ["wiki", "#/item/wi-431/wiki"],
  ["session", "#/session/ses-retry"],
  ["session-background-chat", "#/session/ses-chat-bg"],
  ["session-stop-hook", "#/session/ses-hook"],
  ["automations", "#/automations"],
  ["settings", "#/settings"],
  ["settings-appearance", "#/settings/appearance"],
  ["settings-notifications", "#/settings/notifications"],
  ["settings-memory", "#/settings/memory"],
  ["settings-about", "#/settings/about"],
  ["settings-usage", "#/settings/usage"],
  ["connectors", "#/settings/connectors"],
  ["agents", "#/agents"],
  ["skills", "#/skills"],
  ["learnings", "#/learnings"],
  ["activity", "#/activity"],
  ["archive", "#/done"],
  ["archived", "#/archived"],
];

// States behind a click: [name, address, what to click (CSS selector, or text: a menu trigger's label; `a >> b` clicks a, then b)].
const STATES = [
  ["panel-open", "#/session/ses-keyset", "[data-top=panel]"],
  ["menu-more", "#/home", "[data-rail=more]"],
  ["menu-generate", "#/item/wi-431", "text:Generate"],
  ["menu-project", "#/item/wi-431", ".page-head .menu > .icon-btn"],
  ["menu-session-row", "#/item/wi-431", ".side-lists .pane-row-wrap .menu > .icon-btn"],
  ["dialog-add-source", "#/item/wi-431", "[aria-label='Add a source']"],
  ["palette", "#/home", "[data-rail=search]"],
  ["menu-agents-restore", "#/agents", "text:Restore the starters"],
  ["menu-composer-chip", "#/home", ".composer .menu-trigger"],
  ["menu-wiki", "#/item/wi-431/wiki", ".wiki-page-head .menu > .icon-btn"],
  ["menu-fallback-add", "#/settings/usage", "[aria-label='Add a fallback model']"],
  ["panel-agents", "#/session/ses-retry", "[data-top=panel]:not([inert] *) >> [data-panel-tab=agents]:not([inert] *)"],
  ["menu-spawn-model", "#/session/ses-dark", ".ask [aria-label='Model']"],
  ["menu-composer-models", "#/session/ses-keyset", "[aria-label='Session settings']"],
  ["menu-terminal-places", "#/session/ses-keyset", "[data-top=panel]:not([inert] *) >> [data-panel-tab=terminal]:not([inert] *) >> [aria-label='Panel actions']:not([inert] *)"],
  ["dialog-run-in-places", "#/session/ses-dark", "[data-top=panel]:not([inert] *) >> [data-panel-tab=terminal]:not([inert] *) >> [aria-label='Panel actions']:not([inert] *) >> text:Run…"],
  // A header with a project, tags and several chips, with the panel narrowing the column.
  ["panel-open-chips", "#/session/ses-release-ci", "[data-top=panel]:not([inert] *)"],
  ["panel-open-webhooks", "#/session/ses-webhooks", "[data-top=panel]:not([inert] *)"],
  ["panel-open-feedback", "#/session/ses-feedback", "[data-top=panel]:not([inert] *)"],
  ["panel-open-term", "#/session/ses-term", "[data-top=panel]:not([inert] *)"],
  ["panel-open-bench", "#/session/ses-bench", "[data-top=panel]:not([inert] *)"],
  ["panel-open-flaky", "#/session/ses-flaky", "[data-top=panel]:not([inert] *)"],
  ["panel-open-chat-bg", "#/session/ses-chat-bg", "[data-top=panel]:not([inert] *)"],
  // Last: the mock's update stays installed, waiting for two sessions, for the rest of the page.
  ["update-waiting", "#/settings/about", "text:Install and restart"],
];

// Run inside the page: every check over what is on screen now. `phase` names the state in each message.
function inspect(phase) {
  const out = [];
  const bad = (cls, el, msg) => out.push({ cls, at: `${phase} ${describe(el)}`, msg });
  const visible = (el) => {
    const r = el.getBoundingClientRect();
    if (r.width < 1 || r.height < 1) return false;
    const cs = getComputedStyle(el);
    return cs.visibility !== "hidden" && cs.display !== "none" && Number(cs.opacity) > 0.05 && r.bottom > 0 && r.top < innerHeight && r.right > 0 && r.left < innerWidth;
  };
  // Wholly on screen: inside the window and every scrolling or clipping box around it. A row cut by a scroll edge
  // is measured as what shows of it, which is not its layout.
  const whole = (el) => {
    const r = el.getBoundingClientRect();
    if (r.top < 0 || r.left < 0 || r.bottom > innerHeight || r.right > innerWidth) return false;
    for (let a = el.parentElement; a; a = a.parentElement) {
      if (getComputedStyle(a).overflow === "visible") continue;
      const b = a.getBoundingClientRect();
      if (r.top < b.top - 0.5 || r.bottom > b.bottom + 0.5) return false;
    }
    return true;
  };
  function describe(el) {
    const cls = typeof el.className === "string" ? el.className.split(" ").filter(Boolean).slice(0, 2).join(".") : el.tagName.toLowerCase();
    const text = (el.getAttribute("aria-label") || el.textContent || "").trim().replace(/\s+/g, " ").slice(0, 28);
    return `${el.tagName.toLowerCase()}${cls ? "." + cls : ""}${text ? ` "${text}"` : ""}`;
  }
  // The most lines any one run of text in `el` takes (a title above a meta line is two runs, not a wrap).
  const textLines = (el) => {
    let most = 0;
    const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    for (let n = walk.nextNode(); n; n = walk.nextNode()) {
      if (!n.textContent.trim() || !visible(n.parentElement)) continue;
      const range = document.createRange();
      range.selectNodeContents(n);
      const tops = [];
      for (const r of range.getClientRects()) {
        if (r.width < 1 || r.height < 1) continue;
        if (!tops.some((t) => Math.abs(t - r.top) < r.height / 2)) tops.push(r.top);
      }
      most = Math.max(most, tops.length);
    }
    return most;
  };
  const textBox = (el) => {
    const range = document.createRange();
    let found = null;
    const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    for (let n = walk.nextNode(); n; n = walk.nextNode()) if (n.textContent.trim()) { found = n; break; }
    if (!found) return null;
    range.selectNodeContents(found);
    const r = range.getBoundingClientRect();
    return r.width > 0 ? r : null;
  };
  const mid = (r) => (r.top + r.bottom) / 2;

  // 1. Single-line roles: a control, chip, tab, pop-up or row title never wraps.
  const SINGLE = "button, a, summary, label, .btn, .crumb-project, .crumb-title, .menu-trigger, .popup, .composer-chip, .crumb-tag, .tag, [role=tab], .tab, .seg-item, .row-title, .side-label, .tab-title, .pane-row-title, .menu-item, .page-title, .section-title";
  for (const el of document.querySelectorAll(SINGLE)) {
    if (!visible(el) || el.closest("[data-multiline], .md, .ask-option, .dialog-body textarea")) continue;
    if (!el.textContent.trim()) continue;
    if (textLines(el) > 1) bad("wraps", el, "single-line control wraps onto more lines");
    // An icon and its label share a line: the icon's box sits below or above the text line.
    const icon = el.querySelector(":scope > svg, :scope > .glyph, :scope > span > svg:first-child");
    const t = textBox(el);
    const twoLine = [...el.querySelectorAll(".row-meta, .pane-row-phrase")].some(visible);
    if (icon && t && visible(icon) && !twoLine) {
      const ir = icon.getBoundingClientRect();
      if (ir.top >= t.bottom - 1 || ir.bottom <= t.top + 1) bad("wraps", el, "icon and label on different lines");
      else if (Math.abs(mid(ir) - mid(t)) > 1.5) bad("centre", el, `icon ${Math.round(mid(ir) - mid(t))}px off the label's centre`);
    }
  }
  // 2. Clipped content: wider than its box with no ellipsis, unless it scrolls on purpose.
  for (const el of document.querySelectorAll(".stage *, .rail *, .menu-pop *, .dialog *")) {
    if (el.children.length > 0 && !el.matches("button, a, .row-title, .side-label, .tab-title")) continue;
    if (!visible(el) || !el.textContent.trim() || el.closest("pre, code, .xterm, .md, svg, textarea, input, .sr-only")) continue;
    const cs = getComputedStyle(el);
    if (el.scrollWidth <= el.clientWidth + 1 || el.clientWidth === 0) continue;
    if (cs.textOverflow === "ellipsis" || /auto|scroll/.test(cs.overflowX) || cs.webkitLineClamp !== "none") continue;
    bad("clip", el, `content ${el.scrollWidth - el.clientWidth}px wider than its box, no ellipsis`);
  }
  // 2b. Split words: a table column squeezed until a word breaks across lines, although the word would fit if its
  // column could widen (only a word wider than the table's whole container may break).
  for (const cell of document.querySelectorAll("td, th")) {
    if (!visible(cell)) continue;
    const room = (cell.closest("table")?.parentElement ?? cell).clientWidth;
    const walk = document.createTreeWalker(cell, NodeFilter.SHOW_TEXT);
    for (let n = walk.nextNode(); n; n = walk.nextNode()) {
      // Words as the line breaker sees them: a hyphen is an allowed break.
      for (const m of n.textContent.matchAll(/[^\s-]+-?/g)) {
        const range = document.createRange();
        range.setStart(n, m.index);
        range.setEnd(n, m.index + m[0].length);
        const lines = [...range.getClientRects()].filter((r) => r.width >= 1);
        const width = lines.reduce((w, r) => w + r.width, 0);
        if (lines.length > 1 && width <= room + 1) bad("split", cell, `"${m[0]}" breaks across lines in a ${cell.clientWidth}px column`);
      }
    }
  }
  // 2c. Overlap: the parts of a bar (the session breadcrumb: its groups and what each holds) sit side by side; none draws over another.
  // Also the strip of a project's tabs and the panel's own header: with the panel open they are the narrowest.
  for (const bar of document.querySelectorAll(".crumb, .tabstrip, .panel-tabs, .page-head")) {
    const parts = [...bar.children].flatMap((g) => [g, ...(g.classList.contains("tab") ? [] : g.children)]).filter(visible);
    const boxes = [...new Set(parts)].map((el) => [el, el.getBoundingClientRect()]);
    for (const [i, [a, ar]] of boxes.entries()) {
      for (const [b, br] of boxes.slice(i + 1)) {
        if (a.contains(b) || b.contains(a)) continue;
        if (Math.min(ar.right, br.right) - Math.max(ar.left, br.left) > 1 && Math.min(ar.bottom, br.bottom) - Math.max(ar.top, br.top) > 1) bad("overlap", a, `overlaps ${describe(b)}`);
      }
    }
  }
  // 3. Rows hold their token height (single-line rows exactly; two-line rows may be taller).
  const px = (v) => parseFloat(getComputedStyle(document.documentElement).getPropertyValue(v));
  const ROWS = [
    [".rail .rail-btn", "--row-h", true],
    [".side-lists .pane-row:not(:has(.pane-row-phrase))", "--row-h", true],
    // A second line under the title: the live phrase, or what still runs in the background / how it stopped.
    [".side-lists .pane-row:has(.pane-row-phrase)", "--row-h", false],
    [".set-row", "--row-h-lg", false],
    [".stage .list > .row:not(:has(.row-meta))", "--row-h-lg", true],
  ];
  for (const [sel, token, exact] of ROWS) {
    const want = px(token);
    for (const el of document.querySelectorAll(sel)) {
      if (!visible(el)) continue;
      const h = Math.round(el.getBoundingClientRect().height);
      if (exact ? Math.abs(h - want) > 1 : h < want - 1) bad("row-height", el, `${h}px, ${token} is ${want}px`);
    }
  }
  // 4. Marks and labels in a row share a centre line; a trailing badge sits on it too.
  for (const row of document.querySelectorAll(".rail .rail-btn, .side-lists .pane-row, .pane-row, .tab, .menu-item, .row")) {
    if (!visible(row) || !whole(row)) continue;
    const label = row.querySelector(".side-label, .tab-title, .row-title, .pane-row-title, .menu-label") ?? row;
    // A two-line row centres its mark on both lines, not on the title.
    const block = [...row.querySelectorAll(".row-meta, .pane-row-phrase")].some(visible) ? row.querySelector(".row-main, .pane-row-main") : null;
    const t = block ? block.getBoundingClientRect() : textBox(label);
    if (!t) continue;
    if (!block && textLines(label) === 1) {
      const d = mid(t) - mid(row.getBoundingClientRect());
      if (Math.abs(d) > 1.5) bad("centre", row, `label ${Math.round(d)}px off the row's centre`);
    }
    for (const mark of row.querySelectorAll(":scope > svg, :scope > .glyph, :scope > .row-icon, :scope > .rail-dot, :scope > .pane-glyph, :scope > .icon")) {
      if (!visible(mark)) continue;
      const d = mid(mark.getBoundingClientRect()) - mid(t);
      if (Math.abs(d) > 1.5) bad("centre", row, `${describe(mark)} ${Math.round(d)}px off the label's centre`);
    }
  }
  // 5. Hover and selected fills are flat.
  for (const el of document.querySelectorAll("[aria-current], [aria-selected=true], .rail-btn, .pane-row, .row, .tab")) {
    if (!visible(el)) continue;
    const img = getComputedStyle(el).backgroundImage;
    if (img && img !== "none") bad("fill", el, "gradient fill");
  }
  // 6. Page columns are centred in the space they own (±2px).
  for (const inner of document.querySelectorAll(".page > .page-inner")) {
    if (!visible(inner)) continue;
    const page = inner.parentElement.getBoundingClientRect();
    const r = inner.getBoundingClientRect();
    const owned = inner.parentElement.clientWidth;
    const left = r.left - page.left, right = owned - (r.right - page.left);
    if (Math.abs(left - right) > 2) bad("centre", inner, `column off-centre: left ${Math.round(left)} right ${Math.round(right)}`);
  }
  // 8. A menu sits wholly inside the window, and its labels are never cut.
  for (const pop of document.querySelectorAll(".menu-pop")) {
    if (!visible(pop)) continue;
    const r = pop.getBoundingClientRect();
    if (r.left < 0 || r.top < 0 || r.right > innerWidth || r.bottom > innerHeight) bad("clip", pop, "menu runs past the window edge");
    for (const l of pop.querySelectorAll(".menu-label")) if (l.scrollWidth > l.clientWidth + 1) bad("clip", l, "menu label cut");
  }
  // 7. The conversation and its composer are centred in what the session owns (left of the panel when there is room),
  // and never sit under the panel.
  for (const main of document.querySelectorAll(".session-main")) {
    if (!visible(main)) continue;
    const m = main.getBoundingClientRect();
    const panel = document.querySelector(".panel");
    const pr = panel && visible(panel) ? panel.getBoundingClientRect() : null;
    for (const el of main.querySelectorAll(".session-col, .composer")) {
      if (!visible(el)) continue;
      const r = el.getBoundingClientRect();
      const left = r.left - m.left, right = m.right - r.right;
      if (Math.abs(left - right) > 2) bad("centre", el, `off-centre in the session: left ${Math.round(left)} right ${Math.round(right)}`);
      if (pr && r.right > pr.left + 1 && m.right <= pr.left + 1) bad("centre", el, "sits under the panel");
    }
  }
  // Said twice: two text blocks in one card (an answer card, a row) carry the same words.
  for (const card of document.querySelectorAll(".ask")) {
    if (!visible(card)) continue;
    const seen = new Map();
    for (const el of card.querySelectorAll(".ask-title, .ask-body, .ask-code, .ask-evidence-head, .ask-why")) {
      const t = (el.textContent || "").trim().replace(/\s+/g, " ");
      if (t.length < 4 || !visible(el)) continue;
      if (seen.has(t)) bad("repeat", el, `says "${t.slice(0, 24)}" twice`);
      seen.set(t, el);
    }
  }
  // Reachable: a region that shows the pointer cursor (a clickable row) is a link, a button or otherwise focusable, so the
  // keyboard can open it. Only the region's root is named; what it holds inherits the cursor.
  const FOCUSABLE = "a[href], button, input, select, textarea, summary, label, [role=button], [role=tab], [role=menuitem], [role=option], [role=checkbox], [role=switch], [tabindex], [inert], [aria-hidden=true]";
  for (const el of document.querySelectorAll("body *")) {
    if (!visible(el) || el.closest(FOCUSABLE) || el.namespaceURI !== "http://www.w3.org/1999/xhtml") continue;
    if (getComputedStyle(el).cursor === "pointer" && getComputedStyle(el.parentElement).cursor !== "pointer") bad("keyboard", el, "clickable but the keyboard cannot reach it");
  }
  // A question waiting for you reads in the transcript, under the answer; it never floats over the text in the message box's layer.
  for (const card of document.querySelectorAll(".composer-wrap .ask")) if (visible(card)) bad("covered", card, "a pending question floats over the transcript");
  // A text field or select shows keyboard focus (a thin ring besides its fill).
  for (const sel of ["input.input", "select"]) {
    const field = [...document.querySelectorAll(sel)].find(visible);
    if (!field || field.closest("[inert]")) continue;
    const before = document.activeElement;
    field.focus({ focusVisible: true });
    // A field in a closed disclosure cannot take focus: nothing to check.
    if (document.activeElement === field && getComputedStyle(field).boxShadow === "none") bad("focus", field, "no visible focus ring");
    field.blur();
    if (before instanceof HTMLElement) before.focus();
  }
  return out;
}

// What a hover must leave in place: the row's title and its mark stay visible and uncovered.
function hoverCheck([phase, index]) {
  const rows = [...document.querySelectorAll(".side-lists .pane-row-wrap, .pane-row-wrap, .stage .row, .tab")].filter((r) => r.getBoundingClientRect().height > 0);
  const row = rows[index];
  if (!row) return { done: true };
  const title = row.querySelector(".side-label, .tab-title, .row-title, .pane-row-title");
  const mark = row.querySelector(".glyph, .row-icon, .pane-glyph");
  const issues = [];
  for (const [name, el] of [["title", title], ["mark", mark]]) {
    if (!el) continue;
    const r = el.getBoundingClientRect();
    if (r.width < 6) { issues.push(`${name} collapsed to ${Math.round(r.width)}px`); continue; }
    const hit = document.elementFromPoint(r.left + Math.min(4, r.width / 2), (r.top + r.bottom) / 2);
    if (hit && !el.contains(hit) && !hit.contains(el)) issues.push(`${name} covered by ${hit.className || hit.tagName}`);
  }
  return { done: false, issues, at: `${phase} ${(row.textContent || "").trim().slice(0, 30)}` };
}

async function main() {
  const vite = spawn("bunx", ["vite", "--port", String(PORT), "--strictPort", "--bypass-lock"], { env: { ...process.env, VITE_COCKPIT_MOCK: "all" }, stdio: ["ignore", "pipe", "pipe"] });
  const stop = () => vite.kill("SIGTERM");
  process.on("exit", stop);
  await new Promise((ok, fail) => {
    const t = setTimeout(() => fail(new Error("vite did not start")), 60_000);
    vite.stdout.on("data", (b) => /Local:|ready in/.test(String(b)) && (clearTimeout(t), ok()));
  });
  const browser = await webkit.launch({ headless: true });
  const found = [];
  try {
    for (const [w, h] of SIZES) {
      for (const theme of THEMES) {
        for (const side of QUICK ? ["open"] : ["open", "closed"]) {
          const page = await browser.newPage({ viewport: { width: w, height: h } });
          await page.goto(`http://localhost:${PORT}/#/home`);
          await page.evaluate(([t, s]) => { localStorage.clear(); localStorage.setItem("cockpit.theme", t); if (s === "closed") localStorage.setItem("cockpit.sidebar", "false"); }, [theme, side]);
          await page.reload();
          await page.waitForTimeout(800);
          for (const [name, hash] of SCREENS) {
            await page.evaluate((x) => (location.hash = x), hash);
            await page.waitForTimeout(700);
            const phase = `${w}x${h} ${theme} side-${side} ${name}`;
            for (const v of await page.evaluate(inspect, phase)) found.push(v);
            if (side === "open" && theme === THEMES[0]) {
              for (let i = 0; i < 12; i++) {
                // A row below the fold of a scrolled list is brought into view first: the mouse can only hover what is on screen.
                const box = await page.evaluate((i) => { const rows = [...document.querySelectorAll(".side-lists .pane-row-wrap, .pane-row-wrap, .stage .row, .tab")].filter((r) => r.getBoundingClientRect().height > 0); rows[i]?.scrollIntoView({ block: "nearest" }); const r = rows[i]?.getBoundingClientRect(); return r ? [r.left + r.width / 2, r.top + r.height / 2] : null; }, i);
                if (!box) break;
                await page.mouse.move(box[0], box[1]);
                await page.waitForTimeout(120);
                const res = await page.evaluate(hoverCheck, [`${phase} hover`, i]).catch((e) => (process.env.DEBUG && console.error(String(e)), null));
                if (res && !res.done) for (const m of res.issues) found.push({ cls: "hover", at: res.at, msg: m });
                if (process.env.DEBUG && res) console.error("hover", i, JSON.stringify(res));
                for (const v of await page.evaluate(inspect, `${phase} hover#${i}`)) if (v.cls === "fill" || v.cls === "wraps") found.push(v);
              }
              await page.mouse.move(1, h - 1);
            }
          }
          for (const [name, hash, what] of STATES) {
            await page.evaluate((x) => (location.hash = x), hash);
            await page.waitForTimeout(700);
            // `a >> b`: click a, then b (a panel's tab once the panel is open).
            let clicked = false;
            let failed = "";
            // Each step waits for its element (a menu renders late on a slow CI runner) instead of a fixed sleep.
            for (const step of what.split(" >> ")) {
              clicked = await page.waitForFunction((what) => {
                const el = what.startsWith("text:") ? [...document.querySelectorAll("button, [role=button]")].find((b) => b.textContent.trim().startsWith(what.slice(5))) : document.querySelector(what);
                const target = el?.closest("button, a") ?? el;
                if (!target) return false;
                target.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
                return true;
              }, step, { timeout: STEP_WAIT_MS, polling: 100 }).then(() => true, (e) => {
                if (e.name !== "TimeoutError") throw e;
                return false;
              });
              if (!clicked) { failed = step; break; }
              await page.waitForTimeout(300);
            }
            if (!clicked && side === "closed" && what.includes("side-lists")) continue;
            if (!clicked) {
              // Name the step that never appeared and what the panel and any open menu did show, so a log alone says why.
              const shown = await page.evaluate(() => [...document.querySelectorAll("[data-panel]:not([inert]) button, .menu-pop button")].map((b) => b.getAttribute("aria-label") || b.textContent.trim()).filter(Boolean).join(" | "));
              found.push({ cls: "missing", at: `${w}x${h} ${theme} side-${side} ${name}`, msg: `nothing to click: ${failed} (step ${what.split(" >> ").indexOf(failed) + 1} of ${what.split(" >> ").length}); buttons shown: ${shown}` });
              continue;
            }
            await page.waitForTimeout(500);
            for (const v of await page.evaluate(inspect, `${w}x${h} ${theme} side-${side} ${name}`)) found.push(v);
            await page.keyboard.press("Escape");
            await page.waitForTimeout(150);
          }
          await page.close();
        }
      }
    }
  } finally {
    await browser.close();
    stop();
  }
  // One line per defect, de-duplicated across sizes and themes.
  const seen = new Map();
  for (const v of found) {
    const key = `${v.cls}|${v.at.replace(/^\S+ \S+ \S+ /, "")}|${v.msg}`;
    const combo = v.at.match(/^\S+ \S+ \S+/)?.[0] ?? "";
    seen.set(key, [...(seen.get(key) ?? []), combo]);
  }
  const lines = [...seen.keys()].sort();
  const byClass = {};
  for (const k of lines) byClass[k.split("|")[0]] = (byClass[k.split("|")[0]] ?? 0) + 1;
  // Each line names the size, theme and side it was found in, so a failure in CI says which combination.
  for (const k of lines) console.log(`${k.replace(/\|/g, "  ")}  [${[...new Set(seen.get(k))].join(", ")}]`);
  console.log(`ui-check: ${lines.length} defect(s) ${JSON.stringify(byClass)} over ${SIZES.length} size(s) × ${THEMES.length} theme(s) × ${SCREENS.length} screens`);
  process.exit(lines.length ? 1 : 0);
}
await main();
