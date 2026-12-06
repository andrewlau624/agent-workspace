// A project's canvas: boxes for the project, its sessions, their artifacts and the user's notes and links,
// joined by thin curved lines. Hand-rolled (one CSS transform for pan/zoom, one SVG for the lines): no graph
// library, so it costs a few kilobytes and nothing while it is not on screen.
import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Markdown } from "../../components/Markdown";
import { Chip, IconButton, StateIcon } from "../../components/ui";
import { useKeys, useQuery, useStored } from "../../lib/hooks";
import { baseName, sessionTitle } from "../../lib/model";
import type { CanvasEdge, CanvasNode, Session, WorkItem } from "../../types";

export const CANVAS_SHORTCUTS = [
  { keys: "drag", label: "Move a box, or pan from the background" },
  { keys: "scroll", label: "Pan" },
  { keys: "⌘ scroll", label: "Zoom" },
  { keys: "drag a handle", label: "Draw a line to another box" },
  { keys: "double-click", label: "Open a session or artifact, or edit a note" },
  { keys: "n", label: "Add a note" },
  { keys: "⌫", label: "Delete the selected note or line" },
];

interface View {
  x: number;
  y: number;
  k: number;
}
type Point = { x: number; y: number };
type Gesture =
  | { kind: "pan"; from: Point; view: View }
  | { kind: "move"; id: string; from: Point; at: Point; moved: boolean }
  | { kind: "line"; id: string };

const [MIN_ZOOM, MAX_ZOOM] = [0.2, 2];
const PREVIEW_CHARS = 700;
const clamp = (k: number) => Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, k));
const curve = (a: Point, b: Point) => {
  const c = Math.max(60, Math.abs(b.x - a.x) / 2);
  return `M${a.x} ${a.y}C${a.x + c} ${a.y} ${b.x - c} ${b.y} ${b.x} ${b.y}`;
};
/** A line between two boxes: right edge to left edge, or, when the target is not to the right (a fork below its parent), a bracket down their left edges. */
function link(a: CanvasNode, b: CanvasNode): string {
  if (b.x >= a.x + a.w) return curve(out(a), into(b));
  const [p, q] = [into(a), into(b)];
  const c = Math.min(90, Math.max(48, Math.abs(q.y - p.y) / 5));
  return `M${p.x} ${p.y}C${p.x - c} ${p.y} ${q.x - c} ${q.y} ${q.x} ${q.y}`;
}
const out = (n: CanvasNode): Point => ({ x: n.x + n.w, y: n.y + n.h / 2 });
const into = (n: CanvasNode): Point => ({ x: n.x, y: n.y + n.h / 2 });
/** A preview is text only: a diagram would pull in the diagram renderer for a thumbnail. */
const preview = (text: string) => text.replace(/```mermaid[\s\S]*?```/g, "").trim().slice(0, PREVIEW_CHARS);

/** The last thing said in a session, refreshed whenever the session changes. */
const SessionPreview = memo(function SessionPreview({ id, stamp }: { id: string; stamp: string }) {
  const [text, setText] = useState("");
  useEffect(() => {
    let live = true;
    api.transcriptMessages(id).then(
      (messages) => {
        for (let i = messages.length - 1; i >= 0 && live; i--) {
          const said = messages[i]!.blocks.filter((b) => b.type === "text").map((b) => b.text).join("\n\n");
          if (said.trim()) return setText(preview(said));
        }
      },
      () => {},
    );
    return () => {
      live = false;
    };
  }, [id, stamp]);
  return <Markdown source={text} />;
});

const ArtifactPreview = memo(function ArtifactPreview({ id }: { id: string }) {
  const body = useQuery(() => api.artifactRead(id), [id]);
  if (!body.data) return null;
  return body.data.artifact.kind === "mermaid" ? <span className="mono node-quiet">{body.data.content.slice(0, PREVIEW_CHARS)}</span> : <Markdown source={preview(body.data.content)} />;
});

