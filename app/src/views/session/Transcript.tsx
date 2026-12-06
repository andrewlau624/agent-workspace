import { useVirtualizer } from "@tanstack/react-virtual";
import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Markdown } from "../../components/Markdown";
import { Button, Empty, Icon } from "../../components/ui";
import { useAction } from "../../lib/hooks";
import { clock, HARNESS_LABEL } from "../../lib/model";
import type { Message, MessageRole, Session } from "../../types";

const ROLE_LABEL = { user: "You", system: "System" } as const;

/** What one line of the transcript shows: a message's text, or one tool call with its result, collapsed. */
type Row =
  | { key: string; kind: "text"; role: MessageRole; ts: string | null; text: string }
  | { key: string; kind: "tool"; name: string; summary: string; output: string | null; failed: boolean };

/** Messages carry blocks; a tool result arrives in a later message than its call and is shown inside the call's row. */
function toRows(messages: Message[]): Row[] {
  const rows: Row[] = [];
  const calls = new Map<string, Extract<Row, { kind: "tool" }>>();
  messages.forEach((m, i) => {
    m.blocks.forEach((b, j) => {
      const key = `${m.id ?? `n${i}`}:${j}`;
      if (b.type === "text") rows.push({ key, kind: "text", role: m.role, ts: m.timestamp, text: b.text });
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
  return rows;
}

const ToolRow = memo(function ToolRow({ row, open, running, onToggle }: { row: Extract<Row, { kind: "tool" }>; open: boolean; running: boolean; onToggle: () => void }) {
  return (
    <div className="tool">
      <button type="button" className="tool-head" aria-expanded={open} onClick={onToggle}>
        <Icon name={open ? "chevron-down" : "chevron-right"} size={13} />
        <span className="tool-name">{row.name}</span>
        <span className="tool-summary">{row.summary}</span>
        {row.failed && (
          <span className="tool-status tone-danger">
            <Icon name="x-circle" size={13} /> failed
          </span>
        )}
        {row.output === null && running && <span className="tool-status">running</span>}
      </button>
      {open && <pre className="tool-out">{row.output || "(no output)"}</pre>}
    </div>
  );
});

const TextRow = memo(function TextRow({ row, agent }: { row: Extract<Row, { kind: "text" }>; agent: string }) {
  return (
    <div className={`msg msg-${row.role}`}>
      <div className="msg-head">
        <span className="msg-who">{row.role === "assistant" ? agent : ROLE_LABEL[row.role]}</span>
        {row.ts && <span className="msg-time">{clock(row.ts)}</span>}
      </div>
      <Markdown source={row.text} />
    </div>
  );
});

export function Transcript({ session, readOnly, onFork }: { session: Session; readOnly: boolean; onFork: () => void }) {
  const app = useApp();
  const [messages, setMessages] = useState<Message[]>([]);
  const [openTools, setOpenTools] = useState<ReadonlySet<string>>(new Set());
  const [atBottom, setAtBottom] = useState(true);
  const [draft, setDraft] = useState("");
  const [run, busy] = useAction(app.fail);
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

  const rowList = useMemo(() => toRows(messages), [messages]);
  const count = rowList.length;
  // Only the rows near the viewport are in the DOM; a 10k-message transcript costs the same as a short one.
  const rows = useVirtualizer({
    count,
    getScrollElement: () => scroller.current,
    estimateSize: (i) => (rowList[i]?.kind === "tool" ? 34 : 96),
    getItemKey: (i) => rowList[i]?.key ?? i,
    overscan: 6,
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
  const toggle = useCallback((id: string) => setOpenTools((prev) => {
    const next = new Set(prev);
    if (!next.delete(id)) next.add(id);
    return next;
  }), []);

  const send = () => {
    const text = draft.trim();
    if (!text) return;
    stick.current = true;
    setDraft("");
    void run(() => api.sessionSend(session.id, text));
  };

  const agent = HARNESS_LABEL[session.harness];
  const tools = rowList.filter((r) => r.kind === "tool").length;
  const working = session.state === "working";

  return (
    <div className="panel panel-fill transcript">
      <div className="panel-strip">
        <span>
          {count - tools} messages · {tools} tool calls, collapsed
        </span>
      </div>
      <div className="transcript-scroll" ref={scroller} onScroll={onScroll}>
        {count === 0 && <Empty title="No messages yet" hint="Send the first message below." />}
        <div className="transcript-inner" style={{ height: rows.getTotalSize() }}>
          {rows.getVirtualItems().map((v) => {
            const row = rowList[v.index]!;
            return (
              <div key={v.key} data-index={v.index} ref={rows.measureElement} className="transcript-row" style={{ transform: `translateY(${v.start}px)` }}>
                {row.kind === "tool" ? <ToolRow row={row} open={openTools.has(row.key)} running={working} onToggle={() => toggle(row.key)} /> : <TextRow row={row} agent={agent} />}
              </div>
            );
          })}
        </div>
      </div>
      {!atBottom && (
        <button type="button" className="jump" onClick={() => ((stick.current = true), rows.scrollToIndex(count - 1, { align: "end" }))}>
          <Icon name="chevron-down" size={13} /> Latest
        </button>
      )}

      {readOnly ? (
        <div className="composer composer-note">
          <span>This session runs in your own terminal, so it is read-only here until it ends.</span>
          <Button icon="fork" onClick={onFork}>
            Continue here in a fork
          </Button>
        </div>
      ) : (
        <form
          className="composer"
          onSubmit={(e) => {
            e.preventDefault();
            send();
          }}
        >
          <textarea
            ref={composer}
            className="composer-input"
            rows={Math.min(8, Math.max(1, draft.split("\n").length))}
            placeholder={`Message ${agent}`}
            aria-label={`Message ${agent}`}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                send();
              } else if (e.key === "Escape") e.currentTarget.blur();
            }}
          />
          <Button variant="primary" icon="send" type="submit" busy={busy} disabled={!draft.trim()}>
            Send
          </Button>
        </form>
      )}
    </div>
  );
}
