// The glyph vocabulary: every state and pull-request mark in the app, drawn here once (16 × 16, 1.5 stroke) so the
// list pane, the breadcrumb, cards and the panel share them. Colour lives in app.css (`.glyph-*`); it is the only
// colour on a row. One row shows at most one leading glyph: needs, failed, working, PR, branch, unread, sleeping, idle.
import type { ReactNode } from "react";
import type { IconSize } from "./ui";
import { atWork, sleeping, type Mark, type PrTone } from "../lib/model";
import { prsTone } from "../lib/sessionPrs";
import type { Session, WorkItem } from "../types";

export type GlyphKind =
  | "idle"
  | "sleeping"
  | "unread"
  | "working"
  | "needs"
  | "failed"
  | "pr"
  | "branch"
  | "tree"
  | "clock"
  | "box"
  | "step-done"
  | "step-failed"
  | "step-running"
  | "step-pending"
  | "analysis"
  | "server";

const dot = (r: number) => <circle cx="8" cy="8" r={r} fill="currentColor" stroke="none" />;
const SHAPES: Record<GlyphKind, ReactNode> = {
  idle: dot(2),
  // An idle session whose process the app closed: the idle dot, hollow.
  sleeping: <circle cx="8" cy="8" r="2.25" />,
  unread: dot(3),
  needs: dot(3),
  failed: dot(3),
  working: <circle cx="8" cy="8" r="5.25" strokeDasharray="2 2.5" />,
  pr: (
    <>
      <circle cx="4" cy="3.9" r="1.6" />
      <circle cx="4" cy="12.1" r="1.6" />
      <circle cx="12" cy="12.1" r="1.6" />
      <path d="M4 5.5v5M12 10.5V7a2 2 0 0 0-2-2H8.4M10 3.2 8.2 5 10 6.8" />
    </>
  ),
  branch: (
    <>
      <circle cx="4" cy="3.9" r="1.6" />
      <circle cx="4" cy="12.1" r="1.6" />
      <circle cx="12" cy="5.6" r="1.6" />
      <path d="M4 5.5v5M12 7.2c0 2.6-8 1.6-8 3.3" />
    </>
  ),
  tree: <path d="M3 3.5h4v3H3zM9.5 9.5h3.5v3H9.5zM9.5 4.5h3.5v0M5 6.5V11h4.5M5 5h4.5" />,
  clock: (
    <>
      <circle cx="8" cy="8" r="5.75" />
      <path d="M8 4.8V8l2.1 1.3" />
    </>
  ),
  box: <path d="M2.5 3.5h11v3h-11zM3.5 6.5v6h9v-6M6.5 9h3" />,
  "step-done": (
    <>
      <circle cx="8" cy="8" r="7" fill="currentColor" stroke="none" />
      <path d="M5 8.2 7.1 10.3 11 6.2" className="glyph-knockout" />
    </>
  ),
  "step-failed": (
    <>
      <circle cx="8" cy="8" r="7" fill="currentColor" stroke="none" />
      <path d="M5.6 5.6l4.8 4.8M10.4 5.6l-4.8 4.8" className="glyph-knockout" />
    </>
  ),
  "step-running": <path d="M8 1.75A6.25 6.25 0 1 1 1.75 8" />,
  "step-pending": <circle cx="8" cy="8" r="6.25" strokeDasharray="2 2.4" />,
  analysis: <path d="M2.5 4h8M2.5 8h5M2.5 12h7M12.5 6.5v4M10.5 8.5h4" />,
  // The neutral connector mark: two stacked servers. For any connector without a licensed brand mark.
  server: (
    <>
      <rect x="2.5" y="2.5" width="11" height="4.5" rx="1.5" />
      <rect x="2.5" y="9" width="11" height="4.5" rx="1.5" />
      <path d="M5 4.75h.01M5 11.25h.01" />
    </>
  ),
};
const LABEL: Partial<Record<GlyphKind, string>> = { needs: "Needs you", failed: "Failed", working: "Working", unread: "New since you last looked", branch: "On a branch", sleeping: "Sleeping: reopens when you send" };
const PR_LABEL: Record<PrTone, string> = { open: "Pull request open", attention: "Pull request needs you", failed: "Pull request closed", merged: "Pull request merged", draft: "Draft pull request" };

/** One glyph. `tone` colours a pull request by its state. With no `label` (and no built-in one) it is decoration. */
export function Glyph({ kind, tone, label, size = "md" }: { kind: GlyphKind; tone?: PrTone; label?: string; size?: IconSize }) {
  const name = label ?? (kind === "pr" && tone ? PR_LABEL[tone] : LABEL[kind]);
  return (
    <svg className={`glyph glyph-${kind} size-${size}`} data-tone={tone} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" role={name ? "img" : undefined} aria-label={name} aria-hidden={name ? undefined : true}>
      {name && <title>{name}</title>}
      {SHAPES[kind]}
    </svg>
  );
}

export interface RowGlyph {
  kind: GlyphKind;
  tone?: PrTone;
}
/** The one glyph of a session row. Precedence: needs, failed, working, PR, branch, unread, sleeping, idle.
 *  `prs`: its pull requests (`session_pull_requests`); several are marked with the one that wants the user most.
 *  On a branch with none of them: the "branch" mark. */
/** `featureBranch`: the session's branch when git says it is not the repo's default (`SessionPullRequests.feature_branch`). */
export function sessionGlyph(s: Session, blocked: boolean, prs: readonly WorkItem[], featureBranch: string | null = null): RowGlyph {
  if (blocked || s.state === "waiting") return { kind: "needs" };
  if (s.state === "failed") return { kind: "failed" };
  if (atWork(s)) return { kind: "working" };
  const tone = prsTone(prs);
  if (tone) return { kind: "pr", tone };
  if (featureBranch) return { kind: "branch" };
  return { kind: s.changed_since_seen ? "unread" : sleeping(s) ? "sleeping" : "idle" };
}
/** News the leading glyph cannot carry: a pull request or branch outranks the unread dot, so a row with news says it at the end. */
export const unreadBehind = (s: Session, glyph: RowGlyph) => s.changed_since_seen && (glyph.kind === "pr" || glyph.kind === "branch");
/** The glyph of a rolled-up mark (a project, a rail icon). */
export const markGlyph = (mark: Mark): GlyphKind => (mark === "needs" ? "needs" : mark === "failed" ? "failed" : mark === "running" ? "working" : mark === "unseen" ? "unread" : "idle");
