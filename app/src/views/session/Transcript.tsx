import { useVirtualizer } from "@tanstack/react-virtual";
import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Markdown } from "../../components/Markdown";
import { Button, Icon } from "../../components/ui";
import { useAction } from "../../lib/hooks";
import { HARNESS_LABEL } from "../../lib/model";
import type { Message, MessageRole, Session } from "../../types";

/** What one line of the transcript shows: a message's text, one tool call with its result (collapsed), or the "still working" mark. */
type Row =
  | { key: string; kind: "text"; role: MessageRole; text: string }
  | { key: string; kind: "tool"; name: string; summary: string; output: string | null; failed: boolean }
  | { key: string; kind: "working" };

/** Messages carry blocks; a tool result arrives in a later message than its call and is shown inside the call's row. */
function toRows(messages: Message[], working: boolean): Row[] {
  const rows: Row[] = [];
  const calls = new Map<string, Extract<Row, { kind: "tool" }>>();
  messages.forEach((m, i) => {
    m.blocks.forEach((b, j) => {
      const key = `${m.id ?? `n${i}`}:${j}`;
      if (b.type === "text") rows.push({ key, kind: "text", role: m.role, text: b.text });
      else if (b.type === "thinking") rows.push({ key, kind: "tool", name: "Thinking", summary: b.text.split("\n", 1)[0] ?? "", output: b.text, failed: false });
      else if (b.type === "tool_call") {
        const row: Row = { key, kind: "tool", name: b.name, summary: b.input_summary, output: null, failed: false };
        calls.set(b.id, row);
        rows.push(row);
      } else {
        const call = calls.get(b.tool_call_id);
        if (call) Object.assign(call, { output: b.text, failed: b.is_error });
      }
    });
  });
  if (working) rows.push({ key: "working", kind: "working" });
  return rows;
}

/** A tool call is one quiet line until it is opened. */
const ToolRow = memo(function ToolRow({ row, open, onToggle }: { row: Extract<Row, { kind: "tool" }>; open: boolean; onToggle: () => void }) {
  return (
    <div className="tool">
      <button type="button" className={`tool-head ${row.failed ? "tone-danger" : ""}`} aria-expanded={open} onClick={onToggle}>
        <Icon name={row.failed ? "x-circle" : open ? "chevron-down" : "chevron-right"} size={13} />
        <span className="tool-name">{row.name}</span>
        <span className="tool-summary">{row.summary}</span>
      </button>
      {open && <pre className="code tool-out">{row.output || "…"}</pre>}
    </div>
  );
});

const TextRow = memo(function TextRow({ row }: { row: Extract<Row, { kind: "text" }> }) {
  return (
    <div className={`msg msg-${row.role}`}>
      <Markdown source={row.text} />
    </div>
  );
});

const TOP = 72; // empty space above the first message
const BOTTOM = 190; // room for the floating composer

export function Transcript({ session, readOnly, waiting }: { session: Session; readOnly: boolean; waiting: boolean }) {
  const app = useApp();
  const [messages, setMessages] = useState<Message[]>([]);
  const [openTools, setOpenTools] = useState<ReadonlySet<string>>(new Set());
  const [atBottom, setAtBottom] = useState(true);
  const [draft, setDraft] = useState("");
  const [run] = useAction(app.fail);
  const scroller = useRef<HTMLDivElement>(null);
  const composer = useRef<HTMLTextAreaElement>(null);
  // A session opened a moment ago by "New session" lands with the message box focused.
  useEffect(() => {
    if (app.takeComposerFocus(session.id)) composer.current?.focus();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [session.id]);
  const stick = useRef(true);

  useEffect(() => {
    // One stream carries the history and then the live tail, so nothing can fall between the two.
    const seen = new Set<string>();
    return api.transcriptFollow(session.id, (batch) => {
      const fresh = batch.filter((m) => m.id === null || (!seen.has(m.id) && seen.add(m.id)));
      if (fresh.length > 0) setMessages((prev) => [...prev, ...fresh]);
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [session.id]);

  const working = session.state === "working";
  const rowList = useMemo(() => toRows(messages, working), [messages, working]);
  const count = rowList.length;
  // Only the rows near the viewport are in the DOM; a 10k-message transcript costs the same as a short one.
  const rows = useVirtualizer({
    count,
    getScrollElement: () => scroller.current,
    estimateSize: (i) => (rowList[i]?.kind === "text" ? 96 : 40),
    getItemKey: (i) => rowList[i]?.key ?? i,
    overscan: 6,
    paddingStart: TOP,
    paddingEnd: BOTTOM,
  });

  useEffect(() => {
    if (count > 0 && stick.current) rows.scrollToIndex(count - 1, { align: "end" });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [count]);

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

  const send = () => {
    const text = draft.trim();
    if (!text) return;
    stick.current = true;
    setDraft("");
    void run(() => api.sessionSend(session.id, text));
  };
  const stop = () => void run(() => api.sessionInterrupt(session.id));

  return (
    <>
      <div className="session-scroll" ref={scroller} onScroll={onScroll}>
        <div className="session-col" style={{ height: rows.getTotalSize() }}>
          {rows.getVirtualItems().map((v) => {
            const row = rowList[v.index]!;
            return (
              <div key={v.key} data-index={v.index} ref={rows.measureElement} className="transcript-row" style={{ transform: `translateY(${v.start}px)` }}>
                {row.kind === "tool" ? (
                  <ToolRow row={row} open={openTools.has(row.key)} onToggle={() => toggle(row.key)} />
                ) : row.kind === "text" ? (
                  <TextRow row={row} />
                ) : (
                  <div className="working" role="status" aria-label="Working">
                    <i />
                    <i />
                    <i />
                  </div>
                )}
              </div>
            );
          })}
        </div>
      </div>

      <div className="composer-wrap">
        {!atBottom && (
          <button type="button" className="jump" aria-label="Latest" title="Latest" onClick={() => ((stick.current = true), rows.scrollToIndex(count - 1, { align: "end" }))}>
            <Icon name="chevron-down" size={16} />
          </button>
        )}
        {waiting && atBottom && (
          <a className="waiting-pill" href="#/inbox">
            <Icon name="inbox" size={14} />
            Waiting for you
          </a>
        )}
        {readOnly ? (
          <div className="composer">
            <div className="composer-row">
              <span className="composer-note">Running in your terminal</span>
              <Button icon="fork" onClick={() => app.fork(session)}>
                Fork to continue here
              </Button>
            </div>
          </div>
        ) : (
          <form
            className="composer"
            onSubmit={(e) => {
              e.preventDefault();
              send();
            }}
            onClick={(e) => e.target === e.currentTarget && composer.current?.focus()}
          >
            <textarea
              ref={composer}
              className="composer-input"
              rows={Math.min(10, Math.max(1, draft.split("\n").length))}
              placeholder={`Message ${HARNESS_LABEL[session.harness]}`}
              aria-label="Message"
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                  e.preventDefault();
                  send();
                } else if (e.key === "Escape") e.currentTarget.blur();
              }}
            />
            <div className="composer-row">
              {working && !draft.trim() ? (
                <button type="button" className="round-btn stop" aria-label="Stop" title="Stop" onClick={stop}>
                  <Icon name="stop" size={14} />
                </button>
              ) : (
                <button type="submit" className="round-btn send" aria-label="Send" title="Send" disabled={!draft.trim()}>
                  <Icon name="arrow-up" size={16} />
                </button>
              )}
            </div>
          </form>
        )}
      </div>
    </>
  );
}
