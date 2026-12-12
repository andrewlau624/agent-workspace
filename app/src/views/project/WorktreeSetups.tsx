// A project's overview: how the setup recipe (`cockpit_ops::repo_setup`) went in each of its worktrees, with what the
// steps printed and a retry. Nothing when no repo of the project has `run` steps.
import { api } from "../../api";
import { Button, QueryError, StateMark } from "../../components/ui";
import { useAction, useQuery } from "../../lib/hooks";
import { ago, type Mark } from "../../lib/model";
import type { SetupState } from "../../types";

const SHOWN: Record<SetupState, { mark: Mark; label: string }> = {
  pending: { mark: "running", label: "Setup queued" },
  running: { mark: "running", label: "Setting up" },
  ok: { mark: "ready", label: "Set up" },
  partial: { mark: "failed", label: "Setup partly failed" },
  failed: { mark: "failed", label: "Setup failed" },
};

export function WorktreeSetups({ itemId, fail }: { itemId: string; fail: (e: unknown) => void }) {
  // Read again whenever a setup's row changes (queued, started, finished), whoever wrote it.
  const setups = useQuery(() => api.worktreeSetups(itemId), [itemId], `worktree-setups:${itemId}`, ["worktree_setups"]);
  const [act, busy] = useAction(fail);
  if (setups.error) return <QueryError error={setups.error} retry={setups.reload} />;
  if (!setups.data || setups.data.length === 0) return null;

  return (
    <section className="section" aria-label="Worktree setup">
      <h2 className="section-title">Worktree setup</h2>
      <ul className="list">
        {setups.data.map((s) => {
          const shown = SHOWN[s.state];
          const done = s.state !== "pending" && s.state !== "running";
          return (
            <li key={s.workspace_id} className="row row-static worktree-setup">
              <span className="row-icon">
                <StateMark mark={shown.mark} space />
              </span>
              <span className="row-main">
                <span className="row-title" title={s.path}>
                  {s.repo}
                </span>
                <span className="row-meta">
                  {shown.label}
                  {s.finished_at && ` ${ago(s.finished_at)} ago`}
                </span>
                {s.output && (
                  <details>
                    <summary>Log</summary>
                    <pre className="code">{s.output}</pre>
                  </details>
                )}
              </span>
              {done && (
                <span className="row-end">
                  <Button icon="refresh" busy={busy} onClick={() => void act(() => api.worktreeSetupRetry(s.workspace_id))}>
                    Run again
                  </Button>
                </span>
              )}
            </li>
          );
        })}
      </ul>
    </section>
  );
}
