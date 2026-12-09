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
import { terminalChoices, type TerminalChoice } from "../../lib/places";
import { RunInPlaces, type PlannedRun } from "./RunInPlaces";
import { takeTerminalAsk, useTerminalAsked } from "../../lib/terminalAsk";
import { usePanelMenu } from "./panel/menu";
import { cssVar, tokenPx } from "../../lib/tokens";

const SCROLLBACK = 5000; // spec §3.4; the backend keeps the same number of lines
const [COLS, ROWS] = [80, 24]; // until the first fit

/** A colour token as sRGB: xterm's WebGL renderer misreads `oklch()` (the whole screen came out in the selection colour). */
const rgb = (name: string) => {
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 1;
  const g = canvas.getContext("2d", { willReadFrequently: true });
  if (!g) return cssVar(name);
  g.fillStyle = cssVar(name);
  g.fillRect(0, 0, 1, 1);
  const [r, gr, b] = g.getImageData(0, 0, 1, 1).data;
  return `rgb(${r}, ${gr}, ${b})`;
};
const theme = () => ({ background: rgb("--term-bg"), foreground: rgb("--term-fg"), cursor: rgb("--term-fg"), selectionBackground: rgb("--term-select") });
// A terminal keeps the number it was given: closing "api · main 1" does not rename "api · main 2".
const numbers = new Map<string, number>();
const counters = new Map<string, number>();
/** The place's name ("repo · branch"), numbered when another open terminal is in the same folder. */
function label(t: TerminalInfo, name: string, all: TerminalInfo[]): string {
  if (!numbers.has(t.id)) {
    const n = (counters.get(t.cwd) ?? 0) + 1;
    counters.set(t.cwd, n);
    numbers.set(t.id, n);
  }
  return all.some((o) => o.id !== t.id && o.cwd === t.cwd) ? `${name} ${numbers.get(t.id)}` : name;
}
// Folders opened from "<repo> worktrees" that are not the session's places, per session: their terminals stay in its
// panel for as long as the terminals themselves live (the app's life).
const openedElsewhere = new Map<string, Set<string>>();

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
      fontFamily: cssVar("--font-mono"),
      fontSize: tokenPx("--text-sm"),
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

/**
 * The terminals of every place the session has (its folder, its pull requests' worktrees in any linked repo, its
 * project's and child sessions' folders, every worktree git lists for their repos, and any worktree of a linked repo it
 * opened one in), one tab each, two side by side on demand. Opening the panel with none starts one; "Open terminal in…"
 * from a session menu opens that one; "Run…" opens one per chosen place with a command typed in.
 */
