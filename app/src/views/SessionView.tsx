import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useApp } from "../App";
import { api } from "../api";
import { Glyph, sessionGlyph } from "../components/glyphs";
import { Empty, Icon, IconButton, InlineEdit, Menu } from "../components/ui";
import { useActive, useQuery, useViewCommands } from "../lib/hooks";
import { backgroundLine, prTone, routeHash, sessionTitle, touchedElsewhere } from "../lib/model";
import { prChip, PR_PLACE_TOPICS } from "../lib/sessionPrs";
import { remedyAction } from "../lib/remedy";
import { reportUsage, usageAge } from "../lib/usage";
import "../styles/session.css";
import type { Session, SessionInspection, SessionTicket, Topic, WorkItem } from "../types";
import { BrandMark } from "../components/BrandMark";
import { SessionMenu } from "../components/SessionMenu";
import { useTerminalAsked } from "../lib/terminalAsk";
import { renameTab, useTabstripSlot } from "./project/ProjectView";
import { ContextMenu, contextUse } from "./session/Inspector";
import { settleTasks, useLive } from "./session/live";
import { SettingsMenu, TagMenu, useInspection, useModeControl, useModelControl } from "./session/ModelMenu";
import { Transcript } from "./session/Transcript";
import { SessionConnectorsChip } from "./settings/ConnectorPicker";
import { Counts } from "./session/Work";
import { MIN_COLUMN, useChanges, useWorkspace, Workspace, type Tab } from "./session/Workspace";

const NO_PRS: WorkItem[] = [];
const NO_TOPICS: readonly Topic[] = [];
const SESSION_PR_TOPICS: readonly Topic[] = [...PR_PLACE_TOPICS, "pr_checks", "github_events"];
const NO_TICKETS: SessionTicket[] = [];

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
  // Tasks the stream left running are stopped once the session is no longer at work (`settleTasks`).
  const streamed = useLive(sessionId);
  const live = useMemo(() => settleTasks(streamed, session), [streamed, session]);
  const base = useInspection(sessionId);
  // The mode the session itself reports, whoever changed it (you, a plan approval, the agent).
  const inspection = base && live.mode ? { ...base, live: true, permission_mode: live.mode } : base;
  // A terminal that still has the session open keeps it: it continues there, and here once that ends.
  // It reads processes, not tables: read again when the session's state moves, not on every write.
  const owner = useQuery(() => api.sessionOwner(sessionId), [sessionId, session?.state], undefined, NO_TOPICS);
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

