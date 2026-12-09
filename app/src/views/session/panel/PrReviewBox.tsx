import { useState } from "react";
import { useApp } from "../../../App";
import { api } from "../../../api";
import { Button, Dialog, Segmented } from "../../../components/ui";
import { useAction } from "../../../lib/hooks";
import type { ReviewEvent } from "../../../rrw/types";

const EVENT: Record<ReviewEvent, { label: string; verb: string; done: string }> = {
  comment: { label: "Comment", verb: "Comment on", done: "Review comment posted" },
  approve: { label: "Approve", verb: "Approve", done: "Approved" },
  request_changes: { label: "Request changes", verb: "Request changes on", done: "Changes requested" },
};

/** The user's own review of a pull request, as on GitHub's "Review changes": a body and what it says. It is written
 *  to GitHub (`gh pr review`) only after a confirmation naming the pull request; GitHub's answer shows after the sync
 *  that `onDone` starts. */
export function PrReviewBox({ repo, number, url, onDone }: { repo: string; number: number; url: string | null; onDone: () => void }) {
  const app = useApp();
  const [act, busy] = useAction(app.fail);
  const [event, setEvent] = useState<ReviewEvent>("comment");
  const [body, setBody] = useState("");
  const [confirming, setConfirming] = useState(false);
  const needsBody = event !== "approve" && !body.trim();
  const submit = () =>
    act(async () => {
      await api.prReview(repo, number, event, body);
      setConfirming(false);
      setBody("");
      app.notify(EVENT[event].done, url ? { label: "Open", run: () => window.open(url, "_blank", "noreferrer") } : undefined);
      onDone();
    });
  return (
    <section className="prx-section prx-review" aria-label="Your review">
      <header className="prx-section-head">
        <span>Your review</span>
        <Segmented label="Review" value={event} onChange={setEvent} options={(Object.keys(EVENT) as ReviewEvent[]).map((e) => ({ value: e, label: EVENT[e].label }))} />
      </header>
      <textarea className="input" rows={3} aria-label="Review body" placeholder={event === "approve" ? "Leave a comment (optional)" : "Leave a comment"} value={body} onChange={(e) => setBody(e.target.value)} />
      <span className="prx-actions">
        <Button variant="primary" disabled={needsBody || busy} onClick={() => setConfirming(true)}>
          Submit review
        </Button>
      </span>
      {confirming && (
        <Dialog
          title={`${EVENT[event].verb} ${repo} #${number}?`}
          onClose={() => setConfirming(false)}
          footer={
            <>
              <Button onClick={() => setConfirming(false)}>Cancel</Button>
              <Button variant="primary" busy={busy} onClick={() => void submit()}>
                {EVENT[event].label}
              </Button>
            </>
          }
        >
          <p>This posts a review to GitHub as your gh account. It cannot be undone from the app.</p>
        </Dialog>
      )}
    </section>
  );
}
