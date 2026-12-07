import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useApp } from "../App";
import { api } from "../api";
import { Glyph, sessionGlyph } from "../components/glyphs";
import { Button, Dialog, Empty, Icon, IconButton, InlineEdit, Menu } from "../components/ui";
import { useActive, useQuery, useViewCommands } from "../lib/hooks";
import { prTone, routeHash, sessionPr, sessionTitle } from "../lib/model";
import { reportUsage, usageAge } from "../lib/usage";
import "../styles/session.css";
import type { Session, SessionInspection } from "../types";
import { projectPlaces, renameTab, useTabstripSlot } from "./project/ProjectView";
import { ContextMenu, contextUse } from "./session/Inspector";
import { useLive } from "./session/live";
import { SettingsMenu, TagMenu, useInspection, useModeControl, useModelControl } from "./session/ModelMenu";
import { Transcript } from "./session/Transcript";
import { Counts } from "./session/Work";
import { MIN_COLUMN, useChanges, useWorkspace, Workspace, type Tab } from "./session/Workspace";

export const SESSION_SHORTCUTS = [
  { keys: "↵", label: "Send the message (queued while a turn runs)" },
  { keys: "⇧↵", label: "New line" },
  { keys: "/", label: "Commands and skills" },
  { keys: "@", label: "Mention a file" },
  { keys: "↑", label: "Earlier prompts" },
  { keys: "esc esc / ⌘.", label: "Stop the run" },
  { keys: "⌘J", label: "Show or hide terminals" },
  { keys: "⌘W", label: "Close the panel, then the session" },
  { keys: "esc", label: "Close the panel (with the panel focused)" },
];

/**
 * A session in the conversation column: the conversation in one centred column, the message box below it, and the
 * floating panel over the stage at the right. Its header is one bar: in a project, the tab strip's right side (the
 * session's tags, chips, "…" and panel toggle are portalled there); for a chat outside a project, a breadcrumb.
 */
