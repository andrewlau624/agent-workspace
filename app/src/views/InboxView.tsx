import { useEffect, useMemo, useRef, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Markdown } from "../components/Markdown";
import { Button, Empty, Icon, Segmented, type IconName } from "../components/ui";
import { useAction, useKeys, useListNav, useQuery } from "../lib/hooks";
import { baseName, KIND_LABEL, relTime, sessionTitle } from "../lib/model";
import "../styles/inbox.css";
import type { InboxAnswer, InboxItem, InboxKind, LearnOp, LearnProposal, LearningAnswer, Question, StructuralKind } from "../types";

type Lane = "open" | "learnings" | "closed";

/** Every key the inbox answers to. Nothing on screen names them: the command palette lists these. */
export const INBOX_SHORTCUTS: { keys: string; label: string }[] = [
  { keys: "j / k / ↑ / ↓", label: "Move through the list" },
  { keys: "l", label: "Next lane: Needs you, Learnings, Closed" },
  { keys: "a", label: "Allow a permission, approve a digest or a learning" },
  { keys: "d", label: "Deny a permission" },
  { keys: "1–9", label: "Pick that option of a decision or a single-choice question" },
  { keys: "r", label: "Write your own answer" },
  { keys: "e", label: "Dismiss the item; in Learnings, reword the rule" },
  { keys: "x", label: "Reject a learning" },
  { keys: "o", label: "Open the item's session" },
];

const KIND_ICON: Record<InboxKind, IconName> = { question: "help", permission: "shield", decision: "fork", learning: "book", notice: "bell", digest: "award" };
const OP_LABEL: Record<LearnOp, string> = { add: "Add rule", edit: "Edit rule", merge: "Merge", delete: "Delete rule" };

const STRUCTURAL_LABEL: Record<StructuralKind, string> = { rewrite_skill: "Rewrite skill", merge_skills: "Merge skills", split_skill: "Split skill", retire_skill: "Retire skill", new_skill: "New skill", rule_to_hook: "Rule to hook" };

/**
 * A learning in the lane. The pending learn proposal is the source: it also holds the error of an
 * approval that could not be applied. Its Learning inbox item mirrors it (payload.proposal_id, same
 * keys), so an open item is only listed by itself when its proposal row is not in the list.
 */
interface Learning extends Pick<LearnProposal, "tier" | "op" | "structural" | "target_path" | "diff" | "quote" | "rule" | "rationale" | "evidence" | "eval" | "error" | "created_at"> {
  /** The proposal id. */
  id: string;
  /** The open inbox item that mirrors it: the decision is written there. Null once that item is closed. */
  inboxId: string | null;
  title: string;
  /** The proposed line without its bullet, when the proposal is one line that may be reworded at approval. */
  editable: string | null;
}

function toLearnings(proposals: LearnProposal[], openInbox: InboxItem[]): Learning[] {
  const items = openInbox.filter((i) => i.kind === "learning");
  const fromLearn = proposals.map<Learning>((p) => ({
    ...p,
    inboxId: items.find((i) => i.id === p.inbox_item_id || i.payload.proposal_id === p.id)?.id ?? null,
    title: p.rule?.rule ?? p.rationale ?? p.quote,
    editable: !p.structural && p.delta.new.length === 1 ? (p.delta.new[0] ?? "").replace(/^- /, "") : null,
  }));
  const listed = new Set(proposals.flatMap((p) => [p.id, p.inbox_item_id]));
  const fromInbox = items
    .filter((i) => !listed.has(i.id) && !(i.payload.proposal_id && listed.has(i.payload.proposal_id)))
    .map<Learning>(({ id, title, payload: l, created_at }) => ({
      id: l.proposal_id ?? id, inboxId: id, title: l.rule?.rule ?? l.rationale ?? title, editable: null, tier: l.tier ?? "delta", op: l.op ?? "add", structural: l.structural ?? null,
      target_path: l.target_path ?? "", diff: l.diff ?? "", quote: l.quote ?? "", rule: l.rule ?? null, rationale: l.rationale ?? null, evidence: l.evidence ?? [], eval: l.eval ?? null, error: null, created_at,
    }));
  return [...fromLearn, ...fromInbox].sort((a, b) => a.created_at.localeCompare(b.created_at));
}

