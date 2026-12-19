// One picker for every level a connector can be switched at: everywhere (a pause), a project, an agent's "only these"
// list, the composer's "not this time" list, and a live session (switched now, with Reconnect for a failed one). A
// connector that needs sign-in has Sign in at every level (lib/connectorSignIn.ts). Rows
// and switches are lib/connectorPicker.ts; this file asks the backend and writes. See WIRING.md "Connector controls".
import { useEffect, useState } from "react";
import type { Session, Topic } from "../../types";
import { useApp } from "../../App";
import { api } from "../../api";
import { BrandMark } from "../../components/BrandMark";
import { connectorName, isOwnServer } from "../../components/brandMarks";
import { Button, Chip, Dialog, Empty, QueryError } from "../../components/ui";
import type { ConnectorUsage, PolicyTarget, ResolvedConnectors, ResolveRequest, SessionConnector } from "../../connectorControlsApi";
import { costText, profileRows, resolvedRows, sessionProblems, sessionRows, totalText, withOff, withOnly, type PickerRow } from "../../lib/connectorPicker";
import { signedInText, signInConnector } from "../../lib/connectorSignIn";
import { useQuery } from "../../lib/hooks";
import "../../styles/settings.css";

export type PickerTarget =
  | { kind: "global" }
  | { kind: "project"; workItemId: string; cwd: string | null }
  /** An agent's `mcp_servers`, kept in the editor's draft until it saves. null: every configured connector. */
  | { kind: "profile"; only: string[] | null; onChange: (only: string[] | null) => void }
  /** The composer: `connectors_off` for the session it starts, kept by the composer. */
  | { kind: "draft"; cwd: string | null; workItemId: string | null; profileId: string | null; off: string[]; onChange: (off: string[]) => void }
  | { kind: "session"; sessionId: string };

/** What `connectorsResolve` is asked for a level: that level's ids and nothing narrower. */
function request(target: Exclude<PickerTarget, { kind: "session" }>): ResolveRequest {
  switch (target.kind) {
    case "global":
    case "profile":
      return {};
    case "project":
      return { cwd: target.cwd, work_item_id: target.workItemId };
    case "draft":
      return { cwd: target.cwd, work_item_id: target.workItemId, profile_id: target.profileId };
  }
}

/** The session's connectors, shared by its header chip and the picker it opens. */
const sessionKey = (sessionId: string) => `session-connectors:${sessionId}`;
/** What a session's connector list reads. Not `connector_tools` / `connector_memory`: listing the connectors writes those, so reloading on them never ends. */
const SESSION_CONNECTOR_TOPICS: readonly Topic[] = ["sessions", "connector_names", "connector_policy", "connector_calls"];

const usageText = (u: ConnectorUsage | undefined) => (u && u.calls > 0 ? `Used ${u.calls} ${u.calls === 1 ? "time" : "times"} in 30 days` : u ? "Not used in 30 days" : null);

