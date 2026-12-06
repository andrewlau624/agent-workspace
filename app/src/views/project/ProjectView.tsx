import { useEffect } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Empty, Icon, IconButton, Menu, Page, StateIcon, type IconName } from "../../components/ui";
import { useAction, useQuery, useStored } from "../../lib/hooks";
import { baseName, KIND_LABEL, relTime, sessionTitle } from "../../lib/model";
import type { Artifact, Check, Session, WorkItem } from "../../types";
import { ArtifactBody } from "../session/Artifacts";
import { SessionView } from "../SessionView";
import { Canvas } from "./Canvas";

const FAILED = new Set(["failure", "timed_out", "cancelled", "action_required", "startup_failure"]);
/** A pull request in one quiet line: what failed, else that its checks passed, else where it stands. */
function checkLine(item: WorkItem, checks: Check[]): { text: string; tone: "danger" | "ok" | "neutral" } {
  const failed = checks.filter((c) => FAILED.has(c.conclusion));
  if (failed.length) return { text: `${failed.map((c) => c.name).join(", ")} failed`, tone: "danger" };
  if (checks.length) return { text: "Checks passed", tone: "ok" };
  return { text: item.status === "open" ? "Open" : item.status === "merged" ? "Merged" : "Closed", tone: "neutral" };
}

/** The project at a glance: plain lists, and a click goes there. */
function Dashboard({ item, sessions, artifacts, onOpen }: { item: WorkItem; sessions: Session[]; artifacts: Artifact[]; onOpen: (tab: string) => void }) {
  const app = useApp();
  const checks = useQuery(() => (item.kind === "pr" ? api.workItemChecks(item.id) : Promise.resolve<Check[]>([])), [item.id, item.kind]);
  const waiting = app.openInbox.filter((i) => i.work_item_id === item.id || sessions.some((s) => s.id === i.session_id));
  const pr = item.kind === "pr" ? checkLine(item, checks.data ?? []) : null;
  const failing = (checks.data ?? []).find((c) => FAILED.has(c.conclusion));
  return (
    <Page title={item.title}>
      <div className="dash">
        {waiting.length > 0 && (
          <section className="dash-section">
            <h2 className="label">Waiting for you</h2>
            <ul className="list">
              {waiting.map((i) => (
                <li key={i.id} className="row" onClick={() => app.go({ view: "inbox" })}>
                  <span className="row-icon tone-accent">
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
        {pr && (
          <section className="dash-section">
            <h2 className="label">Pull requests</h2>
            <ul className="list">
              <li className="row dash-pr" onClick={() => (failing?.url ?? item.url) && window.open(failing?.url ?? item.url!, "_blank", "noreferrer")}>
                <span className={`row-icon tone-${pr.tone}`}>
                  <Icon name={pr.tone === "danger" ? "x-circle" : pr.tone === "ok" ? "check-circle" : "pr"} size={14} />
                </span>
                <span className="row-main">
                  <span className="row-title" title={item.repo ?? undefined}>
                    {item.repo ? baseName(item.repo) : item.title}
                    {item.number ? ` #${item.number}` : ""}
                  </span>
                </span>
                <span className={`row-end tone-${pr.tone}`}>{pr.text}</span>
              </li>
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

  if (!item) {
    // A session whose project is not listed still opens, on its own.
    if (tab.startsWith("s:")) return <SessionView sessionId={tab.slice(2)} />;
    return <div className="page">{app.loaded && <Empty>This project no longer exists</Empty>}</div>;
  }

  const describe = (key: string): { title: string; icon: IconName } | null => {
    const id = key.slice(2);
    if (key.startsWith("s:")) {
      const s = sessions.find((x) => x.id === id);
      return s ? { title: sessionTitle(s, app.prompts), icon: "chat" } : key === tab ? { title: "New session", icon: "chat" } : null;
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
            <Icon name={t.icon} size={14} />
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