export function InboxView() {
  const app = useApp();
  const [lane, setLane] = useState<Lane>("open");
  // Things an agent is blocked on come first; notices and digests can wait. Oldest first inside each.
  const open = useMemo(() => {
    const blocking = (i: InboxItem) => (i.kind === "notice" || i.kind === "digest" ? 1 : 0);
    return app.openInbox.filter((i) => i.kind !== "learning").sort((a, b) => blocking(a) - blocking(b) || a.created_at.localeCompare(b.created_at));
  }, [app.openInbox]);
  const learnings = useMemo(() => toLearnings(app.proposals, app.openInbox), [app.proposals, app.openInbox]);
  const closed = useQuery(async () => (lane === "closed" ? [...(await api.inboxList("answered")), ...(await api.inboxList("dismissed"))].sort((a, b) => (b.answered_at ?? "").localeCompare(a.answered_at ?? "")) : []), [lane]);

  useKeys({ l: () => setLane(lane === "open" ? "learnings" : lane === "learnings" ? "closed" : "open") });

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
            { value: "learnings", label: "Learnings" },
            { value: "closed", label: "Closed" },
          ]}
        />
      </header>
      {lane === "open" && <ItemLane items={open} empty="Nothing needs you" />}
      {lane === "learnings" && <LearningLane items={learnings} />}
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

