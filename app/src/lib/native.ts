// What makes the page behave like a Mac window instead of a web page. Installed once, before React (main.tsx).
import { isTauri } from "@tauri-apps/api/core";

/** The band at the top of the window that drags it, as tall as the sidebar's top row and the tab strip's free space. */
const DRAG_BAND = 40;
const CONTROL = "button, a, input, textarea, select, summary, label, [role='tab'], [role='option'], [role='menuitem'], [draggable='true'], [contenteditable], [data-modal], .menu-pop, .inline-edit, .toast, .banner";
const EDITABLE = "input, textarea, [contenteditable]";

const element = (t: EventTarget | null) => (t instanceof Element ? t : t instanceof Node ? t.parentElement : null);
/** Text the user may select (and so copy from the system menu): whatever `app.css` gives `user-select: text`. */
function selectable(el: Element | null): boolean {
  if (!el) return false;
  const style = getComputedStyle(el);
  return (style.userSelect || style.webkitUserSelect) !== "none";
}
const inCanvas = (t: EventTarget | null) => !!element(t)?.closest(".canvas");

export function initNative() {
  const root = document.documentElement;

  // The system menu belongs to text: a field, or text that can be selected. Everything else has the app's own "…" menus.
  window.addEventListener("contextmenu", (e) => {
    const el = element(e.target);
    if (el?.closest(EDITABLE) || selectable(el)) return;
    e.preventDefault();
  });

  // The page never zooms. The canvas has its own zoom and handles these itself.
  for (const type of ["gesturestart", "gesturechange", "gestureend"]) window.addEventListener(type, (e) => inCanvas(e.target) || e.preventDefault(), { passive: false });
  window.addEventListener("wheel", (e) => e.ctrlKey && !inCanvas(e.target) && e.preventDefault(), { passive: false });
  window.addEventListener("keydown", (e) => {
    if ((e.metaKey || e.ctrlKey) && !e.altKey && ["=", "+", "-", "_", "0"].includes(e.key) && !inCanvas(document.activeElement) && !inCanvas(e.target)) e.preventDefault();
  });

  // Nothing is dragged out of the window as a ghost unless the app made it draggable.
  window.addEventListener("dragstart", (e) => {
    if (!element(e.target)?.closest("[draggable='true']")) e.preventDefault();
  });

  if (!isTauri()) return;
  // The title bar is overlaid: the page runs to the top edge and leaves room for the window buttons (app.css, `data-chrome`).
  const mac = /Mac/i.test(navigator.platform);
  void import("@tauri-apps/api/window").then(({ getCurrentWindow }) => {
    const win = getCurrentWindow();
    const chrome = () => void win.isFullscreen().then((full) => (mac && !full ? root.setAttribute("data-chrome", "overlay") : root.removeAttribute("data-chrome")), console.error);
    chrome();
    window.addEventListener("resize", chrome);
    // The top band drags the window wherever no control sits in it; a double click zooms it, as a title bar does.
    window.addEventListener(
      "mousedown",
      (e) => {
        if (e.button !== 0 || e.clientY > DRAG_BAND || document.querySelector("[data-modal]")) return;
        const el = element(e.target);
        if (!el || el.closest(CONTROL)) return;
        e.preventDefault();
        void (e.detail === 2 ? win.toggleMaximize() : win.startDragging()).catch(console.error);
      },
      true,
    );
  });
}
