// The floating panel beside the conversation: a card with its own tabs (views/session/panel/registry.tsx).
// Closed until asked for; its width and tab are remembered per session. It floats over the stage, inset on three sides;
// the conversation re-centres in the room left beside it, and is never squeezed below MIN_COLUMN: in a window too
// narrow for both, the panel lies over the conversation instead (SessionView reserves the room).
import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../../api";
import { IconButton, Menu, type MenuItem } from "../../components/ui";
import type { FileChange, Message, Session, SessionChanges } from "../../types";
import { PanelMenu } from "./panel/menu";
import { PANEL_TAB_IDS, PANEL_TABS, type PanelContext, type PanelTab } from "./panel/registry";
import { changeSize } from "./rows";
import { tokenPx } from "../../lib/tokens";

export type Tab = PanelTab;

export interface WorkspaceState {
  open: boolean;
  tab: Tab;
  width: number;
}
const key = (sessionId: string) => `cockpit.workspace.${sessionId}`;
/** The narrowest the conversation beside the panel may get before the panel lies over it instead. */
export const MIN_COLUMN = 560;
/** 480 was the old default, stored with every open and close: it is not a width anyone chose. */
const OLD_START = 480;
/** Default width and drag limits, from tokens.css. */
const limits = () => ({ MIN: tokenPx("--panel-min"), MAX: tokenPx("--panel-max"), START: tokenPx("--panel-w") });
export function useWorkspace(sessionId: string) {
  const load = (): WorkspaceState => {
    const { MIN, MAX, START } = limits();
    try {
      const v = JSON.parse(localStorage.getItem(key(sessionId)) ?? "null") as Partial<WorkspaceState> | null;
      return { open: v?.open === true, tab: v?.tab && PANEL_TAB_IDS.includes(v.tab) ? v.tab : "changes", width: typeof v?.width === "number" && v.width !== OLD_START ? Math.min(MAX, Math.max(MIN, v.width)) : START };
    } catch {
      return { open: false, tab: "changes", width: START };
    }
  };
  const [state, setState] = useState(load);
  const at = useRef(sessionId);
  if (at.current !== sessionId) ((at.current = sessionId), setState(load()));
  const set = (patch: Partial<WorkspaceState>) =>
    setState((now) => {
      const next = { ...now, ...patch };
      try {
        localStorage.setItem(key(sessionId), JSON.stringify(next));
      } catch {
        /* private mode: not remembered */
      }
      return next;
    });
  return [state, set] as const;
}

/** What the transcript's edits say changed, for a folder that is not a repository (or before git answers). */
function fromTranscript(messages: Message[]): SessionChanges {
  const files = new Map<string, FileChange>();
  for (const m of messages)
    for (const b of m.blocks) {
      if (b.type !== "tool_result" || b.detail?.kind !== "file_change" || b.is_error) continue;
      const d = b.detail;
      const size = changeSize(d);
      const f = files.get(d.file_path) ?? { path: d.file_path, status: d.created ? ("added" as const) : ("modified" as const), insertions: 0, deletions: 0, binary: false, hunks: [] };
      files.set(d.file_path, { ...f, insertions: f.insertions + size.add, deletions: f.deletions + size.del, hunks: [...f.hunks, ...(d.hunks.length || !d.content ? d.hunks : [{ old_start: 0, old_lines: 0, new_start: 1, new_lines: size.add, lines: d.content.replace(/\n$/, "").split("\n").map((l) => `+${l}`) }])] });
    }
  const list = [...files.values()];
  return { is_repo: false, branch: null, base: null, insertions: list.reduce((n, f) => n + f.insertions, 0), deletions: list.reduce((n, f) => n + f.deletions, 0), files: list };
}

