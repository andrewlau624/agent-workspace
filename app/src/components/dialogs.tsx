import { useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { useAction } from "../lib/hooks";
import { HARNESS_LABEL, sessionTitle } from "../lib/model";
import type { Harness, Session } from "../types";
import { Button, Dialog, MockTag, Segmented } from "./ui";

type Place = "folder" | "none";

export function NewSessionDialog({ workItemId, onClose }: { workItemId?: string; onClose: () => void }) {
  const app = useApp();
  const [place, setPlace] = useState<Place>("folder");
  const [cwd, setCwd] = useState("");
  const [harness, setHarness] = useState<Harness>("claude_code");
  const [itemId, setItemId] = useState(workItemId ?? "");
  const [prompt, setPrompt] = useState("");
  const [run, busy] = useAction(app.fail);
  const needsFolder = place === "folder" && !cwd.trim();
  const openItems = app.items.filter((i) => i.status === "open");

  const start = () =>
    run(async () => {
      const session = await api.sessionStart({ harness, cwd: place === "folder" ? cwd.trim() : null, prompt: prompt.trim(), work_item_id: itemId || null });
      onClose();
      app.go({ view: "session", id: session.id });
    });

  return (
    <Dialog
      title="New session"
      onClose={onClose}
      footer={
        <>
          <MockTag of="sessionStart" />
          <span className="spacer" />
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" icon="play" busy={busy} disabled={needsFolder} onClick={start}>
            Start session
          </Button>
        </>
      }
    >
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          if (!needsFolder) void start();
        }}
      >
        <div className="field">
          <span className="field-label" id="ns-where">Where</span>
          <Segmented label="Where" value={place} onChange={setPlace} options={[{ value: "folder", label: "In a folder" }, { value: "none", label: "No folder" }]} />
          {place === "folder" ? (
            <input className="input mono" data-autofocus aria-labelledby="ns-where" placeholder="~/code/my-repo" value={cwd} onChange={(e) => setCwd(e.target.value)} spellCheck={false} />
          ) : (
            <p className="field-hint">A plain chat with no working directory. You can promote it to a work item later.</p>
          )}
        </div>
        <div className="field">
          <span className="field-label">Agent</span>
          <Segmented label="Agent" value={harness} onChange={setHarness} options={[{ value: "claude_code", label: HARNESS_LABEL.claude_code }, { value: "opencode", label: HARNESS_LABEL.opencode }]} />
          {harness === "opencode" && <p className="field-hint">Uses the shared OpenCode server. Good for cheap or simple tasks.</p>}
        </div>
        <label className="field">
          <span className="field-label">Work item (optional)</span>
          <select className="input" value={itemId} onChange={(e) => setItemId(e.target.value)}>
            <option value="">None, just a session</option>
            {openItems.map((i) => (
              <option key={i.id} value={i.id}>
                {i.repo ? `${i.repo}${i.number ? ` #${i.number}` : ""} · ` : ""}
                {i.title}
              </option>
            ))}
          </select>
        </label>
        <label className="field">
          <span className="field-label">First message (optional)</span>
          <textarea className="input" rows={3} placeholder="What should the agent do?" value={prompt} onChange={(e) => setPrompt(e.target.value)} />
        </label>
      </form>
    </Dialog>
  );
}

export function PromoteDialog({ session, onClose }: { session: Session; onClose: () => void }) {
  const app = useApp();
  const [title, setTitle] = useState(sessionTitle(session));
  const [toWorktree, setToWorktree] = useState(false);
  const [run, busy] = useAction(app.fail);

  const promote = () =>
    run(async () => {
      const item = await api.sessionPromote({ session_id: session.id, title: title.trim(), to_worktree: toWorktree });
      onClose();
      app.go({ view: "item", id: item.id });
    });

  return (
    <Dialog
      title="Promote to work item"
      onClose={onClose}
      footer={
        <>
          <MockTag of="sessionPromote" />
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
          <input type="checkbox" checked={toWorktree} disabled={!session.repo} onChange={(e) => setToWorktree(e.target.checked)} />
          <span>Move the session to its own worktree{!session.repo && " (needs a git repo)"}</span>
        </label>
        <p className="field-hint">The session keeps its transcript. The work item gives it a place in the Work tab and an Artifacts tab.</p>
      </form>
    </Dialog>
  );
}
