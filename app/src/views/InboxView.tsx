import { useEffect, useRef, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { AnswerCard, blocksSession } from "../components/AnswerCard";
import { Empty, Icon, QueryError, Segmented, type IconName } from "../components/ui";
import { useKeys, useListNav, useQuery } from "../lib/hooks";
import { ago, sessionRoute, sessionTitle } from "../lib/model";
import "../styles/inbox.css";
import type { InboxAnswer, InboxItem, InboxKind } from "../types";

type Lane = "open" | "closed";

/** Every key the inbox answers to. Nothing on screen names them: the command palette lists these. None of them answers anything. */
export const INBOX_SHORTCUTS: { keys: string; label: string }[] = [
  { keys: "j / k / ↑ / ↓", label: "Move through the list" },
  { keys: "o", label: "Open the item's session" },
  { keys: "⌘↵", label: "Allow, or send the answer (with the card focused)" },
  { keys: "1–9", label: "Choose that option (with the card focused)" },
];

const KIND_ICON: Record<InboxKind, IconName> = { question: "help", permission: "shield", decision: "fork", learning: "book", notice: "bell", digest: "award" };

export function InboxView({ focus }: { focus?: string }) {
  const app = useApp();
  const [lane, setLane] = useState<Lane>("open");
  const closed = useQuery(async () => (lane === "closed" ? [...(await api.inboxList("answered")), ...(await api.inboxList("dismissed"))].filter(blocksSession).sort((a, b) => (b.answered_at ?? "").localeCompare(a.answered_at ?? "")) : []), [lane]);

  return (
    <div className="inbox">
      <header className="page-head inbox-head">
        <h1 className="page-title">Inbox</h1>
        <Segmented
          label="Lane"
          value={lane}
          onChange={setLane}
          options={[
            { value: "open", label: "Needs you" },
            { value: "closed", label: "Answered" },
          ]}
        />
      </header>
      {lane === "open" && <ItemLane items={app.openInbox} empty="Nothing needs you" focus={focus} />}
      {lane === "closed" && (closed.error ? <QueryError error={closed.error} retry={closed.reload} /> : <ItemLane items={closed.data ?? []} empty="Nothing answered yet" />)}
    </div>
  );
}

function ItemLane({ items, empty, focus }: { items: InboxItem[]; empty: string; focus?: string }) {
  const app = useApp();
  const [selected, setSelected] = useListNav(items.length);
  const listRef = useRef<HTMLUListElement>(null);
  useEffect(() => {
    listRef.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [selected]);
  // A link into the inbox names its item; that one is shown, not the oldest.
  useEffect(() => {
    const at = focus ? items.findIndex((i) => i.id === focus) : -1;
    if (at >= 0) setSelected(at);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focus, items.length]);
  const item = items[selected];
  const session = app.sessions.find((s) => s.id === item?.session_id);
  useKeys({ o: session ? () => app.go(sessionRoute(session)) : undefined });
  if (!item) return <Empty>{empty}</Empty>;
  return (
    <div className="split inbox-body">
      <ul className="list inbox-list" role="listbox" aria-label="Inbox items" ref={listRef}>
        {items.map((i, n) => {
          const from = app.sessions.find((s) => s.id === i.session_id);
          return (
            <li key={i.id} role="option" aria-selected={n === selected} className="row" onClick={() => setSelected(n)}>
              <span className="row-icon">
                <Icon name={KIND_ICON[i.kind]} />
              </span>
              <span className="row-main">
                <span className="row-title">{i.title}</span>
                {from && <span className="row-meta">{sessionTitle(from, app.prompts)}</span>}
              </span>
              <span className="row-end">{ago(i.created_at)}</span>
            </li>
          );
        })}
      </ul>
      <div className="inbox-detail">{item.state === "open" ? <AnswerCard key={item.id} item={item} variant="page" /> : <Closed item={item} />}</div>
    </div>
  );
}

/** One line for a closed item: what it was answered with, in whichever shape its kind uses. */
function answerText(answer: InboxAnswer): string {
  if ("type" in answer) return answer.type === "answers" ? Object.values(answer.answers).flat().join(", ") : answer.type === "allow" ? (answer.always ? "Always allowed" : "Allowed") : "Denied";
  if ("choice" in answer) return answer.choice;
  return "Answered";
}

function Closed({ item }: { item: InboxItem }) {
  return (
    <article className="ask ask-page">
      <h3 className="ask-title">{item.title}</h3>
      <p className="ask-quiet">
        {item.answer ? answerText(item.answer) : item.state === "answered" ? "Answered" : "Cancelled"}
        {item.answered_at && ` · ${ago(item.answered_at)}`}
      </p>
    </article>
  );
}
