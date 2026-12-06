import { useEffect, useMemo, useRef, useState } from "react";
import { useApp } from "../App";
import { api } from "../api";
import { Markdown } from "../components/Markdown";
import { Button, Chip, Empty, Icon, Kbd, MockTag, Segmented, ViewHead, type IconName } from "../components/ui";
import { useAction, useKeys, useListNav, useQuery } from "../lib/hooks";
import { KIND_LABEL, relTime, sessionTitle } from "../lib/model";
import type { InboxAnswer, InboxItem, InboxKind, LearnOp, LearnProposal } from "../types";

type Lane = "open" | "learnings" | "closed";

const KIND_ICON: Record<InboxKind, IconName> = { question: "help", permission: "shield", decision: "fork", learning: "book", notice: "bell", digest: "award" };
const OP_LABEL: Record<LearnOp, string> = { add: "Add rule", edit: "Edit rule", merge: "Merge", delete: "Delete rule" };

/** A learning shown in the lane: a learn proposal, or a `learning` inbox row carrying the same fields in its payload. */
interface Learning {
  id: string;
  from: "proposal" | "inbox";
  title: string;
  op: LearnOp;
  tier: LearnProposal["tier"];
  target: string;
  why: string;
  quote: string;
  quoteSessionId: string | null;
  diff: string;
  evidence: number | null;
  created_at: string;
}

