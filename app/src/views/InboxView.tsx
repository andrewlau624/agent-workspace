import { useEffect, useMemo, useRef, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Markdown } from "../components/Markdown";
import { Button, Chip, Empty, Icon, Kbd, Segmented, ViewHead, type IconName } from "../components/ui";
import { useAction, useKeys, useListNav, useQuery } from "../lib/hooks";
import { baseName, KIND_LABEL, relTime, sessionTitle } from "../lib/model";
import type { InboxAnswer, InboxItem, InboxKind, LearnOp, LearnProposal, LearningAnswer, Question, StructuralKind } from "../types";

type Lane = "open" | "learnings" | "closed";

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
    <div className="view view-fill">
      <ViewHead
        title="Inbox"
        meta={
          <span>
            {open.length} waiting for you · {learnings.length} learnings to review
          </span>
        }
        actions={
          <Segmented
            label="Lane"
            value={lane}
            onChange={setLane}
            options={[
              { value: "open", label: `Needs you ${open.length}` },
              { value: "learnings", label: `Learnings ${learnings.length}` },
              { value: "closed", label: "Closed" },
            ]}
          />
        }
      />
      {lane === "open" && <ItemLane items={open} />}
      {lane === "learnings" && <LearningLane items={learnings} />}
      {lane === "closed" && <ItemLane items={closed.data ?? []} readOnly />}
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

