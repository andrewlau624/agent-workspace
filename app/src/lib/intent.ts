// What "address this" or "start" asks the agent to do, decided from a pull request's own data: an open review thread or
// requested changes ask for `address_review`, a failed check for `fix_checks`. Nothing unresolved: nothing to address.
// Being unseen is not a reason: a comment the user already read still waits while its thread is open.
import type { WorkIntent, WorkItemRole } from "../types";

/** The parts of a pull request (a `WorkItem` or a `LinkedItem`) that say what is left to address. */
export interface PrOpen {
  unresolved_threads: number | null;
  review_decision: string | null;
  checks_failed: number;
}

/** What is left to address on a pull request, review first (a fix for a comment often fixes the check too). */
export function prIntents(pr: PrOpen): WorkIntent[] {
  const out: WorkIntent[] = [];
  if ((pr.unresolved_threads ?? 0) > 0 || pr.review_decision?.toLowerCase() === "changes_requested") out.push("address_review");
  if (pr.checks_failed > 0) out.push("fix_checks");
  return out;
}

/** What Start asks for on an item nobody works on yet: a review when the user's review was requested, else the explainer. */
export const startIntent = (role: WorkItemRole | null): WorkIntent => (role === "review" ? "review" : "explain");

export const INTENT_LABEL: Record<WorkIntent, string> = {
  explain: "Start",
  review: "Review",
  fix_checks: "Fix checks",
  address_review: "Address review",
  resolve_conflicts: "Resolve with agent",
};
