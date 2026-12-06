import { useEffect } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Empty, Icon, IconButton, Live, Menu, Page, StateIcon, type IconName } from "../../components/ui";
import { useAction, useQuery, useStored } from "../../lib/hooks";
import { baseName, KIND_LABEL, relTime, sessionTitle } from "../../lib/model";
import type { Artifact, Session, WorkItem } from "../../types";
import { ArtifactBody } from "../session/Artifacts";
import { SessionView } from "../SessionView";
import { Canvas } from "./Canvas";

const FAILED = new Set(["failure", "timed_out", "cancelled", "action_required", "startup_failure"]);
/** A pull request in one quiet line: what failed, else that its checks passed, else where it stands. */
function PullRequest({ pr }: { pr: WorkItem }) {
  const checks = useQuery(() => api.workItemChecks(pr.id), [pr.id]);
  const failed = (checks.data ?? []).filter((c) => FAILED.has(c.conclusion));
  const text = failed.length ? `${failed.map((c) => c.name).join(", ")} failed` : checks.data?.length ? "Checks passed" : pr.status === "open" ? "Open" : pr.status === "merged" ? "Merged" : "Closed";
  const url = failed[0]?.url ?? pr.url;
  return (
    <li className="row dash-pr" onClick={() => url && window.open(url, "_blank", "noreferrer")}>
      <span className="row-icon tone-neutral">
        <Icon name={failed.length ? "x-circle" : checks.data?.length ? "check-circle" : "pr"} size={14} />
      </span>
      <span className="row-main">
        <span className="row-title" title={pr.repo ?? undefined}>
          {pr.repo ? baseName(pr.repo) : pr.title}
          {pr.number ? ` #${pr.number}` : ""}
        </span>
      </span>
      <span className="row-end">{text}</span>
    </li>
  );
}

/** The project at a glance: plain lists, and a click goes there. */
function Dashboard({ item, sessions, artifacts, onOpen }: { item: WorkItem; sessions: Session[]; artifacts: Artifact[]; onOpen: (tab: string) => void }) {
  const app = useApp();
  const prs = useQuery(() => api.workItemPullRequests(item.id), [item.id]);
  const waiting = app.openInbox.filter((i) => i.work_item_id === item.id || sessions.some((s) => s.id === i.session_id));
  return (
    <Page title={item.title}>
      <div className="dash">
        {waiting.length > 0 && (
          <section className="dash-section">
            <h2 className="label">Waiting for you</h2>
            <ul className="list">
              {waiting.map((i) => (
                <li key={i.id} className="row" onClick={() => app.go({ view: "inbox" })}>
                  <span className="row-icon tone-neutral">
                    <Icon name="alert" size={14} />
                  </span>
                  <span className="row-main">
                    <span className="row-title">{i.title}</span>
                  </span>
                  <span className="row-end">{KIND_LABEL[i.kind]}</span>
                </li>
              ))}
            </ul>
          </section>
        )}
        <section className="dash-section">
          <h2 className="label">Sessions</h2>
          <ul className="list">
            {sessions.map((s) => (
              <li key={s.id} className="row dash-session" onClick={() => onOpen(`s:${s.id}`)}>
                <span className="row-icon">
                  <StateIcon state={s.state} />
                </span>
                <span className="row-main">
                  <span className="row-title">{sessionTitle(s, app.prompts)}</span>
                </span>
                <span className="row-end">{relTime(s.updated_at)}</span>
              </li>
            ))}
          </ul>
          {sessions.length === 0 && <Empty>No sessions yet</Empty>}
        </section>
        {artifacts.length > 0 && (
          <section className="dash-section">
            <h2 className="label">Artifacts</h2>
            <ul className="list">
              {artifacts.map((a) => (
                <li key={a.id} className="row dash-artifact" onClick={() => onOpen(`a:${a.id}`)}>
                  <span className="row-icon">
                    <Icon name="file" size={14} />
                  </span>
                  <span className="row-main">
                    <span className="row-title">{a.title}</span>
                  </span>
                  <span className="row-end">{relTime(a.created_at)}</span>
                </li>
              ))}
            </ul>
          </section>
        )}
        {prs.data && prs.data.length > 0 && (
          <section className="dash-section">
            <h2 className="label">Pull requests</h2>
            <ul className="list">
              {prs.data.map((pr) => (
                <PullRequest key={pr.id} pr={pr} />
              ))}
            </ul>
          </section>
        )}
      </div>
    </Page>
  );
}

