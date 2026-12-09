import { useEffect, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { useQuery } from "../lib/hooks";
import { sessionRoute } from "../lib/model";
import { sessionActions } from "../lib/places";
import { askTerminal } from "../lib/terminalAsk";
import type { Session } from "../types";
import { Menu, type MenuItem } from "./ui";

/**
 * The "…" of a session wherever it is shown (sidebar row, session header, Home): `sessionActions`, after `before`.
 * Its places are asked for when the menu first opens.
 */
export function SessionMenu({ session, onRename, before = [] }: { session: Session; /** Absent where it cannot be renamed in place. */ onRename?: () => void; before?: (MenuItem | false | null | undefined)[] }) {
  const app = useApp();
  const [opened, setOpened] = useState(false);
  const places = useQuery(() => (opened ? api.sessionTerminalPlaces(session.id) : Promise.resolve(undefined)), [opened, session.id, session.cwd]);
  useEffect(() => {
    if (places.error) app.fail(places.error);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [places.error]);
  const projects = app.items.filter((i) => i.status === "open" && !i.parent_id && app.entries.some((e) => e.item?.id === i.id && e.group !== "pickup")).slice(0, 5);
  // A failure is said once (above); the menu still offers everything else.
  const items = sessionActions(session, projects, places.error ? [] : places.data, {
    rename: onRename,
    promote: app.promote,
    move: app.moveSession,
    archive: (s) => app.archive({ key: `session:${s.id}`, route: sessionRoute(s), item: null, sessions: [s] }),
    terminal: (path) => (askTerminal(session.id, path), app.go(sessionRoute(session))),
  });
  return <Menu items={[...before, ...items]} onOpen={() => setOpened(true)} />;
}
