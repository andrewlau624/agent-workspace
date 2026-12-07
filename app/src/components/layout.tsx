// Layout primitives. Every screen in the main column is built from these, so all pages start at the same left edge,
// share one header recipe and keep one rhythm. The classes live in styles/layout.css; every measure is a token
// (--page-x, --page-top, --page-head-h, --page-gap, --section-gap, --row-h).
import type { HTMLAttributes, ReactNode } from "react";

type Div = Omit<HTMLAttributes<HTMLDivElement>, "title">;

/** One screen: its scroll area, the inset frame and one header. `wide` lifts the reading-column cap (Work) and keeps a
 * right inset that matches the left one. */
export function Page({ title, actions, wide, children, ...rest }: { title: ReactNode; actions?: ReactNode; wide?: boolean; children?: ReactNode } & Div) {
  return (
    <div className="page" {...rest}>
      <div className={wide ? "page-inner page-wide" : "page-inner"}>
        <PageHeader title={title} actions={actions} />
        {children}
      </div>
    </div>
  );
}

/** The one header recipe: the title on the page's text edge, actions on the right, a fixed height. A string title
 * becomes the page's h1; anything else (an inline rename) is drawn as given and should carry `page-title`. */
export function PageHeader({ title, actions, className }: { title: ReactNode; actions?: ReactNode; className?: string }) {
  return (
    <header className={className ? `page-head ${className}` : "page-head"}>
      {typeof title === "string" ? <h1 className="page-title">{title}</h1> : title}
      {actions && <div className="page-actions">{actions}</div>}
    </header>
  );
}

/** A block of a page: an optional heading (with a count and quiet actions), then its rows. */
export function Section({ title, count, actions, children, className, ...rest }: { title?: ReactNode; count?: number; actions?: ReactNode; children?: ReactNode } & Div) {
  return (
    <section className={className ? `section ${className}` : "section"} {...rest}>
      {title !== undefined && (
        <header className="section-head">
          <h2 className="section-title">
            {title}
            {count !== undefined && <span className="section-count">{count}</span>}
          </h2>
          {actions && <div className="section-actions">{actions}</div>}
        </header>
      )}
      {children}
    </section>
  );
}

/** One list row at --row-h: a title plus at most one quiet line (`.row-main`, `.row-title`, `.row-meta`, `.row-end`). */
export function Row({ className, children, ...rest }: { children?: ReactNode } & HTMLAttributes<HTMLDivElement>) {
  return (
    <div className={className ? `row ${className}` : "row"} {...rest}>
      {children}
    </div>
  );
}

/** A raised surface: one elevation, no ring. */
export function Card({ className, children, ...rest }: { children?: ReactNode } & HTMLAttributes<HTMLDivElement>) {
  return (
    <div className={className ? `card ${className}` : "card"} {...rest}>
      {children}
    </div>
  );
}
