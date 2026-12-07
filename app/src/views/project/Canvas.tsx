// A project's canvas: boxes for the project, its sessions, their artifacts and the user's notes and links,
// joined by thin curved lines. Hand-rolled (one CSS transform for pan/zoom, one SVG for the lines): no graph
// library, so it costs a few kilobytes and nothing while it is not on screen.
//
// Gestures never capture the pointer: a captured pointer retargets `click` and `dblclick` to the capturing
// element (Chrome) and a double-click on a box is lost. While a gesture runs, move and up are read from the window.
import "../../styles/canvas.css";
import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Markdown } from "../../components/Markdown";
import { Button, Chip, Icon, IconButton, Live, StateIcon } from "../../components/ui";
import { useQuery } from "../../lib/hooks";
import { baseName, KIND_LABEL, sessionTitle } from "../../lib/model";
import type { CanvasEdge, CanvasNode, InboxAnswer, InboxItem, Session, WorkItem } from "../../types";

export const CANVAS_SHORTCUTS = [
  { keys: "drag", label: "Move a box, or pan from the background" },
  { keys: "scroll · space drag", label: "Pan" },
  { keys: "⌘ scroll · pinch", label: "Zoom" },
  { keys: "⌘0 · ⌘1", label: "Zoom to 100% · fit everything" },
  { keys: "⇧ click · ⇧ drag", label: "Add to the selection · select an area" },
  { keys: "drag a handle", label: "Draw a line to another box" },
  { keys: "drag an edge", label: "Resize a box" },
  { keys: "double-click", label: "Open a session or artifact, edit a note, or add a note on the background" },
  { keys: "n", label: "Add a note" },
  { keys: "arrows", label: "Nudge the selection (⇧ for 10)" },
  { keys: "⌫", label: "Delete the selected notes or line" },
  { keys: "⌘Z · ⇧⌘Z", label: "Undo · redo" },
  { keys: "esc", label: "Clear the selection" },
];

interface View {
  x: number;
  y: number;
  k: number;
}
type Point = { x: number; y: number };
type Rect = { x: number; y: number; w: number; h: number };
type Side = "e" | "s" | "w" | "n";
type Rects = Record<string, Rect>;
/** `from` is where the press landed on the canvas element, `last` where the pointer is in the window now. */
type Press = { from: Point; last: Point; moved: boolean };
type Gesture = Press &
  (
    | { kind: "pan"; view: View; forced: boolean }
    | { kind: "move"; ids: string[]; start: Point; orig: Rects; now: Rects; hit: string; shift: boolean; wasSelected: boolean }
    | { kind: "size"; id: string; dir: string; start: Point; orig: Rect; now: Rect }
    | { kind: "line"; id: string; side: Side }
    | { kind: "marquee"; start: Point; keep: string[] }
  );
/** What was made or removed, as it stood: enough to put it back. */
type Snap = { nodes: CanvasNode[]; edges: CanvasEdge[] };
type Step = { kind: "place"; before: Rects; after: Rects; nudgedAt?: number } | { kind: "create" | "delete"; snap: Snap } | { kind: "text"; id: string; before: string; after: string };

const [MIN_ZOOM, MAX_ZOOM] = [0.2, 2];
/** The most one wheel event may zoom: a mouse notch reports 100 px or more, a trackpad a few. */
const WHEEL_STEP = 1.1;
const BUTTON_STEP = 1.2;
const PREVIEW_CHARS = 700;
const PREVIEW_LINES = 6;
const PREVIEW_EVERY_MS = 4000;
const [MIN_W, MIN_H] = [180, 72];
const [NOTE_W, NOTE_H] = [260, 160];
const DRAG_PX = 3;
const [EDGE_PX, EDGE_SPEED] = [36, 14];
const PLACE_AFTER_MS = 150;
const SIDES: Side[] = ["e", "s", "w", "n"];
const DIRS = ["n", "e", "s", "w", "ne", "se", "sw", "nw"];
const INTERACTIVE = "button, a, input, textarea, select, [contenteditable=''], [contenteditable='true'], [data-ask]";
const NORMAL: Record<Side, Point> = { n: { x: 0, y: -1 }, e: { x: 1, y: 0 }, s: { x: 0, y: 1 }, w: { x: -1, y: 0 } };

const clamp = (k: number) => Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, k));
const rectOf = (n: Rect): Rect => ({ x: n.x, y: n.y, w: n.w, h: n.h });
const sameRect = (a: Rect, b: Rect) => a.x === b.x && a.y === b.y && a.w === b.w && a.h === b.h;
const isTyping = (t: EventTarget | null) => t instanceof HTMLElement && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName));
const anchor = (r: Rect, s: Side): Point => (s === "n" ? { x: r.x + r.w / 2, y: r.y } : s === "s" ? { x: r.x + r.w / 2, y: r.y + r.h } : s === "w" ? { x: r.x, y: r.y + r.h / 2 } : { x: r.x + r.w, y: r.y + r.h / 2 });
const curve = (a: Point, b: Point) => {
  const c = Math.max(60, Math.abs(b.x - a.x) / 2);
  return `M${a.x} ${a.y}C${a.x + c} ${a.y} ${b.x - c} ${b.y} ${b.x} ${b.y}`;
};
/** A curve that leaves `a` and arrives at `b` square to the sides it touches. With no arrival side (a line still being drawn) it just ends there. */
function bend(a: Point, sa: Side, b: Point, sb: Side | null): string {
  const c = Math.max(40, Math.min(160, Math.hypot(b.x - a.x, b.y - a.y) / 2));
  const [p, q] = [NORMAL[sa], sb ? NORMAL[sb] : { x: 0, y: 0 }];
  return `M${a.x} ${a.y}C${a.x + p.x * c} ${a.y + p.y * c} ${b.x + q.x * c} ${b.y + q.y * c} ${b.x} ${b.y}`;
}
/** The pair of sides two boxes are closest by. */
function nearest(a: Rect, b: Rect): [Side, Side] {
  let best: [Side, Side] = ["e", "w"];
  let least = Infinity;
  for (const sa of SIDES)
    for (const sb of SIDES) {
      const [p, q] = [anchor(a, sa), anchor(b, sb)];
      const d = Math.hypot(p.x - q.x, p.y - q.y);
      if (d < least) [best, least] = [[sa, sb], d];
    }
  return best;
}
/**
 * A line between two boxes. One the user drew joins the nearest sides. One drawn from the data runs right edge to
 * left edge, or, when the target is not to the right (a fork below its parent), as a bracket down their left edges.
 */
