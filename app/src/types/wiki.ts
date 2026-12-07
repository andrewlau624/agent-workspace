// A project's wiki (the adoption spec under docs/audit, WS4): pages written from the project's repositories, kept with
// the project the way its notes and artifacts are. Placeholder shapes for the coming backend, keyed by project id.
export interface WikiStatus {
  /** Null: never generated. */
  generated_at: string | null;
  /** Commits on the project's repositories since then; above zero the wiki is stale. */
  commits_behind: number;
  generating: boolean;
}
export interface WikiPageRef {
  id: string;
  title: string;
  /** The section heading it is listed under ("Getting started"). */
  section: string;
  parent_id: string | null;
}
export interface WikiPage {
  id: string;
  title: string;
  /** Markdown; diagrams are fenced `mermaid` blocks. */
  markdown: string;
  /** Files the page was written from. Shown by name; the full path is the tooltip. */
  sources: string[];
}
export interface WikiAnswer {
  markdown: string;
  /** Pages the answer was drawn from. */
  pages: string[];
}
