import { useVirtualizer } from "@tanstack/react-virtual";
import { memo, useCallback, useEffect, useRef, useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Markdown } from "../../components/Markdown";
import { Button, Empty, Icon, MockTag } from "../../components/ui";
import { useAction } from "../../lib/hooks";
import { clock, HARNESS_LABEL } from "../../lib/model";
import type { Session, TranscriptMessage } from "../../types";

const ROLE_LABEL = { user: "You", system: "System" } as const;

const ToolRow = memo(function ToolRow({ m, open, onToggle }: { m: TranscriptMessage; open: boolean; onToggle: () => void }) {
  const tool = m.tool!;
  return (
    <div className="tool">
      <button type="button" className="tool-head" aria-expanded={open} onClick={onToggle}>
        <Icon name={open ? "chevron-down" : "chevron-right"} size={13} />
        <span className="tool-name">{tool.name}</span>
        <span className="tool-summary">{tool.summary}</span>
        {tool.status === "error" && (
          <span className="tool-status tone-danger">
            <Icon name="x-circle" size={13} /> failed
          </span>
        )}
        {tool.status === "running" && <span className="tool-status">running</span>}
        {tool.duration_ms !== null && <span className="tool-time">{tool.duration_ms < 1000 ? `${tool.duration_ms} ms` : `${(tool.duration_ms / 1000).toFixed(1)} s`}</span>}
      </button>
      {open && <pre className="tool-out">{tool.output || "(no output)"}</pre>}
    </div>
  );
});

const Message = memo(function Message({ m, agent }: { m: TranscriptMessage; agent: string }) {
  return (
    <div className={`msg msg-${m.role}`}>
      <div className="msg-head">
        <span className="msg-who">{m.role === "assistant" ? agent : ROLE_LABEL[m.role as "user" | "system"]}</span>
        <span className="msg-time">{clock(m.ts)}</span>
      </div>
      <Markdown source={m.text} />
    </div>
  );
});

export function Transcript({ session, readOnly, onFork }: { session: Session; readOnly: boolean; onFork: () => void }) {
  const app = useApp();
  const [messages, setMessages] = useState<TranscriptMessage[] | null>(null);
  const [openTools, setOpenTools] = useState<ReadonlySet<string>>(new Set());
  const [atBottom, setAtBottom] = useState(true);
  const [draft, setDraft] = useState("");
  const [run, busy] = useAction(app.fail);
  const scroller = useRef<HTMLDivElement>(null);
  const stick = useRef(true);

  useEffect(() => {
    let live = true;
    api.transcriptMessages(session.id).then((m) => live && setMessages(m), (e) => app.fail(String(e)));
    const off = api.transcriptFollow(session.id, (m) => setMessages((prev) => (prev && !prev.some((p) => p.id === m.id) ? [...prev, m] : prev)));
    return () => {
      live = false;
      off();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [session.id]);

  const count = messages?.length ?? 0;
  // Only the rows near the viewport are in the DOM; a 10k-message transcript costs the same as a short one.
  const rows = useVirtualizer({
    count,
    getScrollElement: () => scroller.current,
    estimateSize: (i) => (messages?.[i]?.tool ? 34 : 96),
    getItemKey: (i) => messages?.[i]?.id ?? i,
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
  const tools = messages?.filter((m) => m.tool).length ?? 0;

  return (
    <div className="panel panel-fill transcript">
      <div className="panel-strip">
        <span>
          {count} messages · {tools} tool calls, collapsed
        </span>
        <MockTag of="transcriptMessages" />
      </div>
      <div className="transcript-scroll" ref={scroller} onScroll={onScroll}>
        {messages && count === 0 && <Empty title="No messages yet" hint="Send the first message below." />}
        <div className="transcript-inner" style={{ height: rows.getTotalSize() }}>
          {rows.getVirtualItems().map((v) => {
            const m = messages![v.index]!;
            return (
              <div key={v.key} data-index={v.index} ref={rows.measureElement} className="transcript-row" style={{ transform: `translateY(${v.start}px)` }}>
                {m.tool ? <ToolRow m={m} open={openTools.has(m.id)} onToggle={() => toggle(m.id)} /> : <Message m={m} agent={agent} />}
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
          <MockTag of="sessionSend" />
          <Button variant="primary" icon="send" type="submit" busy={busy} disabled={!draft.trim()}>
            Send
          </Button>
        </form>
      )}
    </div>
  );
}
