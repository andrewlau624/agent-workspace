import { useEffect, useState, type ReactNode } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { ListPane, PaneRow } from "../components/shell/ListPane";
import { Button, Empty, Icon, Menu, QueryError, Segmented, StateMark } from "../components/ui";
import { Page } from "../components/layout";
import { humanError } from "../lib/errors";
import { optimistic } from "../lib/cache";
import { useAction, useQuery } from "../lib/hooks";
import { ago, HARNESS_NAME, modelName } from "../lib/model";
import { MODES, modeLabel } from "../lib/modes";
import { appearance, setAppearance } from "../lib/theme";
import { checkNow, install, putOff, restartNow, useUpdate } from "../lib/update";
import type { LinkedRepo, MemoryUsage, NotificationLevel, PermissionMode } from "../types";
import type { ChildSettings } from "../agentsApi";
import "../styles/settings.css";
import { ConnectorMemoryRows, ConnectorsSection } from "./settings/Connectors";
import { RepoSetupEditor } from "./settings/RepoSetup";
import { UsageSection } from "./settings/Usage";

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
      <ConnectorMemoryRows />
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

const ARCHIVE_AFTER = [0, 1, 3, 7, 14, 30];
const archiveAfterLabel = (days: number) => (days === 0 ? "Never" : days === 1 ? "1 day" : `${days} days`);

/** When finished chats archive on their own (`chats.archive_after_days`): merged side chats you never wrote to, and chats that finished and went quiet. */
function FinishedChatsGroup({ fail }: { fail: (e: unknown) => void }) {
  const days = useQuery(() => api.chatArchiveAfterDays(), [], "chat-archive-after-days");
  const put = (next: number) => void optimistic<number, number>("chat-archive-after-days", () => next, api.chatArchiveAfterDaysSet(next)).catch(fail);
  // Any stored value is a choice the menu shows, so one set outside the presets (the CLI) is not hidden.
  const choices = days.data === undefined || ARCHIVE_AFTER.includes(days.data) ? ARCHIVE_AFTER : [...ARCHIVE_AFTER, days.data].sort((a, b) => a - b);
  return (
    <section className="set-section set-group" aria-label="Finished chats">
      <div className="set-row">
        <span>Auto-archive finished chats</span>
        <Menu
          label="Auto-archive finished chats after"
          trigger={popup(days.data === undefined ? "…" : archiveAfterLabel(days.data))}
          items={choices.map((n) => ({ label: archiveAfterLabel(n), checked: days.data === n, onSelect: () => put(n) }))}
        />
      </div>
      <p className="set-note">Side chats archive once their PR merges if you never wrote to them; other chats after that many days without activity. Archived chats stay in search and Archive. Writing to one brings it back.</p>
    </section>
  );
}

/** What an agent's spawn_session does: which agent a child runs as, how many may run, and whether you are asked first. */
function ChildSessionsGroup({ fail }: { fail: (e: unknown) => void }) {
  const settings = useQuery(() => api.childrenSettings(), [], "children-settings");
  const profiles = useQuery(() => api.profilesList(), [], "profiles");
  const now = settings.data;
  const put = (patch: Partial<ChildSettings>) => now && void api.childrenSetSettings({ ...now, ...patch }).then(() => settings.reload(), fail);
  const runsAs = profiles.data?.find((p) => p.id === now?.default_profile);
  return (
    <section className="set-section set-group" aria-label="Child sessions">
      <div className="set-row">
        <span title="An agent can start child sessions in their own worktrees. When it does not name an agent or model, the child runs as this one.">Child sessions run as</span>
        <Menu
          label="Child sessions run as"
          trigger={popup(now ? (runsAs ? runsAs.name : "Like their parent") : "…")}
          items={[
            { label: "Like their parent", checked: !now?.default_profile, onSelect: () => put({ default_profile: null }) },
            ...(profiles.data ?? []).map((p, n) => ({ label: p.name, title: [HARNESS_NAME[p.harness], p.model].filter(Boolean).join(" · "), section: n === 0 ? "Agent" : undefined, checked: p.id === now?.default_profile, onSelect: () => put({ default_profile: p.id }) })),
          ]}
        />
      </div>
      <div className="set-row">
        <span>Child sessions at once</span>
        <Menu
          label="Child sessions at once"
          trigger={popup(now ? String(now.max_children) : "…")}
          items={[1, 2, 3, 4, 6, 8].map((n) => ({ label: String(n), checked: now?.max_children === n, onSelect: () => put({ max_children: n }) }))}
        />
      </div>
      <label className="set-row">
        <span>Ask before starting one</span>
        <button type="button" role="switch" className="switch" aria-checked={now?.require_approval ?? true} aria-label="Ask before starting a child session" disabled={!now} onClick={() => put({ require_approval: !now?.require_approval })} />
      </label>
    </section>
  );
}

