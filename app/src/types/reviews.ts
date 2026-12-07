// Reviews (the adoption spec under docs/audit, WS5). Placeholder shapes for the coming backend.
export type ReviewGroup = "to_review" | "mine" | "reviewed";
export interface ReviewEntry {
  id: string;
  /** The pull request's work item. */
  work_item_id: string;
  group: ReviewGroup;
  title: string;
  repo: string;
  number: number;
  /** One quiet line: "Changes requested", "Checks failed". */
  status: string | null;
}
export type FindingSeverity = "high" | "medium" | "low";
export interface ReviewFinding {
  id: string;
  severity: FindingSeverity;
  /** "Bug", "Tests", "Style". */
  category: string;
  title: string;
  path: string | null;
  line: number | null;
  suggestion: string | null;
  dismissed: boolean;
}
export interface Review {
  entry: ReviewEntry;
  analysis: string;
  findings: ReviewFinding[];
  /** Changed files, in the order to read them. */
  files: { path: string; insertions: number; deletions: number }[];
}