interface BoxProps {
  node: CanvasNode;
  item: WorkItem;
  session: Session | undefined;
  title: string;
  selected: boolean;
  target: boolean;
  editing: boolean;
  onEdited: (id: string, text: string) => void;
}
const Box = memo(function Box({ node, item, session, title, selected, target, editing, onEdited }: BoxProps) {
  const pill = node.kind === "session" || node.kind === "artifact";
  return (
    <div className={`node node-${node.kind}`} data-node={node.id} data-selected={selected || undefined} data-target={target || undefined} style={{ left: node.x, top: node.y, width: node.w, height: node.h }}>
      {pill && (
        <span className="node-pill">
          {session && <StateIcon state={session.state} />}
          <span className="chip-text">{title}</span>
        </span>
      )}
      <div className="node-body">
        {node.kind === "item" && (
          <>
            <span>{item.title}</span>
            {item.repo && (
              <Chip icon={item.kind === "pr" ? "pr" : item.kind === "issue" ? "issue" : "folder"} title={item.repo}>
                {baseName(item.repo)}
                {item.number ? ` #${item.number}` : ""}
              </Chip>
            )}
          </>
        )}
        {node.kind === "session" && node.ref_id && <SessionPreview id={node.ref_id} stamp={session?.updated_at ?? ""} />}
        {node.kind === "artifact" && node.ref_id && <ArtifactPreview id={node.ref_id} />}
        {(node.kind === "note" || node.kind === "link") &&
          (editing ? (
            <textarea
              className="node-edit"
              autoFocus
              defaultValue={node.text}
              aria-label={node.kind === "link" ? "Link" : "Note"}
              placeholder={node.kind === "link" ? "https://" : ""}
              onPointerDown={(e) => e.stopPropagation()}
              onKeyDown={(e) => (e.key === "Escape" || (e.key === "Enter" && (node.kind === "link" || e.metaKey))) && e.currentTarget.blur()}
              onBlur={(e) => onEdited(node.id, e.currentTarget.value.trim())}
            />
          ) : node.kind === "link" ? (
            <a className="link" href={node.text} target="_blank" rel="noreferrer" title={node.text} draggable={false}>
              {node.text.replace(/^https?:\/\/(www\.)?/, "").replace(/\/$/, "")}
            </a>
          ) : (
            node.text
          ))}
      </div>
      <span className="node-handle" data-handle={node.id} />
    </div>
  );
});