const blocks = (i: InboxItem) => i.state === "open" && i.kind !== "notice" && i.kind !== "digest";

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
              <span className={`row-icon ${blocks(i) ? "tone-accent" : ""}`}>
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
  if ("decision" in answer) return answer.decision;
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
    if (item.kind === "digest") keys.a = () => answer({ approve: "all" });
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
            {item.kind === "digest" && (
              <Button variant="primary" busy={busy} onClick={() => answer({ approve: "all" })}>
                Approve all
              </Button>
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

function LearningLane({ items }: { items: Learning[] }) {
  const [selected, setSelected] = useListNav(items.length);
  const listRef = useScrollSelected(selected);
  const item = items[selected];
  if (!item) return <Empty>No learnings</Empty>;
  return (
    <div className="split inbox-body">
      <ul className="list inbox-list" role="listbox" aria-label="Learning proposals" ref={listRef}>
        {items.map((l, n) => (
          <li key={l.id} role="option" aria-selected={n === selected} className="row" onClick={() => setSelected(n)}>
            <span className={`row-icon ${l.error ? "tone-danger" : ""}`} title={l.error ? "Not applied" : undefined}>
              <Icon name={l.error ? "alert" : "book"} />
            </span>
            <span className="row-main">
              <span className="row-title">{l.title}</span>
              <span className="row-meta">
                {l.structural ? STRUCTURAL_LABEL[l.structural] : OP_LABEL[l.op]}
                {l.target_path && ` · ${baseName(l.target_path)}`}
              </span>
            </span>
            <span className="row-end">{relTime(l.created_at).replace(" ago", "")}</span>
          </li>
        ))}
      </ul>
      <div className="inbox-detail">
        <LearningDetail key={item.id} item={item} />
      </div>
    </div>
  );
}

/** A unified diff from learn (`--- a/…`, `+++ b/…`, `@@` hunks). The file header is dropped: the path is the block's heading. */
function Diff({ text }: { text: string }) {
  const lines = text.replace(/\n$/, "").split("\n");
  const hunk = lines.findIndex((l) => l.startsWith("@@"));
  const body = lines.filter((l, n) => !(n < hunk && (l.startsWith("--- ") || l.startsWith("+++ "))));
  return (
    <div className="code diff" role="group" aria-label="Proposed change">
      {body.map((line, n) => {
        const sign = line[0] === "+" ? "add" : line[0] === "-" ? "del" : "ctx";
        return (
          <div key={n} className={`diff-line diff-${sign}`}>
            <span className="diff-sign" aria-label={sign === "add" ? "added" : sign === "del" ? "removed" : undefined}>
              {sign === "add" ? "+" : sign === "del" ? "−" : " "}
            </span>
            <span className="diff-text">{(line.startsWith("@@") ? line : line.slice(1)) || " "}</span>
          </div>
        );
      })}
    </div>
  );
}

function LearningDetail({ item }: { item: Learning }) {
  const app = useApp();
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(item.editable ?? "");
  const [run, busy] = useAction(app.fail);
  const quoteSession = app.sessions.find((s) => s.id === item.evidence[0]?.session_id);

  // The decision goes to the mirrored inbox item (the app then applies it, as `cockpit learn apply-answered`).
  // Once that item is closed (an approval that failed to apply), the proposal is decided directly.
  const decide = (answer: LearningAnswer) =>
    run(() => (item.inboxId ? api.inboxAnswer(item.inboxId, answer) : answer.decision === "approve" ? api.learnApprove(item.id, answer.text) : api.learnReject(item.id)));
  const approve = (text?: string) => decide(text ? { decision: "approve", text } : { decision: "approve" });
  const reject = () => decide({ decision: "reject" });
  const edit = item.editable !== null ? () => setEditing(true) : undefined;
  const evalTone = item.eval?.status === "passed" ? "tone-ok" : item.eval?.status === "failed" ? "tone-danger" : "";
  useKeys({ a: busy || editing ? undefined : () => approve(), x: busy || editing ? undefined : reject, e: editing ? undefined : edit });

  return (
    <article className="detail">
      <h2 className="detail-title">{item.title}</h2>
      <p className="detail-meta">
        <span>{item.structural ? STRUCTURAL_LABEL[item.structural] : OP_LABEL[item.op]}</span>
        {item.rule && <span>{item.rule.scope === "global" ? "All projects" : "This project"}</span>}
        {item.eval && <span className={evalTone}>Eval {item.eval.status.replace("_", " ")}</span>}
      </p>

      {item.quote && (
        <figure className="quote">
          <blockquote>{item.quote}</blockquote>
          {quoteSession && (
            <figcaption>
              <button type="button" className="link" onClick={() => app.go({ view: "session", id: quoteSession.id })}>
                {sessionTitle(quoteSession, app.prompts)}
              </button>
            </figcaption>
          )}
        </figure>
      )}
      {item.rule?.why && <p className="detail-note">{item.rule.why}</p>}
      {item.rule?.example && <p className="detail-note">{item.rule.example}</p>}
      {item.rule && item.rationale && <p className="detail-note">{item.rationale}</p>}
      {item.eval && (item.eval.validation || item.eval.note) && <p className="detail-note">{[item.eval.validation, item.eval.note].filter(Boolean).join(" · ")}</p>}
      {item.error && <p className="inline-error">{item.error}</p>}

      <div className="code-block">
        {item.target_path && (
          <div className="code-head" title={item.target_path}>
            {baseName(item.target_path)}
          </div>
        )}
        {editing ? <textarea className="input diff-edit" aria-label="Rule text" data-autofocus autoFocus value={draft} onChange={(e) => setDraft(e.target.value)} rows={3} /> : <Diff text={item.diff} />}
      </div>

      <div className="answer-row">
        {editing ? (
          <>
            <Button variant="primary" busy={busy} disabled={!draft.trim()} onClick={() => approve(draft.trim())}>
              Approve
            </Button>
            <Button variant="ghost" onClick={() => (setEditing(false), setDraft(item.editable ?? ""))}>
              Cancel
            </Button>
          </>
        ) : (
          <>
            <Button variant="primary" busy={busy} onClick={() => approve()}>
              Approve
            </Button>
            {edit && <Button onClick={edit}>Reword</Button>}
            <Button variant="danger" busy={busy} onClick={reject}>
              Reject
            </Button>
          </>
        )}
      </div>
    </article>
  );
}