const LEVELS: { value: NotificationLevel; label: string; title: string }[] = [
  { value: "off", label: "Off", title: "No banners. The Dock badge still counts what needs you." },
  { value: "needs_me", label: "Needs me", title: "A banner only when an agent waits for your answer." },
  { value: "everything", label: "Everything", title: "A banner for anything that needs you: answers, failures, warnings." },
];

/** Which news gets a macOS banner (`notificationLevel`); the notify loop reads it on its next pass. */
function NotificationsSection({ fail }: { fail: (e: unknown) => void }) {
  const level = useQuery(() => api.notificationLevel(), [], "notification-level");
  const put = (next: NotificationLevel) => void optimistic<NotificationLevel, NotificationLevel>("notification-level", () => next, api.notificationLevelSet(next)).catch(fail);
  return (
    <section className="set-section set-group" aria-label="Notifications">
      <div className="set-row">
        <span title={LEVELS.find((l) => l.value === level.data)?.title}>Banners</span>
        {level.data && <Segmented label="Banners" value={level.data} onChange={put} options={LEVELS} />}
      </div>
    </section>
  );
}

/** Which sync is in flight: one row's, or the retry at the top. */
const ALL = "*";

export const SECTIONS: [string, string][] = [
  ["new", "New chats"],
  ["appearance", "Appearance"],
  ["notifications", "Notifications"],
  ["repositories", "Repositories"],
  ["connectors", "Connectors"],
  ["usage", "Usage"],
  ["memory", "Memory"],
  ["about", "About"],
];

export function SettingsPane() {
  const app = useApp();
  const { offered } = useUpdate();
  const at = app.route.view === "settings" ? (app.route.section ?? "new") : "";
  return (
    <ListPane title="Settings">
      <div className="pane-list">
        {SECTIONS.map(([id, label]) => (
          <PaneRow key={id} row={`settings:${id}`} href={`#/settings/${id}`} active={at === id} title={label} unread={id === "about" && offered} end={id === "about" && offered ? <span className="unread-dot" role="img" aria-label="Update available" /> : undefined} />
        ))}
      </div>
    </ListPane>
  );
}

/** The version, and the update when one is waiting. Quiet: one row, and only it shows what went wrong. */
function AboutSection() {
  const { state, offered } = useUpdate();
  const busy = state?.phase === "downloading" || state?.phase === "installing";
  const percent = state?.total ? Math.min(100, Math.round((state.downloaded / state.total) * 100)) : null;
  return (
    <section className="set-section set-group" aria-label="About">
      <div className="set-row">
        <span>Version</span>
        <span className="set-value">{state?.current ?? "…"}</span>
      </div>
      {state?.phase === "installed" ? (
        <div className="set-row" data-testid="update-row">
          {state.error ? <span className="set-bad">{state.error}</span> : <span>Version {state.available} is installed</span>}
          <span className="set-actions">
            <span className="set-value">
              {state.busy_sessions > 0 ? `Restarts when ${state.busy_sessions} ${state.busy_sessions === 1 ? "session finishes" : "sessions finish"}` : "Restarting"}
            </span>
            <Button variant="primary" onClick={restartNow}>
              Restart now
            </Button>
          </span>
        </div>
      ) : state && (offered || busy) ? (
        <div className="set-row" data-testid="update-row">
          {busy ? (
            <span>{state.phase === "installing" ? `Installing ${state.available}` : `Downloading ${state.available}`}</span>
          ) : state.error ? (
            <span className="set-bad">{state.error}</span>
          ) : (
            <span>Version {state.available} is available</span>
          )}
          {busy ? (
            <span className="set-value">{state.phase === "installing" ? "Restarting soon" : percent === null ? "Starting" : `${percent}%`}</span>
          ) : (
            <span className="set-actions">
              <Button variant="ghost" onClick={putOff}>
                Later
              </Button>
              <Button variant="primary" onClick={install}>
                {state.error ? "Try again" : "Install and restart"}
              </Button>
            </span>
          )}
        </div>
      ) : (
        state && (
          <div className="set-row">
            {state.error ? <span className="set-bad">{state.error}</span> : <span>Updates</span>}
            {!state.enabled ? (
              <span className="set-value">Not checked in a dev build</span>
            ) : state.phase === "checking" ? (
              <span className="set-value">Checking</span>
            ) : (
              <span className="set-actions">
                {!state.error && <span className="set-value">{state.available ? `Version ${state.available} put off` : "Up to date"}</span>}
                <button type="button" className="link" onClick={checkNow}>
                  Check now
                </button>
              </span>
            )}
          </div>
        )
      )}
    </section>
  );
}

