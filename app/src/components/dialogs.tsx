import { useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { useAction } from "../lib/hooks";
import { sessionTitle } from "../lib/model";
import type { Session } from "../types";
import { Button, Dialog } from "./ui";

export function PromoteDialog({ session, onClose }: { session: Session; onClose: () => void }) {
  const app = useApp();
  const [title, setTitle] = useState(sessionTitle(session));
  const [toWorktree, setToWorktree] = useState(false);
  const [run, busy] = useAction(app.fail);

  const promote = () =>
    run(async () => {
      const item = await api.sessionPromote({ session_id: session.id, title: title.trim() });
      onClose();
      app.go({ view: "item", id: item.id });
      // The item exists either way; a worktree that cannot be made is reported, not rolled back.
      if (toWorktree && session.cwd) await api.workItemCreateWorktree({ work_item_id: item.id, repo_path: session.cwd, branch: null });
    });

  return (
    <Dialog
      title="Promote to work item"
      onClose={onClose}
      footer={
        <>
          <span className="spacer" />
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" icon="promote" busy={busy} disabled={!title.trim()} onClick={promote}>
            Promote
          </Button>
        </>
      }
    >
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          if (title.trim()) void promote();
        }}
      >
        <label className="field">
          <span className="field-label">Title</span>
          <input className="input" data-autofocus value={title} onChange={(e) => setTitle(e.target.value)} />
        </label>
        <label className="check">
          <input type="checkbox" checked={toWorktree} disabled={!session.cwd} onChange={(e) => setToWorktree(e.target.checked)} />
          <span>Create a git worktree for it{!session.cwd && " (the session has no folder)"}</span>
        </label>
        <p className="field-hint">The session keeps its transcript and its folder. The worktree is a new branch off this folder's repo, where new sessions for the item start.</p>
      </form>
    </Dialog>
  );
}