function link(a: Rect, b: Rect, user: boolean): string {
  if (user) {
    const [sa, sb] = nearest(a, b);
    return bend(anchor(a, sa), sa, anchor(b, sb), sb);
  }
  if (b.x >= a.x + a.w) return curve(anchor(a, "e"), anchor(b, "w"));
  const [p, q] = [anchor(a, "w"), anchor(b, "w")];
  const c = Math.min(90, Math.max(48, Math.abs(q.y - p.y) / 5));
  return `M${p.x} ${p.y}C${p.x - c} ${p.y} ${q.x - c} ${q.y} ${q.x} ${q.y}`;
}
/** A preview is text only: a diagram would pull in the diagram renderer for a thumbnail. */
const preview = (text: string) => text.replace(/```mermaid[\s\S]*?```/g, "").trim().slice(0, PREVIEW_CHARS);
function readView(key: string): View | null {
  try {
    const v = JSON.parse(localStorage.getItem(key) ?? "null") as View | null;
    return v && [v.x, v.y, v.k].every(Number.isFinite) ? { x: v.x, y: v.y, k: clamp(v.k) } : null;
  } catch {
    return null;
  }
}

/** The last thing said in a session. A working session changes many times a second: the transcript is read at most once every few seconds. */
const SessionPreview = memo(function SessionPreview({ id, stamp }: { id: string; stamp: string }) {
  const [text, setText] = useState("");
  const read = useRef(0);
  useEffect(() => {
    let live = true;
    const timer = setTimeout(
      () => {
        read.current = Date.now();
        api.transcriptMessages(id).then(
          (messages) => {
            for (let i = messages.length - 1; i >= 0 && live; i--) {
              const said = messages[i]!.blocks.filter((b) => b.type === "text").map((b) => b.text).join("\n\n");
              // The last few lines: where the session is now, not how its answer began.
              if (said.trim()) return setText(preview(said.trim().split("\n").filter((l) => l.trim()).slice(-PREVIEW_LINES).join("\n\n")));
            }
          },
          () => {},
        );
      },
      Math.max(0, read.current + PREVIEW_EVERY_MS - Date.now()),
    );
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [id, stamp]);
  return <Markdown source={text} />;
});

const ArtifactPreview = memo(function ArtifactPreview({ id }: { id: string }) {
  const body = useQuery(() => api.artifactRead(id), [id]);
  if (body.error) return <span className="node-quiet">{body.error}</span>;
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
  /** `null` when the edit was cancelled. */
  onEdited: (id: string, text: string | null) => void;
}
/** A box is exactly as big as its stored size; what does not fit fades out at the bottom. */
const Box = memo(function Box({ node, item, session, title, selected, target, editing, onEdited }: BoxProps) {
  const pill = node.kind === "session" || node.kind === "artifact";
  const text = node.kind === "note" || node.kind === "link";
  const cancelled = useRef(false);
  return (
    <div className={`node node-${node.kind}`} data-node={node.id} data-selected={selected || undefined} data-target={target || undefined} data-editing={editing || undefined} style={{ left: node.x, top: node.y, width: node.w, height: node.h }}>
      {pill && (
        <span className="node-pill">
          <Icon name={node.kind === "session" ? "chat" : "file"} size={13} />
          <span className="chip-text">{title}</span>
          {session && (session.state === "working" ? <Live /> : <StateIcon state={session.state} size={13} />)}
        </span>
      )}
      <div className="node-body">
        {text && !editing && (
          <span className="node-mark">
            <Icon name={node.kind === "link" ? "link" : "note"} size={12} />
          </span>
        )}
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
        {text &&
          (editing ? (
            <>
              {/* The strip above the text is what a box being edited is dragged by. */}
              <span className="node-grip" aria-hidden="true" />
              <textarea
                className="node-edit"
                autoFocus
                defaultValue={node.text}
                aria-label={node.kind === "link" ? "Link" : "Note"}
                placeholder={node.kind === "link" ? "https://" : ""}
                onKeyDown={(e) => {
                  if (e.key === "Escape") (e.stopPropagation(), (cancelled.current = true), e.currentTarget.blur());
                  else if (e.key === "Enter" && (node.kind === "link" || e.metaKey || e.ctrlKey)) (e.preventDefault(), e.currentTarget.blur());
                }}
                onBlur={(e) => onEdited(node.id, cancelled.current ? null : e.currentTarget.value.trim())}
              />
            </>
          ) : node.kind === "link" ? (
            <a className="link" href={node.text} target="_blank" rel="noreferrer" title={node.text} draggable={false}>
              {node.text.replace(/^https?:\/\/(www\.)?/, "").replace(/\/$/, "")}
            </a>
          ) : (
            node.text
          ))}
      </div>
      {DIRS.map((d) => (
        <span key={d} className="node-resize" data-resize={node.id} data-dir={d} />
      ))}
      {SIDES.map((s) => (
        <span key={s} className="node-handle" data-handle={node.id} data-side={s} />
      ))}
    </div>
  );
});

const [ASK_W, ASK_H, ASK_GAP] = [260, 132, 28];
const hits = (a: Rect, b: Rect) => a.x < b.x + b.w + 12 && b.x < a.x + a.w + 12 && a.y < b.y + b.h + 12 && b.y < a.y + a.h + 12;
/** Where the action boxes go: under their session, else beside it, else further down, never on top of a box or of each other. Derived on every render; nothing is stored. */
function placeAsks(asks: InboxItem[], sessionNode: (id: string) => CanvasNode | undefined, boxes: Rect[], heights: Record<string, number>): { ask: InboxItem; from: CanvasNode; at: Point; h: number }[] {
  // A session's title pill sits above its box, so the space a box takes starts a little higher than the box.
  const taken = boxes.map((b) => ({ ...b, y: b.y - 32, h: b.h + 32 }));
  return asks.flatMap((ask) => {
    const from = ask.session_id ? sessionNode(ask.session_id) : undefined;
    if (!from) return [];
    const h = heights[ask.id] ?? ASK_H;
    const free = (p: Point) => !taken.some((r) => hits({ ...p, w: ASK_W, h }, r));
    const tries: Point[] = [{ x: from.x + 40, y: from.y + from.h + ASK_GAP }, { x: from.x + from.w + 48, y: from.y + from.h - 24 }, { x: from.x - ASK_W - 48, y: from.y + from.h - 24 }];
    let at = tries.find(free);
    for (let y = tries[0]!.y; !at; y += 40) if (free({ x: tries[0]!.x, y })) at = { x: tries[0]!.x, y };
    taken.push({ ...at, w: ASK_W, h });
    return [{ ask, from, at, h }];
  });
}

/** Something a session is waiting on, answerable where it stands. It goes away once answered. Several questions are asked one after another. */
function Ask({ ask, at, onFail, onSize }: { ask: InboxItem; at: Point; onFail: (e: unknown) => void; onSize: (id: string, height: number) => void }) {
  const el = useRef<HTMLDivElement>(null);
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [given, setGiven] = useState<Record<string, string | string[]>>({});
  const [picked, setPicked] = useState<string[]>([]);
  useLayoutEffect(() => {
    const box = el.current!;
    const seen = new ResizeObserver(() => onSize(ask.id, box.offsetHeight));
    seen.observe(box);
    return () => seen.disconnect();
  }, [ask.id, onSize]);
  const answer = (a: InboxAnswer) => (setBusy(true), void api.inboxAnswer(ask.id, a).catch((e) => (setBusy(false), onFail(e))));
  const questions = ask.payload.questions ?? [];
  const q = questions.find((x) => !(x.key in given));
  const say = (value: string | string[]) => {
    if (!q) return;
    const next = { ...given, [q.key]: value };
    setText("");
    setPicked([]);
    if (questions.every((x) => x.key in next)) answer({ type: "answers", answers: next });
    else setGiven(next);
  };
  const typed = Boolean(q && (q.options.length === 0 || q.multi_select || q.allow_custom));
  return (
    <div ref={el} className="node node-ask" data-ask={ask.id} style={{ left: at.x, top: at.y, width: ASK_W }} onPointerDown={(e) => e.stopPropagation()} onDoubleClick={(e) => e.stopPropagation()}>
      <span className="node-ask-kind">{KIND_LABEL[ask.kind]}</span>
      <span>{ask.title}</span>
      {q && questions.length > 1 && <span className="node-ask-question">{q.question}</span>}
      <span className="node-ask-actions">
        {ask.kind === "permission" && (
          <>
            <Button variant="primary" busy={busy} onClick={() => answer({ type: "allow" })}>
              Allow
            </Button>
            <Button busy={busy} onClick={() => answer({ type: "deny" })}>
              Deny
            </Button>
          </>
        )}
        {ask.kind === "decision" &&
          (ask.payload.options ?? []).map((o) => (
            <Button key={o} busy={busy} onClick={() => answer({ choice: o })}>
              {o}
            </Button>
          ))}
        {q?.options.map((o) =>
          q.multi_select ? (
            <Button key={o.label} busy={busy} aria-pressed={picked.includes(o.label)} onClick={() => setPicked(picked.includes(o.label) ? picked.filter((l) => l !== o.label) : [...picked, o.label])}>
              {o.label}
            </Button>
          ) : (
            <Button key={o.label} busy={busy} onClick={() => say(o.label)}>
              {o.label}
            </Button>
          ),
        )}
        {q && typed && (
          <form
            style={{ display: "contents" }}
            onSubmit={(e) => {
              e.preventDefault();
              const all = q.multi_select ? [...picked, ...(text.trim() ? [text.trim()] : [])] : text.trim();
              if (all.length) say(all);
            }}
          >
            <input className="input" aria-label="Answer" placeholder={q.options.length ? "Something else" : "Answer"} value={text} onChange={(e) => setText(e.target.value)} />
            <Button variant="primary" icon="arrow-up" type="submit" busy={busy} aria-label="Send" />
          </form>
        )}
      </span>
    </div>
  );
}

interface CanvasProps {
  item: WorkItem;
  onOpen: (tab: string) => void;
}
/** Each project has its own canvas state (view, selection, undo history): a different project is a different canvas. */
export function Canvas(props: CanvasProps) {
  return <Board key={props.item.id} {...props} />;
}

function Board({ item, onOpen }: CanvasProps) {
  const app = useApp();
  const loaded = useQuery(() => api.canvasLoad(item.id), [item.id]);
  const root = useRef<HTMLDivElement>(null);
  const viewKey = `cockpit.canvas.${item.id}`;
  // The view lives in a ref and is drawn once a frame: several wheel events between two frames all count.
  // It is written to storage when it comes to rest, not on every event.
  const [view, drawView] = useState<View | null>(() => readView(viewKey));
  const viewRef = useRef<View>(view ?? { x: 0, y: 0, k: 1 });
  const frame = useRef(0);
  const saveTimer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const setView = useCallback(
    (next: View, now = false) => {
      viewRef.current = next;
      if (now) drawView(next);
      else
        frame.current ||= requestAnimationFrame(() => {
          frame.current = 0;
          drawView(viewRef.current);
        });
      clearTimeout(saveTimer.current);
      saveTimer.current = setTimeout(() => localStorage.setItem(viewKey, JSON.stringify(viewRef.current)), 250);
    },
    [viewKey],
  );
  /** Places the user has just put boxes, shown until the saved canvas says the same. */
  const [local, setLocal] = useState<Record<string, Partial<Rect>>>({});
  const [askHeights, setAskHeights] = useState<Record<string, number>>({});
  const onAskSize = useCallback((id: string, height: number) => setAskHeights((h) => (h[id] === height ? h : { ...h, [id]: height })), []);
  const [sel, setSel] = useState<string[]>([]);
  const [selEdge, setSelEdge] = useState<string | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const [line, setLine] = useState<{ from: string; side: Side; to: Point; target: string | null } | null>(null);
  const [marquee, setMarquee] = useState<Rect | null>(null);
  const [panning, setPanning] = useState(false);
  const [space, setSpace] = useState(false);
  const gesture = useRef<Gesture | null>(null);
  const pointer = useRef<Point | null>(null);
  const auto = useRef(0);
  const fail = (e: unknown) => app.fail(e instanceof Error ? e.message : String(e));

  const nodes = (loaded.data?.nodes ?? []).map((n) => (local[n.id] ? { ...n, ...local[n.id] } : n));
  const byId = new Map(nodes.map((n) => [n.id, n]));
  const edges: CanvasEdge[] = loaded.data?.edges ?? [];
  const v: View = view ?? viewRef.current;
  /** Where every box is right now, ahead of the next render (two arrow keys can land before one). */
  const rects = useRef<Rects>({});
  rects.current = Object.fromEntries(nodes.map((n) => [n.id, rectOf(n)]));

  const toLocal = (p: { clientX: number; clientY: number } | Point): Point => {
    const r = root.current!.getBoundingClientRect();
    return "clientX" in p ? { x: p.clientX - r.left, y: p.clientY - r.top } : { x: p.x - r.left, y: p.y - r.top };
  };
  const world = (p: Point): Point => ({ x: (p.x - viewRef.current.x) / viewRef.current.k, y: (p.y - viewRef.current.y) / viewRef.current.k });
  const centre = (): Point => ({ x: root.current!.clientWidth / 2, y: root.current!.clientHeight / 2 });

  // ── view: fit, zoom, wheel, pinch ──
  const fit = useCallback(() => {
    const el = root.current;
    const all = Object.values(rects.current);
    if (!el || all.length === 0) return;
    const [x0, y0] = [Math.min(...all.map((n) => n.x)), Math.min(...all.map((n) => n.y)) - 40];
    const [x1, y1] = [Math.max(...all.map((n) => n.x + n.w)), Math.max(...all.map((n) => n.y + n.h))];
    const k = clamp(Math.min((el.clientWidth - 96) / (x1 - x0), (el.clientHeight - 160) / (y1 - y0), 1));
    cancelAnimationFrame(tween.current);
    setView({ k, x: (el.clientWidth - (x1 - x0) * k) / 2 - x0 * k, y: (el.clientHeight - 60 - (y1 - y0) * k) / 2 - y0 * k }, true);
  }, [setView]);
  // The first time a canvas is opened it is framed whole; after that it opens where it was left.
  useLayoutEffect(() => {
    if (!view && loaded.data) fit();
  }, [view, loaded.data, fit]);

  const zoomed = (from: View, at: Point, k: number): View => {
    const next = clamp(k);
    return { k: next, x: at.x - ((at.x - from.x) / from.k) * next, y: at.y - ((at.y - from.y) / from.k) * next };
  };
  const tween = useRef(0);
  const goal = useRef<number | null>(null);
  /** Buttons and keys glide to the new zoom; a second press while gliding adds to the first. */
  const zoomTo = (k: number, at: Point = centre()) => {
    const [from, to, t0] = [viewRef.current, clamp(k), performance.now()];
    goal.current = to;
    cancelAnimationFrame(tween.current);
    const step = (now: number) => {
      const t = Math.min(1, (now - t0) / 140);
      setView(zoomed(from, at, from.k * (to / from.k) ** (1 - (1 - t) ** 3)));
      if (t < 1) tween.current = requestAnimationFrame(step);
      else goal.current = null;
    };
    tween.current = requestAnimationFrame(step);
  };
  const zoomBy = (factor: number) => zoomTo((goal.current ?? viewRef.current.k) * factor);
  const stopTween = () => (cancelAnimationFrame(tween.current), (goal.current = null));

  const onWheel = (e: WheelEvent) => {
    // A note being edited scrolls its own text.
    const edit = (e.target as HTMLElement).closest?.<HTMLElement>(".node-edit");
    if (edit && edit.scrollHeight > edit.clientHeight && !e.ctrlKey && !e.metaKey) return;
    e.preventDefault();
    // Lines (Firefox, some mice) and pages are turned into pixels.
    const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? root.current!.clientHeight : 1;
    let [dx, dy] = [e.deltaX * unit, e.deltaY * unit];
    const now = viewRef.current;
    if (e.ctrlKey || e.metaKey) {
      stopTween();
      const factor = Math.min(WHEEL_STEP, Math.max(1 / WHEEL_STEP, Math.exp(-dy * 0.01)));
      setView(zoomed(now, toLocal(e), now.k * factor));
    } else {
      // Shift turns a plain mouse wheel sideways where the system has not already.
      if (e.shiftKey && dx === 0) [dx, dy] = [dy, 0];
      setView({ ...now, x: now.x - dx, y: now.y - dy });
    }
    const g = gesture.current;
    if (g && g.kind !== "pan") step(g);
  };
  // Safari and WKWebView report a trackpad pinch as gesture events (with the scale since it began), not as ctrl+wheel.
  const pinch = useRef<{ k: number } | null>(null);
  const onGesture = (e: Event) => {
    e.preventDefault();
    const g = e as Event & { scale?: number; clientX?: number; clientY?: number };
    if (e.type === "gesturestart") (stopTween(), (pinch.current = { k: viewRef.current.k }));
    else if (e.type === "gesturechange" && pinch.current && g.scale) setView(zoomed(viewRef.current, g.clientX === undefined ? centre() : toLocal({ clientX: g.clientX, clientY: g.clientY ?? 0 }), pinch.current.k * g.scale));
    else if (e.type === "gestureend") pinch.current = null;
  };

  // ── saving: places are written a moment after the last change, and at once when the canvas goes away ──
  const pending = useRef(new Map<string, Rect>());
  const placeTimer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const flush = (): Promise<void> => {
    clearTimeout(placeTimer.current);
    const jobs = [...pending.current];
    pending.current.clear();
    if (jobs.length === 0) return Promise.resolve();
    return Promise.all(jobs.map(([id, r]) => api.canvasPlace(id, r.x, r.y, r.w, r.h))).then(() => void loaded.reload(), fail);
  };
  const place = (next: Rects, now = false) => {
    rects.current = { ...rects.current, ...next };
    setLocal((m) => ({ ...m, ...next }));
    for (const [id, r] of Object.entries(next)) pending.current.set(id, r);
    clearTimeout(placeTimer.current);
    if (now) return flush();
    placeTimer.current = setTimeout(flush, PLACE_AFTER_MS);
    return Promise.resolve();
  };
  // A place is forgotten once the saved canvas has it, or the box is gone.
  useEffect(() => {
    if (!loaded.data) return;
    setLocal((m) => {
      const rest = Object.entries(m).filter(([id, p]) => {
        const saved = loaded.data!.nodes.find((n) => n.id === id);
        if (gesture.current || pending.current.has(id)) return true;
        return saved !== undefined && !(Object.keys(p) as (keyof Rect)[]).every((k) => saved[k] === p[k]);
      });
      return rest.length === Object.keys(m).length ? m : Object.fromEntries(rest);
    });
  }, [loaded.data]);

  // ── history ──
  /** Putting a removed box back gives it a new id: old ids in the history are followed to the current one. */
  const alias = useRef(new Map<string, string>());
  const cur = (id: string) => {
    while (alias.current.has(id)) id = alias.current.get(id)!;
    return id;
  };
  const past = useRef<Step[]>([]);
  const future = useRef<Step[]>([]);
  const record = (s: Step) => {
    past.current.push(s);
    if (past.current.length > 200) past.current.shift();
    future.current = [];
  };
  /** Changes run one after another, so an undo never overtakes the change it undoes. */
  const queue = useRef<Promise<unknown>>(Promise.resolve());
  const run = <T,>(job: () => Promise<T>): Promise<T | undefined> => {
    const p = queue.current.then(job);
    queue.current = p.catch(() => {});
    return p.then(
      (r) => (loaded.reload(), r),
      (e) => (fail(e), loaded.reload(), undefined),
    );
  };
  const destroy = async (snap: Snap) => {
    await flush();
    // A line goes with either of its boxes; only lines between boxes that stay are removed on their own.
    for (const e of snap.edges) if (!snap.nodes.some((n) => n.id === e.from_node || n.id === e.to_node)) await api.canvasDisconnect(cur(e.id));
    for (const n of snap.nodes) await api.canvasRemove(cur(n.id));
  };
  const restore = async (snap: Snap) => {
    for (const n of snap.nodes) {
      const id = await api.canvasAdd(item.id, n.kind, n.text, n.x, n.y);
      alias.current.set(cur(n.id), id);
      await api.canvasPlace(id, n.x, n.y, n.w, n.h);
    }
    for (const e of snap.edges) alias.current.set(cur(e.id), await api.canvasConnect(cur(e.from_node), cur(e.to_node)));
    setSel(snap.nodes.map((n) => cur(n.id)));
  };
  const apply = (s: Step, back: boolean) => {
    if (s.kind === "place") return run(() => place(Object.fromEntries(Object.entries(back ? s.before : s.after).map(([id, r]) => [cur(id), r])), true));
    if (s.kind === "text") return run(() => api.canvasSetText(cur(s.id), back ? s.before : s.after));
    return run(() => ((s.kind === "create") === back ? destroy(s.snap) : restore(s.snap)));
  };
  const undo = () => {
    const s = past.current.pop();
    if (!s) return;
    future.current.push(s);
    setSelEdge(null);
    void apply(s, true);
  };
  const redo = () => {
    const s = future.current.pop();
    if (!s) return;
    past.current.push(s);
    setSelEdge(null);
    void apply(s, false);
  };

  // ── changes ──
  /** Add a note or link centred on a point; one that would land exactly on another steps aside. */
  const add = (kind: "note" | "link", at: Point = world(centre()), then?: (id: string) => Promise<unknown>) => {
    let [x, y] = [Math.round(at.x - NOTE_W / 2), Math.round(at.y - NOTE_H / 2)];
    while (nodes.some((n) => Math.abs(n.x - x) < 12 && Math.abs(n.y - y) < 12)) [x, y] = [x + 24, y + 24];
    void run(async () => {
      const id = await api.canvasAdd(item.id, kind, "", x, y);
      await then?.(id);
      return id;
    }).then((id) => {
      if (!id) return;
      setSel([id]);
      setSelEdge(null);
      setEditing(id);
    });
  };
  const userEdgesOf = (ids: string[]) => edges.filter((e) => e.origin === "user" && (ids.includes(e.from_node) || ids.includes(e.to_node)));
  const edited = (id: string, text: string | null) => {
    setEditing(null);
    const node = byId.get(id);
    if (!node) return;
    const fresh = node.text === "";
    // A new note left empty or cancelled was never there. An existing one that is emptied is deleted, and undo brings it back.
    if (fresh && !text) return void (setSel((now) => now.filter((x) => x !== id)), run(() => api.canvasRemove(id)));
    if (text === null || text === node.text) return;
    if (!text) return removeNodes([node]);
    void run(() => api.canvasSetText(id, text));
    record(fresh ? { kind: "create", snap: { nodes: [{ ...node, text }], edges: userEdgesOf([id]) } } : { kind: "text", id, before: node.text, after: text });
  };
  const removeNodes = (gone: CanvasNode[], line?: CanvasEdge) => {
    const snap: Snap = { nodes: gone, edges: [...new Set([...userEdgesOf(gone.map((n) => n.id)), ...(line ? [line] : [])])] };
    record({ kind: "delete", snap });
    void run(() => destroy(snap));
  };
  const pickedEdge = edges.find((e) => e.id === selEdge && e.origin === "user");
  const removableNodes = sel.map((id) => byId.get(id)).filter((n): n is CanvasNode => n?.kind === "note" || n?.kind === "link");
  const removable = removableNodes.length > 0 || Boolean(pickedEdge);
  const remove = () => {
    if (!removable) return;
    removeNodes(removableNodes, pickedEdge);
    setSel(sel.filter((id) => !removableNodes.some((n) => n.id === id)));
    setSelEdge(null);
  };
  const joined = (a: string, b: string) => edges.some((e) => (e.from_node === a && e.to_node === b) || (e.from_node === b && e.to_node === a));
  const connect = (a: string, b: string) =>
    void run(async () => {
      const id = await api.canvasConnect(a, b);
      record({ kind: "create", snap: { nodes: [], edges: [{ id, from_node: a, to_node: b, origin: "user" }] } });
    });
  const open = (node: CanvasNode) => {
    if (node.kind === "session" && node.ref_id) onOpen(`s:${node.ref_id}`);
    else if (node.kind === "artifact" && node.ref_id) onOpen(`a:${node.ref_id}`);
    else if (node.kind === "note" || node.kind === "link") (setSel([node.id]), setSelEdge(null), setEditing(node.id));
    else if (node.kind === "item") onOpen("dashboard");
  };
  const nudge = (dx: number, dy: number) => {
    const ids = sel.filter((id) => rects.current[id]);
    if (ids.length === 0) return;
    const before = Object.fromEntries(ids.map((id) => [id, rects.current[id]!]));
    const after = Object.fromEntries(ids.map((id) => [id, { ...before[id]!, x: before[id]!.x + dx, y: before[id]!.y + dy }]));
    void place(after);
    // A run of arrow presses is one step to undo.
    const last = past.current.at(-1);
    if (last?.kind === "place" && last.nudgedAt && Date.now() - last.nudgedAt < 800 && Object.keys(last.after).join() === ids.join()) Object.assign(last, { after, nudgedAt: Date.now() });
    else record({ kind: "place", before, after, nudgedAt: Date.now() });
  };

  // ── pointer ──
  const nodeAt = (p: Point, except: string) => {
    for (let i = nodes.length - 1; i >= 0; i--) {
      const n = nodes[i]!;
      if (n.id !== except && p.x >= n.x && p.x <= n.x + n.w && p.y >= n.y && p.y <= n.y + n.h) return n.id;
    }
    return null;
  };
  /** Bring a running gesture up to where the pointer and the view are now. */
  const step = (g: Gesture) => {
    const at = toLocal(g.last);
    if (!g.moved && Math.hypot(at.x - g.from.x, at.y - g.from.y) < DRAG_PX) return;
    g.moved = true;
    const p = world(at);
    if (g.kind === "pan") setView({ ...g.view, x: g.view.x + at.x - g.from.x, y: g.view.y + at.y - g.from.y });
    else if (g.kind === "move") {
      const [dx, dy] = [p.x - g.start.x, p.y - g.start.y];
      g.now = Object.fromEntries(g.ids.map((id) => [id, { ...g.orig[id]!, x: Math.round(g.orig[id]!.x + dx), y: Math.round(g.orig[id]!.y + dy) }]));
      setLocal((m) => ({ ...m, ...g.now }));
    } else if (g.kind === "size") {
      const [dx, dy] = [p.x - g.start.x, p.y - g.start.y];
      let { x, y, w, h } = g.orig;
      if (g.dir.includes("e")) w = Math.max(MIN_W, Math.round(w + dx));
      if (g.dir.includes("s")) h = Math.max(MIN_H, Math.round(h + dy));
      if (g.dir.includes("w")) (w = Math.max(MIN_W, Math.round(g.orig.w - dx))), (x = g.orig.x + g.orig.w - w);
      if (g.dir.includes("n")) (h = Math.max(MIN_H, Math.round(g.orig.h - dy))), (y = g.orig.y + g.orig.h - h);
      g.now = { x, y, w, h };
      setLocal((m) => ({ ...m, [g.id]: g.now }));
    } else if (g.kind === "line") {
      const over = nodeAt(p, g.id);
      setLine({ from: g.id, side: g.side, to: p, target: over && !joined(g.id, over) ? over : null });
    } else {
      const area: Rect = { x: Math.min(g.start.x, p.x), y: Math.min(g.start.y, p.y), w: Math.abs(p.x - g.start.x), h: Math.abs(p.y - g.start.y) };
      setMarquee(area);
      const inside = nodes.filter((n) => n.x < area.x + area.w && area.x < n.x + n.w && n.y < area.y + area.h && area.y < n.y + n.h).map((n) => n.id);
      setSel([...new Set([...g.keep, ...inside])]);
    }
  };
  /** While something is dragged against the edge of the canvas, the canvas slides under it. */
  const edgePan = () => {
    const g = gesture.current;
    if (!g || g.kind === "pan" || g.kind === "size" || !root.current) return;
    if (g.moved) {
      const r = root.current.getBoundingClientRect();
      const push = (near: number, far: number) => (near < EDGE_PX ? -EDGE_SPEED * Math.min(1, (EDGE_PX - near) / EDGE_PX) : far < EDGE_PX ? EDGE_SPEED * Math.min(1, (EDGE_PX - far) / EDGE_PX) : 0);
      const [dx, dy] = [push(g.last.x - r.left, r.right - g.last.x), push(g.last.y - r.top, r.bottom - g.last.y)];
      if (dx || dy) {
        setView({ ...viewRef.current, x: viewRef.current.x - dx, y: viewRef.current.y - dy });
        step(g);
      }
    }
    auto.current = requestAnimationFrame(edgePan);
  };
  const begin = (g: Gesture) => {
    gesture.current = g;
    cancelAnimationFrame(auto.current);
    auto.current = requestAnimationFrame(edgePan);
  };
  const end = () => {
    gesture.current = null;
    cancelAnimationFrame(auto.current);
    setPanning(false);
    setLine(null);
    setMarquee(null);
  };

  const down = (e: ReactPointerEvent) => {
    const t = e.target as HTMLElement;
    if (gesture.current || t.closest(".canvas-tools, .canvas-zoom")) return;
    stopTween();
    const at = toLocal(e);
    const press: Press = { from: at, last: { x: e.clientX, y: e.clientY }, moved: false };
    // Space or the middle button pans from anywhere, over a box too.
    if (e.button === 1 || (e.button === 0 && space)) {
      e.preventDefault();
      setPanning(true);
      return begin({ ...press, kind: "pan", view: viewRef.current, forced: true });
    }
    if (e.button !== 0 || t.closest(INTERACTIVE)) return;
    const handle = t.closest<HTMLElement>("[data-handle]");
    const resize = t.closest<HTMLElement>("[data-resize]");
    const node = t.closest<HTMLElement>("[data-node]")?.dataset.node;
    const edge = t.closest<SVGElement>("[data-edge]")?.dataset.edge;
    if (handle) {
      const id = handle.dataset.handle!;
      begin({ ...press, kind: "line", id, side: handle.dataset.side as Side });
    } else if (resize) {
      const id = resize.dataset.resize!;
      setSel([id]);
      setSelEdge(null);
      begin({ ...press, kind: "size", id, dir: resize.dataset.dir!, start: world(at), orig: rects.current[id]!, now: rects.current[id]! });
    } else if (node && rects.current[node]) {
      const wasSelected = sel.includes(node);
      const ids = e.shiftKey ? (wasSelected ? sel : [...sel, node]) : wasSelected ? sel : [node];
      setSel(ids);
      setSelEdge(null);
      const orig = Object.fromEntries(ids.filter((id) => rects.current[id]).map((id) => [id, rects.current[id]!]));
      begin({ ...press, kind: "move", ids: Object.keys(orig), start: world(at), orig, now: orig, hit: node, shift: e.shiftKey, wasSelected });
    } else if (edge) {
      setSel([]);
      setSelEdge(edge);
    } else if (e.shiftKey || e.metaKey || e.ctrlKey) {
      begin({ ...press, kind: "marquee", start: world(at), keep: e.shiftKey ? sel : [] });
    } else {
      setPanning(true);
      begin({ ...press, kind: "pan", view: viewRef.current, forced: false });
    }
  };
  const move = (e: PointerEvent) => {
    pointer.current = { x: e.clientX, y: e.clientY };
    const g = gesture.current;
    if (!g) return;
    g.last = { x: e.clientX, y: e.clientY };
    step(g);
  };
  const up = (e: PointerEvent) => {
    const g = gesture.current;
    if (!g) return;
    g.last = { x: e.clientX, y: e.clientY };
    step(g);
    end();
    if (g.kind === "pan") {
      if (!g.moved && !g.forced) (setSel([]), setSelEdge(null));
    } else if (g.kind === "move") {
      if (g.moved) {
        void place(g.now);
        if (g.ids.some((id) => !sameRect(g.orig[id]!, g.now[id]!))) record({ kind: "place", before: g.orig, after: g.now });
      } else if (g.shift) {
        if (g.wasSelected) setSel(sel.filter((id) => id !== g.hit));
      } else setSel([g.hit]);
    } else if (g.kind === "size") {
      if (!g.moved || sameRect(g.orig, g.now)) return;
      void place({ [g.id]: g.now });
      record({ kind: "place", before: { [g.id]: g.orig }, after: { [g.id]: g.now } });
    } else if (g.kind === "line" && g.moved) {
      const p = world(toLocal(g.last));
      const over = nodeAt(p, g.id);
      if (over) {
        if (!joined(g.id, over)) connect(g.id, over);
      } else if (!nodeAt(p, "")) add("note", p, (id) => api.canvasConnect(g.id, id)); // dropped on nothing: a note there, joined
    }
  };
  /** Give up a running gesture: boxes go back where they were. */
  const cancel = () => {
    const g = gesture.current;
    if (!g) return false;
    end();
    if (g.kind === "move") setLocal((m) => ({ ...m, ...g.orig }));
    else if (g.kind === "size") setLocal((m) => ({ ...m, [g.id]: g.orig }));
    else if (g.kind === "pan") setView(g.view);
    else if (g.kind === "marquee") setSel(g.keep);
    return true;
  };
  /** Pressing on a box that is being edited, outside its text, must not take the caret away: the box is dragged and stays in edit mode. */
  const keepFocus = (e: ReactMouseEvent) => {
    const t = e.target as HTMLElement;
    if (e.button === 1 || (editing && !t.closest(".node-edit") && t.closest<HTMLElement>("[data-node]")?.dataset.node === editing)) e.preventDefault();
  };
  const doubleClick = (e: ReactMouseEvent) => {
    const t = e.target as HTMLElement;
    if (e.button !== 0 || space || t.closest(`${INTERACTIVE}, .canvas-tools, .canvas-zoom, [data-handle], [data-resize], [data-edge]`)) return;
    const node = byId.get(t.closest<HTMLElement>("[data-node]")?.dataset.node ?? "");
    if (node) open(node);
    else add("note", world(toLocal(e)));
  };

  // ── keys ──
  const key = (e: KeyboardEvent) => {
    // Typing in a note, an answer field or anywhere else is never a canvas shortcut; dialogs own the keyboard.
    if (isTyping(e.target) || document.querySelector("[data-modal]")) return;
    const onControl = e.target instanceof HTMLElement && Boolean(e.target.closest("button, a"));
    const mod = e.metaKey || e.ctrlKey;
    const done = () => (e.preventDefault(), e.stopPropagation());
    if (mod) {
      const k = e.key.toLowerCase();
      if (k === "z") (done(), e.shiftKey ? redo() : undo());
      else if (k === "y") (done(), redo());
      else if (k === "0") (done(), zoomTo(1));
      else if (k === "1") (done(), fit());
      else if (k === "=" || k === "+") (done(), zoomBy(BUTTON_STEP));
      else if (k === "-") (done(), zoomBy(1 / BUTTON_STEP));
      else if (k === "a") (done(), setSel(nodes.map((n) => n.id)), setSelEdge(null));
      return;
    }
    if (e.altKey) return;
    if (e.key === " ") {
      if (onControl) return;
      e.preventDefault();
      if (!space) setSpace(true);
    } else if (e.key === "Escape") {
      if (cancel() || sel.length > 0 || selEdge) (done(), setSel([]), setSelEdge(null));
    } else if (e.key === "Backspace" || e.key === "Delete") {
      if (removable) (done(), remove());
    } else if (e.key === "Enter") {
      const only = sel.length === 1 ? byId.get(sel[0]!) : undefined;
      if (only && !onControl) (done(), open(only));
    } else if (e.key.startsWith("Arrow")) {
      if (sel.length === 0) return;
      const d = e.shiftKey ? 10 : 1;
      done();
      nudge(e.key === "ArrowLeft" ? -d : e.key === "ArrowRight" ? d : 0, e.key === "ArrowUp" ? -d : e.key === "ArrowDown" ? d : 0);
    } else if (e.key === "n" || e.key === "N") {
      // At the pointer when it is over the canvas, else in the middle of what is on screen.
      const r = root.current!.getBoundingClientRect();
      const p = pointer.current;
      done();
      add("note", p && p.x >= r.left && p.x <= r.right && p.y >= r.top && p.y <= r.bottom ? world(toLocal(p)) : undefined);
    } else if (e.code === "Digit1" && e.shiftKey) (done(), fit());
  };

  // One set of listeners for the life of the canvas; each calls the handlers of the latest render.
  const live = useRef({ onWheel, onGesture, move, up, cancel, key, flush, edited });
  live.current = { onWheel, onGesture, move, up, cancel, key, flush, edited };
  useEffect(() => {
    const el = root.current!;
    const wheel = (e: WheelEvent) => live.current.onWheel(e);
    const gestured = (e: Event) => live.current.onGesture(e);
    const moved = (e: PointerEvent) => live.current.move(e);
    const lifted = (e: PointerEvent) => live.current.up(e);
    const cancelled = () => void live.current.cancel();
    const pressed = (e: KeyboardEvent) => live.current.key(e);
    const released = (e: KeyboardEvent) => e.key === " " && setSpace(false);
    const left = () => (setSpace(false), void live.current.flush());
    // Not passive: the page behind must not scroll or zoom.
    el.addEventListener("wheel", wheel, { passive: false });
    for (const type of ["gesturestart", "gesturechange", "gestureend"]) el.addEventListener(type, gestured, { passive: false });
    window.addEventListener("pointermove", moved);
    window.addEventListener("pointerup", lifted);
    window.addEventListener("pointercancel", cancelled);
    window.addEventListener("keydown", pressed);
    window.addEventListener("keyup", released);
    window.addEventListener("blur", left);
    window.addEventListener("pagehide", left);
    return () => {
      el.removeEventListener("wheel", wheel);
      for (const type of ["gesturestart", "gesturechange", "gestureend"]) el.removeEventListener(type, gestured);
      window.removeEventListener("pointermove", moved);
      window.removeEventListener("pointerup", lifted);
      window.removeEventListener("pointercancel", cancelled);
      window.removeEventListener("keydown", pressed);
      window.removeEventListener("keyup", released);
      window.removeEventListener("blur", left);
      window.removeEventListener("pagehide", left);
      cancelAnimationFrame(frame.current);
      frame.current = 0;
      cancelAnimationFrame(tween.current);
      cancelAnimationFrame(auto.current);
      clearTimeout(saveTimer.current);
      localStorage.setItem(viewKey, JSON.stringify(viewRef.current));
      void live.current.flush();
    };
  }, [viewKey]);
  const onEdited = useCallback((id: string, text: string | null) => live.current.edited(id, text), []);

  const artifacts = useQuery(() => api.artifactsList({ work_item_id: item.id }), [item.id]);
  const titleOf = (n: CanvasNode) => {
    if (n.kind === "session") {
      const s = app.sessions.find((x) => x.id === n.ref_id);
      return s ? sessionTitle(s, app.prompts) : "";
    }
    return n.kind === "artifact" ? (artifacts.data?.find((a) => a.id === n.ref_id)?.title ?? "") : "";
  };
  const from = line && byId.get(line.from);
  const lineTo = line?.target ? byId.get(line.target) : undefined;
  const asks = placeAsks(
    app.openInbox.filter((i) => i.kind !== "notice"),
    (sessionId) => nodes.find((n) => n.kind === "session" && n.ref_id === sessionId),
    nodes,
    askHeights,
  );

  return (
    <div
      className="canvas"
      ref={root}
      data-panning={panning || undefined}
      data-space={space || undefined}
      data-linking={line ? "" : undefined}
      style={{ backgroundSize: `${24 * v.k}px ${24 * v.k}px`, backgroundPosition: `${v.x}px ${v.y}px` }}
      onPointerDown={down}
      onMouseDown={keepFocus}
      onDoubleClick={doubleClick}
    >
      {loaded.error && <p className="inline-error">{loaded.error}</p>}
      <div className="canvas-world" style={{ transform: `translate(${v.x}px, ${v.y}px) scale(${v.k})` }}>
        <svg className="canvas-edges">
          {edges.map((e) => {
            const [a, b] = [byId.get(e.from_node), byId.get(e.to_node)];
            if (!a || !b) return null;
            const d = link(a, b, e.origin === "user");
            return (
              <g key={e.id} data-edge={e.id} data-origin={e.origin}>
                <path className="edge" d={d} data-selected={selEdge === e.id || undefined} />
                <path className="edge-hit" d={d}>
                  {e.origin === "auto" && <title>Drawn from the project itself: it goes when the session or artifact does</title>}
                </path>
              </g>
            );
          })}
          {asks.map(({ ask, from: s, at }) => {
            const [x, y] = [s.x + 20, s.y + s.h];
            const below = at.x > s.x && at.x < s.x + s.w;
            return <path key={ask.id} className="edge edge-ask" d={below ? `M${x} ${y}C${x} ${at.y + 24} ${x} ${at.y + 24} ${at.x} ${at.y + 24}` : curve(at.x > s.x ? anchor(s, "e") : { x: at.x + ASK_W, y: at.y + 24 }, at.x > s.x ? { x: at.x, y: at.y + 24 } : anchor(s, "w"))} />;
          })}
          {from && line && (lineTo ? <path className="edge edge-draft" d={link(from, lineTo, true)} /> : <path className="edge edge-draft" d={bend(anchor(from, line.side), line.side, line.to, null)} />)}
          {line && !lineTo && <circle className="edge-end" cx={line.to.x} cy={line.to.y} r={4 / v.k} />}
        </svg>
        {nodes.map((n) => (
          <Box key={n.id} node={n} item={item} session={n.kind === "session" ? app.sessions.find((s) => s.id === n.ref_id) : undefined} title={titleOf(n)} selected={sel.includes(n.id)} target={line?.target === n.id} editing={editing === n.id} onEdited={onEdited} />
        ))}
        {asks.map(({ ask, at }) => (
          <Ask key={ask.id} ask={ask} at={at} onFail={fail} onSize={onAskSize} />
        ))}
      </div>
      {marquee && <div className="canvas-marquee" style={{ left: marquee.x * v.k + v.x, top: marquee.y * v.k + v.y, width: marquee.w * v.k, height: marquee.h * v.k }} />}

      {/* The floating controls do not take the keyboard focus on a click: space, ⌫ and the arrows stay with the canvas. */}
      <div className="canvas-tools" role="toolbar" aria-label="Canvas" onMouseDown={(e) => e.preventDefault()}>
        <IconButton icon="note" label="Add a note" size={18} onClick={() => add("note")} />
        <IconButton icon="link" label="Add a link" size={18} onClick={() => add("link")} />
        <IconButton icon="trash" label="Delete" size={18} disabled={!removable} onClick={remove} />
      </div>
      <div className="canvas-zoom" onMouseDown={(e) => e.preventDefault()}>
        <IconButton icon="fit" label="Fit" onClick={fit} />
        <IconButton icon="zoom-in" label="Zoom in" onClick={() => zoomBy(BUTTON_STEP)} />
        <button type="button" className="canvas-zoom-level" title="Zoom to 100%" aria-label={`Zoom ${Math.round(v.k * 100)}%: reset to 100%`} onClick={() => zoomTo(1)}>
          {Math.round(v.k * 100)}%
        </button>
        <IconButton icon="zoom-out" label="Zoom out" onClick={() => zoomBy(1 / BUTTON_STEP)} />
      </div>
    </div>
  );
}