/** The session's changes: git's answer for its folder, asked again when a turn ends or an edit lands; the transcript's edits otherwise. */
export function useChanges(session: Session, messages: Message[], turns: number): SessionChanges | null {
  const local = useMemo(() => fromTranscript(messages), [messages]);
  const edits = local.files.length + local.insertions + local.deletions;
  const [git, setGit] = useState<SessionChanges | null>(null);
  useEffect(() => setGit(null), [session.id]);
  useEffect(() => {
    let live = true;
    const t = setTimeout(() => void api.sessionChanges(session.id).then((c) => live && setGit(c), () => live && setGit(null)), 250);
    return () => ((live = false), clearTimeout(t));
  }, [session.id, turns, edits, session.state]);
  const use = git?.is_repo ? git : local;
  return use.files.length > 0 ? use : null;
}

interface WorkspaceProps {
  ctx: PanelContext;
  state: WorkspaceState;
  onChange: (patch: Partial<WorkspaceState>) => void;
}

/** The tabs there is something to show for, in order; one behind the "…" only while it is the open one. */
export const panelTabs = (ctx: PanelContext, open: Tab) => PANEL_TABS.filter((t) => (t.shown ? t.shown(ctx) : true) && (!t.behindMenu || t.id === open));

export function Workspace({ ctx, state, onChange }: WorkspaceProps) {
  const tabs = panelTabs(ctx, state.tab);
  const tab = tabs.find((t) => t.id === state.tab) ?? tabs[0]!;
  const drag = useRef<{ x: number; width: number } | null>(null);
  const { MIN, MAX } = limits();
  const clamp = (w: number) => Math.round(Math.min(MAX, Math.max(MIN, w)));
  // Escape closes the panel, unless something inside it (a menu, a field, the terminal) wants the key.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented || document.querySelector("[data-modal], .menu-pop")) return;
      const t = e.target as HTMLElement | null;
      if (t?.closest?.("[data-panel]") && !t.closest("input, textarea, .term-host, [contenteditable]")) onChange({ open: false });
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onChange]);
  // The open tab's own actions (panel/menu.ts), shown first in the "…".
  const [own, setOwn] = useState<MenuItem[] | null>(null);
  const others = PANEL_TABS.filter((t) => t.behindMenu && t.id !== tab.id).map((t, n): MenuItem => ({ label: t.label, onSelect: () => onChange({ tab: t.id }), section: n === 0 && own?.length ? "Panel" : undefined }));
  const Body = tab.Body;
  return (
    <aside className="panel" style={{ width: state.width }} data-panel data-workspace data-tab={tab.id} aria-label="Panel">
      <div
        className="panel-grip"
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize the panel"
        aria-valuenow={state.width}
        aria-valuemin={MIN}
        aria-valuemax={MAX}
        tabIndex={0}
        onPointerDown={(e) => ((drag.current = { x: e.clientX, width: state.width }), e.currentTarget.setPointerCapture(e.pointerId))}
        onPointerMove={(e) => drag.current && onChange({ width: clamp(drag.current.width + drag.current.x - e.clientX) })}
        onPointerUp={() => (drag.current = null)}
        onKeyDown={(e) => {
          if (e.key === "ArrowLeft" || e.key === "ArrowRight") (e.preventDefault(), onChange({ width: clamp(state.width + (e.key === "ArrowLeft" ? 1 : -1) * tokenPx("--space-6")) }));
        }}
      />
      <div className="panel-tabs" role="tablist" aria-label="Panel">
        {tabs.map((t) => (
          <button key={t.id} type="button" role="tab" aria-selected={t === tab} className="panel-tab" data-panel-tab={t.id} onClick={() => onChange({ tab: t.id })}>
            {t.label}
          </button>
        ))}
        <span className="panel-end">
          <Menu label="Panel actions" items={[...(own ?? []), ...others]} />
          <IconButton icon="x" label="Close the panel" onClick={() => onChange({ open: false })} />
        </span>
      </div>
      <PanelMenu.Provider value={setOwn}>
        <Body ctx={ctx} />
      </PanelMenu.Provider>
    </aside>
  );
}