export function Terminals({ session, onClose }: { session: Session; onClose?: () => void }) {
  const app = useApp();
  // Read again when the sessions' places or the tables they come from change, not on every write a working chat makes.
  const places = useQuery(() => api.sessionTerminalPlaces(session.id), [session.id, app.placesKey], `terminal-places:${session.id}`, ["workspaces", "work_items", "project_resources", "github_repos", "session_pr_links"]);
  const linked = useQuery(() => api.linkedRepoPlaces(), [], "linked-repo-places", ["github_repos", "workspaces"]);
  const choices = terminalChoices(session.cwd, places.data ?? [], linked.data);
  const elsewhere = openedElsewhere.get(session.id) ?? new Set<string>();
  const own = (cwd: string | null) => cwd === session.cwd || (places.data ?? []).some((p) => p.path === cwd);
  const folders = [...new Set([session.cwd, ...(places.data ?? []).map((p) => p.path), ...elsewhere])];
  const named = (cwd: string) => choices.find((c) => c.path === cwd)?.label ?? (cwd === "~" ? "Home" : baseName(cwd));
  const list = useQuery(async () => (await Promise.all(folders.map((cwd) => api.terminalsList(cwd)))).flat(), [folders.join("\n")]);
  const [activeId, setActiveId] = useState<string | null>(null);
  // Side by side: the terminal beside the active one, and which of the two the next tab click puts a terminal in.
  const [split, setSplit] = useState(false);
  const [besideId, setBesideId] = useState<string | null>(null);
  const [focus, setFocus] = useState<0 | 1>(0);
  const [running, setRunning] = useState(false);
  const [run] = useAction(app.fail);
  const mount = useRef<HTMLDivElement>(null);
  const mountBeside = useRef<HTMLDivElement>(null);
  const terminals = list.data ?? [];
  const active = terminals.find((t) => t.id === activeId) ?? terminals[0];
  const beside = split ? (terminals.find((t) => t.id === besideId && t.id !== active?.id) ?? terminals.find((t) => t.id !== active?.id)) : undefined;
  useTerminal(active?.id, mount, app.fail, list.reload);
  useTerminal(beside?.id, mountBeside, app.fail, list.reload);

  const remember = (cwd: string | null) => {
    if (cwd && !own(cwd)) openedElsewhere.set(session.id, new Set([...elsewhere, cwd]));
  };
  const open = (cwd: string | null = session.cwd) =>
    run(async () => {
      remember(cwd);
      const t = await api.terminalOpen(cwd, COLS, ROWS);
      list.reload();
      show(t.id);
    });
  /** Puts a terminal on screen: in the focused pane when two are shown, else as the one shown. */
  const show = (id: string) => {
    if (split && focus === 1) setBesideId(id);
    else setActiveId(id);
  };
  /** "Run…": a terminal per place, in order; the first two side by side. */
  const runIn = async (runs: PlannedRun[]) => {
    const opened: TerminalInfo[] = [];
    try {
      for (const r of runs) {
        remember(r.place.path);
        opened.push(await api.terminalRun(r.place.path, r.repo, r.command, COLS, ROWS));
      }
      setRunning(false);
    } catch (e) {
      app.fail(e instanceof Error ? e.message : String(e));
    }
    list.reload();
    const [first, second] = opened;
    if (first) setActiveId(first.id);
    if (second) (setBesideId(second.id), setSplit(true), setFocus(0));
  };
  const close = (id: string) =>
    run(async () => {
      await api.terminalClose(id);
      list.reload();
    });
  const first = useRef(true);
  const asked = useTerminalAsked(session.id);
  useEffect(() => {
    if (!list.data) return;
    const ask = takeTerminalAsk(session.id);
    if (ask) {
      first.current = false;
      return void open(ask.cwd);
    }
    if (!first.current) return;
    first.current = false;
    if (list.data.length === 0) void open();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [list.data, asked]);

  const toItem = (c: TerminalChoice, n: number): MenuItem => ({ label: c.label, title: c.title, hint: c.hint, section: c.section !== choices[n - 1]?.section ? c.section : undefined, onSelect: () => void open(c.path) });
  const starts: MenuItem[] = [
    ...choices.map(toItem),
    ...(linked.data === undefined && !linked.error ? [{ label: "Finding worktrees…", disabled: true, onSelect: () => {} }] : []),
  ];
  const runItem: MenuItem = { label: "Run…", icon: "play", title: "Run a command in each chosen place, each in its own terminal", onSelect: () => setRunning(true) };
  // One shell needs no tab row: "New terminal" and "Run…" are then in the panel's "…".
  const inPanel = usePanelMenu(terminals.length < 2 ? [runItem, ...starts] : []);
  const pane = (t: TerminalInfo, ref: React.RefObject<HTMLDivElement | null>, n: 0 | 1) => (
    <div className="term-mount" key={t.id} onMouseDown={() => setFocus(n)} title={split ? named(t.cwd) : undefined}>
      <div className="term-host" ref={ref} />
    </div>
  );

  return (
    <>
      {(terminals.length >= 2 || !inPanel || onClose) && (
      <div className="side-panel-head terminals" role="tablist" aria-label="Terminals">
        {terminals.map((t) => {
          const name = label(t, named(t.cwd), terminals);
          return (
            <span key={t.id} className="tab" role="tab" aria-selected={t.id === active?.id || t.id === beside?.id} title={t.command ? `${t.cwd}\n${t.command}` : t.cwd} onClick={() => (t.id === active?.id ? setFocus(0) : t.id === beside?.id ? setFocus(1) : show(t.id))}>
              <Icon name={t.command ? "play" : "terminal"} />
              <span className="tab-title">{name}</span>
              <button type="button" className="tab-close" aria-label={`Close ${name}`} onClick={(e) => (e.stopPropagation(), void close(t.id))}>
                <Icon name="x" size="sm" />
              </button>
            </span>
          );
        })}
        <Menu icon="plus" label="New terminal" items={starts} />
        <IconButton icon="play" label="Run…" onClick={() => setRunning(true)} />
        {terminals.length >= 2 && <IconButton icon="panel" label="Side by side" active={split} onClick={() => (setSplit(!split), setFocus(0))} />}
        {onClose && (
          <span className="tabstrip-end">
            <IconButton icon="x" label="Close" onClick={onClose} />
          </span>
        )}
      </div>
      )}
      <QueryError error={places.error ?? list.error} retry={places.error ? places.reload : list.reload} />
      {active && (
        // One element whether one or two are shown, so showing the second does not move the first's xterm.
        <div className="term-panes">
          {pane(active, mount, 0)}
          {beside && pane(beside, mountBeside, 1)}
        </div>
      )}
      {running && <RunInPlaces cwd={session.cwd} places={places.data ?? []} onClose={() => setRunning(false)} onRun={runIn} />}
    </>
  );
}