export function Canvas({ item, onOpen }: { item: WorkItem; onOpen: (tab: string) => void }) {
  const app = useApp();
  const loaded = useQuery(() => api.canvasLoad(item.id), [item.id]);
  const root = useRef<HTMLDivElement>(null);
  const [view, setView] = useStored<View | null>(`cockpit.canvas.${item.id}`, null);
  /** Positions the user has just dragged to, shown until the saved canvas says the same. */
  const [moved, setMoved] = useState<Record<string, Point>>({});
  const [selected, setSelected] = useState<{ node?: string; edge?: string }>({});
  const [editing, setEditing] = useState<string | null>(null);
  const [line, setLine] = useState<{ from: string; to: Point; target: string | null } | null>(null);
  const [panning, setPanning] = useState(false);
  const gesture = useRef<Gesture | null>(null);
  const fail = (e: unknown) => app.fail(e instanceof Error ? e.message : String(e));

  const nodes = (loaded.data?.nodes ?? []).map((n) => (moved[n.id] ? { ...n, ...moved[n.id] } : n));
  const byId = new Map(nodes.map((n) => [n.id, n]));
  const edges: CanvasEdge[] = loaded.data?.edges ?? [];
  const v: View = view ?? { x: 0, y: 0, k: 1 };

  const fit = useCallback(() => {
    const el = root.current;
    const all = loaded.data?.nodes ?? [];
    if (!el || all.length === 0) return;
    const [x0, y0] = [Math.min(...all.map((n) => n.x)), Math.min(...all.map((n) => n.y)) - 48];
    const [x1, y1] = [Math.max(...all.map((n) => n.x + n.w)), Math.max(...all.map((n) => n.y + n.h))];
    const k = clamp(Math.min((el.clientWidth - 160) / (x1 - x0), (el.clientHeight - 220) / (y1 - y0), 1));
    setView({ k, x: (el.clientWidth - (x1 - x0) * k) / 2 - x0 * k, y: (el.clientHeight - 60 - (y1 - y0) * k) / 2 - y0 * k });
  }, [loaded.data, setView]);
  // The first time a canvas is opened it is framed whole; after that it opens where it was left.
  useLayoutEffect(() => {
    if (!view && loaded.data) fit();
  }, [view, loaded.data, fit]);

  const zoomAt = (at: Point, k: number) => {
    const next = clamp(k);
    setView({ k: next, x: at.x - ((at.x - v.x) / v.k) * next, y: at.y - ((at.y - v.y) / v.k) * next });
  };
  const zoomBy = (factor: number) => root.current && zoomAt({ x: root.current.clientWidth / 2, y: root.current.clientHeight / 2 }, v.k * factor);
  const local = (e: { clientX: number; clientY: number }): Point => {
    const r = root.current!.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  };
  const world = (p: Point): Point => ({ x: (p.x - v.x) / v.k, y: (p.y - v.y) / v.k });

  // Wheel pans; with ⌘ or a pinch it zooms about the pointer. Not passive: the page behind must not scroll.
  const wheel = useRef<(e: WheelEvent) => void>(() => {});
  wheel.current = (e) => {
    e.preventDefault();
    if (e.ctrlKey || e.metaKey) zoomAt(local(e), v.k * Math.exp(-e.deltaY * 0.01));
    else setView({ ...v, x: v.x - e.deltaX, y: v.y - e.deltaY });
  };
  useEffect(() => {
    const el = root.current!;
    const on = (e: WheelEvent) => wheel.current(e);
    el.addEventListener("wheel", on, { passive: false });
    return () => el.removeEventListener("wheel", on);
  }, []);

  const down = (e: ReactPointerEvent) => {
    if (e.button !== 0) return;
    const t = e.target as HTMLElement;
    if (t.closest(".canvas-tools, .canvas-zoom, .node-edit")) return;
    const handle = t.closest<HTMLElement>("[data-handle]")?.dataset.handle;
    const node = t.closest<HTMLElement>("[data-node]")?.dataset.node;
    const edge = t.closest<SVGElement>("[data-edge]")?.dataset.edge;
    const at = local(e);
    if (handle) {
      gesture.current = { kind: "line", id: handle };
      setLine({ from: handle, to: world(at), target: null });
    } else if (node) {
      const n = byId.get(node)!;
      gesture.current = { kind: "move", id: node, from: at, at: { x: n.x, y: n.y }, moved: false };
      setSelected({ node });
    } else if (edge) {
      setSelected({ edge });
      return;
    } else {
      gesture.current = { kind: "pan", from: at, view: v };
      setSelected({});
      setPanning(true);
    }
    try {
      root.current?.setPointerCapture(e.pointerId);
    } catch {
      // A synthetic pointer (the dev self-test) cannot be captured; the gesture works without it.
    }
  };
  const move = (e: ReactPointerEvent) => {
    const g = gesture.current;
    if (!g) return;
    const at = local(e);
    if (g.kind === "pan") setView({ ...g.view, x: g.view.x + at.x - g.from.x, y: g.view.y + at.y - g.from.y });
    else if (g.kind === "move") {
      const [dx, dy] = [(at.x - g.from.x) / v.k, (at.y - g.from.y) / v.k];
      if (!g.moved && Math.hypot(dx, dy) * v.k < 3) return;
      g.moved = true;
      setMoved((m) => ({ ...m, [g.id]: { x: Math.round(g.at.x + dx), y: Math.round(g.at.y + dy) } }));
    } else {
      const over = document.elementFromPoint(e.clientX, e.clientY)?.closest<HTMLElement>("[data-node]")?.dataset.node;
      setLine({ from: g.id, to: world(at), target: over && over !== g.id ? over : null });
    }
  };
  const up = () => {
    const g = gesture.current;
    gesture.current = null;
    setPanning(false);
    if (g?.kind === "move" && g.moved) {
      const n = byId.get(g.id);
      if (n) void api.canvasPlace(n.id, n.x, n.y, n.w, n.h).then(loaded.reload, fail);
    } else if (g?.kind === "line") {
      const target = line?.target;
      setLine(null);
      if (target && !edges.some((x) => x.from_node === g.id && x.to_node === target)) void api.canvasConnect(g.id, target).then(loaded.reload, fail);
    }
  };
  // A dragged position is forgotten once the saved canvas has it.
  useEffect(() => {
    setMoved((m) => {
      const rest = Object.entries(m).filter(([id, p]) => {
        const saved = loaded.data?.nodes.find((n) => n.id === id);
        return !(saved && saved.x === p.x && saved.y === p.y);
      });
      return rest.length === Object.keys(m).length ? m : Object.fromEntries(rest);
    });
  }, [loaded.data]);

  const add = (kind: "note" | "link") => {
    const el = root.current!;
    const centre = world({ x: el.clientWidth / 2, y: el.clientHeight / 2 });
    void api.canvasAdd(item.id, kind, "", Math.round(centre.x - 130), Math.round(centre.y - 80)).then((id) => {
      loaded.reload();
      setSelected({ node: id });
      setEditing(id);
    }, fail);
  };
  const onEdited = useCallback(
    (id: string, text: string) => {
      setEditing(null);
      // A note left empty is not kept.
      void (text ? api.canvasSetText(id, text) : api.canvasRemove(id)).then(loaded.reload, (e) => app.fail(String(e)));
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [loaded.reload],
  );
  const picked = selected.node ? byId.get(selected.node) : undefined;
  const pickedEdge = edges.find((e) => e.id === selected.edge && e.origin === "user");
  const removable = (picked && (picked.kind === "note" || picked.kind === "link")) || pickedEdge;
  const remove = () => {
    if (pickedEdge) void api.canvasDisconnect(pickedEdge.id).then(loaded.reload, fail);
    else if (picked && removable) void api.canvasRemove(picked.id).then(loaded.reload, fail);
    setSelected({});
  };
  useKeys({ Backspace: removable ? remove : undefined, Delete: removable ? remove : undefined, n: () => add("note") });

  const open = (e: React.MouseEvent) => {
    const node = byId.get((e.target as HTMLElement).closest<HTMLElement>("[data-node]")?.dataset.node ?? "");
    if (!node) return;
    if (node.kind === "session" && node.ref_id) onOpen(`s:${node.ref_id}`);
    else if (node.kind === "artifact" && node.ref_id) onOpen(`a:${node.ref_id}`);
    else if (node.kind === "note" || node.kind === "link") setEditing(node.id);
    else if (node.kind === "item") onOpen("dashboard");
  };

  const artifacts = useQuery(() => api.artifactsList({ work_item_id: item.id }), [item.id]);
  const titleOf = (n: CanvasNode) => {
    if (n.kind === "session") {
      const s = app.sessions.find((x) => x.id === n.ref_id);
      return s ? sessionTitle(s, app.prompts) : "";
    }
    return n.kind === "artifact" ? (artifacts.data?.find((a) => a.id === n.ref_id)?.title ?? "") : "";
  };
  const from = line && byId.get(line.from);

  return (
    <div className="canvas" ref={root} data-panning={panning || undefined} style={{ backgroundSize: `${24 * v.k}px ${24 * v.k}px`, backgroundPosition: `${v.x}px ${v.y}px` }} onPointerDown={down} onPointerMove={move} onPointerUp={up} onPointerCancel={up} onDoubleClick={open}>
      {loaded.error && <p className="inline-error">{loaded.error}</p>}
      <div className="canvas-world" style={{ transform: `translate(${v.x}px, ${v.y}px) scale(${v.k})` }}>
        <svg className="canvas-edges" aria-hidden="true">
          {edges.map((e) => {
            const [a, b] = [byId.get(e.from_node), byId.get(e.to_node)];
            if (!a || !b) return null;
            const d = link(a, b);
            return (
              <g key={e.id} data-edge={e.origin === "user" ? e.id : undefined}>
                <path className="edge" d={d} data-selected={selected.edge === e.id || undefined} />
                {e.origin === "user" && <path className="edge-hit" d={d} />}
              </g>
            );
          })}
          {from && line && <path className="edge" d={curve(out(from), line.to)} />}
        </svg>
        {nodes.map((n) => (
          <Box key={n.id} node={n} item={item} session={n.kind === "session" ? app.sessions.find((s) => s.id === n.ref_id) : undefined} title={titleOf(n)} selected={selected.node === n.id} target={line?.target === n.id} editing={editing === n.id} onEdited={onEdited} />
        ))}
      </div>

      <div className="canvas-tools" role="toolbar" aria-label="Canvas">
        <IconButton icon="note" label="Add a note" size={18} onClick={() => add("note")} />
        <IconButton icon="link" label="Add a link" size={18} onClick={() => add("link")} />
        <IconButton icon="trash" label="Delete" size={18} disabled={!removable} onClick={remove} />
      </div>
      <div className="canvas-zoom">
        <IconButton icon="fit" label="Fit" onClick={fit} />
        <IconButton icon="zoom-in" label="Zoom in" onClick={() => zoomBy(1.25)} />
        <span className="canvas-zoom-level">{Math.round(v.k * 100)}%</span>
        <IconButton icon="zoom-out" label="Zoom out" onClick={() => zoomBy(0.8)} />
      </div>
    </div>
  );
}
