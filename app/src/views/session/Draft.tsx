import { useCallback, useState, type ReactNode } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { humanError, sidecarNotReady } from "../../lib/errors";
import { baseName } from "../../lib/model";
import { Composer, useDraft } from "./Composer";
import { defaults } from "../../lib/modes";
import { ModeMenu, ModelMenu, type Choice } from "./ModelMenu";

interface DraftProps {
  /** The folder the chat will run in; null is a quick chat with no folder. */
  folder: string | null;
  workItemId?: string;
  workspaceId?: string;
  /** Quiet controls inside the message box, after the folder (a project's folder chooser, the model). */
  tools?: ReactNode;
}

/**
 * A chat that does not exist yet: the message box alone, focused. The session is created by the first message,
 * so changing your mind leaves nothing behind. A message that cannot be sent stays in the box with the reason above it.
 */
export function DraftView({ folder, workItemId, workspaceId, tools }: DraftProps) {
  const [choice, setChoice] = useState<Choice>(() => ({ model: defaults.model(), mode: defaults.mode() }));
  const app = useApp();
  const [draft, setDraft] = useDraft(`new:${workItemId ?? ""}:${folder ?? ""}`);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // "/" and "@" work before the session exists: the folder's own commands, skills and files.
  const commands = useCallback(() => api.sessionCommands({ cwd: folder ?? undefined }).then((l) => l.commands), [folder]);

  const send = () => {
    const prompt = draft.trim();
    if (!prompt || busy) return;
    setBusy(true);
    setError(null);
    app.start({ prompt, cwd: folder, workItemId, workspaceId, model: choice.model, permissionMode: choice.mode }).then(
      () => setDraft(""),
      (e) => (setBusy(false), setError(sidecarNotReady(e) ? "The agent is still getting ready" : humanError(e))),
    );
  };

  return (
    <div className="session draft">
      <div className="session-main">
        <div className="session-lead">
          <ModelMenu choice={choice} onChoice={setChoice} />
          <ModeMenu choice={choice} onChoice={setChoice} />
        </div>
        <div className="composer-wrap composer-centre">
          {error && (
            <p className="send-error" role="alert">
              {error}
              <button type="button" className="link" onClick={send}>
                Retry
              </button>
            </p>
          )}
          <Composer
            value={draft}
            onChange={setDraft}
            onSend={send}
            busy={busy}
            placeholder="Ask anything"
            commands={folder ? commands : undefined}
            cwd={folder ?? undefined}
            onError={app.fail}
            focusOnMount
            tools={
              <>
                {folder && !workItemId && (
                  <span className="composer-chip" title={folder}>
                    {baseName(folder)}
                  </span>
                )}
                {tools}
              </>
            }
          />
        </div>
      </div>
    </div>
  );
}
