// Small shared pieces. One icon set (24px grid, 1.75 stroke), drawn here so nothing is fetched.
import { useEffect, useRef, useState, type ButtonHTMLAttributes, type ReactNode } from "react";
import { isMocked, type Backend } from "../api";
import { STATE_LABEL, STATE_TONE, type Tone } from "../lib/model";
import type { SessionState } from "../types";

const c = (cx: number, cy: number, r: number) => `M${cx - r} ${cy}a${r} ${r} 0 1 0 ${2 * r} 0a${r} ${r} 0 1 0 ${-2 * r} 0`;
const ICONS = {
  inbox: "M22 12h-6l-2 3h-4l-2-3H2M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z",
  list: "M8 6h13M8 12h13M8 18h13M3 6h.01M3 12h.01M3 18h.01",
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
  pr: `${c(18, 18, 2.5)}${c(6, 6, 2.5)}M13 6h3a2 2 0 0 1 2 2v7.5M6 8.5V21`,
  issue: `${c(12, 12, 9.5)}${c(12, 12, 1.5)}`,
  folder: "M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z",
  plus: "M12 5v14M5 12h14",
  search: `${c(11, 11, 7.5)}M21 21l-4.6-4.6`,
  external: "M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6M15 3h6v6M10 14 21 3",
  refresh: "M23 4v6h-6M1 20v-6h6M3.51 9a9 9 0 0 1 14.85-3.36L23 10M1 14l4.64 4.36A9 9 0 0 0 20.49 15",
  fork: `M6 8.5V15.5${c(18, 6, 2.5)}${c(6, 6, 2.5)}${c(6, 18, 2.5)}M18 8.5a9 9 0 0 1-9.5 9.5`,
  stop: "M6 6h12v12H6z",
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
  send: "M22 2 11 13M22 2l-7 20-4-9-9-4z",
  promote: "M12 19V5M5 12l7-7 7 7",
} as const;
export type IconName = keyof typeof ICONS;

export function Icon({ name, size = 16 }: { name: IconName; size?: number }) {
  return (
    <svg className="icon" width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d={ICONS[name]} />
    </svg>
  );
}

export function Chip({ tone = "neutral", icon, children }: { tone?: Tone | "accent"; icon?: IconName; children: ReactNode }) {
  return (
    <span className={`chip chip-${tone}`}>
      {icon && <Icon name={icon} size={12} />}
      {children}
    </span>
  );
}

const STATE_ICON: Record<SessionState, IconName> = { waiting: "alert", working: "play", idle: "circle", done: "check-circle", failed: "x-circle" };
/** State is carried by an icon plus a tinted chip, never by a stripe on the row. */
export function StateChip({ state }: { state: SessionState }) {
  return (
    <Chip tone={STATE_TONE[state]} icon={STATE_ICON[state]}>
      {STATE_LABEL[state]}
    </Chip>
  );
}
export function StateIcon({ state }: { state: SessionState }) {
  return (
    <span className={`state-icon tone-${STATE_TONE[state]}`} title={STATE_LABEL[state]}>
      <Icon name={STATE_ICON[state]} size={14} />
      <span className="sr-only">{STATE_LABEL[state]}</span>
    </span>
  );
}

export const Kbd = ({ children }: { children: ReactNode }) => <kbd className="kbd">{children}</kbd>;

/** Marks a panel whose data comes from src/mock in this run. Renders nothing once the call is wired. */
export function MockTag({ of }: { of: keyof Backend }) {
  if (!isMocked(of)) return null;
  return (
    <span className="mock-tag" title={`api.${of} is served by src/mock (see app/WIRING.md)`}>
      mock
    </span>
  );
}

interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: "primary" | "default" | "ghost" | "danger";
  icon?: IconName;
  kbd?: string;
  busy?: boolean;
}
export function Button({ variant = "default", icon, kbd, busy, children, disabled, ...rest }: ButtonProps) {
  return (
    <button type="button" className={`btn btn-${variant}`} disabled={disabled || busy} aria-busy={busy || undefined} {...rest}>
      {icon && <Icon name={icon} size={14} />}
      {children && <span className="btn-label">{children}</span>}
      {kbd && <Kbd>{kbd}</Kbd>}
    </button>
  );
}

