import { useEffect, useMemo, useRef, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Markdown } from "../components/Markdown";
import { Button, Empty, Icon, Segmented, type IconName } from "../components/ui";
import { useAction, useKeys, useListNav, useQuery } from "../lib/hooks";
import { KIND_LABEL, relTime, sessionTitle } from "../lib/model";
import "../styles/inbox.css";
import type { InboxAnswer, InboxItem, InboxKind, Question } from "../types";

type Lane = "open" | "closed";

/** Every key the inbox answers to. Nothing on screen names them: the command palette lists these. */
export const INBOX_SHORTCUTS: { keys: string; label: string }[] = [
  { keys: "j / k / ↑ / ↓", label: "Move through the list" },
  { keys: "l", label: "Next lane: Needs you, Closed" },
  { keys: "a", label: "Allow a permission" },
  { keys: "d", label: "Deny a permission" },
  { keys: "1–9", label: "Pick that option of a decision or a single-choice question" },
  { keys: "r", label: "Write your own answer" },
  { keys: "e", label: "Dismiss the item" },
  { keys: "o", label: "Open the item's session" },
];

const KIND_ICON: Record<InboxKind, IconName> = { question: "help", permission: "shield", decision: "fork", learning: "book", notice: "bell", digest: "award" };

export function InboxView() {
  const app = useApp();
  const [lane, setLane] = useState<Lane>("open");
  // Only what a running session is blocked on. Oldest first, so the longest-waiting item is on top.
  const open = useMemo(() => app.openInbox.filter(blocksSession).sort((a, b) => a.created_at.localeCompare(b.created_at)), [app.openInbox]);
  const closed = useQuery(async () => (lane === "closed" ? [...(await api.inboxList("answered")), ...(await api.inboxList("dismissed"))].filter(blocksSession).sort((a, b) => (b.answered_at ?? "").localeCompare(a.answered_at ?? "")) : []), [lane]);

  useKeys({ l: () => setLane(lane === "open" ? "closed" : "open") });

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
            { value: "closed", label: "Closed" },
          ]}
        />
      </header>
      {lane === "open" && <ItemLane items={open} empty="Nothing needs you" />}
      {lane === "closed" && <ItemLane items={closed.data ?? []} empty="Nothing closed" />}
    </div>
  );
}

/** A Bash-style `{ command }` input reads as the command; anything else as JSON. */
function toolInputText(input: unknown): string {
  if (typeof input === "string") return input;
  const keys = input && typeof input === "object" ? Object.keys(input) : [];
  const command = (input as { command?: unknown } | null)?.command;
  return keys.length === 1 && typeof command === "string" ? command : JSON.stringify(input, null, 2);
}

