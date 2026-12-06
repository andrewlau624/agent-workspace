import { useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Button, Chip, Empty, Icon, Kbd, StateChip, ViewHead, type IconName } from "../components/ui";
import { useAction, useKeys } from "../lib/hooks";
import { HARNESS_LABEL, relTime, sessionPlace, sessionTitle, type Route } from "../lib/model";
import type { Session } from "../types";
import { Artifacts } from "./session/Artifacts";
import { Terminals } from "./session/Terminals";
import { Transcript } from "./session/Transcript";

type Tab = "transcript" | "terminals" | "artifacts";
const TABS: { key: Tab; label: string; icon: IconName }[] = [
  { key: "transcript", label: "Transcript", icon: "chat" },
  { key: "terminals", label: "Terminals", icon: "terminal" },
  { key: "artifacts", label: "Artifacts", icon: "file" },
];

/** One view for both routes: a session on its own, or a work item with the sessions that belong to it. */
export default function SessionView({ route }: { route: Extract<Route, { id: string }> }) {
  const app = useApp();
  const [tab, setTab] = useState<Tab>("transcript");
  const [picked, setPicked] = useState<string | null>(null);
  const [run, busy] = useAction(app.fail);

  const item = route.view === "item" ? app.items.find((i) => i.id === route.id) : undefined;
  const own: Session[] = route.view === "item" ? app.sessions.filter((s) => s.work_item_id === route.id) : app.sessions.filter((s) => s.id === route.id);
  const session = own.find((s) => s.id === picked) ?? own[0];
  const parent = !item && session?.work_item_id ? app.items.find((i) => i.id === session.work_item_id) : undefined;
  const waiting = session ? app.openInbox.filter((i) => i.session_id === session.id).length : 0;

  useKeys({ "1": () => setTab("transcript"), "2": () => setTab("terminals"), "3": () => setTab("artifacts") });

  if (!app.loaded) return <div className="view" aria-busy="true" />;
  if (!session && !item)
    return (
      <div className="view">
        <Empty title="This session is not in the database" hint={<a className="link" href="#/work">Back to Work</a>} />
      </div>
    );

  const title = item?.title ?? (session ? sessionTitle(session) : "");
  const fork = () => session && run(async () => app.go({ view: "session", id: (await api.sessionFork(session.id)).id }));
  const readOnly = session?.origin === "terminal" && session.state !== "done" && session.state !== "failed";

  return (
    <div className="view view-fill">
      <ViewHead
        title={title}
        meta={
          <>
            {session && <StateChip state={session.state} />}
            {item && (
              <Chip icon={item.kind === "pr" ? "pr" : item.kind === "issue" ? "issue" : "file"}>
                {item.repo ? `${item.repo}${item.number ? ` #${item.number}` : ""}` : "Manual item"}
              </Chip>
            )}
            {session && <span>{HARNESS_LABEL[session.harness]}{session.model ? ` · ${session.model}` : ""}</span>}
            {session && <span className="mono meta-path">{sessionPlace(session)}</span>}
            {session && <span>updated {relTime(session.updated_at)}</span>}
            {waiting > 0 && (
              <a className="link" href="#/inbox">
                {waiting} waiting in inbox
              </a>
            )}
            {parent && (
              <a className="link" href={`#/item/${encodeURIComponent(parent.id)}`}>
                part of {parent.title}
              </a>
            )}
          </>
        }
        actions={
          <>
            {item?.url && (
              <a className="btn btn-ghost" href={item.url} target="_blank" rel="noreferrer">
                <Icon name="external" size={14} />
                <span className="btn-label">GitHub</span>
              </a>
            )}
            {session?.state === "working" && (
              <Button icon="stop" busy={busy} onClick={() => run(() => api.sessionInterrupt(session.id))}>
                Interrupt
              </Button>
            )}
            {session && (
              <Button icon="fork" busy={busy} onClick={fork}>
                Fork
              </Button>
            )}
            {session && !session.work_item_id && (
              <Button icon="promote" onClick={() => app.promote(session)}>
                Promote
              </Button>
            )}
            {item && (
              <Button variant={session ? "default" : "primary"} icon="plus" onClick={() => app.startSession(item.id)}>
                New session
              </Button>
            )}
          </>
        }
      />

      <div className="tabbar">
        <div className="tabs" role="tablist" aria-label="Session panels">
          {TABS.map((t, n) => (
            <button key={t.key} type="button" role="tab" aria-selected={tab === t.key} className="tab" onClick={() => setTab(t.key)}>
              <Icon name={t.icon} size={14} />
              {t.label}
              <Kbd>{n + 1}</Kbd>
            </button>
          ))}
        </div>
        {own.length > 1 && (
          <label className="session-pick">
            <span>Session</span>
            <select className="input input-sm" value={session?.id} onChange={(e) => setPicked(e.target.value)}>
              {own.map((s) => (
                <option key={s.id} value={s.id}>
                  {sessionTitle(s)} ({s.origin})
                </option>
              ))}
            </select>
          </label>
        )}
      </div>

      {!session ? (
        <div className="panel panel-fill">
          <Empty title="No session on this item yet" hint="Start one to get a transcript, terminals and an explainer artifact." />
        </div>
      ) : (
        <>
          {tab === "transcript" && <Transcript key={session.id} session={session} readOnly={readOnly} onFork={fork} />}
          {tab === "terminals" && <Terminals key={session.id} session={session} />}
          {tab === "artifacts" && <Artifacts key={session.id} session={session} />}
        </>
      )}
    </div>
  );
}