function toLearnings(proposals: LearnProposal[], inbox: InboxItem[]): Learning[] {
  const fromInbox = inbox
    .filter((i) => i.kind === "learning")
    .map<Learning>((i) => ({ id: i.id, from: "inbox", title: i.title, op: i.payload.op ?? "add", tier: "delta", target: i.payload.target ?? "", why: i.body, quote: i.payload.quote ?? "", quoteSessionId: i.session_id, diff: i.payload.diff ?? "", evidence: null, created_at: i.created_at }));
  const fromLearn = proposals.map<Learning>((p) => ({ id: p.id, from: "proposal", title: p.title, op: p.op, tier: p.tier, target: p.target, why: p.why, quote: p.quote, quoteSessionId: p.quote_session_id, diff: p.diff, evidence: p.evidence_count, created_at: p.created_at }));
  return [...fromInbox, ...fromLearn].sort((a, b) => a.created_at.localeCompare(b.created_at));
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

function ItemDetail({ item }: { item: InboxItem }) {
  const app = useApp();
  const [text, setText] = useState("");
  const [run, busy] = useAction(app.fail);
  const input = useRef<HTMLInputElement>(null);
  const isOpen = item.state === "open";
  const session = app.sessions.find((s) => s.id === item.session_id);
  const options = (item.payload.options ?? []).slice(0, 4);
  const choice = item.kind === "question" || item.kind === "decision";
  const freeText = item.kind === "question" && item.payload.allow_text !== false;

  const answer = (a: InboxAnswer) => run(() => api.inboxAnswer(item.id, a));
  const dismiss = () => run(() => api.inboxDismiss(item.id));

  const keys: Record<string, (() => void) | undefined> = {};
  if (isOpen && !busy) {
    if (choice) options.forEach((o, n) => (keys[String(n + 1)] = () => answer({ choice: o })));
    if (item.kind === "permission") Object.assign(keys, { a: () => answer({ decision: "allow" }), d: () => answer({ decision: "deny" }) });
    if (item.kind === "digest") keys.a = () => answer({ decision: "approve" });
    if (freeText) keys.r = () => input.current?.focus();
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

      {item.kind === "permission" && item.payload.tool && (
        <div className="code-block">
          <div className="code-head">{item.payload.tool}</div>
          <pre>{toolInputText(item.payload.input)}</pre>
        </div>
      )}
      {item.kind === "digest" && item.payload.markdown && <Markdown className="quoted" source={item.payload.markdown} />}

      {isOpen ? (
        <div className="answers">
          {choice && options.length > 0 && (
            <div className="options">
              {options.map((o, n) => (
                <button key={o} type="button" className="option" disabled={busy} onClick={() => answer({ choice: o })}>
                  <Kbd>{n + 1}</Kbd>
                  <span>{o}</span>
                </button>
              ))}
            </div>
          )}
          {freeText && (
            <form
              className="reply"
              onSubmit={(e) => {
                e.preventDefault();
                if (text.trim()) void answer({ text: text.trim() });
              }}
            >
              <input ref={input} className="input" placeholder="Or answer in your own words" aria-label="Free-text answer" value={text} onChange={(e) => setText(e.target.value)} onKeyDown={(e) => e.key === "Escape" && e.currentTarget.blur()} />
              <Kbd>r</Kbd>
              <Button variant="primary" icon="send" busy={busy} disabled={!text.trim()} onClick={() => answer({ text: text.trim() })}>
                Send
              </Button>
            </form>
          )}
          <div className="answer-row">
            {item.kind === "permission" && (
              <>
                <Button variant="primary" icon="check" kbd="a" busy={busy} onClick={() => answer({ decision: "allow" })}>
                  Allow
                </Button>
                <Button variant="danger" icon="x" kbd="d" busy={busy} onClick={() => answer({ decision: "deny" })}>
                  Deny
                </Button>
              </>
            )}
            {item.kind === "digest" && (
              <Button variant="primary" icon="check" kbd="a" busy={busy} onClick={() => answer({ decision: "approve" })}>
                Approve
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
            {item.answer && <>: <code>{item.answer.choice ?? item.answer.text ?? item.answer.decision ?? JSON.stringify(item.answer)}</code></>}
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
                    {OP_LABEL[l.op]}
                    {l.tier === "structural" && " · structural"}
                    {l.target && ` · ${l.target.split("/").pop()}`}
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

function Diff({ text }: { text: string }) {
  return (
    <div className="diff" role="group" aria-label="Proposed change">
      {text.split("\n").map((line, n) => {
        const sign = line[0] === "+" ? "add" : line[0] === "-" ? "del" : "ctx";
        return (
          <div key={n} className={`diff-line diff-${sign}`}>
            <span className="diff-sign" aria-label={sign === "add" ? "added" : sign === "del" ? "removed" : undefined}>
              {sign === "add" ? "+" : sign === "del" ? "−" : " "}
            </span>
            <span className="diff-text">{line.slice(1) || " "}</span>
          </div>
        );
      })}
    </div>
  );
}

function LearningDetail({ item }: { item: Learning }) {
  const app = useApp();
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(item.diff);
  const [run, busy] = useAction(app.fail);
  const quoteSession = app.sessions.find((s) => s.id === item.quoteSessionId);

  const approve = (edited?: string) => run(() => (item.from === "proposal" ? api.learnApprove(item.id, edited) : api.inboxAnswer(item.id, { decision: "approve", edited })));
  const reject = () => run(() => (item.from === "proposal" ? api.learnReject(item.id) : api.inboxAnswer(item.id, { decision: "reject" })));
  useKeys({ a: busy || editing ? undefined : () => approve(), x: busy || editing ? undefined : reject, e: editing ? undefined : () => setEditing(true) });

  return (
    <article className="detail">
      <header className="detail-head">
        <Chip icon="book">{OP_LABEL[item.op]}</Chip>
        {item.tier === "structural" && <Chip tone="accent">Structural</Chip>}
        {item.evidence !== null && <span className="detail-age">seen in {item.evidence} {item.evidence === 1 ? "session" : "sessions"}</span>}
        <MockTag of={item.from === "proposal" ? "learnProposals" : "inboxList"} />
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
      {item.why && <p className="detail-why">{item.why}</p>}

      <div className="code-block">
        <div className="code-head">{item.target || "target not given"}</div>
        {editing ? <textarea className="diff-edit" aria-label="Edit the proposed change" data-autofocus value={draft} onChange={(e) => setDraft(e.target.value)} rows={Math.min(16, draft.split("\n").length + 1)} spellCheck={false} /> : <Diff text={item.diff} />}
      </div>

      <div className="answer-row">
        {editing ? (
          <>
            <Button variant="primary" icon="check" busy={busy} disabled={!draft.trim()} onClick={() => approve(draft)}>
              Approve edited
            </Button>
            <Button variant="ghost" onClick={() => (setEditing(false), setDraft(item.diff))}>
              Cancel edit
            </Button>
          </>
        ) : (
          <>
            <Button variant="primary" icon="check" kbd="a" busy={busy} onClick={() => approve()}>
              Approve
            </Button>
            <Button icon="edit" kbd="e" onClick={() => setEditing(true)}>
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
