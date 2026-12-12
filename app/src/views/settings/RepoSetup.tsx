// Settings → Repositories: one repo's setup recipe (`cockpit_ops::repo_setup`). `run` steps are run by the app in each
// new worktree of the repo; `tell` steps are told to a session working in it. "Suggest from repo" adds the commands
// "Run…" offers for the clone (package.json scripts, Makefile targets) as `tell` steps: the user picks what to run.
import { useEffect, useState } from "react";
import { api } from "../../api";
import { Button, IconButton, QueryError, Segmented } from "../../components/ui";
import { useAction, useQuery } from "../../lib/hooks";
import type { LinkedRepo, SetupStep, SetupStepKind } from "../../types";

const KINDS: { value: SetupStepKind; label: string }[] = [
  { value: "run", label: "Run" },
  { value: "tell", label: "Tell" },
];

export function RepoSetupEditor({ repo, fail, onClose }: { repo: LinkedRepo; fail: (e: unknown) => void; onClose: () => void }) {
  const saved = useQuery(() => api.repoSetupGet(repo.repo), [repo.repo], `repo-setup:${repo.repo}`);
  const [steps, setSteps] = useState<SetupStep[] | null>(null);
  const [act, busy] = useAction(fail);
  useEffect(() => {
    if (saved.data && steps === null) setSteps(saved.data.steps);
  }, [saved.data, steps]);
  if (saved.error) return <QueryError error={saved.error} retry={saved.reload} />;
  if (!steps) return null;

  const put = (at: number, patch: Partial<SetupStep>) => setSteps(steps.map((s, i) => (i === at ? { ...s, ...patch } : s)));
  const suggest = () =>
    act(async () => {
      const found = await api.terminalCommands(repo.repo, repo.path!);
      const have = new Set(steps.map((s) => s.text));
      setSteps([...steps, ...found.suggestions.filter((c) => !have.has(c.command)).map((c): SetupStep => ({ kind: "tell", text: c.command }))]);
    });
  const save = () =>
    act(async () => {
      const next = await api.repoSetupSet(repo.repo, steps);
      setSteps(next.steps);
      saved.reload();
      onClose();
    });

  return (
    <div className="repo-setup" aria-label={`Setup recipe of ${repo.repo}`}>
      <p className="set-note">Run: the app runs it in each new worktree of {repo.repo}. Tell: a session working in it is told at start.</p>
      {steps.map((step, i) => (
        <div key={i} className="repo-setup-step">
          <Segmented label="Step kind" value={step.kind} options={KINDS} onChange={(kind) => put(i, { kind })} />
          <input className="input" aria-label={`Step ${i + 1}`} value={step.text} placeholder={step.kind === "run" ? "bun install" : "Test with `bun test src`."} onChange={(e) => put(i, { text: e.target.value })} />
          <IconButton icon="trash" label="Remove step" onClick={() => setSteps(steps.filter((_, j) => j !== i))} />
        </div>
      ))}
      <div className="repo-setup-actions">
        <Button icon="plus" onClick={() => setSteps([...steps, { kind: "run", text: "" }])}>
          Add step
        </Button>
        <Button icon="sparkle" busy={busy} disabled={!repo.path} title={repo.path ? undefined : "Link the repository's clone first"} onClick={() => void suggest()}>
          Suggest from repo
        </Button>
        <span className="repo-setup-end">
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" busy={busy} onClick={() => void save()}>
            Save
          </Button>
        </span>
      </div>
    </div>
  );
}
