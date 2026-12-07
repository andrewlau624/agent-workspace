import { useEffect, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Button, Empty, Menu, Page, QueryError, Segmented, StateMark } from "../components/ui";
import { humanError } from "../lib/errors";
import { useAction, useQuery } from "../lib/hooks";
import { ago } from "../lib/model";
import { defaults, MODES, modeLabel } from "../lib/modes";
import { appearance, setAppearance } from "../lib/theme";
import type { LinkedRepo, MemoryUsage } from "../types";
import "../styles/settings.css";

/** How often the memory line is read while Settings is open. One syscall per process: cheap. */
const MEMORY_EVERY_MS = 3000;
const LIVE_CAPS = [1, 2, 3, 4, 6, 8, 12, 0];
const capLabel = (cap: number) => (cap === 0 ? "No limit" : String(cap));
const mb = (n: number) => (n >= 1024 ? `${(n / 1024).toFixed(1)} GB` : `${Math.round(n)} MB`);

/** Live: the app, its web view, the sidecar, the agent processes and the terminals, and the cap on live agent sessions. */
function MemorySection({ fail }: { fail: (e: unknown) => void }) {
  const [usage, setUsage] = useState<MemoryUsage | null>(null);
  useEffect(() => {
    let live = true;
    const read = () => api.memoryUsage().then((u) => live && setUsage(u), () => {});
    read();
    const timer = setInterval(read, MEMORY_EVERY_MS);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, []);
  const setCap = (cap: number) => api.agentLimitSet(cap).then((max_live) => setUsage((u) => u && { ...u, max_live }), fail);
  return (
    <section className="set-section" aria-labelledby="set-memory">
      <header className="set-head">
        <h2 className="set-title" id="set-memory">
          Memory
        </h2>
        <span className="set-memory-total mono">{usage ? mb(usage.total_mb) : "…"}</span>
      </header>
      <div className="set-row">
        <span>In use now</span>
        <span className="set-memory mono" data-testid="memory-line">
          {usage
            ? `App ${mb(usage.app_mb)} · Web view ${mb(usage.webview_mb)} · Sidecar ${mb(usage.sidecar_mb)} · Agents ${mb(usage.agents_mb)} (${usage.live_sessions ?? 0} live, ${usage.agent_processes} processes) · Terminals ${mb(usage.terminals_mb)}`
            : "…"}
        </span>
      </div>
      <div className="set-row">
        <span title="Each live session keeps a Claude Code process and its MCP servers in memory. Over the limit, the session idle longest is closed; it resumes where it was on its next message.">Live agent sessions at once</span>
        <Menu
          label="Live agent sessions at once"
          trigger={<span className="model-name">{usage ? capLabel(usage.max_live) : "…"}</span>}
          items={LIVE_CAPS.map((cap) => ({ label: capLabel(cap), checked: usage?.max_live === cap, onSelect: () => void setCap(cap) }))}
        />
      </div>
    </section>
  );
}

/** Which sync is in flight: one row's, or the retry at the top. */
const ALL = "*";

export function SettingsView() {
  const [look, setLook] = useState(appearance);
  const models = useQuery(() => api.modelsList(), []);
  const [start, setStart] = useState(() => ({ model: defaults.model(), mode: defaults.mode() }));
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
      <section className="set-section" aria-labelledby="set-new">
        <header className="set-head">
          <h2 className="set-title" id="set-new">
            New sessions
          </h2>
        </header>
          <div className="set-row">
            <span>Model</span>
                          <Menu
                label="Default model"
                trigger={<span className="model-name">{models.data?.find((m) => m.value === (start.model ?? "default"))?.display_name ?? start.model ?? "Default"}</span>}
                items={(models.data ?? []).map((m) => ({ label: m.display_name, checked: m.value === (start.model ?? "default"), onSelect: () => (defaults.setModel(m.value), setStart({ ...start, model: defaults.model() })) }))}
              />
          </div>
          <div className="set-row">
            <span>Permission mode</span>
                          <Menu
                label="Default permission mode"
                trigger={<span className="model-name">{modeLabel(start.mode ?? "default")}</span>}
                items={MODES.map(([value, label, title]) => ({ label, title, checked: value === (start.mode ?? "default"), danger: value === "bypass_permissions", onSelect: () => (defaults.setMode(value), setStart({ ...start, mode: defaults.mode() })) }))}
              />
          </div>
      </section>
      <section className="set-section" aria-labelledby="set-look">
        <header className="set-head">
          <h2 className="set-title" id="set-look">
            Appearance
          </h2>
          <Segmented
            label="Appearance"
            value={look}
            onChange={(choice) => (setAppearance(choice), setLook(choice))}
            options={[
              { value: "system", label: "System" },
              { value: "light", label: "Light" },
              { value: "dark", label: "Dark" },
            ]}
          />
        </header>
      </section>
      <MemorySection fail={app.fail} />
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
                    <span className="row-meta">{r.last_synced_at ? (ago(r.last_synced_at) === "now" ? "Synced just now" : `Synced ${ago(r.last_synced_at)} ago`) : "Not synced yet"}</span>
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