export function SessionView({ sessionId }: { sessionId: string }) {
  const app = useApp();
  const [ws, setWs] = useWorkspace(sessionId);
  const show = (tab: Tab) => setWs({ open: true, tab });
  const toggle = (tab: Tab) => (ws.open && ws.tab === tab ? setWs({ open: false }) : show(tab));
  const active = useActive();
  useEffect(() => {
    if (!active) return;
    const onKey = (e: KeyboardEvent) => (e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "j" && (e.preventDefault(), toggle("terminal"));
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  useViewCommands({ terminals: () => toggle("terminal"), artifacts: () => toggle("notes"), inspector: () => toggle("inspector"), panel: () => setWs({ open: !ws.open }), // ⌘W: the panel first; then the session, which in a project is a tab the project closes.
    "close-tab": () => (ws.open ? setWs({ open: false }) : !app.sessions.find((x) => x.id === sessionId)?.work_item_id && app.go({ view: "home" })),
  });

  const session = app.sessions.find((s) => s.id === sessionId);
  const live = useLive(sessionId);
  const base = useInspection(sessionId);
  // The mode the session itself reports, whoever changed it (you, a plan approval, the agent).
  const inspection = base && live.mode ? { ...base, live: true, permission_mode: live.mode } : base;
  // A terminal that still has the session open keeps it: it continues there, and here once that ends.
  const owner = useQuery(() => api.sessionOwner(sessionId), [sessionId, session?.state]);
  const keep = (text: string) =>
    void api
      .noteCreate({ title: (text.replace(/[#*`>]/g, "").trim().split("\n", 1)[0] ?? "Note").slice(0, 80) || "Note", markdown: text, work_item_id: session?.work_item_id ?? null, session_id: sessionId })
      .then(() => app.notify("Kept as a note", { label: "Open", run: () => show("notes") }), app.fail);
  // A session started a moment ago is not in the list until the next reload: ask for the row itself before calling it gone.
  const [gone, setGone] = useState(false);
  useEffect(() => {
    if (session || !app.loaded) return setGone(false);
    let live = true;
    void api.sessionsGet(sessionId).then((row) => live && setGone(row === null), () => live && setGone(true));
    return () => void (live = false);
  }, [session, app.loaded, sessionId]);
  // The plan's usage, for the rail's ring: asked of a session that is already live here, at most every few minutes.
  const isLive = !!inspection?.live && session?.harness === "claude_code";
  useEffect(() => {
    if (!isLive || usageAge() < 5 * 60_000) return;
    void api.sessionPlanUsage(sessionId).then(reportUsage, () => {});
  }, [isLive, sessionId, session?.state]);

  if (!session) return <div className="page">{gone && <Empty>This session no longer exists</Empty>}</div>;
  return <Open session={session} live={live} inspection={inspection} inTerminal={owner.data?.owner === "terminal"} ws={ws} setWs={setWs} show={show} toggle={toggle} onKeep={keep} />;
}

/** The children this session started: their state, branch and result, with a way in and a way to stop them. */
function ChildrenDialog({ session, kids, onClose, onRefresh }: { session: Session; kids: import("../agentsApi").ChildSession[]; onClose: () => void; onRefresh: () => void }) {
  const app = useApp();
  const [stopping, setStopping] = useState(false);
  const atWork = kids.some((k) => k.state === "started" && (k.session_state === "working" || k.session_state === "waiting"));
  const stop = () => {
    setStopping(true);
    void api.childrenStop(session.id).then(
      (ids) => {
        setStopping(false);
        app.notify(ids.length ? `Stopped ${ids.length} child session${ids.length === 1 ? "" : "s"}` : "Nothing to stop");
        onRefresh();
      },
      (e) => (setStopping(false), app.fail(e)),
    );
  };
  return (
    <Dialog title="Child sessions" onClose={onClose} wide footer={<><Button onClick={onClose}>Close</Button>{atWork && <Button variant="danger" icon="stop" busy={stopping} onClick={stop}>Stop children</Button>}</>}>
      <p className="set-note">Children work in their own git worktrees. The agent starts them with its spawn_session tool; approval is asked on Home first.</p>
      <ul className="list">
        {kids.map((k) => (
          <li key={k.id} className="row">
            <span className="row-main">
              <span className="row-title">{k.title ?? k.task}</span>
              <span className="row-meta">
                {k.state === "started" ? (k.session_state ?? "started") : k.state}
                {k.branch ? ` · ${k.branch}` : ""}
                {k.result ? ` · ${k.result}` : k.error ? ` · ${k.error}` : ""}
              </span>
            </span>
            <span className="row-end">
              {k.session_id && (
                <Button variant="ghost" icon="arrow-right" onClick={() => (onClose(), app.go({ view: "session", id: k.session_id! }))}>
                  Open
                </Button>
              )}
            </span>
          </li>
        ))}
      </ul>
      {kids.length === 0 && <Empty>No child sessions yet</Empty>}
    </Dialog>
  );
}

type OpenProps = { session: Session; live: ReturnType<typeof useLive>; inspection: SessionInspection | undefined; inTerminal: boolean; ws: ReturnType<typeof useWorkspace>[0]; setWs: ReturnType<typeof useWorkspace>[1]; show: (tab: Tab) => void; toggle: (tab: Tab) => void; onKeep: (text: string) => void };
function Open({ session, live, inspection, inTerminal, ws, setWs, show, toggle, onKeep }: OpenProps) {
  const app = useApp();
  const changes = useChanges(session, live.messages, live.turns);
  // Which agent started it, and the children it started.
  const agent = useQuery(() => api.sessionProfile(session.id), [session.id], `session-profile:${session.id}`);
  const kids = useQuery(() => api.childrenList(session.id), [session.id], `children:${session.id}`);
  const [childrenOpen, setChildrenOpen] = useState(false);
  // The pull request on the session's branch.
  const pr = sessionPr(session, app.items);
  const project = session.work_item_id ? app.items.find((i) => i.id === session.work_item_id) : undefined;
  // In a project: every folder its terminals may open in.
  const workspaces = useQuery(() => (project ? api.workspacesList(project.id) : Promise.resolve([])), [project?.id]);
  // The Recording tab: hidden until this session has one.
  const recordings = useQuery(() => api.recordingsList({ sessionId: session.id, limit: 1 }), [session.id], `recordings:${session.id}`);
  const places = project ? projectPlaces(workspaces.data ?? [], app.sessions.filter((s) => s.work_item_id === project.id)) : undefined;
  const claude = session.harness === "claude_code";
  const model = useModelControl({ sessionId: session.id, inspection });
  const mode = useModeControl({ sessionId: session.id, inspection });
  const blocked = app.openInbox.some((i) => i.session_id === session.id);
  const glyph = sessionGlyph(session, blocked, app.items);
  const title = sessionTitle(session, app.prompts);
  // In a project, the controls go to the tab strip; only the session on screen puts them there.
  const strip = useTabstripSlot();
  const active = useActive();
  const inStrip = !!strip && !!project && active;
  // The panel floats over the stage; the conversation keeps clear of it while what is left is at least MIN_COLUMN wide.
  const box = useRef<HTMLDivElement>(null);
  const [room, setRoom] = useState(0);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const measure = () => {
      const inset = parseFloat(getComputedStyle(el).getPropertyValue("--space-3")) || 0;
      const need = ws.width + 2 * inset;
      setRoom(ws.open && el.clientWidth - need >= MIN_COLUMN ? need : 0);
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [ws.open, ws.width]);
  // The context ring is said only once it matters.
  const fuller = (contextUse(inspection)?.ratio ?? 0) >= 0.5;

  const controls = (
    <>
          <span className="crumb-tags">
            {claude && <TagMenu control={model} label="Model" />}
            {fuller && (
              <ContextMenu
                inspection={inspection}
                onInspect={() => show("inspector")}
                onCompact={claude ? () => void api.sessionCompact(session.id).catch(app.fail) : undefined}
                onCompactWith={() => window.dispatchEvent(new CustomEvent("cockpit:compose", { detail: "/compact " }))}
              />
            )}
            <TagMenu control={mode} label="Permission mode" mode={mode.mode} />
            {agent.data && (
              <a className="tag" href={routeHash({ view: "agents", id: agent.data.profile_id })} title={`Started from the ${agent.data.profile_name} agent`}>
                {agent.data.profile_name}
              </a>
            )}
          </span>
          <span className="crumb-chips">
            {pr && (
              <button type="button" className="crumb-chip" title={pr.title} aria-label={`Pull request ${pr.number}`} data-top="pr" onClick={() => toggle("pr")}>
                <Glyph kind="pr" tone={prTone(pr)} />#{pr.number}
              </button>
            )}
          </span>
          <span className="crumb-end">
            <Menu
              items={[
                inStrip && { label: "Rename", icon: "edit", onSelect: () => renameTab(`s:${session.id}`) },
                { label: "Terminal", icon: "terminal", onSelect: () => show("terminal") },
                { label: kids.data?.length ? `Child sessions (${kids.data.length})` : "Child sessions", icon: "fork", onSelect: () => setChildrenOpen(true) },
                { label: "Notes", icon: "file", onSelect: () => show("notes") },
                { label: "Inspector", icon: "gauge", onSelect: () => show("inspector") },
                { label: "Archive", icon: "archive", onSelect: () => app.archive({ key: `session:${session.id}`, route: { view: "session", id: session.id }, item: null, sessions: [session] }) },
              ]}
            />
            {changes && (
              <button type="button" className="crumb-chip" aria-label={`Changes: ${changes.insertions} added, ${changes.deletions} removed`} title="Changes" data-top="changes" onClick={() => toggle("changes")}>
                <Counts add={changes.insertions} del={changes.deletions} />
              </button>
            )}
            <IconButton icon="panel" label={ws.open ? "Close the panel" : "Open the panel"} active={ws.open} data-top="panel" onClick={() => setWs({ open: !ws.open })} />
          </span>
    </>
  );

  return (
    <div className="session" ref={box} data-state={session.state} data-workspace-open={ws.open || undefined} style={room ? ({ "--panel-room": `${room}px` } as React.CSSProperties) : undefined}>
      <div className="session-main">
        {inStrip ? (
          createPortal(controls, strip)
        ) : (
          <header className="crumb" data-crumb>
            <span className="crumb-path">
              {project ? (
                <a className="crumb-project" href={routeHash({ view: "item", id: project.id })}>
                  <Icon name="layout" />
                  <span className="crumb-project-name">{project.title}</span>
                </a>
              ) : (
                <span className="crumb-project">
                  <Icon name="chat" />
                  <span className="crumb-project-name">Chats</span>
                </span>
              )}
              <Icon name="chevron-right" size="sm" />
              {glyph.kind !== "idle" && glyph.kind !== "unread" && <Glyph {...glyph} />}
              <InlineEdit className="crumb-title" label="Rename" value={title} onSave={(next) => app.renameSession(session, next)} />
            </span>
            {controls}
          </header>
        )}

        <Transcript key={session.id} session={session} live={live} inspection={inspection} inTerminal={inTerminal} onKeep={onKeep} onOpen={show} pr={pr} mode={mode} agentName={agent.data?.profile_name} effort={claude ? model.effort : null} settings={<SettingsMenu model={claude ? model : { label: "", items: [] }} mode={mode} />} />
        {childrenOpen && <ChildrenDialog session={session} kids={kids.data ?? []} onClose={() => setChildrenOpen(false)} onRefresh={kids.reload} />}
      </div>
      {ws.open && <Workspace ctx={{ session, places, inspection, unshaped: live.others, changes, pr, recordings: recordings.data?.length ?? 0 }} state={ws} onChange={setWs} />}
    </div>
  );
}
