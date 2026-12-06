import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { useEffect, useRef, useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Button, Empty, Icon } from "../../components/ui";
import { useAction, useQuery } from "../../lib/hooks";
import type { Session, TerminalInfo } from "../../types";

const SCROLLBACK = 5000; // spec §3.4; the backend keeps the same number of lines
const [COLS, ROWS] = [80, 24]; // until the first fit

const css = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();
const label = (t: TerminalInfo, index: number) => `${t.cmd?.[0] ?? "shell"} ${index + 1}${t.running ? "" : " (exited)"}`;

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

export function Terminals({ session }: { session: Session }) {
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

  return (
    <div className="panel panel-fill terminals">
      <div className="panel-strip">
        <div className="term-tabs" role="tablist" aria-label="Terminals">
          {terminals.map((t, i) => (
            <span key={t.id} className="term-tab" role="tab" aria-selected={t.id === active?.id}>
              <button type="button" className="term-tab-name" onClick={() => setActiveId(t.id)}>
                <Icon name="terminal" size={13} />
                {label(t, i)}
              </button>
              <button type="button" className="icon-btn" aria-label={`Close ${label(t, i)}`} onClick={() => close(t.id)}>
                <Icon name="x" size={12} />
              </button>
            </span>
          ))}
          <Button variant="ghost" icon="plus" busy={busy} onClick={open}>
            New terminal
          </Button>
        </div>
        <span className="mono strip-path">{session.cwd ?? "no folder"}</span>
      </div>
      {list.error && <p className="inline-error">{list.error}</p>}
      {active ? (
        <div className="term-mount" key={active.id}>
          <div className="term-host" ref={mount} />
        </div>
      ) : (
        <Empty title="No terminal open" hint={session.cwd ? `A new terminal starts in ${session.cwd}.` : "This session has no folder; a terminal starts in your home directory."} />
      )}
    </div>
  );
}
