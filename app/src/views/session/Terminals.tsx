import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { useEffect, useRef, useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Button, Empty, Icon, MockTag } from "../../components/ui";
import { useAction, useQuery } from "../../lib/hooks";
import type { Session, TerminalInfo } from "../../types";

const SCROLLBACK = 5000; // spec §3.4

/**
 * A terminal outlives the tab that shows it: the xterm instance (buffer + scrollback)
 * lives here in a detached host element, and the React view only mounts that element.
 * The GPU renderer exists only while the terminal is on screen.
 */
interface Live {
  term: Terminal;
  fit: FitAddon;
  host: HTMLDivElement;
  webgl: WebglAddon | null;
  detach: () => void;
}
const live = new Map<string, Live>();

const css = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();

function ensure(id: string): Live {
  let t = live.get(id);
  if (t) return t;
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
  const host = document.createElement("div");
  host.className = "term-host";
  const detach = api.terminalAttach(id, (data) => term.write(data));
  const input = term.onData((data) => void api.terminalWrite(id, data));
  const resize = term.onResize(({ cols, rows }) => void api.terminalResize(id, cols, rows));
  t = { term, fit, host, webgl: null, detach: () => (detach(), input.dispose(), resize.dispose()) };
  live.set(id, t);
  return t;
}

function show(t: Live, into: HTMLElement) {
  into.replaceChildren(t.host);
  if (!t.term.element) t.term.open(t.host);
  if (!t.webgl) {
    try {
      const webgl = new WebglAddon();
      webgl.onContextLoss(() => hide(t));
      t.term.loadAddon(webgl);
      t.webgl = webgl;
    } catch {
      // No WebGL2: xterm keeps its DOM renderer.
    }
  }
  t.fit.fit();
  t.term.focus();
}

/** Drops the WebGL context and its glyph atlas; the buffer stays so the tab can come back. */
function hide(t: Live) {
  t.webgl?.dispose();
  t.webgl = null;
}

function destroy(id: string) {
  const t = live.get(id);
  if (!t) return;
  hide(t);
  t.detach();
  t.term.dispose();
  live.delete(id);
}

export function Terminals({ session }: { session: Session }) {
  const app = useApp();
  const list = useQuery(() => api.terminalsList(session.id), [session.id]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [run, busy] = useAction(app.fail);
  const mount = useRef<HTMLDivElement>(null);
  const terminals = list.data ?? [];
  const active = terminals.find((t) => t.id === activeId) ?? terminals[0];

  useEffect(() => {
    const el = mount.current;
    if (!active || !el) return;
    const t = ensure(active.id);
    show(t, el);
    const observer = new ResizeObserver(() => t.fit.fit());
    observer.observe(el);
    return () => {
      observer.disconnect();
      hide(t);
      t.host.remove();
    };
  }, [active?.id]);

  const open = () =>
    run(async () => {
      const t: TerminalInfo = await api.terminalOpen(session.id);
      list.reload();
      setActiveId(t.id);
    });
  const close = (id: string) =>
    run(async () => {
      destroy(id);
      await api.terminalClose(id);
      list.reload();
    });

  return (
    <div className="panel panel-fill terminals">
      <div className="panel-strip">
        <div className="term-tabs" role="tablist" aria-label="Terminals">
          {terminals.map((t) => (
            <span key={t.id} className="term-tab" role="tab" aria-selected={t.id === active?.id}>
              <button type="button" className="term-tab-name" onClick={() => setActiveId(t.id)}>
                <Icon name="terminal" size={13} />
                {t.title}
              </button>
              <button type="button" className="icon-btn" aria-label={`Close ${t.title}`} onClick={() => close(t.id)}>
                <Icon name="x" size={12} />
              </button>
            </span>
          ))}
          <Button variant="ghost" icon="plus" busy={busy} onClick={open}>
            New terminal
          </Button>
        </div>
        <span className="mono strip-path">{session.cwd ?? "no folder"}</span>
        <MockTag of="terminalOpen" />
      </div>
      {active ? (
        <div className="term-mount" ref={mount} />
      ) : (
        <Empty title="No terminal open" hint={session.cwd ? `A new terminal starts in ${session.cwd}.` : "This session has no folder; a terminal starts in your home directory."} />
      )}
    </div>
  );
}