/** `repo`: a repository to link, named by the remedy that opened Repositories ("Link repository"). */
export function SettingsView({ section = "new", repo }: { section?: string; repo?: string }) {
  const [look, setLook] = useState(appearance);
  const models = useQuery(() => api.modelsList(), [], undefined, []);
  const app = useApp();
  const launch = useQuery(() => api.launchDefaults("claude_code"), []);
  const start = { model: launch.data?.model ?? null, mode: launch.data?.permission_mode ?? null };
  /** "Default" in either menu goes back to Claude Code's own. */
  const setStart = (next: { model: string | null; mode: PermissionMode | null }) =>
    void api.launchDefaultsSet("claude_code", { model: next.model === "default" ? null : next.model, permission_mode: next.mode === "default" ? null : next.mode }).then(launch.reload, app.fail);
  const status = useQuery(() => api.githubStatus(), [], undefined, ["github_repos", "kv"]);
  const [syncing, setSyncing] = useState<string | null>(null);
  const [removed, setRemoved] = useState<ReadonlySet<string>>(new Set());
  const [recipe, setRecipe] = useState<string | null>(null);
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
      <section className="set-section set-group" aria-label="New chats">
          <div className="set-row">
            <span>Model</span>
                          <Menu
                label="Default model"
                trigger={popup((() => { const m = models.data?.find((x) => x.value === (start.model ?? "default")); return m ? modelName(m) : (start.model ?? "Default"); })())}
                items={(models.data ?? []).map((m) => ({ label: modelName(m), checked: m.value === (start.model ?? "default"), onSelect: () => setStart({ ...start, model: m.value }) }))}
              />
          </div>
          <div className="set-row">
            <span>Permission mode</span>
                          <Menu
                label="Default permission mode"
                trigger={popup(modeLabel(start.mode ?? "default"))}
                items={MODES.map(([value, label, title]) => ({ label, title, checked: value === (start.mode ?? "default"), danger: value === "bypass_permissions", onSelect: () => setStart({ ...start, mode: value }) }))}
              />
          </div>
      </section>
      )}
      {section === "new" && <ChildSessionsGroup fail={app.fail} />}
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
      {section === "appearance" && <FinishedChatsGroup fail={app.fail} />}
      {section === "notifications" && <NotificationsSection fail={app.fail} />}
      {section === "memory" && <MemorySection fail={app.fail} />}
      {section === "usage" && <UsageSection popup={popup} fail={app.fail} />}
      {section === "about" && <AboutSection />}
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
        {repo && status.data && !repos.some((r) => r.repo.toLowerCase() === repo.toLowerCase() && r.path) && (
          <p className="set-note" data-testid="link-repo">
            {repo} has no local clone linked yet. Pick the folder you cloned it into.
            <button type="button" className="link" disabled={adding} onClick={() => void add()}>
              Pick folder
            </button>
          </p>
        )}
        {status.data && repos.length === 0 && !repo && <Empty>No repositories yet</Empty>}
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
                      { label: "Setup recipe", icon: "sliders", onSelect: () => setRecipe(r.repo) },
                      { label: "Sync now", icon: "refresh", disabled: syncing !== null, onSelect: () => void sync(r.repo) },
                      { label: "Remove", icon: "trash", danger: true, onSelect: () => remove(r) },
                    ]}
                  />
                </span>
                {recipe === r.repo && <RepoSetupEditor repo={r} fail={app.fail} onClose={() => setRecipe(null)} />}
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
