import { useEffect, useState, type ReactNode } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { ListPane, PaneRow } from "../components/shell/ListPane";
import { useUsage } from "../lib/usage";
import { Button, Empty, Icon, Menu, QueryError, Segmented, StateMark } from "../components/ui";
import { Page } from "../components/layout";
import { humanError } from "../lib/errors";
import { useAction, useQuery } from "../lib/hooks";
import { optimistic } from "../lib/cache";
import { ago, modelName } from "../lib/model";
import { defaults, MODES, modeLabel } from "../lib/modes";
import { appearance, setAppearance } from "../lib/theme";
import type { LinkedRepo, MemoryUsage } from "../types";
import type { RecordingSettings } from "../rrw/types";
import "../styles/settings.css";
import { ConnectorsSection } from "./settings/Connectors";

/** How often the memory line is read while Settings is open. One syscall per process: cheap. */
const MEMORY_EVERY_MS = 3000;
const LIVE_CAPS = [1, 2, 3, 4, 6, 8, 12, 0];
const capLabel = (cap: number) => (cap === 0 ? "No limit" : String(cap));
/** A pop-up's face: the value and a small up/down chevron, no fill (the NSPopUpButton look). */
const popup = (value: ReactNode) => (
  <span className="popup">
    <span className="model-name">{value}</span>
    <Icon name="updown" size="sm" />
  </span>
);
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
    <section className="set-section" aria-label="Memory">
      <div className="set-group" data-testid="memory-line">
        <div className="set-row">
          <span>Memory in use</span>
          <span className="set-value">{usage ? mb(usage.total_mb) : "…"}</span>
        </div>
        {usage &&
          ([
            ["App", mb(usage.app_mb)],
            ["Web view", mb(usage.webview_mb)],
            ["Sidecar", mb(usage.sidecar_mb)],
            ["Agents", `${mb(usage.agents_mb)} · ${usage.live_sessions ?? 0} live, ${usage.agent_processes} processes`],
            ["Terminals", mb(usage.terminals_mb)],
          ] as const).map(([label, value]) => (
            <div key={label} className="set-row set-sub">
              <span>{label}</span>
              <span className="set-value">{value}</span>
            </div>
          ))}
      </div>
      <div className="set-group">
      <div className="set-row">
        <span title="Each live session keeps a Claude Code process and its MCP servers in memory. Over the limit, the session idle longest is closed; it resumes where it was on its next message.">Live agent sessions at once</span>
        <Menu
          label="Live agent sessions at once"
          trigger={popup(usage ? capLabel(usage.max_live) : "…")}
          items={LIVE_CAPS.map((cap) => ({ label: capLabel(cap), checked: usage?.max_live === cap, onSelect: () => void setCap(cap) }))}
        />
      </div>
      </div>
    </section>
  );
}

/** When a test run records itself, and how many recordings a project keeps. */
function RecordingsSection({ fail }: { fail: (e: unknown) => void }) {
  const settings = useQuery(() => api.recordingSettingsGet(), [], "recording-settings");
  const set = (next: RecordingSettings) => void optimistic<RecordingSettings, RecordingSettings>("recording-settings", () => next, api.recordingSettingsSet(next)).catch(fail);
  const now = settings.data;
  return (
    <section className="set-section set-group" aria-label="Recordings">
      <div className="set-row">
        <span title="After a session opens a pull request, the app is started with the project's run command and the change is tested step by step. Projects without a run command are skipped.">Record a test run when a pull request opens</span>
        {now && (
          <Segmented
            label="Record a test run when a pull request opens"
            value={now.auto_run}
            onChange={(auto_run) => set({ ...now, auto_run })}
            options={[
              { value: "after_pr_with_run_command", label: "Projects with a run command" },
              { value: "off", label: "Off" },
            ]}
          />
        )}
      </div>
      <div className="set-row">
        <span>Recordings kept per project</span>
        {now && <Menu label="Recordings kept per project" trigger={popup(now.keep_recordings)} items={[5, 10, 20, 50].map((n) => ({ label: String(n), checked: now.keep_recordings === n, onSelect: () => set({ ...now, keep_recordings: n }) }))} />}
      </div>
    </section>
  );
}

/** Which sync is in flight: one row's, or the retry at the top. */
const ALL = "*";

export const SECTIONS: [string, string][] = [
  ["new", "New sessions"],
  ["appearance", "Appearance"],
  ["repositories", "Repositories"],
  ["connectors", "Connectors"],
  ["recordings", "Recordings"],
  ["usage", "Usage"],
  ["memory", "Memory"],
];

export function SettingsPane() {
  const app = useApp();
  const at = app.route.view === "settings" ? (app.route.section ?? "new") : "";
  return (
    <ListPane title="Settings">
      <div className="pane-list">
        {SECTIONS.map(([id, label]) => (
          <PaneRow key={id} row={`settings:${id}`} href={`#/settings/${id}`} active={at === id} title={label} />
        ))}
      </div>
    </ListPane>
  );
}

const share = (v: number | null) => (v === null ? "Not reported" : `${Math.round(v * 100)}%`);
/** The plan's usage windows, as a live session last reported them (lib/usage.ts). */
function UsageSection() {
  const usage = useUsage();
  if (!usage) return <Empty>Usage shows here once a session has run</Empty>;
  return (
    <section className="set-section set-group" aria-label="Usage">
      <div className="set-row">
        <span>This week</span>
        <span className="set-value">{share(usage.week)}</span>
      </div>
      <div className="set-row">
        <span>This session window</span>
        <span className="set-value">{share(usage.session)}</span>
      </div>
    </section>
  );
}

export function SettingsView({ section = "new" }: { section?: string }) {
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
    <Page title={SECTIONS.find(([id]) => id === section)?.[1] ?? "Settings"}>
      {section === "new" && (
      <section className="set-section set-group" aria-label="New sessions">
          <div className="set-row">
            <span>Model</span>
                          <Menu
                label="Default model"
                trigger={popup((() => { const m = models.data?.find((x) => x.value === (start.model ?? "default")); return m ? modelName(m) : (start.model ?? "Default"); })())}
                items={(models.data ?? []).map((m) => ({ label: modelName(m), checked: m.value === (start.model ?? "default"), onSelect: () => (defaults.setModel(m.value), setStart({ ...start, model: defaults.model() })) }))}
              />
          </div>
          <div className="set-row">
            <span>Permission mode</span>
                          <Menu
                label="Default permission mode"
                trigger={popup(modeLabel(start.mode ?? "default"))}
                items={MODES.map(([value, label, title]) => ({ label, title, checked: value === (start.mode ?? "default"), danger: value === "bypass_permissions", onSelect: () => (defaults.setMode(value), setStart({ ...start, mode: defaults.mode() })) }))}
              />
          </div>
      </section>
      )}
      {section === "appearance" && (
      <section className="set-section set-group" aria-label="Appearance">
        <div className="set-row">
          <span>Appearance</span>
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
        </div>
      </section>
      )}
      {section === "memory" && <MemorySection fail={app.fail} />}
      {section === "usage" && <UsageSection />}
      {section === "recordings" && <RecordingsSection fail={app.fail} />}
      {section === "connectors" && <ConnectorsSection />}
      {section === "repositories" && (
      <section className="set-section" aria-label="Repositories">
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
        {repos.length > 0 && <ul className="list set-group">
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
        </ul>}
        <div className="set-foot">
          <Button icon="plus" busy={adding} onClick={() => void add()}>
            Add repository
          </Button>
        </div>
      </section>
      )}
    </Page>
  );
}
