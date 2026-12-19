import { useApp } from "../App";
import { api } from "../api";
import { Empty, Icon, IconButton, pressable } from "../components/ui";
import { Page } from "../components/layout";
import { useAction, useQuery } from "../lib/hooks";
import { archiveNote, relTime, sessionTitle } from "../lib/model";
import type { Session } from "../types";

/** Why a rule archived the chat (the chat tidy), under its title; nothing for one the user archived. Its pull requests are read only when the reason names one. */
function ArchiveWhy({ session }: { session: Session }) {
  const prs = useQuery(() => (session.archive?.reason === "merged_untouched" ? api.sessionPullRequests(session.id) : Promise.resolve([])), [session.id, session.archive?.reason]);
  const note = prs.data ? archiveNote(session, prs.data) : null;
  return note ? <span className="row-meta">{note}</span> : null;
}

/** Archive: everything put away with "Archive", projects and sessions, each restorable. */
export function ArchivedView() {
  const app = useApp();
  const items = useQuery(() => api.archivedWorkItems(), []);
  const sessions = useQuery(() => api.archivedSessions(), []);
  const [act] = useAction(app.fail);
  const restore = (kind: "session" | "item", id: string) => act(() => api.archiveSet(kind, id, false));
  const rows = [
    ...(items.data ?? []).map((i) => ({ kind: "item" as const, id: i.id, title: i.title, at: i.updated_at, session: null })),
    ...(sessions.data ?? []).map((s) => ({ kind: "session" as const, id: s.id, title: sessionTitle(s, app.prompts), at: s.updated_at, session: s })),
  ].sort((a, b) => b.at.localeCompare(a.at));
  return (
    <Page title="Archive">
      {items.error && <p className="inline-error">{items.error}</p>}
      {sessions.error && <p className="inline-error">{sessions.error}</p>}
      {items.data && sessions.data && rows.length === 0 && <Empty>Nothing here yet</Empty>}
      <ul className="list">
        {rows.map((r) => (
          <li key={`${r.kind}:${r.id}`} className="row archived-row" {...pressable(() => app.go({ view: r.kind, id: r.id }))}>
            <Icon name={r.kind === "item" ? "layout" : "chat"} />
            <span className="row-main">
              <span className="row-title">{r.title}</span>
              {r.session && <ArchiveWhy session={r.session} />}
            </span>
            <span className="row-end" onClick={(e) => e.stopPropagation()}>
              {relTime(r.at)}
              <IconButton icon="restore" label="Restore" onClick={() => restore(r.kind, r.id)} />
            </span>
          </li>
        ))}
      </ul>
    </Page>
  );
}