export function Segmented<T extends string>({ value, onChange, options, label }: { value: T; onChange: (v: T) => void; options: { value: T; label: ReactNode }[]; label: string }) {
  return (
    <div className="segmented" role="tablist" aria-label={label}>
      {options.map((o) => (
        <button key={o.value} type="button" role="tab" aria-selected={o.value === value} className="segment" onClick={() => onChange(o.value)}>
          {o.label}
        </button>
      ))}
    </div>
  );
}

export function usePaged<T>(items: T[], perPage: number) {
  const [page, setPage] = useState(0);
  const pages = Math.max(1, Math.ceil(items.length / perPage));
  const current = Math.min(page, pages - 1);
  return { rows: items.slice(current * perPage, current * perPage + perPage), page: current, pages, setPage, total: items.length, from: items.length ? current * perPage + 1 : 0, to: Math.min(items.length, (current + 1) * perPage) };
}

export function Pager({ p, noun }: { p: ReturnType<typeof usePaged<unknown>>; noun: string }) {
  return (
    <div className="pager">
      <span className="pager-count">
        {p.total === 0 ? `No ${noun}` : `${p.from} to ${p.to} of ${p.total} ${noun}`}
      </span>
      <div className="pager-btns">
        <button type="button" className="icon-btn" aria-label="Previous page" disabled={p.page === 0} onClick={() => p.setPage(p.page - 1)}>
          <Icon name="chevron-left" size={14} />
        </button>
        <span className="pager-page">
          {p.page + 1} / {p.pages}
        </span>
        <button type="button" className="icon-btn" aria-label="Next page" disabled={p.page >= p.pages - 1} onClick={() => p.setPage(p.page + 1)}>
          <Icon name="chevron-right" size={14} />
        </button>
      </div>
    </div>
  );
}

/** A framed panel. `fixed` gives every card in a row the same height; long content paginates in `footer`. */
export function Card({ title, tag, actions, footer, fixed, className = "", children }: { title: ReactNode; tag?: ReactNode; actions?: ReactNode; footer?: ReactNode; fixed?: boolean; className?: string; children: ReactNode }) {
  return (
    <section className={`card ${fixed ? "card-fixed" : ""} ${className}`}>
      <header className="card-head">
        <h2 className="card-title">{title}</h2>
        {tag}
        <div className="card-actions">{actions}</div>
      </header>
      <div className="card-body">{children}</div>
      {footer && <footer className="card-foot">{footer}</footer>}
    </section>
  );
}

export function Empty({ title, hint }: { title: string; hint?: ReactNode }) {
  return (
    <div className="empty">
      <p className="empty-title">{title}</p>
      {hint && <p className="empty-hint">{hint}</p>}
    </div>
  );
}

export function Dialog({ title, onClose, children, footer, wide }: { title: string; onClose: () => void; children: ReactNode; footer?: ReactNode; wide?: boolean }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    (ref.current?.querySelector<HTMLElement>("[data-autofocus]") ?? ref.current?.querySelector<HTMLElement>(".dialog-body input, .dialog-body textarea, button"))?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      previous?.focus?.();
    };
  }, [onClose]);
  return (
    <div className="scrim" data-modal onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div ref={ref} className={`dialog ${wide ? "dialog-wide" : ""}`} role="dialog" aria-modal="true" aria-label={title}>
        <header className="dialog-head">
          <h2 className="dialog-title">{title}</h2>
          <button type="button" className="icon-btn" aria-label="Close" onClick={onClose}>
            <Icon name="x" size={14} />
          </button>
        </header>
        <div className="dialog-body">{children}</div>
        {footer && <footer className="dialog-foot">{footer}</footer>}
      </div>
    </div>
  );
}

export function ViewHead({ title, meta, actions }: { title: ReactNode; meta?: ReactNode; actions?: ReactNode }) {
  return (
    <header className="view-head">
      <div className="view-head-text">
        <h1 className="view-title">{title}</h1>
        {meta && <div className="view-meta">{meta}</div>}
      </div>
      {actions && <div className="view-actions">{actions}</div>}
    </header>
  );
}
