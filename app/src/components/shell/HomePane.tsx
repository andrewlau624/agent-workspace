// The pieces a list of sessions is made of: the row, the nesting of children, and the live phrase of a running one.
import { useEffect, useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { routeHash, runningCallLine, sessionNote, sessionRoute, sessionTitle } from "../../lib/model";
import { type Capability, toolCapability } from "../../lib/tools";
import type { LiveEvent, Session } from "../../types";
import { Glyph, sessionGlyph, unreadBehind } from "../glyphs";
import { SessionMenu } from "../SessionMenu";
import { useNow } from "../../views/session/Work";
import { InlineEdit } from "../ui";
import { prefetchSession } from "./Kept";
import { PaneRow } from "./ListPane";

export const DRAG = "application/x-cockpit-entry";


/** What a running session is doing, said in two words, from its live events. `undefined`: this batch says nothing new. */
const TOOL_PHRASE: Record<Capability, string> = { runs: "Running a command", reads: "Reading", edits: "Editing", searches: "Searching", web: "Browsing", spawns: "Running a subagent", tracks: "Planning", plans: "Planning", skills: "Working" };
const toolPhrase = (name: string) => {
  const capability = toolCapability(name);
  return capability ? TOOL_PHRASE[capability] : "Working";
};
function phraseOf(batch: LiveEvent[]): string | null | undefined {
  for (let i = batch.length - 1; i >= 0; i--) {
    const e = batch[i]!;
    if (e.kind === "turn_result") return null;
    if (e.kind === "status" && e.status === "compacting") return "Compacting";
    if (e.kind === "api_retry") return "Retrying";
    if (e.kind === "tool_progress" && e.description) return e.description;
    if (e.kind === "block_start") return e.block === "thinking" ? "Thinking" : e.block === "text" ? "Writing" : toolPhrase(e.tool_name ?? "");
  }
  return undefined;
}
/** The live phrase of every running session, by id. Follows only the sessions that are running. */
export function useLivePhrases(ids: string[]): Record<string, string> {
  const [phrases, setPhrases] = useState<Record<string, string>>({});
  const key = ids.join(" ");
  useEffect(() => {
    const offs = (key ? key.split(" ") : []).map((id) =>
      api.sessionLiveFollow(id, (batch) => {
        const phrase = phraseOf(batch);
        if (phrase === undefined) return;
        setPhrases((now) => {
          if ((now[id] ?? null) === phrase) return now;
          const next = { ...now };
          if (phrase) next[id] = phrase;
          else delete next[id];
          return next;
        });
      }),
    );
    return () => offs.forEach((off) => off());
  }, [key]);
  return phrases;
}

/** Parents first, each followed by the sessions started from it. A child whose parent is not listed stands on its own. */
export function nest(sessions: Session[]): { session: Session; child: boolean }[] {
  const ids = new Set(sessions.map((s) => s.id));
  const kids = new Map<string, Session[]>();
  for (const s of sessions) if (s.parent_session_id && ids.has(s.parent_session_id)) kids.set(s.parent_session_id, [...(kids.get(s.parent_session_id) ?? []), s]);
  const out: { session: Session; child: boolean }[] = [];
  const seen = new Set<string>();
  const add = (s: Session, child: boolean) => {
    if (seen.has(s.id)) return;
    seen.add(s.id);
    out.push({ session: s, child });
    for (const k of kids.get(s.id) ?? []) add(k, true);
  };
  for (const s of sessions) if (!s.parent_session_id || !ids.has(s.parent_session_id)) add(s, false);
  for (const s of sessions) add(s, false);
  return out;
}

export function SessionRow({ session, child, current, phrase, blocked }: { session: Session; child: boolean; current: string; phrase?: string; blocked: boolean }) {
  const app = useApp();
  const [renaming, setRenaming] = useState(false);
  const title = sessionTitle(session, app.prompts);
  const href = routeHash(sessionRoute(session));
  const glyph = sessionGlyph(session, blocked, app.sessionPrs(session.id), app.sessionFeatureBranch(session.id));
  // The call its turn waits on says more than the live phrase ("Running a command"), and its time ticks.
  const now = useNow(Boolean(session.running_call));
  if (renaming)
    return (
      <span className="pane-row pane-edit" data-child={child || undefined}>
        <InlineEdit value={title} label="Name" editing onSave={(next) => (setRenaming(false), app.renameSession(session, next))} onCancel={() => setRenaming(false)} />
      </span>
    );
  return (
    <PaneRow
      row={`session:${session.id}`}
      href={href}
      active={href === current}
      glyph={<Glyph {...glyph} />}
      title={title}
      phrase={runningCallLine(session, now) ?? phrase ?? sessionNote(session, now) ?? undefined}
      unread={session.changed_since_seen}
      end={unreadBehind(session, glyph) ? <Glyph kind="unread" /> : undefined}
      child={child}
      draggable
      onDragStart={(e) => (e.dataTransfer.setData(DRAG, `session:${session.id}`), (e.dataTransfer.effectAllowed = "move"))}
      onWarm={() => prefetchSession(session.id)}
      menu={<SessionMenu session={session} onRename={() => setRenaming(true)} />}
    />
  );
}

