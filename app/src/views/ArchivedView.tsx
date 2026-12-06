import { useApp } from "../App";
import { api } from "../api";
import { Empty, Icon, Menu, Page } from "../components/ui";
import { useAction, useQuery } from "../lib/hooks";
import { relTime, sessionTitle } from "../lib/model";

/** Everything put away with "Archive": projects and sessions, each restorable. */
export function ArchivedView() {
  const app = useApp();
  const items = useQuery(() => api.archivedWorkItems(), []);
  const sessions = useQuery(() => api.archivedSessions(), []);
  const [act] = useAction(app.fail);
  const restore = (kind: "session" | "item", id: string) => act(() => api.archiveSet(kind, id, false));
  const rows = [
    ...(items.data ?? []).map((i) => ({ kind: "item" as const, id: i.id, title: i.title, at: i.updated_at })),
    ...(sessions.data ?? []).map((s) => ({ kind: "session" as const, id: s.id, title: sessionTitle(s, app.prompts), at: s.updated_at })),
  ];
  return (
    <Page title="Archived">
      {items.data && sessions.data && rows.length === 0 && <Empty>Nothing is archived.</Empty>}
      <ul className="list">
        {rows.map((r) => (
          <li key={`${r.kind}:${r.id}`} className="row archived-row">
            <Icon name={r.kind === "item" ? "layout" : "chat"} />
            <span className="row-main">
              <span className="row-title">{r.title}</span>
            </span>
            <span className="row-end">{relTime(r.at)}</span>
            <Menu items={[{ label: "Restore", icon: "restore", onSelect: () => restore(r.kind, r.id) }]} />
          </li>
        ))}
      </ul>
    </Page>
  );
}
