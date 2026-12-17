// Pull requests, tickets and web pages as plain rows: the service's mark, the short name, one quiet word. A row is a
// link that opens in the browser (or the service's app); the app shows nothing of what is behind it.
import type { ReactNode } from "react";
import { BrandMark } from "./BrandMark";
import { parseRef, refLabel, type Ref } from "../lib/refs";

export interface LinkRow {
  key: string;
  url: string;
  /** What the row reads as instead of the link's own short name (a ticket's title). */
  label?: string | null;
  /** One quiet word at the end: a ticket's state, a pull request's checks. */
  note?: string | null;
  /** After the link, outside it: a row's "…" menu. */
  menu?: ReactNode;
}

/** The service a web page belongs to, for its mark: notion.so → notion, docs.google.com → googledocs. */
function hostBrand(host: string): string {
  const parts = host.split(".");
  if (host.endsWith("google.com") && parts.length > 2) return `google${parts[0]}`;
  return parts.length >= 2 ? parts[parts.length - 2]! : host;
}

function markOf(ref: Ref): string {
  switch (ref.kind) {
    case "github_pr":
    case "github_issue":
      return "github";
    case "linear":
      return "linear";
    case "web":
      return hostBrand(refLabel(ref).split("/")[0]!);
  }
}

export function LinkList({ links, label }: { links: readonly LinkRow[]; label: string }) {
  return (
    <ul className="list" aria-label={label}>
      {links.map((l) => {
        const ref = parseRef(l.url) ?? { kind: "web" as const, url: l.url };
        return (
          <li key={l.key} className="row" title={l.url}>
            <a className="row-link" href={l.url} target="_blank" rel="noreferrer">
              <span className="row-icon">
                <BrandMark name={markOf(ref)} />
              </span>
              <span className="row-main">
                <span className="row-title">{l.label ?? refLabel(ref)}</span>
              </span>
              {l.note && <span className="row-end">{l.note}</span>}
            </a>
            {l.menu}
          </li>
        );
      })}
    </ul>
  );
}