type OpenProps = { session: Session; live: ReturnType<typeof useLive>; inspection: SessionInspection | undefined; inTerminal: boolean; ws: ReturnType<typeof useWorkspace>[0]; setWs: ReturnType<typeof useWorkspace>[1]; show: (tab: Tab) => void; toggle: (tab: Tab) => void; onKeep: (text: string) => void };
function Open({ session, live, inspection, inTerminal, ws, setWs, show, toggle, onKeep }: OpenProps) {
  const app = useApp();
  const changes = useChanges(session, live.messages, live.turns);
  // Which agent started it, and the children it started.
  const agent = useQuery(() => api.sessionProfile(session.id), [session.id], `session-profile:${session.id}`);
  const kids = useQuery(() => api.childrenList(session.id), [session.id], `children:${session.id}`);
  const [agentFocus, setAgentFocus] = useState<string | null>(null);
  const openAgent = (key: string | null) => (setAgentFocus(key), show("agents"));
  const hasAgents = (kids.data?.length ?? 0) > 0 || Object.keys(live.tasks).length > 0 || live.messages.some((m) => m.blocks.some((b) => b.type === "tool_call" && b.name === "Agent"));
  // Its pull requests (the ones on its places' branches, and its project's), and the one the PR tab shows.
  // Full rows: their checks and activity too. Read again when the sessions' places change, not on every write of a working chat.
  const prsQuery = useQuery(() => api.sessionPullRequests(session.id), [session.id, app.placesKey], `session-prs:${session.id}`, SESSION_PR_TOPICS);
  const prs = prsQuery.data ?? NO_PRS;
  const chip = prChip(prs);
  // A chat outside projects: the Linear tickets it or its pull requests name (a project's are its sources).
  const ticketsQuery = useQuery(() => (session.work_item_id ? Promise.resolve(NO_TICKETS) : api.sessionsTickets([session.id])), [session.id, session.work_item_id], `session-tickets:${session.id}`);
  const tickets = ticketsQuery.data ?? NO_TICKETS;
  const [prFocus, setPrFocus] = useState<string | null>(null);
  const openPr = (id: string) => (setPrFocus(id), show("pr"));
  const project = session.work_item_id ? app.items.find((i) => i.id === session.work_item_id) : undefined;
  // Pull requests this chat also touched whose home is another row (a chat that opened it first, a project): a chip to that row.
  const elsewhere = useMemo(() => touchedElsewhere(app.entries, session.id), [app.entries, session.id]);
  const claude = session.harness === "claude_code";
  const model = useModelControl({ sessionId: session.id, inspection });
  const mode = useModeControl({ sessionId: session.id, inspection });
  const blocked = app.openInbox.some((i) => i.session_id === session.id);
  const glyph = sessionGlyph(session, blocked, prs, app.sessionFeatureBranch(session.id));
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
  // "Rename" in the "…" of a chat outside a project: its title becomes the field (a new key starts it editing).
  const [renaming, setRenaming] = useState(0);
  // "Open terminal in…" from any menu of this session: the panel opens on its terminals, and they open the one asked for.
  const terminalAsked = useTerminalAsked(session.id);
  useEffect(() => {
    if (terminalAsked && !(ws.open && ws.tab === "terminal")) show("terminal");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [terminalAsked]);
  // The context ring is said only once it matters.
  const fuller = (contextUse(inspection)?.ratio ?? 0) >= 0.5;

  const background = backgroundLine(session);
  const controls = (
    <>
          {background && (
            <span className="crumb-tag crumb-note" title={session.background_tasks.map((t) => t.description || t.task_type || t.task_id).join("\n")}>
              {background}
            </span>
          )}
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
            {claude && <SessionConnectorsChip session={session} />}
            {chip?.kind === "one" && (
              <button type="button" className="crumb-chip" title={chip.pr.title} aria-label={`Pull request ${chip.pr.number}`} data-top="pr" onClick={() => (setPrFocus(chip.pr.id), toggle("pr"))}>
                <Glyph kind="pr" tone={prTone(chip.pr)} />#{chip.pr.number}
              </button>
            )}
            {elsewhere.map(({ part, home }) => (
              <a key={part.item.id} className="crumb-chip" href={routeHash(home.route)} title={`Also touched ${part.item.title}: it lives in ${home.title}`} aria-label={`Also touched pull request ${part.item.number ?? part.item.title}, which lives in ${home.title}`}>
                <Icon name="link" />#{part.item.number}
              </a>
            ))}
            {tickets.map((t) => (
              <a key={t.identifier} className="crumb-chip" href={t.url} target="_blank" rel="noreferrer" title={[t.title, t.state].filter(Boolean).join(" · ")} aria-label={`Linear ticket ${t.identifier}`}>
                <BrandMark name="linear" />
                {t.identifier}
              </a>
            ))}
            {chip?.kind === "many" && (
              <Menu
                label={`${chip.prs.length} pull requests`}
                align="end"
                trigger={
                  <span className="crumb-chip" data-top="pr">
                    <Glyph kind="pr" tone={chip.tone} />
                    {chip.prs.length}
                  </span>
                }
                items={chip.prs.map((p) => ({ label: `#${p.number} ${p.title}`, title: p.repo ?? undefined, checked: ws.open && ws.tab === "pr" && p.id === prFocus, onSelect: () => openPr(p.id) }))}
              />
            )}
          </span>
          <span className="crumb-end">
            <SessionMenu
              session={session}
              onRename={inStrip ? () => renameTab(`s:${session.id}`) : () => setRenaming((n) => n + 1)}
              before={[
                { label: "Terminal", icon: "terminal", onSelect: () => show("terminal") },
                hasAgents && { label: "Agents", icon: "fork", onSelect: () => openAgent(null) },
                { label: "Notes", icon: "file", onSelect: () => show("notes") },
                { label: "Inspector", icon: "gauge", onSelect: () => show("inspector") },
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
              <InlineEdit key={renaming} editing={renaming > 0} className="crumb-title" label="Rename" value={title} onSave={(next) => app.renameSession(session, next)} />
            </span>
            {controls}
          </header>
        )}

        <SessionProblem sessionId={session.id} />
        <Transcript key={session.id} session={session} live={live} inspection={inspection} inTerminal={inTerminal} onKeep={onKeep} onOpenAgent={openAgent} prs={prs} onOpenPr={openPr} mode={mode} agentName={agent.data?.profile_name} effort={claude ? model.effort : null} settings={<SettingsMenu model={claude ? model : { label: "", items: [] }} mode={mode} />} />
      </div>
      {ws.open && <Workspace ctx={{ session, inspection, unshaped: live.others, changes, prs, prFocus, onPrFocus: setPrFocus, live, kids: kids.data ?? [], agentFocus, onAgentFocus: setAgentFocus }} state={ws} onChange={setWs} />}
    </div>
  );
}

/**
 * The session's latest problem from the attention feed (a repo it could not be set up in, recorded when it started),
 * with its remedy. Questions and stops are the transcript's to show; this is what has no other place in the session.
 */
function SessionProblem({ sessionId }: { sessionId: string }) {
  const app = useApp();
  const [dismissed, setDismissed] = useState<string | null>(null);
  const problem = app.attention.find((i) => i.kind === "problem" && i.subject.kind === "session" && i.subject.id === sessionId);
  if (!problem || dismissed === `${problem.key}@${problem.created_at}`) return null;
  const remedy = problem.remedy ? remedyAction(problem.remedy) : null;
  return (
    <div className="banner" role="alert" data-testid="session-problem">
      <span className="banner-text">{problem.reason}</span>
      {remedy && (
        <button type="button" className="link" onClick={remedy.run}>
          {remedy.label}
        </button>
      )}
      <IconButton icon="x" label="Dismiss" onClick={() => setDismissed(`${problem.key}@${problem.created_at}`)} />
    </div>
  );
}
