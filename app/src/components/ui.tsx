// Small shared pieces. One icon set (24-unit grid, drawn at --icon-sm/md/lg with a 1.5px stroke at every size), drawn here so nothing is fetched.
import { useEffect, useLayoutEffect, useRef, useState, type ButtonHTMLAttributes, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { useFocusTrap } from "../lib/hooks";
import { tokenPx } from "../lib/tokens";
import type { Mark, Tone } from "../lib/model";
import { Glyph, markGlyph } from "./glyphs";

/** Props that make a clickable row (a div or li) a keyboard control: focusable, named a button, opened by Enter or Space. */
export const pressable = (onActivate: () => void) => ({
  role: "button" as const,
  tabIndex: 0,
  onClick: onActivate,
  onKeyDown: (e: ReactKeyboardEvent<HTMLElement>) => {
    if (e.target !== e.currentTarget || (e.key !== "Enter" && e.key !== " ")) return;
    e.preventDefault();
    onActivate();
  },
});

const c = (cx: number, cy: number, r: number) => `M${cx - r} ${cy}a${r} ${r} 0 1 0 ${2 * r} 0a${r} ${r} 0 1 0 ${-2 * r} 0`;
const ICONS = {
  inbox: "M22 12h-6l-2 3h-4l-2-3H2M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z",
  board: "M4 4h4.5v15H4zM9.75 4h4.5v9h-4.5zM15.5 4H20v12h-4.5z",
  layout: "M3 3h7v9H3zM14 3h7v5h-7zM14 12h7v9h-7zM3 16h7v5H3z",
  activity: "M22 12h-4l-3 9L9 3l-3 9H2",
  award: `${c(12, 8, 6)}M15.48 12.89 17 22l-5-3-5 3 1.52-9.11`,
  clock: `${c(12, 12, 9.5)}M12 6.5V12l3.5 2`,
  terminal: "M4 17l6-6-6-6M12 19h8",
  file: "M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8zM14 2v6h6",
  chat: "M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z",
  "chevron-right": "M9 18l6-6-6-6",
  "chevron-down": "M6 9l6 6 6-6",
  "chevron-left": "M15 18l-6-6 6-6",
  check: "M20 6 9 17l-5-5",
  x: "M18 6 6 18M6 6l12 12",
  alert: `${c(12, 12, 9.5)}M12 7.5v5M12 16.5h.01`,
  play: "M6 4l13 8-13 8V4z",
  circle: c(12, 12, 8),
  "check-circle": `${c(12, 12, 9.5)}M8 12.5l2.8 2.8L16 9.8`,
  "x-circle": `${c(12, 12, 9.5)}M15 9l-6 6M9 9l6 6`,
  "plus-circle": `${c(12, 12, 9.5)}M12 8v8M8 12h8`,
  pr: `${c(18, 18, 2.5)}${c(6, 6, 2.5)}M13 6h3a2 2 0 0 1 2 2v7.5M6 8.5V21`,
  issue: `${c(12, 12, 9.5)}${c(12, 12, 1.5)}`,
  folder: "M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z",
  plus: "M12 5v14M5 12h14",
  search: `${c(11, 11, 7.5)}M21 21l-4.6-4.6`,
  external: "M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6M15 3h6v6M10 14 21 3",
  refresh: "M23 4v6h-6M1 20v-6h6M3.51 9a9 9 0 0 1 14.85-3.36L23 10M1 14l4.64 4.36A9 9 0 0 0 20.49 15",
  fork: `M6 8.5V15.5${c(18, 6, 2.5)}${c(6, 6, 2.5)}${c(6, 18, 2.5)}M18 8.5a9 9 0 0 1-9.5 9.5`,
  stop: "M7 7h10v10H7z",
  up: "M7 17 17 7M8 7h9v9",
  down: "M7 7l10 10M17 8v9H8",
  flat: "M5 12h14",
  edit: "M12 20h9M16.5 3.5a2.12 2.12 0 0 1 3 3L7 19l-4 1 1-4z",
  "eye-off": "M17.94 17.94A10.07 10.07 0 0 1 12 20c-7 0-11-8-11-8a18.45 18.45 0 0 1 5.06-5.94M9.9 4.24A9.12 9.12 0 0 1 12 4c7 0 11 8 11 8a18.5 18.5 0 0 1-2.16 3.19M1 1l22 22",
  quote: "M3 21c3 0 7-1 7-8V5H3v7h4M14 21c3 0 7-1 7-8V5h-7v7h4",
  shield: "M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z",
  help: `${c(12, 12, 9.5)}M9.2 9.2a3 3 0 0 1 5.7 1c0 2-2.9 2.6-2.9 2.6M12 16.5h.01`,
  bell: "M18 8A6 6 0 0 0 6 8c0 7-3 9-3 9h18s-3-2-3-9M13.73 21a2 2 0 0 1-3.46 0",
  book: "M4 19.5A2.5 2.5 0 0 1 6.5 17H20M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2z",
  download: "M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4M7 10l5 5 5-5M12 15V3",
  copy: "M20 9h-9a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h9a2 2 0 0 0 2-2v-9a2 2 0 0 0-2-2zM5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1",
  "arrow-up": "M12 19V5M5 12l7-7 7 7",
  "arrow-down": "M12 5v14M19 12l-7 7-7-7",
  more: "M5 12h.01M12 12h.01M19 12h.01",
  sidebar: "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM9 3v18",
  note: "M4 4h16v10l-6 6H4zM14 20v-6h6",
  link: "M10 13a5 5 0 0 0 7.5.5l3-3a5 5 0 0 0-7-7l-1.7 1.7M14 11a5 5 0 0 0-7.5-.5l-3 3a5 5 0 0 0 7 7l1.7-1.7",
  trash: "M3 6h18M8 6V4h8v2M19 6l-1 14H6L5 6M10 11v6M14 11v6",
  archive: "M3 4h18v5H3zM5 9v11h14V9M10 13h4",
  restore: "M3 12a9 9 0 1 0 3-6.7L3 8M3 3v5h5",
  "zoom-in": `${c(11, 11, 7.5)}M21 21l-4.6-4.6M11 8v6M8 11h6`,
  "zoom-out": `${c(11, 11, 7.5)}M21 21l-4.6-4.6M8 11h6`,
  fit: "M8 3H5a2 2 0 0 0-2 2v3M21 8V5a2 2 0 0 0-2-2h-3M3 16v3a2 2 0 0 0 2 2h3M16 21h3a2 2 0 0 0 2-2v-3",
  theme: `${c(12, 12, 9.5)}M12 2.5v19M12 2.5a9.5 9.5 0 0 1 0 19`,
  pin: "M9 4h6l-1 6 3 3v2H7v-2l3-3zM12 15v6",
  bookmark: "M6 3h12v18l-6-4.5L6 21z",
  settings: `${c(12, 12, 3)}M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1 0 2.83 2 2 0 0 1-2.83 0l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-2 2 2 2 0 0 1-2-2v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83 0 2 2 0 0 1 0-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1-2-2 2 2 0 0 1 2-2h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 0-2.83 2 2 0 0 1 2.83 0l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 2-2 2 2 0 0 1 2 2v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 0 2 2 0 0 1 0 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 2 2 2 2 0 0 1-2 2h-.09a1.65 1.65 0 0 0-1.51 1z`,
  gauge: "M4 18a9 9 0 1 1 16 0M12 13l4-5",
  branch: `${c(6, 5, 2.5)}${c(6, 19, 2.5)}${c(18, 8, 2.5)}M6 7.5v9M18 10.5c0 4-6 3-12 6`,
  move: "M5 12h14M13 6l6 6-6 6",
  home: "M3 11l9-8 9 8M5 10v10h14V10",
  send: "M12 19V5M5 12l7-7 7 7",
  bot: "M5 9h14a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-6a2 2 0 0 1 2-2zM12 9V5M12 5h.01M8.5 14h.01M15.5 14h.01",
  "shield-check": "M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10zM8.5 12l2.5 2.5 4.5-5",
  sliders: `M4 7h9M17 7h3M4 17h3M11 17h9${c(15, 7, 2)}${c(9, 17, 2)}`,
  panel: "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM15 3v18",
  "arrow-left": "M19 12H5M11 6l-6 6 6 6",
  "arrow-right": "M5 12h14M13 6l6 6-6 6",
  updown: "m7 15 5 5 5-5M7 9l5-5 5 5",
  repeat: "M17 2l4 4-4 4M3 11V9a3 3 0 0 1 3-3h15M7 22l-4-4 4-4M21 13v2a3 3 0 0 1-3 3H3",
  plug: "M9 2v6M15 2v6M6 8h12v3a6 6 0 0 1-12 0zM12 17v5",
  sparkle: "M12 3l1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9zM19 16l.8 2.2L22 19l-2.2.8L19 22l-.8-2.2L16 19l2.2-.8z",
} as const;
export type IconName = keyof typeof ICONS;

/** `stroke`: the line width on screen in px (1.5 by default, as the glyphs). */
/** The three icon sizes (tokens --icon-sm 12 for chevrons, --icon-md 16 inline, --icon-lg 18 for nav and headers). */
export type IconSize = "sm" | "md" | "lg";
/** `stroke` is in screen pixels: the paths keep it at any size (vector-effect: non-scaling-stroke in app.css). */
export function Icon({ name, size = "md", stroke = 1.5 }: { name: IconName; size?: IconSize; stroke?: number }) {
  return (
    <svg className={`icon size-${size}`} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={name === "more" ? 3 : stroke} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d={ICONS[name]} />
    </svg>
  );
}

/** A small tinted label. A row or card carries at most a couple. */
export function Chip({ tone = "neutral", icon, title, children }: { tone?: Tone; icon?: IconName; title?: string; children: ReactNode }) {
  return (
    <span className={`chip chip-${tone}`} title={title}>
      {icon && <Icon name={icon} size="sm" />}
      <span className="chip-text">{children}</span>
    </span>
  );
}

/** A session is working right now: the rotating ring (still under reduced motion). */
export function Live() {
  return <Glyph kind="working" label="Running" />;
}

/** The state of a row as its one glyph. Ready: nothing (with `space`, an empty slot so titles line up). */
export function StateMark({ mark, space }: { mark: Mark; space?: boolean }) {
  if (mark === "ready") return space ? <span className="glyph-slot" aria-hidden="true" /> : null;
  return <Glyph kind={markGlyph(mark)} />;
}

interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: "primary" | "default" | "ghost" | "danger";
  icon?: IconName;
  busy?: boolean;
}
export function Button({ variant = "default", icon, busy, children, disabled, ...rest }: ButtonProps) {
  return (
    <button type="button" className={`btn btn-${variant}`} disabled={disabled || busy} aria-busy={busy || undefined} {...rest}>
      {icon && <Icon name={icon} />}
      {children && <span className="btn-label">{children}</span>}
    </button>
  );
}

