import { useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Button, Empty, Menu, Page, QueryError, StateMark } from "../components/ui";
import { humanError } from "../lib/errors";
import { useAction, useQuery } from "../lib/hooks";
import { ago } from "../lib/model";
import type { LinkedRepo } from "../types";
import "../styles/settings.css";

/** Which sync is in flight: one row's, or the retry at the top. */
const ALL = "*";

export function SettingsView() {
  const app = useApp();
  const status = useQuery(() => api.githubStatus(), []);
  const [syncing, setSyncing] = useState<string | null>(null);
  const [removed, setRemoved] = useState<ReadonlySet<string>>(new Set());
  const [act, adding] = useAction(app.fail);

  const sync = async (key: string) => {
    setSyncing(key);
    try {
      await api.githubSync();
    } catch (e) {
      app.fail(e);
    } finally {
      setSyncing(null);
      status.reload();
    }
  };
  const add = () =>
    act(async () => {
      const folder = await api.pickFolder();
      if (!folder) return;
      await api.repoAdd(folder);
      status.reload();
      void api.githubSync().then(status.reload, app.fail);
    });
  const hide = (repo: string, gone: boolean) =>
    setRemoved((now) => {
      const set = new Set(now);
      if (gone) set.add(repo);
      else set.delete(repo);
      return set;
    });
  const remove = (r: LinkedRepo) => {
    hide(r.repo, true);
    app.later(
      "Removed",
      () => api.repoRemove(r.repo).then(status.reload),
      () => hide(r.repo, false),
    );
  };

  const repos = (status.data?.repos ?? []).filter((r) => !removed.has(r.repo));
  const overall = status.data?.last_error && !repos.some((r) => r.last_error) ? humanError(status.data.last_error) : null;

  return (
    <Page title="Settings">
      <section className="set-section" aria-labelledby="set-repos">
        <header className="set-head">
          <h2 className="set-title" id="set-repos">
            Repositories
          </h2>
          <Button icon="plus" busy={adding} onClick={() => void add()}>
            Add repository
          </Button>
        </header>
        <QueryError error={status.error} retry={status.reload} />
        {status.data && status.data.login === null && <p className="set-note">GitHub CLI is not signed in</p>}
        {overall && (
          <p className="load-error" role="alert">
            {overall}
            <button type="button" className="link" disabled={syncing !== null} onClick={() => void sync(ALL)}>
              Retry
            </button>
          </p>
        )}
        {status.data && repos.length === 0 && <Empty>No repositories yet</Empty>}
        <ul className="list">
          {repos.map((r) => {
            const busy = syncing === r.repo;
            return (
              <li key={r.repo} className="row row-static" aria-busy={busy || undefined}>
                <span className="row-main">
                  <span className="row-title" title={r.path ?? undefined}>
                    {r.repo}
                  </span>
                  {busy ? (
                    <span className="row-meta">Syncing</span>
                  ) : r.last_error ? (
                    <span className="row-meta set-bad">
                      <StateMark mark="failed" />
                      {humanError(r.last_error)}
                    </span>
                  ) : (
                    <span className="row-meta">{r.last_synced_at ? `Synced ${ago(r.last_synced_at)} ago` : "Not synced yet"}</span>
                  )}
                </span>
                <span className="row-end">
                  <Menu
                    items={[
                      { label: "Sync now", icon: "refresh", disabled: syncing !== null, onSelect: () => void sync(r.repo) },
                      { label: "Remove", icon: "trash", danger: true, onSelect: () => remove(r) },
                    ]}
                  />
                </span>
              </li>
            );
          })}
        </ul>
      </section>
    </Page>
  );
}
