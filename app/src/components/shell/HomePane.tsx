// The pieces a list of sessions is made of: the row, the nesting of children, and the live phrase of a running one.
import { useEffect, useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { routeHash, sessionNote, sessionRoute, sessionTitle } from "../../lib/model";
import type { LiveEvent, Session } from "../../types";
import { Glyph, sessionGlyph } from "../glyphs";
import { InlineEdit, Menu } from "../ui";
import { prefetchSession } from "./Kept";
import { PaneRow } from "./ListPane";

export const DRAG = "application/x-cockpit-entry";


/** What a running session is doing, said in two words, from its live events. `undefined`: this batch says nothing new. */
const TOOL_PHRASE: [RegExp, string][] = [
  [/^(Bash|BashOutput|KillShell)$/, "Running a command"],
  [/^(Read|NotebookRead)$/, "Reading"],
  [/^(Edit|MultiEdit|Write|NotebookEdit)$/, "Editing"],
  [/^(Grep|Glob|LS|ToolSearch)$/, "Searching"],
  [/^(WebFetch|WebSearch)$/, "Browsing"],
  [/^(Agent|Task)$/, "Running a subagent"],
  [/^TodoWrite$/, "Planning"],
];
function phraseOf(batch: LiveEvent[]): string | null | undefined {
  for (let i = batch.length - 1; i >= 0; i--) {
    const e = batch[i]!;
    if (e.kind === "turn_result") return null;
    if (e.kind === "status" && e.status === "compacting") return "Compacting";
    if (e.kind === "api_retry") return "Retrying";
    if (e.kind === "tool_progress" && e.description) return e.description;
    if (e.kind === "block_start") return e.block === "thinking" ? "Thinking" : e.block === "text" ? "Writing" : (TOOL_PHRASE.find(([test]) => test.test(e.tool_name ?? ""))?.[1] ?? "Working");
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
  const glyph = sessionGlyph(session, blocked, app.items);
  const projects = app.items.filter((i) => i.status === "open" && !i.parent_id && i.id !== session.work_item_id && app.entries.some((e) => e.item?.id === i.id && e.group !== "pickup")).slice(0, 5);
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
      phrase={phrase ?? sessionNote(session) ?? undefined}
      unread={session.changed_since_seen}
      child={child}
      draggable
      onDragStart={(e) => (e.dataTransfer.setData(DRAG, `session:${session.id}`), (e.dataTransfer.effectAllowed = "move"))}
      onWarm={() => prefetchSession(session.id)}
      menu={
        <Menu
          items={[
            { label: "Rename", icon: "edit", onSelect: () => setRenaming(true) },
            { label: "Archive", icon: "archive", onSelect: () => app.archive({ key: `session:${session.id}`, route: sessionRoute(session), item: null, sessions: [session] }) },
            session.work_item_id && { label: "Move out of project", icon: "move", onSelect: () => app.moveSession(session, null) },
            !session.work_item_id && { label: "Make a project", icon: "layout", onSelect: () => app.promote(session) },
            ...projects.map((p, n) => ({ label: p.title, icon: "layout" as const, section: n === 0 ? "Move to" : undefined, onSelect: () => app.moveSession(session, p.id) })),
          ]}
        />
      }
    />
  );
}