export function ConnectorPicker({ target }: { target: PickerTarget }) {
  const app = useApp();
  const live = target.kind === "session";
  const id = target.kind === "session" ? target.sessionId : target.kind === "project" ? target.workItemId : target.kind === "draft" ? `${target.cwd}|${target.workItemId}|${target.profileId}` : "";
  // A session's list is shared with its header chip (same key, same raw shape); the rows are made here.
  const query = useQuery<SessionConnector[] | ResolvedConnectors>(() => (target.kind === "session" ? api.sessionConnectors(target.sessionId) : api.connectorsResolve(request(target))), [target.kind, id], live ? sessionKey(id) : undefined, live ? SESSION_CONNECTOR_TOPICS : undefined);
  const base = query.data === undefined ? undefined : Array.isArray(query.data) ? sessionRows(query.data) : target.kind === "profile" ? profileRows(query.data, null) : resolvedRows(query.data, target.kind === "draft" ? "session" : target.kind === "project" ? "project" : "global");
  // What was switched here since the list was read: the list itself takes seconds (`claude mcp list`), so it is not asked again.
  const [switched, setSwitched] = useState<Record<string, boolean>>({});
  const [busy, setBusy] = useState<string | null>(null);
  const [usage, setUsage] = useState<Record<string, ConnectorUsage>>({});
  useEffect(() => setSwitched({}), [target.kind, id]);
  const names = (base ?? []).map((r) => r.name).join("\n");
  useEffect(() => {
    // How much each was used helps decide what to switch off; a live session's rows already say it.
    if (live || !names) return;
    let on = true;
    for (const name of names.split("\n")) void api.connectorUsage(name).then((u) => on && setUsage((now) => ({ ...now, [name]: u })), app.fail);
    return () => void (on = false);
  }, [live, names, app.fail]);

  const rows = (base ?? []).map((r): PickerRow => {
    if (!r.switchable) return r;
    // The composer's and the agent editor's own state is the truth there; elsewhere what was written here.
    if (target.kind === "draft") return { ...r, on: !target.off.includes(r.name) };
    if (target.kind === "profile") return { ...r, on: target.only === null || target.only.includes(r.name) };
    return r.name in switched ? { ...r, on: switched[r.name]! } : r;
  });

  const write = (row: PickerRow, on: boolean): Promise<unknown> => {
    switch (target.kind) {
      case "global":
        return api.connectorPause(row.name, !on);
      case "project": {
        const level: PolicyTarget = { kind: "project", work_item_id: target.workItemId };
        return api.connectorPolicyGet(level).then((p) => api.connectorPolicySet(level, { ...p, off: withOff(p.off, row.name, on) }));
      }
      case "profile":
        return Promise.resolve(target.onChange(withOnly(target.only, rows, row.name, on)));
      case "draft":
        return Promise.resolve(target.onChange(withOff(target.off, row.name, on)));
      case "session":
        return api.sessionConnectorSet(target.sessionId, row.name, on).then((change) => change.applied === "next_resume" && app.notify(`${row.label} ${on ? "returns" : "stays off"} when the session reopens`));
    }
  };
  const flip = (row: PickerRow) => {
    const on = !row.on;
    setBusy(row.name);
    write(row, on).then(
      () => (setBusy(null), setSwitched((now) => ({ ...now, [row.name]: on })), live && query.reload()),
      (e) => (setBusy(null), app.fail(e)),
    );
  };
  const signIn = (row: PickerRow) => {
    setBusy(row.name);
    signInConnector(api, row.name, target.kind === "project" || target.kind === "draft" ? target.cwd : null).then(
      (job) => (setBusy(null), app.notify(signedInText(row.label, job)), query.reload()),
      (e) => (setBusy(null), app.fail(e)),
    );
  };
  const reconnect = (row: PickerRow) => {
    if (target.kind !== "session") return;
    setBusy(row.name);
    api.sessionConnectorReconnect(target.sessionId, row.name).then(
      () => (setBusy(null), app.notify(`${row.label} reconnected`), query.reload()),
      (e) => (setBusy(null), app.fail(e)),
    );
  };

  if (query.error) return <QueryError error={query.error} retry={query.reload} />;
  if (!base) return <Empty>Checking connectors…</Empty>;
  if (rows.length === 0) return <Empty>No connectors yet</Empty>;
  const total = totalText(rows, live);
  return (
    <div className="set-group" aria-label="Connectors">
      {target.kind === "profile" && (
        <label className="set-row">
          <span>Every connector, including ones added later</span>
          <button type="button" role="switch" className="switch" aria-checked={target.only === null} aria-label="Every connector" onClick={() => (target.onChange(target.only === null ? rows.filter((r) => r.switchable && r.on).map((r) => r.name) : null))} />
        </label>
      )}
      {rows.map((r) => (
        <div key={r.name} className="set-row">
          <span className="pick-main">
            <BrandMark name={r.name} size="sm" />
            <span>
              {r.label}{" "}
              <span className="set-value">{[r.note ?? (live ? null : usageText(usage[r.name])), costText(r, live)].filter(Boolean).join(" · ")}
                {r.problem && "\u00a0· "}
                {r.problem && <span className="tone-danger">{r.problem}</span>}
              </span>
            </span>
          </span>
          <span className="set-actions">
            {r.signIn && (
              <Button busy={busy === r.name} onClick={() => signIn(r)}>
                Sign in
              </Button>
            )}
            {r.reconnect && (
              <Button busy={busy === r.name} onClick={() => reconnect(r)}>
                Reconnect
              </Button>
            )}
            <button type="button" role="switch" className="switch" aria-checked={r.on} aria-label={connectorName(r.name)} title={r.note ?? undefined} disabled={!r.switchable || busy === r.name} onClick={() => flip(r)} />
          </span>
        </div>
      ))}
      {total && <p className="set-note">{total}</p>}
    </div>
  );
}

/** The picker in a dialog, for places with room for one chip only (the composer, a session's header). */
export function ConnectorDialog({ target, title, onClose }: { target: PickerTarget; title: string; onClose: () => void }) {
  return (
    <Dialog title={title} onClose={onClose} footer={<Button onClick={onClose}>Done</Button>}>
      <ConnectorPicker target={target} />
    </Dialog>
  );
}

/** A session header's connectors: the marks of what it has (used first), or, when one failed or needs sign-in, that in
 *  words. Either opens the session's picker, where the switch and Reconnect are. */
export function SessionConnectorsChip({ session }: { session: Session }) {
  const [open, setOpen] = useState(false);
  const list = useQuery(() => api.sessionConnectors(session.id), [session.id, session.state], sessionKey(session.id), SESSION_CONNECTOR_TOPICS);
  // Used ones first, most recent first; then the rest. The cockpit's own connector is not shown.
  const rows = (list.data ?? []).filter((c) => c.state !== "off" && !isOwnServer(c.name)).sort((a, b) => (b.last_used_at ?? "").localeCompare(a.last_used_at ?? ""));
  const problems = list.data ? sessionProblems(list.data) : [];
  if (rows.length === 0) return null;
  const shown = rows.slice(0, 4);
  const first = problems[0];
  return (
    <>
      <button type="button" className="crumb-chip crumb-chip-low" aria-label="Connectors in this session" title={problems.map((p) => `${connectorName(p.name)}: ${p.state === "failed" ? "not working" : "needs sign-in"}`).join("\n") || "Connectors"} onClick={() => setOpen(true)}>
        {first ? (
          // Neutral, not red: a server that is down is not the user's doing, and the picker it opens says what can be done.
          <Chip tone="neutral" icon="alert">{problems.length === 1 ? `${connectorName(first.name)} ${first.state === "failed" ? "is not working" : "needs sign-in"}` : `${problems.length} connectors need you`}</Chip>
        ) : (
          <>
            {shown.map((r) => (
              <BrandMark key={r.name} name={r.name} size="sm" />
            ))}
            {rows.length > shown.length && `+${rows.length - shown.length}`}
          </>
        )}
      </button>
      {open && <ConnectorDialog title="Connectors in this session" target={{ kind: "session", sessionId: session.id }} onClose={() => setOpen(false)} />}
    </>
  );
}
