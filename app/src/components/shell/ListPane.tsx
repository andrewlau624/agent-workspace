// The list pane: the column between the rail and the main column. Every rail item fills it with its own list
// (components/shell/registry.tsx). The pieces below are all a pane is made of: a header, section labels with a count,
// group labels, and rows of one glyph, a title and at most one quiet phrase.
import { useRef, type DragEventHandler, type ReactNode } from "react";
import { Icon } from "../ui";

export function ListPane({ title, actions, children, label }: { title: string; actions?: ReactNode; children: ReactNode; label?: string }) {
  const body = useRef<HTMLDivElement>(null);
  // Arrow keys walk the rows; Enter follows the one in focus (it is a link or a button).
  const onKeyDown = (e: React.KeyboardEvent) => {
    if ((e.key !== "ArrowDown" && e.key !== "ArrowUp") || e.metaKey || e.ctrlKey || e.altKey) return;
    const target = e.target as HTMLElement;
    if (target.closest("input, textarea, .menu-pop")) return;
    const rows = [...(body.current?.querySelectorAll<HTMLElement>("[data-pane-row]") ?? [])];
    if (rows.length === 0) return;
    e.preventDefault();
    const at = rows.indexOf(target.closest<HTMLElement>("[data-pane-row]") ?? target);
    const from = at >= 0 ? at : rows.findIndex((r) => r.getAttribute("aria-current") === "page") + (e.key === "ArrowDown" ? -1 : 1);
    rows[Math.max(0, Math.min(rows.length - 1, from + (e.key === "ArrowDown" ? 1 : -1)))]?.focus();
  };
  return (
    <aside className="pane" aria-label={label ?? title} data-pane>
      <header className="pane-head">
        <h2 className="pane-title">{title}</h2>
        {actions && <span className="pane-actions">{actions}</span>}
      </header>
      <div className="pane-body" ref={body} onKeyDown={onKeyDown}>
        {children}
      </div>
    </aside>
  );
}

/** "Needs you 2": a section label with its count. A click folds it. */
export function PaneSection({ label, count, folded, onFold, children }: { label: string; count?: number; folded?: boolean; onFold?: () => void; children?: ReactNode }) {
  return (
    <section className="pane-section" aria-label={label} data-section={label}>
      <button type="button" className="pane-label" aria-expanded={onFold ? !folded : undefined} disabled={!onFold} onClick={onFold}>
        {label}
        {count !== undefined && count > 0 && <span className="pane-count">{count}</span>}
      </button>
      {!folded && children}
    </section>
  );
}

interface GroupProps {
  label: string;
  count?: number;
  /** Where the label leads (a project's overview). Without it the label only folds. */
  href?: string;
  active?: boolean;
  folded?: boolean;
  onFold?: () => void;
  menu?: ReactNode;
  over?: boolean;
  onDragOver?: DragEventHandler;
  onDragLeave?: DragEventHandler;
  onDrop?: DragEventHandler;
  children?: ReactNode;
}
/** A quiet label over some rows: a project under "Sessions", "Pull requests" under "Needs you". */
export function PaneGroup({ label, count, href, active, folded, onFold, menu, over, children, ...drop }: GroupProps) {
  const text = (
    <>
      <span className="pane-group-name">{label}</span>
      {count !== undefined && count > 0 && <span className="pane-count">{count}</span>}
    </>
  );
  return (
    <div className="pane-group" data-group={label}>
      <div className="pane-group-head" data-over={over || undefined} data-current={active || undefined} {...drop}>
        {href ? (
          <a className="pane-group-label" href={href} aria-current={active ? "page" : undefined} data-pane-row title={label}>
            {text}
          </a>
        ) : (
          <button type="button" className="pane-group-label" aria-expanded={!folded} onClick={onFold}>
            {text}
          </button>
        )}
        {onFold && href && (
          <button type="button" className="pane-fold" aria-label={folded ? `Show ${label}` : `Hide ${label}`} aria-expanded={!folded} onClick={onFold}>
            <Icon name={folded ? "chevron-right" : "chevron-down"} size="sm" />
          </button>
        )}
        {menu}
      </div>
      {!folded && children}
    </div>
  );
}

interface RowProps {
  href?: string;
  onClick?: () => void;
  active?: boolean;
  /** The leading glyph, in a 16 box. */
  glyph?: ReactNode;
  title: string;
  /** One quiet line under the title. */
  phrase?: ReactNode;
  /** Changed since you last opened it: the title carries the weight. */
  unread?: boolean;
  /** The glyph carries the unread dot on its corner: news the glyph itself (a pull request, a branch) cannot say. */
  badged?: boolean;
  /** A child of the row above. */
  child?: boolean;
  /** Something at the right end at rest (a quiet word such as "on"). */
  end?: ReactNode;
  menu?: ReactNode;
  tall?: boolean;
  draggable?: boolean;
  onDragStart?: DragEventHandler;
  /** The pointer rests on the row, or the keyboard does: what it opens may be loaded ahead. */
  onWarm?: () => void;
  row?: string;
}
/** One row: a glyph, a title, at most one quiet phrase. Hover shows its "…". */
export function PaneRow({ href, onClick, active, glyph, title, phrase, unread, badged, child, end, menu, tall, draggable, onDragStart, onWarm, row }: RowProps) {
  const inner = (
    <>
      {glyph !== undefined && <span className="pane-glyph" data-unread={badged || undefined}>{glyph}</span>}
      <span className="pane-row-main">
        <span className="pane-row-title">{title}</span>
        {phrase && <span className="pane-row-phrase">{phrase}</span>}
      </span>
      {end && <span className="pane-row-end">{end}</span>}
    </>
  );
  const props = { className: "pane-row", "data-pane-row": row ?? "", "data-child": child || undefined, "data-unread": unread || undefined, "data-tall": tall || undefined, title, draggable, onDragStart, onPointerEnter: onWarm, onFocus: onWarm };
  return (
    <div className="pane-row-wrap">
      {href ? (
        <a {...props} href={href} aria-current={active ? "page" : undefined}>
          {inner}
        </a>
      ) : (
        <button type="button" {...props} aria-current={active ? "page" : undefined} onClick={onClick}>
          {inner}
        </button>
      )}
      {menu}
    </div>
  );
}

/** A pane with nothing in it says so in one line. */
export function PaneEmpty({ children }: { children: ReactNode }) {
  return <p className="pane-empty">{children}</p>;
}