/** A project is a page of tabs: Dashboard, Canvas, then every session or artifact the user has opened. */
export function ProjectView({ itemId, tab }: { itemId: string; tab: string }) {
  const app = useApp();
  const item = app.items.find((i) => i.id === itemId);
  const [open, setOpen] = useStored<string[]>(`cockpit.tabs.${itemId}`, []);
  const [act] = useAction(app.fail);
  const sessions = app.sessions.filter((s) => s.work_item_id === itemId);
  const artifacts = useQuery(() => api.artifactsList({ work_item_id: itemId }), [itemId]);
  const workspaces = useQuery(() => api.workspacesList(itemId), [itemId]);
  const go = (next: string) => app.go({ view: "item", id: itemId, tab: next });
  const closable = tab.startsWith("s:") || tab.startsWith("a:");

  // Whatever comes on screen becomes an open tab, however it was reached.
  useEffect(() => {
    if (closable) setOpen((now) => (now.includes(tab) ? now : [...now, tab]));
  }, [tab, closable, setOpen]);

  // A stored tab whose session or artifact is gone is forgotten.
  const known = app.loaded && artifacts.data ? new Set([...sessions.map((x) => `s:${x.id}`), ...artifacts.data.map((x) => `a:${x.id}`), tab]) : null;
  const stale = known !== null && open.some((k) => !known.has(k));
  useEffect(() => {
    if (stale && known) setOpen((now) => now.filter((k) => known.has(k)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [stale]);

  if (!item) {
    // A session whose project is not listed still opens, on its own.
    if (tab.startsWith("s:")) return <SessionView sessionId={tab.slice(2)} />;
    return <div className="page">{app.loaded && <Empty>This project no longer exists</Empty>}</div>;
  }

  const describe = (key: string): { title: string; icon: IconName; live?: boolean } | null => {
    const id = key.slice(2);
    if (key.startsWith("s:")) {
      const s = sessions.find((x) => x.id === id);
      return s ? { title: sessionTitle(s, app.prompts), icon: "chat", live: s.state === "working" } : key === tab ? { title: "New session", icon: "chat" } : null;
    }
    const a = artifacts.data?.find((x) => x.id === id);
    return a ? { title: a.title, icon: "file" } : !artifacts.data || key === tab ? { title: "", icon: "file" } : null;
  };
  const tabs = (open.includes(tab) || !closable ? open : [...open, tab]).flatMap((key) => {
    const d = describe(key);
    return d ? [{ key, ...d }] : [];
  });
  const close = (key: string) => {
    const at = tabs.findIndex((t) => t.key === key);
    setOpen((now) => now.filter((k) => k !== key));
    if (key === tab) go(tabs[at + 1]?.key ?? tabs[at - 1]?.key ?? "dashboard");
  };
  const worktree = workspaces.data?.find((w) => w.kind === "worktree");

  return (
    <div className="project">
      <div className="tabstrip" role="tablist" aria-label={item.title}>
        {(
          [
            ["dashboard", "Dashboard", "layout"],
            ["canvas", "Canvas", "canvas"],
          ] as const
        ).map(([key, label, icon]) => (
          <button key={key} type="button" role="tab" aria-selected={tab === key} className="tab tab-fixed" onClick={() => go(key)}>
            <Icon name={icon} size={14} />
            {label}
          </button>
        ))}
        {tabs.map((t) => (
          <span key={t.key} role="tab" tabIndex={0} aria-selected={tab === t.key} className="tab" title={t.title} onClick={() => go(t.key)} onKeyDown={(e) => e.key === "Enter" && go(t.key)} onAuxClick={(e) => e.button === 1 && close(t.key)}>
            {t.live ? <Live /> : <Icon name={t.icon} size={14} />}
            <span className="tab-title">{t.title}</span>
            <button type="button" className="tab-close" aria-label={`Close ${t.title}`} onClick={(e) => (e.stopPropagation(), close(t.key))}>
              <Icon name="x" size={12} />
            </button>
          </span>
        ))}
        <IconButton icon="plus" label="New session" onClick={() => app.startSession(item.id)} />
        <span className="tabstrip-end">
          <Menu
            items={[
              item.url && { label: "Open on GitHub", icon: "external", onSelect: () => window.open(item.url!, "_blank", "noreferrer") },
              { label: "New OpenCode session", icon: "plus", onSelect: () => app.startSession(item.id, "opencode") },
              item.status === "open" && !worktree && workspaces.data && { label: "Create worktree", icon: "fork", onSelect: () => act(async () => (await api.workItemCreateWorktree({ work_item_id: item.id, repo_path: item.repo ? null : (sessions.find((s) => s.cwd)?.cwd ?? null), branch: null }), workspaces.reload())) },
              worktree && item.status !== "open" && { label: "Remove worktree", icon: "trash", danger: true, title: worktree.path ?? undefined, onSelect: () => act(async () => (await api.workspaceRemove(worktree.id, false), workspaces.reload())) },
              { label: "Archive", icon: "archive", onSelect: () => app.archive({ key: `item:${item.id}`, route: { view: "item", id: item.id }, item }) },
            ]}
          />
        </span>
      </div>
      <div className="project-body">
        {tab === "canvas" ? (
          <Canvas item={item} onOpen={go} />
        ) : tab.startsWith("s:") ? (
          <SessionView key={tab} sessionId={tab.slice(2)} />
        ) : tab.startsWith("a:") ? (
          <div className="page">
            <div className="article">
              <ArtifactBody key={tab} id={tab.slice(2)} />
            </div>
          </div>
        ) : (
          <Dashboard item={item} sessions={sessions} artifacts={artifacts.data ?? []} onOpen={go} />
        )}
      </div>
    </div>
  );
}
