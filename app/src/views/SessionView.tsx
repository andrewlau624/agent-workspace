import { lazy, Suspense, useEffect, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Empty, IconButton, Menu } from "../components/ui";
import { useQuery, useViewCommands } from "../lib/hooks";
import { sessionTitle } from "../lib/model";
import type { Place } from "./project/ProjectView";
import { Artifacts } from "./session/Artifacts";
import { ContextMeter, Inspector } from "./session/Inspector";
import { ModeMenu, ModelMenu, useInspection } from "./session/ModelMenu";
import { Transcript } from "./session/Transcript";

// xterm is fetched the first time a terminal panel opens.
const Terminals = lazy(() => import("./session/Terminals").then((m) => ({ default: m.Terminals })));

export const SESSION_SHORTCUTS = [
  { keys: "↵", label: "Send the message" },
  { keys: "⇧↵", label: "New line" },
  { keys: "esc esc / ⌘.", label: "Stop the run" },
  { keys: "⌘J", label: "Show or hide terminals" },
];

type Panel = "terminals" | "artifacts" | "inspector";
// Which side panel a session has open, for as long as the app runs: switching tabs does not close it.
const panels = new Map<string, Panel>();

/** A session is the whole screen: the conversation in one centred column, the message box floating below it. */
export function SessionView({ sessionId, places }: { sessionId: string; /** In a project: every folder its terminals may open in. */ places?: Place[] }) {
  const app = useApp();
  const [panel, setPanelState] = useState<Panel | null>(() => panels.get(sessionId) ?? null);
  const setPanel = (p: Panel | null) => (p ? panels.set(sessionId, p) : panels.delete(sessionId), setPanelState(p));
  const toggle = (p: Panel) => setPanel(panel === p ? null : p);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => (e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "j" && (e.preventDefault(), toggle("terminals"));
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  useViewCommands({ terminals: () => toggle("terminals"), artifacts: () => toggle("artifacts"), inspector: () => toggle("inspector") });

  const session = app.sessions.find((s) => s.id === sessionId);
  const inspection = useInspection(sessionId);
  // A terminal that still has the session open keeps it: it continues there, and here once that ends.
  const owner = useQuery(() => api.sessionOwner(sessionId), [sessionId, session?.state]);
  const keep = (text: string) =>
    void api
      .noteCreate({ title: (text.replace(/[#*`>]/g, "").trim().split("\n", 1)[0] ?? "Note").slice(0, 80) || "Note", markdown: text, work_item_id: session?.work_item_id ?? null, session_id: sessionId })
      .then(() => app.notify("Kept as a note", { label: "Open", run: () => setPanel("artifacts") }), app.fail);
  // A session started a moment ago is not in the list until the next reload: ask for the row itself before calling it gone.
  const [gone, setGone] = useState(false);
  useEffect(() => {
    if (session || !app.loaded) return setGone(false);
    let live = true;
    void api.sessionsGet(sessionId).then((row) => live && setGone(row === null), () => live && setGone(true));
    return () => void (live = false);
  }, [session, app.loaded, sessionId]);

  if (!session) return <div className="page">{gone && <Empty>This session no longer exists</Empty>}</div>;

  const loose = !session.work_item_id;
  return (
    <div className={`session ${loose ? "" : "in-project"}`} data-state={session.state}>
      <div className="session-main">
        <div className="session-lead">
          <ModelMenu sessionId={session.id} inspection={inspection} />
          <ModeMenu sessionId={session.id} inspection={inspection} />
          {loose && <span className="session-title">{sessionTitle(session, app.prompts)}</span>}
        </div>
        <div className="session-top">
          <IconButton icon="terminal" label="Terminals" active={panel === "terminals"} onClick={() => toggle("terminals")} />
          <IconButton icon="file" label="Notes" active={panel === "artifacts"} onClick={() => toggle("artifacts")} />
          <IconButton icon="gauge" label="Inspector" active={panel === "inspector"} onClick={() => toggle("inspector")} />
          <Menu
            items={[
              { label: "Branch from here", icon: "branch", onSelect: () => app.branch(session) },
              { label: "Archive", icon: "archive", onSelect: () => app.archive({ key: `session:${session.id}`, route: { view: "session", id: session.id }, item: null, sessions: [session] }) },
            ]}
          />
        </div>
        <Transcript key={session.id} session={session} inTerminal={owner.data?.owner === "terminal"} onKeep={keep} tools={<ContextMeter inspection={inspection} onOpen={() => setPanel("inspector")} />} />
      </div>
      {panel && (
        <aside className="side-panel">
          {panel === "inspector" ? (
            <Inspector inspection={inspection} onClose={() => setPanel(null)} />
          ) : panel === "artifacts" ? (
            <Artifacts session={session} onClose={() => setPanel(null)} />
          ) : (
            <Suspense fallback={null}>
              <Terminals session={session} places={places} onClose={() => setPanel(null)} />
            </Suspense>
          )}
        </aside>
      )}
    </div>
  );
}