function useScrollSelected(selected: number) {
  const ref = useRef<HTMLUListElement>(null);
  useEffect(() => {
    ref.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [selected]);
  return ref;
}

/**
 * True for an item a running agent session is blocked on: a permission, a question, a decision, or the
 * harness's notice that a session is waiting for input (it carries `notification_type`). The inbox lists
 * only these, the sidebar badge counts the open ones, and only these get a macOS banner
 * (`cockpit_ops::notify`, same rule). Anything else in the table is never shown here.
 */
export const blocksSession = (i: InboxItem): boolean =>
  i.kind === "permission" || i.kind === "question" || i.kind === "decision" || (i.kind === "notice" && i.session_id !== null && typeof i.payload.notification_type === "string");

function ItemLane({ items, empty }: { items: InboxItem[]; empty: string }) {
  const app = useApp();
  const [selected, setSelected] = useListNav(items.length);
  const listRef = useScrollSelected(selected);
  const item = items[selected];
  if (!item) return <Empty>{empty}</Empty>;
  return (
    <div className="split inbox-body">
      <ul className="list inbox-list" role="listbox" aria-label="Inbox items" ref={listRef}>
        {items.map((i, n) => {
          const session = app.sessions.find((s) => s.id === i.session_id);
          return (
            <li key={i.id} role="option" aria-selected={n === selected} className="row" onClick={() => setSelected(n)}>
              <span className={`row-icon ${i.state === "open" ? "tone-accent" : ""}`}>
                <Icon name={KIND_ICON[i.kind]} />
              </span>
              <span className="row-main">
                <span className="row-title">{i.title}</span>
                <span className="row-meta">
                  {KIND_LABEL[i.kind]}
                  {session && ` · ${sessionTitle(session, app.prompts)}`}
                </span>
              </span>
              <span className="row-end">{relTime(i.created_at).replace(" ago", "")}</span>
            </li>
          );
        })}
      </ul>
      <div className="inbox-detail">
        <ItemDetail key={item.id} item={item} />
      </div>
    </div>
  );
}

/** One line for a closed item: what it was answered with, in whichever shape its kind uses. */
function answerText(answer: InboxAnswer): string {
  if ("type" in answer) return answer.type === "answers" ? Object.values(answer.answers).flat().join(", ") : answer.type === "allow" && answer.always ? "always allow" : answer.type;
  if ("choice" in answer) return answer.choice;
  return JSON.stringify(answer);
}

/** The agent's questions (Claude's AskUserQuestion, an OpenCode form). One single-choice question is answered by one key. */
function QuestionForm({ questions, busy, onAnswer }: { questions: Question[]; busy: boolean; onAnswer: (answers: Record<string, string | string[]>) => void }) {
  const [picked, setPicked] = useState<Record<string, string | string[]>>({});
  const [text, setText] = useState<Record<string, string>>({});
  const first = useRef<HTMLInputElement>(null);
  const quick = questions.length === 1 && !questions[0]!.multi_select;
  const value = (q: Question) => text[q.key]?.trim() || picked[q.key];
  const complete = questions.every((q) => !q.required || (Array.isArray(value(q)) ? (value(q) as string[]).length > 0 : Boolean(value(q))));
  const submit = () => complete && onAnswer(Object.fromEntries(questions.flatMap((q) => (value(q) ? [[q.key, value(q)!]] : []))));
  const pick = (q: Question, label: string) => {
    if (quick) return onAnswer({ [q.key]: label });
    const now = picked[q.key];
    setPicked({ ...picked, [q.key]: q.multi_select ? (Array.isArray(now) && now.includes(label) ? now.filter((l) => l !== label) : [...(Array.isArray(now) ? now : []), label]) : label });
  };

  const keys: Record<string, (() => void) | undefined> = { r: () => first.current?.focus() };
  if (quick && !busy) questions[0]!.options.slice(0, 9).forEach((o, n) => (keys[String(n + 1)] = () => pick(questions[0]!, o.label)));
  useKeys(keys);

  return (
    <form
      className="answers"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
    >
      {questions.map((q, qn) => {
        const chosen = picked[q.key];
        return (
          <div key={q.key} className="options" role="group" aria-label={q.question}>
            {questions.length > 1 && <p className="detail-note">{q.question}</p>}
            {q.options.map((o) => (
              <button key={o.label} type="button" className="option" aria-pressed={Array.isArray(chosen) ? chosen.includes(o.label) : chosen === o.label} disabled={busy} onClick={() => pick(q, o.label)}>
                {o.label}
                {o.description && <span className="option-note"> · {o.description}</span>}
              </button>
            ))}
            {(q.allow_custom || q.options.length === 0) && (
              <input ref={qn === 0 ? first : undefined} className="input" placeholder={q.options.length ? "Something else" : "Answer"} aria-label={`Free-text answer: ${q.question}`} value={text[q.key] ?? ""} onChange={(e) => setText({ ...text, [q.key]: e.target.value })} onKeyDown={(e) => e.key === "Escape" && e.currentTarget.blur()} />
            )}
          </div>
        );
      })}
      <div className="answer-row">
        <Button variant="primary" type="submit" busy={busy} disabled={!complete}>
          Send
        </Button>
      </div>
    </form>
  );
}

function ItemDetail({ item }: { item: InboxItem }) {
  const app = useApp();
  const [text, setText] = useState("");
  const [run, busy] = useAction(app.fail);
  const input = useRef<HTMLInputElement>(null);
  const isOpen = item.state === "open";
  const session = app.sessions.find((s) => s.id === item.session_id);
  const options = item.kind === "decision" ? (item.payload.options ?? []).slice(0, 9) : [];
  const questions = item.kind === "question" ? (item.payload.questions ?? []) : [];
  // A terminal session without a waiting hook cannot receive the answer: the item is a pointer to that terminal.
  const answerable = item.payload.answerable !== false;

  const answer = (a: InboxAnswer) => run(() => api.inboxAnswer(item.id, a));
  const dismiss = () => run(() => api.inboxDismiss(item.id));

  const keys: Record<string, (() => void) | undefined> = {};
  if (isOpen && !busy) {
    options.forEach((o, n) => (keys[String(n + 1)] = () => answer({ choice: o })));
    if (item.kind === "permission" && answerable) Object.assign(keys, { a: () => answer({ type: "allow" }), d: () => answer({ type: "deny" }) });
    if (item.kind === "decision") keys.r = () => input.current?.focus();
    keys.e = dismiss;
    if (session) keys.o = () => app.go({ view: "session", id: session.id });
  }
  useKeys(keys);

  return (
    <article className="detail">
      <h2 className="detail-title">{item.title}</h2>
      <p className="detail-meta">
        {session && (
          <button type="button" className="link" onClick={() => app.go({ view: "session", id: session.id })}>
            {sessionTitle(session, app.prompts)}
          </button>
        )}
        <span>{relTime(item.created_at)}</span>
      </p>
      {item.body && <Markdown source={item.body} />}

      {item.kind === "permission" && item.payload.tool_name && (
        <div className="code-block">
          <div className="code-head">{item.payload.tool_name}</div>
          <pre className="code">{toolInputText(item.payload.input)}</pre>
        </div>
      )}

      {isOpen ? (
        <>
          {questions.length > 0 && answerable && <QuestionForm questions={questions} busy={busy} onAnswer={(answers) => answer({ type: "answers", answers })} />}
          {options.length > 0 && (
            <div className="options">
              {options.map((o) => (
                <button key={o} type="button" className="option" disabled={busy} onClick={() => answer({ choice: o })}>
                  {o}
                </button>
              ))}
            </div>
          )}
          {item.kind === "decision" && (
            <form
              className="reply"
              onSubmit={(e) => {
                e.preventDefault();
                if (text.trim()) void answer({ choice: text.trim() });
              }}
            >
              <input ref={input} className="input" placeholder="Something else" aria-label="Free-text answer" value={text} onChange={(e) => setText(e.target.value)} onKeyDown={(e) => e.key === "Escape" && e.currentTarget.blur()} />
              <Button variant="primary" icon="arrow-up" type="submit" busy={busy} disabled={!text.trim()} aria-label="Send" title="Send" />
            </form>
          )}
          {!answerable && <p className="detail-note">Answer it in its terminal.</p>}
          <div className="answer-row">
            {item.kind === "permission" && answerable && (
              <>
                <Button variant="primary" busy={busy} onClick={() => answer({ type: "allow" })}>
                  Allow
                </Button>
                {item.payload.can_always_allow && (
                  <Button busy={busy} onClick={() => answer({ type: "allow", always: true })}>
                    Always allow
                  </Button>
                )}
                <Button variant="danger" busy={busy} onClick={() => answer({ type: "deny" })}>
                  Deny
                </Button>
              </>
            )}
            <Button variant="ghost" busy={busy} onClick={dismiss}>
              Dismiss
            </Button>
          </div>
        </>
      ) : (
        <p className="detail-note answered">
          <Icon name={item.state === "answered" ? "check-circle" : "eye-off"} size={14} />
          {item.answer ? answerText(item.answer) : item.state === "answered" ? "Answered" : "Dismissed"}
          <span>{relTime(item.answered_at)}</span>
        </p>
      )}
    </article>
  );
}
