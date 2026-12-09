import { useState } from "react";
import { useApp } from "../../../App";
import { api } from "../../../api";
import { AddressAction } from "../../../components/AddressAction";
import { Glyph, type GlyphKind } from "../../../components/glyphs";
import { Button, Dialog, Menu } from "../../../components/ui";
import { useAction, useStored } from "../../../lib/hooks";
import type { MergeMethod, PrChange } from "../../../rrw/types";
import type { WorkItem } from "../../../types";

const METHOD: Record<MergeMethod, { label: string; hint: string }> = {
  squash: { label: "Squash and merge", hint: "One commit on the base" },
  merge: { label: "Create a merge commit", hint: "Every commit, plus a merge commit" },
  rebase: { label: "Rebase and merge", hint: "Every commit, replayed on the base" },
};

/** Where the pull request stands for merging, from the synced `mergeable` / `merge_state` / `is_draft`. */
type Standing = "draft" | "conflicts" | "behind" | "blocked" | "unstable" | "ready" | "unknown";
function standing(pr: WorkItem, draft: boolean): Standing {
  if (draft) return "draft";
  if (pr.mergeable === "conflicting" || pr.merge_state === "dirty") return "conflicts";
  switch (pr.merge_state) {
    case "behind":
      return "behind";
    case "blocked":
      return "blocked";
    case "unstable":
      return "unstable";
    case "clean":
    case "has_hooks":
      return "ready";
    case "draft":
      return "draft";
    case "unknown":
    case null:
      return "unknown";
  }
}
const LINE: Record<Standing, { glyph: GlyphKind; text: (base: string) => string }> = {
  draft: { glyph: "step-pending", text: () => "This is a draft: mark it ready for review before it can merge" },
  conflicts: { glyph: "step-failed", text: (base) => `Conflicts with ${base}: resolve them before it can merge` },
  behind: { glyph: "step-pending", text: (base) => `Behind ${base}: update the branch to merge` },
  blocked: { glyph: "step-pending", text: () => "Blocked: it needs approving reviews or passing required checks" },
  unstable: { glyph: "step-pending", text: () => "Some checks are failing; it can still merge" },
  ready: { glyph: "step-done", text: () => "Ready to merge" },
  unknown: { glyph: "step-running", text: () => "GitHub is still working out whether it can merge" },
};

type Pending = { kind: "merge"; auto: boolean } | { kind: "change"; change: PrChange };

/** The merge box, as at the end of GitHub's conversation: where the pull request stands and what the user can do about
 *  it. Every action writes to GitHub through `gh` after a confirmation naming the pull request; conflicts go to the agent. */
