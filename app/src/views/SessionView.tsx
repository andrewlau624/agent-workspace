import { useEffect, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Empty, Icon, IconButton, Menu } from "../components/ui";
import { useQuery, useViewCommands } from "../lib/hooks";
import { baseName, sessionTitle } from "../lib/model";
import "../styles/session.css";
import type { Session, SessionInspection } from "../types";
import type { Place } from "./project/ProjectView";
import { useLive } from "./session/live";
import { ModeMenu, ModelMenu, useInspection } from "./session/ModelMenu";
import { Transcript } from "./session/Transcript";
import { Counts } from "./session/Work";
import { useChanges, useWorkspace, Workspace, type Tab } from "./session/Workspace";

export const SESSION_SHORTCUTS = [
  { keys: "↵", label: "Send the message (queued while a turn runs)" },
  { keys: "⇧↵", label: "New line" },
  { keys: "/", label: "Commands and skills" },
  { keys: "@", label: "Mention a file" },
  { keys: "↑", label: "Earlier prompts" },
  { keys: "esc esc / ⌘.", label: "Stop the run" },
  { keys: "⌘J", label: "Show or hide terminals" },
];

const DEFAULT_BRANCH = /^(main|master|trunk|develop)$/;

/** A session is the whole screen: the conversation in one centred column, the message box floating below it. */
export function SessionView({ sessionId, places }: { sessionId: string; /** In a project: every folder its terminals may open in. */ places?: Place[] }) {
  const app = useApp();
  const [ws, setWs] = useWorkspace(sessionId);
  const show = (tab: Tab) => setWs({ open: true, tab });
  const toggle = (tab: Tab) => (ws.open && ws.tab === tab ? setWs({ open: false }) : show(tab));
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => (e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "j" && (e.preventDefault(), toggle("terminal"));
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  useViewCommands({ terminals: () => toggle("terminal"), artifacts: () => toggle("notes"), inspector: () => toggle("inspector") });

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

  if (!session) return <div className="page">{gone && <Empty>This session no longer exists</Empty>}</div>;
  return <Open session={session} places={places} live={live} inspection={inspection} inTerminal={owner.data?.owner === "terminal"} ws={ws} setWs={setWs} show={show} toggle={toggle} onKeep={keep} />;
}

type OpenProps = { session: Session; places?: Place[]; live: ReturnType<typeof useLive>; inspection: SessionInspection | undefined; inTerminal: boolean; ws: ReturnType<typeof useWorkspace>[0]; setWs: ReturnType<typeof useWorkspace>[1]; show: (tab: Tab) => void; toggle: (tab: Tab) => void; onKeep: (text: string) => void };
function Open({ session, places, live, inspection, inTerminal, ws, setWs, show, toggle, onKeep }: OpenProps) {
  const app = useApp();
  const changes = useChanges(session, live.messages, live.turns);
  // The pull request on the session's branch.
  const pr = session.branch && !DEFAULT_BRANCH.test(session.branch) ? app.items.find((i) => i.kind === "pr" && i.head_ref === session.branch && (!session.repo || !i.repo || i.repo === session.repo || baseName(i.repo) === baseName(session.repo))) : undefined;
  // Tabs appear as the work produces them; the inspector only once it was asked for.
  const tabs: Tab[] = [...(changes ? (["changes"] as const) : []), ...(pr ? (["pr"] as const) : []), "terminal", "notes", ...(ws.tab === "inspector" ? (["inspector"] as const) : [])];
  const prState = pr ? (pr.upstream_state ?? "open") : null;

  const loose = !session.work_item_id;
  return (
    <div className={`session ${loose ? "" : "in-project"}`} data-state={session.state} data-workspace-open={ws.open || undefined}>
      <div className="session-main">
        <div className="session-lead">
          <ModelMenu sessionId={session.id} inspection={inspection} />
          <ModeMenu sessionId={session.id} inspection={inspection} />
          {loose && <span className="session-title">{sessionTitle(session, app.prompts)}</span>}
        </div>
        <div className="session-top">
          {/* Open, the workspace's own tabs are the way around: the header keeps only the menu. */}
          {!ws.open && changes && (
            <button type="button" className="top-chip" aria-label={`Changes: ${changes.insertions} added, ${changes.deletions} removed`} title="Changes" data-top="changes" onClick={() => toggle("changes")}>
              <Counts add={changes.insertions} del={changes.deletions} />
            </button>
          )}
          {!ws.open && pr && (
            <button type="button" className="top-chip" title={`${pr.title} · ${prState}`} aria-label={`Pull request ${pr.number}, ${prState}`} data-top="pr" data-state={pr.needs_attention ? "attention" : prState} onClick={() => toggle("pr")}>
              <Icon name="pr" size={14} />#{pr.number}
            </button>
          )}
          {!ws.open && <IconButton icon="terminal" label="Terminals" onClick={() => toggle("terminal")} />}
          {!ws.open && <IconButton icon="file" label="Notes" onClick={() => toggle("notes")} />}
          <Menu
            items={[
              { label: "Inspector", icon: "gauge", onSelect: () => show("inspector") },
              { label: "Branch from here", icon: "branch", onSelect: () => app.branch(session) },
              { label: "Archive", icon: "archive", onSelect: () => app.archive({ key: `session:${session.id}`, route: { view: "session", id: session.id }, item: null, sessions: [session] }) },
            ]}
          />
        </div>
        <Transcript key={session.id} session={session} live={live} inspection={inspection} inTerminal={inTerminal} onKeep={onKeep} onOpen={show} pr={pr} />
      </div>
      {ws.open && <Workspace session={session} places={places} state={ws} tabs={tabs} onChange={setWs} inspection={inspection} unshaped={live.others} changes={changes} pr={pr} />}
    </div>
  );
}
