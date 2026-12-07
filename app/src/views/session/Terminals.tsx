import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { useEffect, useRef, useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Icon, IconButton, Menu, QueryError, type MenuItem } from "../../components/ui";
import { useAction, useQuery } from "../../lib/hooks";
import { baseName } from "../../lib/model";
import type { Session, TerminalInfo } from "../../types";
import type { Place } from "../project/ProjectView";
import { usePanelMenu } from "./panel/menu";

const SCROLLBACK = 5000; // spec §3.4; the backend keeps the same number of lines
const [COLS, ROWS] = [80, 24]; // until the first fit

const css = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();
/** A colour token as sRGB: xterm's WebGL renderer misreads `oklch()` (the whole screen came out in the selection colour). */
const rgb = (name: string) => {
  const g = Object.assign(document.createElement("canvas"), { width: 1, height: 1 }).getContext("2d", { willReadFrequently: true });
  if (!g) return css(name);
  g.fillStyle = css(name);
  g.fillRect(0, 0, 1, 1);
  const [r, gr, b] = g.getImageData(0, 0, 1, 1).data;
  return `rgb(${r}, ${gr}, ${b})`;
};
const theme = () => ({ background: rgb("--term-bg"), foreground: rgb("--term-fg"), cursor: rgb("--term-fg"), selectionBackground: rgb("--term-select") });
// A terminal keeps the number it was given: closing "Shell 1" does not rename "Shell 2".
const numbers = new Map<string, number>();
const counters = new Map<string, number>();
function label(t: TerminalInfo, named: boolean): string {
  if (!numbers.has(t.id)) {
    const n = (counters.get(t.cwd) ?? 0) + 1;
    counters.set(t.cwd, n);
    numbers.set(t.id, n);
  }
  return `${named ? baseName(t.cwd) : (t.cmd?.[0] ?? "Shell")} ${numbers.get(t.id)}`;
}

/**
 * Shows one terminal while it is on screen. The process and its scrollback live in the backend
 * (cockpit_ops TerminalService), so a hidden terminal holds no xterm, no GPU context and no
 * subscription: coming back re-attaches, and the backend replays the scrollback first.
 */
function useTerminal(id: string | undefined, mount: React.RefObject<HTMLDivElement | null>, onError: (message: string) => void, onExit: () => void) {
  const handlers = useRef({ onError, onExit });
  handlers.current = { onError, onExit };
  useEffect(() => {
    const el = mount.current;
    if (!id || !el) return;
    const term = new Terminal({
      scrollback: SCROLLBACK,
      fontFamily: css("--font-mono"),
      fontSize: 12.5,
      cursorBlink: true,
      allowProposedApi: false,
      theme: theme(),
    });
    // Light or dark follows the app while the terminal is open.
    const themed = new MutationObserver(() => (term.options.theme = theme()));
    themed.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(el);
    try {
      const webgl = new WebglAddon();
      webgl.onContextLoss(() => webgl.dispose());
      term.loadAddon(webgl);
    } catch {
      // No WebGL2: xterm keeps its DOM renderer.
    }
    let exited = false;
    const fail = (e: unknown) => handlers.current.onError(e instanceof Error ? e.message : String(e));
    const detach = api.terminalAttach(id, (event) => {
      // `done` after xterm has parsed the bytes: the backend sends no faster than the terminal draws.
      if (event.type === "output") return term.write(event.bytes, event.done);
      exited = true;
      term.write(`\r\n\x1b[2m[process exited${event.code === null ? "" : ` with code ${event.code}`}]\x1b[0m\r\n`);
      handlers.current.onExit();
    });
    const input = term.onData((data) => void (exited || api.terminalWrite(id, data).catch(fail)));
    const resize = term.onResize(({ cols, rows }) => void (exited || api.terminalResize(id, cols, rows).catch(fail)));
    fit.fit();
    term.focus();
    const observer = new ResizeObserver(() => fit.fit());
    observer.observe(el);
    return () => {
      observer.disconnect();
      themed.disconnect();
      detach();
      input.dispose();
      resize.dispose();
      term.dispose();
    };
  }, [id, mount]);
}

/** The terminals of the session's folder (in a project: of every folder the project works in), one tab each. Opening the panel with none starts one. */
export function Terminals({ session, places, onClose }: { session: Session; places?: Place[]; onClose?: () => void }) {
  const app = useApp();
  const folders = [...new Set([session.cwd, ...(places ?? []).map((p) => p.path)])];
  const several = folders.length > 1;
  const list = useQuery(async () => (await Promise.all(folders.map((cwd) => api.terminalsList(cwd)))).flat(), [folders.join("\n")]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [run, busy] = useAction(app.fail);
  const mount = useRef<HTMLDivElement>(null);
  const terminals = list.data ?? [];
  const active = terminals.find((t) => t.id === activeId) ?? terminals[0];
  useTerminal(active?.id, mount, app.fail, list.reload);

  const open = (cwd: string | null = session.cwd) =>
    run(async () => {
      const t = await api.terminalOpen(cwd, COLS, ROWS);
      list.reload();
      setActiveId(t.id);
    });
  const close = (id: string) =>
    run(async () => {
      await api.terminalClose(id);
      list.reload();
    });
  const first = useRef(true);
  useEffect(() => {
    if (!list.data || !first.current) return;
    first.current = false;
    if (list.data.length === 0) void open();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [list.data]);

  // One shell needs no tab row: "New terminal" is then in the panel's "…".
  const starts: MenuItem[] = several
    ? [{ label: session.cwd ? baseName(session.cwd) : "Home", title: session.cwd ?? undefined, section: "New terminal", onSelect: () => void open(session.cwd) }, ...(places ?? []).filter((p) => p.path !== session.cwd).map((p) => ({ label: p.label, title: p.path, onSelect: () => void open(p.path) }))]
    : [{ label: "New terminal", icon: "terminal", disabled: busy, onSelect: () => void open() }];
  const inPanel = usePanelMenu(terminals.length < 2 ? starts : []);

  return (
    <>
      {(terminals.length >= 2 || !inPanel || onClose) && (
      <div className="side-panel-head terminals" role="tablist" aria-label="Terminals">
        {terminals.map((t) => (
          <span key={t.id} className="tab" role="tab" aria-selected={t.id === active?.id} title={t.cwd} onClick={() => setActiveId(t.id)}>
            <Icon name="terminal" size={13} />
            <span className="tab-title">{label(t, several)}</span>
            <button type="button" className="tab-close" aria-label={`Close ${label(t, several)}`} onClick={(e) => (e.stopPropagation(), void close(t.id))}>
              <Icon name="x" size={12} />
            </button>
          </span>
        ))}
        {several ? (
          <Menu icon="plus" label="New terminal" items={starts} />
        ) : (
          <IconButton icon="plus" label="New terminal" disabled={busy} onClick={() => void open()} />
        )}
        {onClose && (
          <span className="tabstrip-end">
            <IconButton icon="x" label="Close" onClick={onClose} />
          </span>
        )}
      </div>
      )}
      <QueryError error={list.error} retry={list.reload} />
      {active && (
        <div className="term-mount" key={active.id}>
          <div className="term-host" ref={mount} />
        </div>
      )}
    </>
  );
}
