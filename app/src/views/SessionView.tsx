import { lazy, Suspense, useEffect, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Empty, IconButton, Menu } from "../components/ui";
import { useKeys } from "../lib/hooks";
import { Artifacts } from "./session/Artifacts";
import { Transcript } from "./session/Transcript";

// xterm is fetched the first time a terminal panel opens.
const Terminals = lazy(() => import("./session/Terminals").then((m) => ({ default: m.Terminals })));

export const SESSION_SHORTCUTS = [
  { keys: "↵", label: "Send the message" },
  { keys: "⇧↵", label: "New line" },
  { keys: "esc", label: "Leave the message box" },
  { keys: "t", label: "Show or hide terminals" },
  { keys: "a", label: "Show or hide artifacts" },
];

type Panel = "terminals" | "artifacts";

/** A session is the whole screen: the conversation in one centred column, the message box floating below it. */
export function SessionView({ sessionId }: { sessionId: string }) {
  const app = useApp();
  const [panel, setPanel] = useState<Panel | null>(null);
  const toggle = (p: Panel) => setPanel((now) => (now === p ? null : p));
  useKeys({ t: () => toggle("terminals"), a: () => toggle("artifacts") });

  const session = app.sessions.find((s) => s.id === sessionId);
  // A session started a moment ago is not in the list until the next reload; only then is it missing.
  const [gone, setGone] = useState(false);
  useEffect(() => {
    if (session || !app.loaded) return setGone(false);
    const timer = setTimeout(() => setGone(true), 3000);
    return () => clearTimeout(timer);
  }, [session, app.loaded]);

  if (!session) return <div className="page">{gone && <Empty>This session no longer exists</Empty>}</div>;

  const live = session.state !== "done" && session.state !== "failed";
  return (
    <div className="session" data-state={session.state}>
      <div className="session-main">
        <div className="session-top">
          <IconButton icon="terminal" label="Terminals" active={panel === "terminals"} onClick={() => toggle("terminals")} />
          <IconButton icon="file" label="Artifacts" active={panel === "artifacts"} onClick={() => toggle("artifacts")} />
          <Menu
            items={[
              { label: "Fork", icon: "fork", onSelect: () => app.fork(session) },
              !session.work_item_id && { label: "Make it a project", icon: "layout", onSelect: () => app.promote(session) },
              !session.work_item_id && { label: "Archive", icon: "archive", onSelect: () => app.archive({ key: `session:${session.id}`, route: { view: "session", id: session.id }, item: null, sessions: [session] }) },
              session.state === "working" && { label: "Stop", icon: "stop", onSelect: () => void api.sessionInterrupt(session.id).catch((e) => app.fail(String(e))) },
            ]}
          />
        </div>
        <Transcript key={session.id} session={session} readOnly={session.origin === "terminal" && live} waiting={app.openInbox.some((i) => i.session_id === session.id)} />
      </div>
      {panel && (
        <aside className="side-panel">
          {panel === "artifacts" ? (
            <Artifacts session={session} onClose={() => setPanel(null)} />
          ) : (
            <Suspense fallback={null}>
              <Terminals session={session} onClose={() => setPanel(null)} />
            </Suspense>
          )}
        </aside>
      )}
    </div>
  );
}