/** An icon alone. `label` is its accessible name and its tooltip; it is not drawn. */
export function IconButton({ icon, label, size = "md", active, ...rest }: { icon: IconName; label: string; size?: IconSize; active?: boolean } & ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button type="button" className="icon-btn" aria-label={label} title={label} aria-pressed={active} {...rest}>
      <Icon name={icon} size={size} />
    </button>
  );
}

export interface MenuItem {
  label: string;
  icon?: IconName;
  onSelect: () => void;
  danger?: boolean;
  disabled?: boolean;
  /** A tooltip, e.g. a full path. */
  title?: string;
  /** Shown with a check: the current choice of a set. */
  checked?: boolean;
  /** A quiet heading above this item: the first of a set (Model, Effort). */
  section?: string;
  /** Quiet trailing text: a model's measured speed and cost. */
  hint?: string | null;
}
/** The "…" of a row, card or screen: where every secondary action lives. Renders nothing when there are no items. */
export function Menu({ items, label = "More", icon = "more", align = "end", trigger, onOpen }: { items: (MenuItem | false | null | undefined | "")[]; label?: string; icon?: IconName; align?: "start" | "end"; /** Drawn in place of the icon: a quiet text trigger (the "New" row, the model picker). */ trigger?: ReactNode; /** Called as it opens: items that are costly to know are asked for then. */ onOpen?: () => void }) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLSpanElement>(null);
  const list = items.filter(Boolean) as MenuItem[];
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => !root.current?.contains(e.target as Node) && setOpen(false);
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") (e.stopPropagation(), setOpen(false));
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const buttons = [...(root.current?.querySelectorAll<HTMLButtonElement>(".menu-item:not(:disabled)") ?? [])];
        const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
        buttons[(at + (e.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length]?.focus();
      }
    };
    // Only a scroll that carries the trigger away closes it: a scroller beside it (a chat re-measuring its rows) does not.
    const scrolled = (e: Event) => (e.target as Node).contains(root.current) && setOpen(false);
    window.addEventListener("scroll", scrolled, true);
    document.addEventListener("mousedown", away);
    document.addEventListener("keydown", key, true);
    return () => {
      window.removeEventListener("scroll", scrolled, true);
      document.removeEventListener("mousedown", away);
      document.removeEventListener("keydown", key, true);
    };
  }, [open]);
  useLayoutEffect(() => {
    if (!open) return;
    // No room below (the message box sits at the bottom of the window): the menu opens upward.
    // The pop-up is placed against the window, not its container, so a pane's edge never clips it: below the trigger
    // (above when there is no room), aligned to its start or end, and kept inside the window.
    const pop = root.current?.querySelector<HTMLElement>(".menu-pop");
    const btn = root.current?.querySelector<HTMLElement>(":scope > button");
    if (pop && btn) {
      const margin = tokenPx("--space-2");
      const gap = tokenPx("--space-1");
      const t = btn.getBoundingClientRect();
      const w = pop.offsetWidth;
      const h = pop.offsetHeight;
      const x = Math.min(Math.max(margin, align === "end" ? t.right - w : t.left), window.innerWidth - w - margin);
      const below = t.bottom + gap;
      const y = below + h > window.innerHeight - margin ? Math.max(margin, t.top - gap - h) : below;
      pop.style.setProperty("--pop-x", `${Math.round(x)}px`);
      pop.style.setProperty("--pop-y", `${Math.round(y)}px`);
      pop.setAttribute("data-placed", "");
      // A transformed ancestor (the floating message box) becomes the fixed box's frame: take its offset back out.
      const got = pop.getBoundingClientRect();
      if (Math.abs(got.left - x) > 0.5 || Math.abs(got.top - y) > 0.5) {
        pop.style.setProperty("--pop-x", `${Math.round(2 * x - got.left)}px`);
        pop.style.setProperty("--pop-y", `${Math.round(2 * y - got.top)}px`);
      }
    }
    root.current?.querySelector<HTMLButtonElement>(".menu-item:not(:disabled)")?.focus();
  }, [open, align]);
  if (list.length === 0) return null;
  return (
    <span className="menu" ref={root} data-open={open || undefined} onClick={(e) => (e.stopPropagation(), e.preventDefault())} onDoubleClick={(e) => e.stopPropagation()}>
      <button type="button" className={trigger ? "menu-trigger" : "icon-btn"} aria-label={label} title={trigger ? undefined : label} aria-haspopup="menu" aria-expanded={open} onClick={() => (!open && onOpen?.(), setOpen(!open))}>
        {trigger ?? <Icon name={icon} />}
      </button>
      {open && (
        <span className={`menu-pop menu-${align}`} role="menu">
          {list.flatMap((item, n) => [
            item.section && (
              <span key={`section:${item.section}`} className="menu-section">
                {item.section}
              </span>
            ),
            <button
              key={n}
              type="button"
              role="menuitem"
              className={`menu-item ${item.danger ? "menu-danger" : ""}`}
              disabled={item.disabled}
              title={item.title}
              onClick={() => {
                setOpen(false);
                item.onSelect();
              }}
            >
              {item.icon && <Icon name={item.icon} />}
              <span className="menu-label">{item.label}</span>
              {item.hint && <span className="menu-hint">{item.hint}</span>}
              {item.checked && <Icon name="check" />}
            </button>,
          ])}
        </span>
      )}
    </span>
  );
}

