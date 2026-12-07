// The sessions that stay open behind the one on screen. Going back to one is a change of visibility, not a load: its
// messages, its follow subscription, its scroll position, its draft, its unfolded rows and its panel are all still there.
// At most KEEP of them (the memory budget of docs/audit/memory.md); the one looked at longest ago is let go.
import { useEffect, useState, useSyncExternalStore } from "react";
import { useApp } from "../../App";
import { Active } from "../../lib/hooks";
import { routeHash, sessionTitle } from "../../lib/model";
import { isGhost, seeded } from "../../lib/starting";
import { SessionView } from "../../views/SessionView";
import { Markdown } from "../Markdown";
import { Icon } from "../ui";

export const KEEP = 6;

// One more may be warmed ahead of a click: the row under the pointer, or the one the arrow keys rest on.
let warm: string | null = null;
let timer: ReturnType<typeof setTimeout> | undefined;
const listeners = new Set<() => void>();
const setWarm = (id: string | null) => {
  if (warm === id) return;
  warm = id;
  listeners.forEach((l) => l());
};
/** Called by a session row on hover or focus; a short dwell, so sweeping the pointer down the list loads nothing. */
export function prefetchSession(id: string | null) {
  clearTimeout(timer);
  if (id && !isGhost(id)) timer = setTimeout(() => setWarm(id), 120);
}
const subscribe = (l: () => void) => (listeners.add(l), () => void listeners.delete(l));

/** A session the backend has not created yet: its place in the window, with the message already said. */
function Starting({ id }: { id: string }) {
  const app = useApp();
  const session = app.sessions.find((s) => s.id === id);
  const project = session?.work_item_id ? app.items.find((i) => i.id === session.work_item_id) : undefined;
  return (
    <div className="session" data-state="working" data-starting>
      <div className="session-main">
        <header className="crumb" data-crumb>
          <span className="crumb-path">
            {project ? (
              <a className="crumb-project" href={routeHash({ view: "item", id: project.id })}>
                {project.title}
              </a>
            ) : (
              <span className="crumb-project">Chats</span>
            )}
            <Icon name="chevron-right" size="sm" />
            <span className="crumb-title">{session ? sessionTitle(session, app.prompts) : "New session"}</span>
          </span>
        </header>
        <div className="session-scroll">
          <div className="session-col starting-col">
            <div className="msg-user-line">
              <div className="msg msg-user" data-pending>
                <Markdown source={seeded(id) ?? ""} />
              </div>
            </div>
            <div className="now" role="status" data-now>
              <div className="now-line">
                <span className="now-dot" aria-hidden="true" />
                <span className="now-label">Starting</span>
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

export function KeptSessions({ shown }: { shown: string | null }) {
  const app = useApp();
  const warmed = useSyncExternalStore(subscribe, () => warm);
  // Most recently shown first.
  const [order, setOrder] = useState<string[]>([]);
  if (shown && order[0] !== shown) setOrder([shown, ...order.filter((id) => id !== shown)].slice(0, KEEP));
  // A session that left the list (archived, deleted) or was only a stand-in is not kept behind the scenes.
  const known = (id: string) => id === shown || (!isGhost(id) && (!app.loaded || app.sessions.some((s) => s.id === id)));
  const ids = [...new Set([...(shown ? [shown] : []), ...order, ...(warmed ? [warmed] : [])])].filter(known);
  useEffect(() => {
    if (order.some((id) => !known(id))) setOrder(order.filter(known));
  });
  // A fixed order in the document: bringing one forward must not move the others (a moved node loses its scroll position).
  return [...ids].sort().map((id) => (
    <div key={id} className="kept" data-kept={id === shown ? "shown" : "hidden"} data-session={id} inert={id !== shown}>
      <Active.Provider value={id === shown}>{isGhost(id) ? <Starting id={id} /> : <SessionView sessionId={id} />}</Active.Provider>
    </div>
  ));
}
