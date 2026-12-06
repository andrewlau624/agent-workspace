import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { useEffect, useRef, useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Icon, IconButton } from "../../components/ui";
import { useAction, useQuery } from "../../lib/hooks";
import type { Session, TerminalInfo } from "../../types";

const SCROLLBACK = 5000; // spec §3.4; the backend keeps the same number of lines
const [COLS, ROWS] = [80, 24]; // until the first fit

const css = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();
const label = (t: TerminalInfo, index: number) => `${t.cmd?.[0] ?? "Shell"} ${index + 1}`;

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
      theme: { background: css("--term-bg"), foreground: css("--term-fg"), cursor: css("--term-fg"), selectionBackground: css("--term-select") },
    });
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
      if (event.type === "output") return term.write(event.bytes);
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
      detach();
      input.dispose();
      resize.dispose();
      term.dispose();
    };
  }, [id, mount]);
}

/** The terminals of the session's folder, in the side panel: one tab each. Opening the panel with none starts one. */
export function Terminals({ session, onClose }: { session: Session; onClose: () => void }) {
  const app = useApp();
  const list = useQuery(() => api.terminalsList(session.cwd), [session.cwd]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [run, busy] = useAction(app.fail);
  const mount = useRef<HTMLDivElement>(null);
  const terminals = list.data ?? [];
  const active = terminals.find((t) => t.id === activeId) ?? terminals[0];
  useTerminal(active?.id, mount, app.fail, list.reload);

  const open = () =>
    run(async () => {
      const t = await api.terminalOpen(session.cwd, COLS, ROWS);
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

  return (
    <>
      <div className="side-panel-head terminals" role="tablist" aria-label="Terminals">
        {terminals.map((t, i) => (
          <span key={t.id} className="tab" role="tab" aria-selected={t.id === active?.id} onClick={() => setActiveId(t.id)}>
            <Icon name="terminal" size={13} />
            <span className="tab-title">{label(t, i)}</span>
            <button type="button" className="tab-close" aria-label={`Close ${label(t, i)}`} onClick={(e) => (e.stopPropagation(), void close(t.id))}>
              <Icon name="x" size={12} />
            </button>
          </span>
        ))}
        <IconButton icon="plus" label="New terminal" disabled={busy} onClick={open} />
        <span className="tabstrip-end">
          <IconButton icon="x" label="Close" onClick={onClose} />
        </span>
      </div>
      {list.error && <p className="inline-error">{list.error}</p>}
      {active && (
        <div className="term-mount" key={active.id}>
          <div className="term-host" ref={mount} />
        </div>
      )}
    </>
  );
}