/** Quiet text tabs for switching what a screen lists. */
export function Segmented<T extends string>({ value, onChange, options, label }: { value: T; onChange: (v: T) => void; options: { value: T; label: ReactNode }[]; label: string }) {
  return (
    <div className="seg" role="tablist" aria-label={label}>
      {options.map((o) => (
        <button key={o.value} type="button" role="tab" aria-selected={o.value === value} className="seg-item" onClick={() => onChange(o.value)}>
          {o.label}
        </button>
      ))}
    </div>
  );
}

/** An empty list says so in one short line. */
export function Empty({ children }: { children: ReactNode }) {
  return <p className="empty">{children}</p>;
}

export function Dialog({ title, onClose, children, footer, wide }: { title: string; onClose: () => void; children: ReactNode; footer?: ReactNode; wide?: boolean }) {
  const ref = useRef<HTMLDivElement>(null);
  // A stray click on the scrim must not throw away what was typed.
  const touched = useRef(false);
  useFocusTrap(ref);
  useEffect(() => {
    (ref.current?.querySelector<HTMLElement>("[data-autofocus]") ?? ref.current?.querySelector<HTMLElement>(".dialog-body input, .dialog-body textarea, button"))?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);
  return (
    <div className="scrim" data-modal onMouseDown={(e) => e.target === e.currentTarget && !touched.current && onClose()}>
      <div ref={ref} className={`dialog ${wide ? "dialog-wide" : ""}`} role="dialog" aria-modal="true" aria-label={title} onInput={() => (touched.current = true)}>
        <h2 className="dialog-title">{title}</h2>
        <div className="dialog-body">{children}</div>
        {footer && <footer className="dialog-foot">{footer}</footer>}
      </div>
    </div>
  );
}

/** A load that failed says so where the list would be, with a way to try again. Never an empty list. */
export function QueryError({ error, retry }: { error: string | null | undefined; retry?: () => void }) {
  if (!error) return null;
  return (
    <p className="inline-error" role="alert">
      {error}
      {retry && (
        <button type="button" className="link" onClick={retry}>
          Retry
        </button>
      )}
    </p>
  );
}

/**
 * A title that is renamed where it stands: click (or Enter) turns it into a field; Enter or leaving saves, Esc cancels.
 * `placeholder` shows when the value is empty (a project's description).
 */
export function InlineEdit({ value, onSave, onCancel, editing: start = false, className = "", label, placeholder, as: Tag = "span" }: { value: string; onSave: (next: string) => void; /** Left without a change. */ onCancel?: () => void; /** Starts as the field (a row being renamed from its menu). */ editing?: boolean; className?: string; label: string; placeholder?: string; as?: "span" | "h1" | "p" }) {
  const [editing, setEditing] = useState(start);
  const [draft, setDraft] = useState(value);
  const cancelled = useRef(false);
  if (!editing)
    return (
      <Tag className={`inline-edit ${value ? "" : "inline-edit-empty"} ${className}`} role="button" tabIndex={0} title={label} onClick={() => (setDraft(value), setEditing(true))} onKeyDown={(e) => e.key === "Enter" && (e.preventDefault(), setDraft(value), setEditing(true))}>
        {value || placeholder}
      </Tag>
    );
  const done = () => {
    setEditing(false);
    const next = draft.trim();
    if (!cancelled.current && next !== value.trim() && (next || placeholder)) onSave(next);
    else onCancel?.();
    cancelled.current = false;
  };
  return (
    <input
      className={`inline-edit-input ${className}`}
      aria-label={label}
      autoFocus
      value={draft}
      placeholder={placeholder}
      onFocus={(e) => e.currentTarget.select()}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={done}
      onKeyDown={(e) => {
        if (e.key === "Enter") e.currentTarget.blur();
        else if (e.key === "Escape") (e.stopPropagation(), (cancelled.current = true), e.currentTarget.blur());
      }}
    />
  );
}
