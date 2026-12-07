import { useVirtualizer } from "@tanstack/react-virtual";
import { memo, useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { AnswerCard } from "../../components/AnswerCard";
import { Markdown } from "../../components/Markdown";
import { Icon, IconButton } from "../../components/ui";
import { humanError, sidecarNotReady } from "../../lib/errors";
import { HARNESS_LABEL } from "../../lib/model";
import type { Message, MessageRole, Session } from "../../types";
import { Composer, useDraft } from "./Composer";

/** What one line of the transcript shows. */
type Row =
  | { key: string; kind: "text"; role: MessageRole; text: string; pending?: boolean }
  | { key: string; kind: "tool"; name: string; summary: string; output: string | null; failed: boolean }
  | { key: string; kind: "working" }
  | { key: string; kind: "failed" };

/** A tool call the user thinks of by another name: a skill being used reads as "Skill", not as a tool. */
const toolName = (name: string) => (name === "Skill" ? "Skill" : name === "Task" || name === "Agent" ? "Agent" : name);
/** Context a hook or the harness put into the turn arrives as a tagged block; it is one quiet row, not a wall of text. */
const SETTING = /^\/(model|effort|fast|permissions)$/;
const INJECTED = /^<(system-reminder|[a-z-]*hook[a-z-]*|command-[a-z-]+|local-command-[a-z-]+)>/i;

/** Messages carry blocks; a tool result arrives in a later message than its call and is shown inside the call's row. */
function toRows(messages: Message[], working: boolean, failed: boolean, pending: string | null): Row[] {
  const rows: Row[] = [];
  const calls = new Map<string, Extract<Row, { kind: "tool" }>>();
  messages.forEach((m, i) => {
    m.blocks.forEach((b, j) => {
      const key = `${m.id ?? `n${i}`}:${j}`;
      if (b.type === "text") {
        // A slash command the user (or "Start") sent reads as what was typed.
        const command = m.role === "user" ? b.text.match(/<command-name>([^<]+)<\/command-name>\s*(?:<command-args>([\s\S]*?)<\/command-args>)?/) : null;
        if (command) {
          const [name, args] = [command[1]!.trim(), (command[2] ?? "").trim()];
          // A setting changed from the picker is recorded as a command: one quiet row, never a message of yours.
          if (SETTING.test(name)) rows.push({ key, kind: "tool", name: name.slice(1, 2).toUpperCase() + name.slice(2), summary: args, output: null, failed: false });
          else rows.push({ key, kind: "text", role: "user", text: `${name} ${args}`.trim() });
          return;
        }
        // What such a command printed back repeats the row above.
        if (m.role === "user" && /^<local-command-stdout>/.test(b.text.trimStart())) return;
        const tag = b.text.trimStart().match(INJECTED);
        if (tag || m.role === "system") rows.push({ key, kind: "tool", name: tag && /hook/i.test(tag[1]!) ? "Hook" : "Context", summary: b.text.replace(/<[^>]+>/g, " ").trim().split("\n", 1)[0] ?? "", output: b.text, failed: false });
        else rows.push({ key, kind: "text", role: m.role, text: b.text });
      } else if (b.type === "thinking") rows.push({ key, kind: "tool", name: "Thinking", summary: b.text.split("\n", 1)[0] ?? "", output: b.text, failed: false });
      else if (b.type === "tool_call") {
        const row: Row = { key, kind: "tool", name: toolName(b.name), summary: b.input_summary, output: null, failed: false };
        calls.set(b.id, row);
        rows.push(row);
      } else {
        const call = calls.get(b.tool_call_id);
        if (call) Object.assign(call, { output: b.text, failed: b.is_error });
      }
    });
  });
  if (pending) rows.push({ key: "pending", kind: "text", role: "user", text: pending, pending: true });
  if (working) rows.push({ key: "working", kind: "working" });
  else if (failed) rows.push({ key: "failed", kind: "failed" });
  return rows;
}

/** A tool call is one quiet line until it is opened. */
const ToolRow = memo(function ToolRow({ row, open, onToggle }: { row: Extract<Row, { kind: "tool" }>; open: boolean; onToggle: () => void }) {
  return (
    <div className="tool" data-failed={row.failed || undefined}>
      <button type="button" className="tool-head" aria-expanded={open} onClick={onToggle}>
        <Icon name={row.failed ? "x-circle" : open ? "chevron-down" : "chevron-right"} size={13} />
        <span className="tool-name">{row.name}</span>
        <span className="tool-summary">{row.summary}</span>
      </button>
      {open && <pre className="code tool-out">{row.output || "…"}</pre>}
    </div>
  );
});

const TextRow = memo(function TextRow({ row, actions }: { row: Extract<Row, { kind: "text" }>; actions?: ReactNode }) {
  return (
    <div className={`msg msg-${row.role}`} data-pending={row.pending || undefined}>
      <Markdown source={row.text} />
      {actions && <div className="msg-actions">{actions}</div>}
    </div>
  );
});

const TOP = 72; // empty space above the first message
const BOTTOM = 190; // room for the floating composer
/**
 * A transcript file larger than this opens at its end: the last 16 MB are read and shown, the rest
 * on request. Measured on a 114 MB transcript: opening it whole peaked at 470 MB in the app and
 * 300 MB in the web view (docs/audit/memory.md).
 */
const TAIL_BYTES = 16 * 1024 * 1024;

interface TranscriptProps {
  session: Session;
  /** The backend says a terminal still holds this session: it continues there, and here once that ends. */
  inTerminal?: boolean;
  /** Quiet controls inside the message box (model, context). */
  tools?: ReactNode;
  /** "Keep this answer": saves an assistant message as a note. */
  onKeep?: (text: string) => void;
}

export function Transcript({ session, inTerminal, tools, onKeep }: TranscriptProps) {
  const app = useApp();
  const [messages, setMessages] = useState<Message[]>([]);
  const [openTools, setOpenTools] = useState<ReadonlySet<string>>(new Set());
  const [atBottom, setAtBottom] = useState(true);
  const [draft, setDraft] = useDraft(session.id);
  const [pending, setPending] = useState<{ text: string; users: number } | null>(null);
  const [sendError, setSendError] = useState<{ text: string; retry: string } | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [follow, setFollow] = useState(0);
  /** Bytes of earlier conversation that were not loaded. */
  const [earlier, setEarlier] = useState(0);
  /** The session whose whole transcript the user asked for. */
  const [wholeOf, setWholeOf] = useState<string | null>(null);
  const whole = wholeOf === session.id;
  const scroller = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const asks = app.openInbox.filter((i) => i.session_id === session.id && i.kind !== "notice");

  useEffect(() => {
    // One stream carries the history and then the live tail, so nothing can fall between the two.
    const seen = new Set<string>();
    let got = false;
    setMessages([]);
    setLoadError(null);
    setEarlier(0);
    let live = true;
    const off = api.transcriptFollow(
      session.id,
      (batch) => {
        got = true;
        const fresh = batch.filter((m) => m.id === null || (!seen.has(m.id) && seen.add(m.id)));
        if (fresh.length > 0) setMessages((prev) => [...prev, ...fresh]);
      },
      whole ? undefined : { bytes: TAIL_BYTES, onSkipped: (bytes) => live && setEarlier(bytes) },
    );
    // The stream reports nothing when it cannot start. If it stays silent, ask once (the end of the
    // transcript is enough to find out) and show why.
    const probe = setTimeout(() => {
      if (!got) api.transcriptTail(session.id).catch((e) => setLoadError(humanError(e)));
    }, 1500);
    return () => ((live = false), clearTimeout(probe), off());
  }, [session.id, follow, whole]);

  const users = useMemo(() => messages.filter((m) => m.role === "user").length, [messages]);
  // The typed message shows at once and gives way to the real one when the transcript delivers it.
  useEffect(() => {
    if (pending && users > pending.users) setPending(null);
  }, [users, pending]);

  const working = session.state === "working";
  const rowList = useMemo(() => toRows(messages, working || (pending !== null && !sendError), session.state === "failed", pending?.text ?? null), [messages, working, session.state, pending, sendError]);
  const count = rowList.length;
  // Only the rows near the viewport are in the DOM; a 10k-message transcript costs the same as a short one.
  const rows = useVirtualizer({
    count,
    getScrollElement: () => scroller.current,
    estimateSize: (i) => (rowList[i]?.kind === "text" ? 96 : 40),
    getItemKey: (i) => rowList[i]?.key ?? i,
    overscan: 6,
    paddingStart: TOP,
    paddingEnd: BOTTOM + asks.length * 180,
  });

  useEffect(() => {
    if (count > 0 && stick.current) rows.scrollToIndex(count - 1, { align: "end" });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [count, asks.length]);

  const onScroll = () => {
    const el = scroller.current;
    if (!el) return;
    const bottom = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
    stick.current = bottom;
    setAtBottom(bottom);
  };
  const toggle = useCallback(
    (id: string) =>
      setOpenTools((prev) => {
        const next = new Set(prev);
        if (!next.delete(id)) next.add(id);
        return next;
      }),
    [],
  );

  const deliver = (text: string) => {
    stick.current = true;
    setSendError(null);
    setPending({ text, users });
    // A "waiting for your reply" notice is answered by replying.
    for (const i of app.openInbox) if (i.session_id === session.id && i.kind === "notice") void api.inboxDismiss(i.id).catch(() => {});
    api.sessionSend(session.id, text).catch((e) => {
      // The message did not go: it is back in the box, and the reason sits above it.
      setPending(null);
      setDraft((now) => now || text);
      setSendError({ text: sidecarNotReady(e) ? "The agent is still getting ready" : humanError(e), retry: text });
    });
  };
  const send = () => {
    const text = draft.trim();
    if (!text) return;
    setDraft("");
    deliver(text);
  };
  const stop = () => void api.sessionInterrupt(session.id).catch(app.fail);
  const lastAsked = () => [...messages].reverse().find((m) => m.role === "user" && m.blocks.some((b) => b.type === "text" && !INJECTED.test(b.text.trimStart())))?.blocks.flatMap((b) => (b.type === "text" ? [b.text] : [])).join("\n");
  const copy = (text: string) => void navigator.clipboard.writeText(text).then(() => app.notify("Copied"), app.fail);

  return (
    <>
      <div className="session-scroll" ref={scroller} onScroll={onScroll}>
        <div className="session-col" style={{ height: rows.getTotalSize() }}>
          {earlier > 0 && (
            <p className="transcript-earlier">
              The first {Math.max(1, Math.round(earlier / (1024 * 1024)))} MB of this conversation are not loaded.
              <button type="button" className="link" onClick={() => setWholeOf(session.id)}>
                Load all
              </button>
            </p>
          )}
          {rows.getVirtualItems().map((v) => {
            const row = rowList[v.index]!;
            return (
              <div key={v.key} data-index={v.index} ref={rows.measureElement} className="transcript-row" style={{ transform: `translateY(${v.start}px)` }}>
                {row.kind === "tool" ? (
                  <ToolRow row={row} open={openTools.has(row.key)} onToggle={() => toggle(row.key)} />
                ) : row.kind === "text" ? (
                  <TextRow
                    row={row}
                    actions={
                      row.role === "assistant" ? (
                        <>
                          <IconButton icon="copy" label="Copy" size={14} onClick={() => copy(row.text)} />
                          {onKeep && <IconButton icon="bookmark" label="Keep this answer" size={14} onClick={() => onKeep(row.text)} />}
                        </>
                      ) : undefined
                    }
                  />
                ) : row.kind === "working" ? (
                  <div className="working" role="status" aria-label="Working">
                    <i />
                    <i />
                    <i />
                  </div>
                ) : (
                  <p className="turn-failed" role="alert">
                    <Icon name="x-circle" size={14} />
                    {(session as { last_error?: string | null }).last_error ? humanError((session as { last_error?: string | null }).last_error) : "The last turn failed"}
                    {lastAsked() && (
                      <button type="button" className="link" onClick={() => deliver(lastAsked()!)}>
                        Retry
                      </button>
                    )}
                  </p>
                )}
              </div>
            );
          })}
        </div>
        {loadError && (
          <p className="load-error" role="alert">
            {loadError}
            <button type="button" className="link" onClick={() => setFollow((n) => n + 1)}>
              Retry
            </button>
          </p>
        )}
      </div>

      <div className="composer-wrap">
        {!atBottom && (
          <button type="button" className="jump" aria-label="Latest" title="Latest" onClick={() => ((stick.current = true), rows.scrollToIndex(count - 1, { align: "end" }))}>
            <Icon name="chevron-down" size={16} />
          </button>
        )}
        {asks.length > 0 && (
          <div className="ask-stack">
            {asks.map((i) => (
              <AnswerCard key={i.id} item={i} source={false} />
            ))}
          </div>
        )}
        {sendError && (
          <p className="send-error" role="alert">
            {sendError.text}
            <button type="button" className="link" onClick={() => (setDraft((now) => (now.trim() === sendError.retry ? "" : now)), deliver(sendError.retry))}>
              Retry
            </button>
          </p>
        )}
        <Composer
          value={draft}
          onChange={setDraft}
          onSend={send}
          placeholder={`Message ${HARNESS_LABEL[session.harness]}`}
          working={working}
          onStop={session.origin === "terminal" && !pending ? undefined : stop}
          blocked={inTerminal ? "Open in a terminal. Exit it there to continue here." : undefined}
          tools={tools}
          focusOnMount
        />
      </div>
    </>
  );
}