function ItemLane({ items, readOnly }: { items: InboxItem[]; readOnly?: boolean }) {
  const app = useApp();
  const [selected, setSelected] = useListNav(items.length);
  const listRef = useScrollSelected(selected);
  const item = items[selected];
  return (
    <div className="split">
      <div className="panel split-list">
        {items.length === 0 ? (
          <Empty title={readOnly ? "Nothing closed yet" : "Nothing needs you"} hint={readOnly ? undefined : "Questions, permission requests and decisions from your agents land here."} />
        ) : (
          <ul className="rows" role="listbox" aria-label="Inbox items" ref={listRef}>
            {items.map((i, n) => {
              const session = app.sessions.find((s) => s.id === i.session_id);
              return (
                <li key={i.id} role="option" aria-selected={n === selected} className="row" onClick={() => setSelected(n)}>
                  <span className={`row-icon ${i.state === "open" && i.kind !== "notice" && i.kind !== "digest" ? "tone-attn" : ""}`}>
                    <Icon name={KIND_ICON[i.kind]} />
                  </span>
                  <span className="row-text">
                    <span className="row-title">{i.title}</span>
                    <span className="row-sub">
                      {KIND_LABEL[i.kind]}
                      {session && ` · ${sessionTitle(session)}`}
                    </span>
                  </span>
                  <span className="row-time">{relTime(i.created_at).replace(" ago", "")}</span>
                </li>
              );
            })}
          </ul>
        )}
      </div>
      <div className="panel split-detail">{item ? <ItemDetail key={item.id} item={item} /> : <Empty title="Select an item" />}</div>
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
            {questions.length > 1 && <p className="detail-why">{q.question}</p>}
            {q.options.map((o, n) => (
              <button key={o.label} type="button" className="option" aria-pressed={Array.isArray(chosen) ? chosen.includes(o.label) : chosen === o.label} disabled={busy} onClick={() => pick(q, o.label)}>
                {quick && n < 9 && <Kbd>{n + 1}</Kbd>}
                <span>
                  {o.label}
                  {o.description && <span className="row-sub"> · {o.description}</span>}
                </span>
              </button>
            ))}
            {(q.allow_custom || q.options.length === 0) && (
              <div className="reply">
                <input ref={qn === 0 ? first : undefined} className="input" placeholder={q.options.length ? "Or answer in your own words" : "Your answer"} aria-label={`Free-text answer: ${q.question}`} value={text[q.key] ?? ""} onChange={(e) => setText({ ...text, [q.key]: e.target.value })} onKeyDown={(e) => e.key === "Escape" && e.currentTarget.blur()} />
                {qn === 0 && <Kbd>r</Kbd>}
              </div>
            )}
          </div>
        );
      })}
      <div className="answer-row">
        <Button variant="primary" icon="send" type="submit" busy={busy} disabled={!complete}>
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
      <header className="detail-head">
        <Chip tone={isOpen && item.kind !== "notice" && item.kind !== "digest" ? "attn" : "neutral"} icon={KIND_ICON[item.kind]}>
          {KIND_LABEL[item.kind]}
        </Chip>
        <span className="detail-age">asked {relTime(item.created_at)}</span>
        {session && (
          <a className="link" href={`#/session/${encodeURIComponent(session.id)}`}>
            {sessionTitle(session)} <Kbd>o</Kbd>
          </a>
        )}
      </header>
      <h2 className="detail-title">{item.title}</h2>
      {item.body && <Markdown source={item.body} />}

      {item.kind === "permission" && item.payload.tool_name && (
        <div className="code-block">
          <div className="code-head">{item.payload.tool_name}</div>
          <pre>{toolInputText(item.payload.input)}</pre>
        </div>
      )}

      {isOpen ? (
        <div className="answers">
          {questions.length > 0 && answerable && <QuestionForm questions={questions} busy={busy} onAnswer={(answers) => answer({ type: "answers", answers })} />}
          {options.length > 0 && (
            <div className="options">
              {options.map((o, n) => (
                <button key={o} type="button" className="option" disabled={busy} onClick={() => answer({ choice: o })}>
                  <Kbd>{n + 1}</Kbd>
                  <span>{o}</span>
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
              <input ref={input} className="input" placeholder="Or answer in your own words" aria-label="Free-text answer" value={text} onChange={(e) => setText(e.target.value)} onKeyDown={(e) => e.key === "Escape" && e.currentTarget.blur()} />
              <Kbd>r</Kbd>
              <Button variant="primary" icon="send" type="submit" busy={busy} disabled={!text.trim()}>
                Send
              </Button>
            </form>
          )}
          {!answerable && <p className="field-hint">This session runs in your own terminal and is not waiting on the app: answer it there.</p>}
          <div className="answer-row">
            {item.kind === "permission" && answerable && (
              <>
                <Button variant="primary" icon="check" kbd="a" busy={busy} onClick={() => answer({ type: "allow" })}>
                  Allow
                </Button>
                {item.payload.can_always_allow && (
                  <Button icon="check" busy={busy} onClick={() => answer({ type: "allow", always: true })}>
                    Always allow
                  </Button>
                )}
                <Button variant="danger" icon="x" kbd="d" busy={busy} onClick={() => answer({ type: "deny" })}>
                  Deny
                </Button>
              </>
            )}
            {item.kind === "digest" && (
              <Button variant="primary" icon="check" kbd="a" busy={busy} onClick={() => answer({ approve: "all" })}>
                Approve all
              </Button>
            )}
            <Button variant="ghost" kbd="e" busy={busy} onClick={dismiss}>
              Dismiss
            </Button>
          </div>
        </div>
      ) : (
        <div className="answered">
          <Icon name={item.state === "answered" ? "check-circle" : "eye-off"} size={14} />
          <span>
            {item.state === "answered" ? `Answered ${relTime(item.answered_at)}` : `Dismissed ${relTime(item.answered_at)}`}
            {item.answer && <>: <code>{answerText(item.answer)}</code></>}
          </span>
        </div>
      )}
    </article>
  );
}

function LearningLane({ items }: { items: Learning[] }) {
  const [selected, setSelected] = useListNav(items.length);
  const listRef = useScrollSelected(selected);
  const item = items[selected];
  return (
    <div className="split">
      <div className="panel split-list">
        {items.length === 0 ? (
          <Empty title="No learnings to review" hint="When you correct an agent, the proposed rule change shows up here as a diff. Nothing is written without your approval." />
        ) : (
          <ul className="rows" role="listbox" aria-label="Learning proposals" ref={listRef}>
            {items.map((l, n) => (
              <li key={l.id} role="option" aria-selected={n === selected} className="row" onClick={() => setSelected(n)}>
                <span className="row-icon">
                  <Icon name="book" />
                </span>
                <span className="row-text">
                  <span className="row-title">{l.title}</span>
                  <span className="row-sub">
                    {l.structural ? STRUCTURAL_LABEL[l.structural] : OP_LABEL[l.op]}
                    {l.target_path && ` · ${baseName(l.target_path)}`}
                    {l.error && " · failed to apply"}
                  </span>
                </span>
                <span className="row-time">{relTime(l.created_at).replace(" ago", "")}</span>
              </li>
            ))}
          </ul>
        )}
      </div>
      <div className="panel split-detail">{item ? <LearningDetail key={item.id} item={item} /> : <Empty title="Select a learning" />}</div>
    </div>
  );
}

/** A unified diff from learn (`--- a/…`, `+++ b/…`, `@@` hunks). The file header is dropped: the path is the block's heading. */
function Diff({ text }: { text: string }) {
  const lines = text.replace(/\n$/, "").split("\n");
  const hunk = lines.findIndex((l) => l.startsWith("@@"));
  const body = lines.filter((l, n) => !(n < hunk && (l.startsWith("--- ") || l.startsWith("+++ "))));
  return (
    <div className="diff" role="group" aria-label="Proposed change">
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
  const seen = item.evidence.length;
  const quoteSession = app.sessions.find((s) => s.id === item.evidence[0]?.session_id);

  // The decision goes to the mirrored inbox item (the app then applies it, as `cockpit learn apply-answered`).
  // Once that item is closed (an approval that failed to apply), the proposal is decided directly.
  const decide = (answer: LearningAnswer) =>
    run(() => (item.inboxId ? api.inboxAnswer(item.inboxId, answer) : answer.decision === "approve" ? api.learnApprove(item.id, answer.text) : api.learnReject(item.id)));
  const approve = (text?: string) => decide(text ? { decision: "approve", text } : { decision: "approve" });
  const reject = () => decide({ decision: "reject" });
  const edit = item.editable !== null ? () => setEditing(true) : undefined;
  useKeys({ a: busy || editing ? undefined : () => approve(), x: busy || editing ? undefined : reject, e: editing ? undefined : edit });

  return (
    <article className="detail">
      <header className="detail-head">
        <Chip icon="book">{item.structural ? STRUCTURAL_LABEL[item.structural] : OP_LABEL[item.op]}</Chip>
        {item.tier === "structural" && <Chip tone="accent">Structural</Chip>}
        {item.rule && <Chip>{item.rule.scope === "global" ? "All projects" : "This project"}</Chip>}
        {item.eval && <Chip tone={item.eval.status === "passed" ? "ok" : item.eval.status === "failed" ? "danger" : "neutral"}>Eval {item.eval.status.replace("_", " ")}</Chip>}
        {seen > 0 && <span className="detail-age">seen {seen === 1 ? "once" : `${seen} times`}</span>}
      </header>
      <h2 className="detail-title">{item.title}</h2>

      {item.quote && (
        <figure className="quote">
          <Icon name="quote" size={14} />
          <blockquote>{item.quote}</blockquote>
          <figcaption>
            You said this{quoteSession ? " in " : ""}
            {quoteSession && (
              <a className="link" href={`#/session/${encodeURIComponent(quoteSession.id)}`}>
                {sessionTitle(quoteSession)}
              </a>
            )}
          </figcaption>
        </figure>
      )}
      {item.rule?.why && <p className="detail-why">Why: {item.rule.why}</p>}
      {item.rule?.example && <p className="detail-why">Example: {item.rule.example}</p>}
      {item.rule && item.rationale && <p className="detail-why">{item.rationale}</p>}
      {item.eval && (item.eval.validation || item.eval.note) && <p className="detail-why">{[item.eval.validation, item.eval.note].filter(Boolean).join(" · ")}</p>}
      {item.error && <p className="inline-error">The last approval was not applied: {item.error}</p>}

      <div className="code-block">
        <div className="code-head">{item.target_path || "target not given"}</div>
        {editing ? <textarea className="diff-edit" aria-label="Rule text" data-autofocus autoFocus value={draft} onChange={(e) => setDraft(e.target.value)} rows={3} /> : <Diff text={item.diff} />}
      </div>

      <div className="answer-row">
        {editing ? (
          <>
            <Button variant="primary" icon="check" busy={busy} disabled={!draft.trim()} onClick={() => approve(draft.trim())}>
              Approve as reworded
            </Button>
            <Button variant="ghost" onClick={() => (setEditing(false), setDraft(item.editable ?? ""))}>
              Cancel edit
            </Button>
          </>
        ) : (
          <>
            <Button variant="primary" icon="check" kbd="a" busy={busy} onClick={() => approve()}>
              Approve
            </Button>
            <Button icon="edit" kbd={edit && "e"} disabled={!edit} title={edit ? undefined : "Only a one-line rule can be reworded here. Approve it, then edit the file."} onClick={edit}>
              Edit
            </Button>
            <Button variant="danger" icon="x" kbd="x" busy={busy} onClick={reject}>
              Reject
            </Button>
          </>
        )}
      </div>
    </article>
  );
}
