import { useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { AnswerCard } from "../components/AnswerCard";
import { Button, StateMark } from "../components/ui";
import { useAction, useQuery } from "../lib/hooks";
import { ago, sessionRoute, type Mark } from "../lib/model";
import { openTarget } from "../lib/nav";
import type { CatchUpEntry, CatchUpKind } from "../types";
import "../styles/settings.css";

/** What happened, in a few plain words: the quiet line of an entry that came with no summary. */
export const CATCHUP_KIND_PHRASE: Record<CatchUpKind, string> = {
  session_finished: "Finished",
  session_blocked: "Waiting for you",
  session_failed: "Failed",
  artifact: "New note",
  review_comment: "Review comment",
  review: "Review",
  bot_review: "Automated review",
  comment: "Comment",
  review_requested: "Review requested",
  ci_failed: "Checks failed",
  ci_passed: "Checks passed",
  pr_merged: "Merged",
  pr_closed: "Closed",
  workflow_succeeded: "Workflow finished",
  workflow_failed: "Workflow failed",
  learning_applied: "Learning applied",
};

const FAILED: ReadonlySet<CatchUpKind> = new Set(["session_failed", "ci_failed", "workflow_failed"]);
const ADDRESSABLE: ReadonlySet<CatchUpKind> = new Set(["review_comment", "review", "bot_review", "ci_failed"]);
const markOf = (kind: CatchUpKind): Mark => (kind === "session_blocked" ? "needs" : FAILED.has(kind) ? "failed" : "ready");
const CAP = 6;

interface Section {
  key: string;
  title: string | null;
  workItemId: string | null;
  entries: CatchUpEntry[];
}

/** "Since you were away": what changed while the app was closed, answerable where it stands. Draws nothing when there is nothing. */
export function CatchUp() {
  const app = useApp();
  const [asking, setAsking] = useState<string | null>(null);
  const feed = useQuery(() => api.catchUp(), []);
  const [hidden, setHidden] = useState(false);
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const [act, busy] = useAction(app.fail);

  const data = feed.data;
  if (hidden || feed.error || !data || data.total === 0) return null;

  const dismiss = () =>
    act(async () => {
      await api.markSeen();
      setHidden(true);
    });
  const address = (e: CatchUpEntry) =>
    act(async () => {
      const prompt = `Please address this: ${e.title}${e.summary ? `\n\n${e.summary}` : ""}`;
      if (!e.session_id) return void (await app.start({ prompt, workItemId: e.item?.work_item_id }));
      await api.sessionSend(e.session_id, prompt);
      const session = app.sessions.find((s) => s.id === e.session_id);
      app.go(session ? sessionRoute(session) : { view: "session", id: e.session_id });
    });

  const sections: Section[] = [
    ...[...data.projects].sort((a, b) => Number(b.needs_you) - Number(a.needs_you)).map((g, n) => ({ key: g.work_item_id ?? `p${n}`, title: g.title, workItemId: g.work_item_id, entries: g.entries })),
    { key: "loose", title: data.loose.title, workItemId: data.loose.work_item_id, entries: data.loose.entries },
    { key: "other", title: null, workItemId: null, entries: data.other },
  ].filter((s) => s.entries.length > 0);

  return (
    <section className="cu" aria-labelledby="cu-title">
      <header className="cu-head">
        <h2 className="cu-title" id="cu-title">
          Since you were away
        </h2>
        <Button variant="ghost" disabled={busy} onClick={() => void dismiss()}>
          Dismiss
        </Button>
      </header>
      {sections.map((s) => {
        const all = open.has(s.key);
        const shown = all ? s.entries : s.entries.slice(0, CAP);
        const id = s.workItemId;
        return (
          <div key={s.key} className="cu-group">
            {s.title &&
              (id ? (
                <button type="button" className="label cu-label" onClick={() => app.go({ view: "item", id })}>
                  {s.title}
                </button>
              ) : (
                <span className="label cu-label">{s.title}</span>
              ))}
            <ul className="list">
              {shown.map((e, n) => {
                const item = e.inbox_item_id ? app.openInbox.find((i) => i.id === e.inbox_item_id) : undefined;
                const line = e.summary?.trim() || CATCHUP_KIND_PHRASE[e.kind];
                return (
                  <li key={`${e.kind}:${e.at}:${n}`} className="cu-entry">
                    {/* Something that waits for an answer opens in place; anything else goes where it happened. */}
                    <button type="button" className="row cu-row" aria-expanded={item ? asking === item.id : undefined} onClick={() => (item ? setAsking(asking === item.id ? null : item.id) : openTarget(app, e.target))}>
                      <span className="cu-mark">
                        <StateMark mark={markOf(e.kind)} />
                      </span>
                      <span className="row-main">
                        <span className="row-title">{e.title}</span>
                        <span className="row-meta">{line}</span>
                      </span>
                      <span className="row-end">{ago(e.at)}</span>
                    </button>
                    {item && asking === item.id && (
                      <div className="cu-under">
                        <AnswerCard item={item} variant="inline" />
                      </div>
                    )}
                    {!item && e.needs_you && ADDRESSABLE.has(e.kind) && (
                      <div className="cu-under">
                        <Button variant="ghost" disabled={busy} onClick={() => void address(e)}>
                          Have the agent address this
                        </Button>
                      </div>
                    )}
                  </li>
                );
              })}
            </ul>
            {!all && s.entries.length > CAP && (
              <button type="button" className="link cu-more" onClick={() => setOpen((now) => new Set(now).add(s.key))}>
                Show more
              </button>
            )}
          </div>
        );
      })}
    </section>
  );
}
