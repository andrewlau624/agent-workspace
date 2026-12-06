import { useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { useAction } from "../lib/hooks";
import { sessionTitle } from "../lib/model";
import type { Session } from "../types";
import { Button, Dialog } from "./ui";

/** Turns a loose session into a project (a manual work item), optionally with its own git worktree. */
export function PromoteDialog({ session, onClose }: { session: Session; onClose: () => void }) {
  const app = useApp();
  const [title, setTitle] = useState(sessionTitle(session, app.prompts));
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
      title="New project"
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" busy={busy} disabled={!title.trim()} onClick={promote}>
            Create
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
        <input className="input" data-autofocus aria-label="Project name" value={title} onChange={(e) => setTitle(e.target.value)} />
        {session.cwd && (
          <label className="check">
            <input type="checkbox" checked={toWorktree} onChange={(e) => setToWorktree(e.target.checked)} />
            <span>Give it a git worktree</span>
          </label>
        )}
      </form>
    </Dialog>
  );
}
