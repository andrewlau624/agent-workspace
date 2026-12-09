// "Run…": one command in each chosen place, each in its own terminal so the output stays apart. The command is per repo
// (`make test-impacted` in the server, `bun test` in the site): offered from the one last run in that repo, with the
// folder's own package.json scripts and Makefile targets as suggestions.
import { useEffect, useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Button, Dialog, Menu } from "../../components/ui";
import { baseName } from "../../lib/model";
import { commandKey, shortRepo, terminalChoices } from "../../lib/places";
import type { Place, RepoCommands } from "../../types";

/** One terminal to open: where, whose command it is, and the command. */
export interface PlannedRun {
  place: Place;
  repo: string;
  command: string;
}

const SOURCE: Record<RepoCommands["suggestions"][number]["source"], string> = { package_script: "package.json", make_target: "Makefile" };

export function RunInPlaces({ cwd, places, onClose, onRun }: { cwd: string | null; places: Place[]; onClose: () => void; onRun: (runs: PlannedRun[]) => Promise<void> }) {
  const app = useApp();
  // The session's places in the terminal menu's order: its own, its pull requests', its folders, the other worktrees.
  const choices = terminalChoices(cwd, places, undefined).flatMap((c) => (c.place ? [{ ...c, place: c.place }] : []));
  const [chosen, setChosen] = useState(() => new Set(choices.filter((c) => c.section === "This chat" || c.section === "Pull requests").map((c) => c.place.path)));
  const picked = choices.filter((c) => chosen.has(c.place.path));
  const keys = [...new Set(picked.map((c) => commandKey(c.place)))];
  const [offered, setOffered] = useState<Record<string, RepoCommands>>({});
  const [commands, setCommands] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    for (const key of keys) {
      if (offered[key]) continue;
      const at = picked.find((c) => commandKey(c.place) === key)!.place.path;
      api.terminalCommands(key, at).then(
        (got) => {
          setOffered((o) => ({ ...o, [key]: got }));
          setCommands((c) => (key in c ? c : { ...c, [key]: got.remembered ?? "" }));
        },
        (e: unknown) => app.fail(e instanceof Error ? e.message : String(e)),
      );
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [keys.join("\n")]);

  const ready = picked.length > 0 && keys.every((k) => (commands[k] ?? "").trim());
  const submit = async () => {
    setBusy(true);
    try {
      await onRun(picked.map((c) => ({ place: c.place, repo: commandKey(c.place), command: commands[commandKey(c.place)]!.trim() })));
    } finally {
      setBusy(false);
    }
  };
  const toggle = (path: string, on: boolean) => setChosen((s) => (on ? new Set([...s, path]) : new Set([...s].filter((p) => p !== path))));
  const named = (key: string) => {
    const p = places.find((x) => commandKey(x) === key);
    return p?.repo ? shortRepo(p.repo) : baseName(key);
  };

  return (
    <Dialog
      title="Run in each place"
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" icon="play" busy={busy} disabled={!ready || busy} onClick={() => void submit()}>
            {picked.length > 1 ? `Run in ${picked.length} terminals` : "Run"}
          </Button>
        </>
      }
    >
      <form className="form" onSubmit={(e) => (e.preventDefault(), ready && !busy && void submit())}>
        <div className="field" role="group" aria-label="Places">
          <span className="field-label">Places</span>
          {choices.map((c) => (
            <label key={c.place.path} className="check" title={c.place.path}>
              <input type="checkbox" checked={chosen.has(c.place.path)} onChange={(e) => toggle(c.place.path, e.target.checked)} />
              <span className="run-place">{c.hint ? `${c.label} ${c.hint}` : c.label}</span>
            </label>
          ))}
        </div>
        {keys.map((key) => {
          const got = offered[key];
          return (
            <div key={key} className="field">
              <span className="field-label">Command in {named(key)}</span>
              <span className="run-command">
                <input className="input" aria-label={`Command in ${named(key)}`} value={commands[key] ?? ""} placeholder={got ? "A command, as you would type it" : "Finding its commands…"} onChange={(e) => setCommands((c) => ({ ...c, [key]: e.target.value }))} />
                {!!got?.suggestions.length && (
                  <Menu
                    icon="chevron-down"
                    label={`Commands ${named(key)} declares`}
                    items={got.suggestions.map((s, n) => ({ label: s.command, section: s.source !== got.suggestions[n - 1]?.source ? SOURCE[s.source] : undefined, checked: s.command === commands[key], onSelect: () => setCommands((c) => ({ ...c, [key]: s.command })) }))}
                  />
                )}
              </span>
            </div>
          );
        })}
      </form>
    </Dialog>
  );
}