export function PrMergeBox({ pr, repo, number, headSha, draft, onDone }: { pr: WorkItem; repo: string; number: number; headSha: string | null; draft: boolean; onDone: () => void }) {
  const app = useApp();
  const [act, busy] = useAction(app.fail);
  const [method, setMethod] = useStored<MergeMethod>(`cockpit.merge-method:${repo}`, "squash");
  const [pending, setPending] = useState<Pending | null>(null);
  const base = pr.base_ref ?? "the base branch";
  const name = `${repo} #${number}`;
  const run = (p: Pending) =>
    act(async () => {
      if (p.kind === "merge") {
        await api.prMerge(repo, number, method, p.auto, headSha!);
        app.notify(p.auto ? "Auto-merge is on" : "Merged");
      } else {
        await api.prChange(repo, number, p.change);
        app.notify(CHANGE[p.change].done);
      }
      setPending(null);
      onDone();
    });


  if (pr.upstream_state === "closed")
    return (
      <section className="prx-section prx-merge" aria-label="Merge">
        <p className="prx-merge-line">
          <Glyph kind="step-failed" />
          Closed without merging
        </p>
        <span className="prx-actions">
          <Button onClick={() => setPending({ kind: "change", change: "reopen" })}>Reopen</Button>
        </span>
        {pending && <Confirm pending={pending} />}
      </section>
    );
  if (pr.upstream_state !== "open") return null;

  const now = standing(pr, draft);
  const canMerge = !!headSha && now !== "draft" && now !== "conflicts" && now !== "blocked";
  const canAuto = !!headSha && (now === "blocked" || now === "unknown" || now === "unstable");
  function Confirm({ pending: p }: { pending: Pending }) {
    const title = p.kind === "merge" ? (p.auto ? `Turn on auto-merge for ${name}?` : `${METHOD[method].label}: ${name}?`) : `${CHANGE[p.change].verb} ${name}?`;
    const say = p.kind === "merge" ? (p.auto ? `GitHub merges it (${METHOD[method].label.toLowerCase()}) once its required reviews and checks pass.` : `It merges into ${base} now, as your gh account.`) : CHANGE[p.change].say(base);
    return (
      <Dialog
        title={title}
        onClose={() => setPending(null)}
        footer={
          <>
            <Button onClick={() => setPending(null)}>Cancel</Button>
            <Button variant={p.kind === "change" && p.change === "close" ? "danger" : "primary"} busy={busy} onClick={() => void run(p)}>
              {p.kind === "merge" ? (p.auto ? "Turn on auto-merge" : "Merge") : CHANGE[p.change].label}
            </Button>
          </>
        }
      >
        <p>{say} This writes to GitHub and cannot be undone from the app.</p>
      </Dialog>
    );
  }

  return (
    <section className="prx-section prx-merge" aria-label="Merge" data-standing={now}>
      <p className="prx-merge-line">
        <Glyph kind={LINE[now].glyph} />
        {LINE[now].text(base)}
      </p>
      <span className="prx-actions">
        {now === "draft" && <Button onClick={() => setPending({ kind: "change", change: "ready_for_review" })}>Ready for review</Button>}
        {now === "conflicts" && <AddressAction itemId={pr.id} intent="resolve_conflicts" className="btn btn-default" />}
        {now === "behind" && <Button onClick={() => setPending({ kind: "change", change: "update_branch" })}>Update branch</Button>}
        {now !== "draft" && now !== "conflicts" && (
          <>
            <Button variant="primary" disabled={!canMerge || busy} onClick={() => setPending({ kind: "merge", auto: false })}>
              {METHOD[method].label}
            </Button>
            <Menu label="Merge method" icon="chevron-down" items={(Object.keys(METHOD) as MergeMethod[]).map((m) => ({ label: METHOD[m].label, hint: METHOD[m].hint, checked: m === method, onSelect: () => setMethod(m) }))} />
            {canAuto && <Button onClick={() => setPending({ kind: "merge", auto: true })}>Enable auto-merge</Button>}
          </>
        )}
        <Menu label="More pull request actions" items={[{ label: "Close pull request", icon: "x", danger: true, onSelect: () => setPending({ kind: "change", change: "close" }) }, pr.url && { label: "Copy link", icon: "copy", onSelect: () => void navigator.clipboard.writeText(pr.url!).then(() => app.notify("Link copied"), app.fail) }]} />
      </span>
      {pending && <Confirm pending={pending} />}
    </section>
  );
}

const CHANGE: Record<PrChange, { label: string; verb: string; done: string; say: (base: string) => string }> = {
  update_branch: { label: "Update branch", verb: "Update the branch of", done: "Branch updated", say: (base) => `GitHub merges ${base} into the pull request's branch.` },
  ready_for_review: { label: "Ready for review", verb: "Mark ready for review:", done: "Marked ready for review", say: () => "It stops being a draft and its reviewers are asked." },
  close: { label: "Close", verb: "Close", done: "Closed", say: () => "It closes without merging; its branch stays." },
  reopen: { label: "Reopen", verb: "Reopen", done: "Reopened", say: () => "It opens again with its branch as it is." },
};
