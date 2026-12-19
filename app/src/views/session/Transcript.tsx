import { useVirtualizer } from "@tanstack/react-virtual";
import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { Glyph } from "../../components/glyphs";
import { useApp } from "../../App";
import { api } from "../../api";
import { AnswerCard } from "../../components/AnswerCard";
import { Markdown } from "../../components/Markdown";
import { Button, Icon, IconButton, Menu } from "../../components/ui";
import { optimistic } from "../../lib/cache";
import { humanError, sidecarNotReady } from "../../lib/errors";
import { HARNESS_LABEL, inTurn, openStop, prTone, retryLine, STOP_LABEL } from "../../lib/model";
import { useActive } from "../../lib/hooks";
import { takeSeed } from "../../lib/starting";
import type { PermissionMode } from "../../types";
import type { Checkpoint, RewindPreview, Session, SessionInspection, SessionStop, WorkItem } from "../../types";
import { Composer, useDraft, type Attached } from "./Composer";
import { rowTasks, type Live, type TaskRun } from "./live";
import { buildRows, tokens, took, withNotices, withPrCards, type Row, type Step } from "./rows";
import { Counts, PinnedChecklist, taskLine, useNow, Work } from "./Work";
import { taskKind } from "./panel/Agents";

const MARK = new URL("../../../src-tauri/icons/128x128.png", import.meta.url).href;
const clock = (at: number) => new Date(at).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
/** "Rate limited · The 5-hour usage limit is reached · 14:02": how the session stopped on its own, and when. */
const stopText = (stop: SessionStop) => [STOP_LABEL[stop.cause], stop.detail && humanError(stop.detail), clock(Date.parse(stop.stopped_at))].filter(Boolean).join(" · ");

/** Who is speaking, before the first block of each assistant turn: the app's mark, the agent's name, the time. */
const TurnHead = memo(function TurnHead({ name, at }: { name: string; at: number }) {
  return (
    <p className="turn-head" data-turn-head>
      <img className="turn-mark" src={MARK} alt="" aria-hidden="true" />
      <span className="turn-name">{name}</span>
      <time className="turn-time" dateTime={new Date(at).toISOString()}>
        {clock(at)}
      </time>
    </p>
  );
});

const TextRow = memo(function TextRow({ text, streaming, actions }: { text: string; streaming?: boolean; actions?: ReactNode }) {
  return (
    <div className="msg msg-assistant" data-streaming={streaming || undefined}>
      <Markdown source={text} />
      {actions && <div className="msg-actions">{actions}</div>}
    </div>
  );
});

const UserRow = memo(function UserRow({ row, menu }: { row: Extract<Row, { kind: "user" }>; menu?: ReactNode }) {
  return (
    <div className="msg-user-line">
      {menu && <span className="msg-menu">{menu}</span>}
      <div className="msg msg-user" data-pending={row.pending || undefined}>
        <Markdown source={row.text} />
        {row.attachments ? <span className="msg-attached">{row.attachments === 1 ? "1 attachment" : `${row.attachments} attachments`}</span> : null}
      </div>
    </div>
  );
});

/** The one live line of a running turn: what it is doing now and for how long. Thinking opens to the text as it is written. */
function Now({ live, calls, onStopTask, onOpenAgent, onBackground, working = true, stored = [] }: { live: Live; calls: Map<string, Extract<Step, { kind: "call" }>>; onStopTask: (taskId: string) => void; onOpenAgent?: (key: string) => void; /** Claude Code only: move a running foreground call to the background. */ onBackground?: (toolUseId: string) => void; working?: boolean; /** Still running by the session's row, not yet named live (`rowTasks`). */ stored?: TaskRun[] }) {
  const now = useNow(true);
  const [open, setOpen] = useState(false);
  const a = live.activity;
  // A subagent's own shells are its business: they show inside it, not as rows of their own.
  const running = [...Object.values(live.tasks), ...stored].filter((t) => t.status === "running" && !t.parent_task_id);
  const top = live.blocks.filter((b) => b.parent_tool_use_id === null);
  const thinking = [...top].reverse().find((b) => b.block === "thinking");
  const last = top[top.length - 1];
  const call = a.tool ? calls.get(a.tool.id) : undefined;
  const label = !working && a.status !== "compacting"
    ? null
    : a.retry
    ? `Retrying ${a.retry.attempt}/${a.retry.max}${a.retry.until > now ? ` in ${Math.ceil((a.retry.until - now) / 1000)}s` : ""}`
    : a.status === "compacting"
      ? "Compacting"
      : a.tool && !(/^(Agent|Task)$/.test(a.tool.name) && (running.length > 0 || live.tasks[a.tool.id]))
        ? [call?.name ?? a.tool.name, call?.summary].filter(Boolean).join(" ")
        : running.length > 0
          ? null
          : last?.block === "thinking" && last.final_uuid === null
            ? `Thinking${a.thinking > 0 ? ` · ${tokens(a.thinking)} tokens` : ""}`
            : last?.block === "text" && last.final_uuid === null
              ? "Writing"
              : "Working";
  const elapsed = live.since !== null && now - live.since >= 1000 ? took(now - live.since) : null;
  const canOpen = Boolean(thinking?.text.trim());
  return (
    <div className="now" role="status" data-now>
      {label && (
        <div className="now-line">
          <span className="now-dot" aria-hidden="true" />
          {canOpen ? (
            <button type="button" className="now-label now-open" aria-expanded={open} onClick={() => setOpen(!open)}>
              {label}
              <Icon name={open ? "chevron-down" : "chevron-right"} size="sm" />
            </button>
          ) : (
            <span className="now-label" title={call?.title}>
              {label}
            </span>
          )}
          {elapsed && <span className="now-time">{elapsed}</span>}
        </div>
      )}
      {running.map((t) => (
        <div key={t.task_id} className="now-line" data-task>
          <span className="now-dot" aria-hidden="true" />
          {onOpenAgent && (!t.task_type || t.task_type === "local_agent") ? (
            <button type="button" className="now-label now-open" title="See what it is doing" onClick={() => onOpenAgent(t.tool_use_id ?? t.task_id)}>
              {[t.subagent_type, t.description].filter(Boolean).join(" · ") || "Agent"}
              <Icon name="chevron-right" size="sm" />
            </button>
          ) : (
            <span className="now-label">{[taskKind(t, t.tool_use_id ? calls.get(t.tool_use_id)?.name : undefined), t.description].filter(Boolean).join(" · ") || "Agent"}</span>
          )}
          {taskLine(t, now) && <span className="now-time">{taskLine(t, now)}</span>}
          {onBackground && !t.background && t.tool_use_id && (
            <button type="button" className="link" title="Keep it running in the background and go on" onClick={() => onBackground(t.tool_use_id!)}>
              Background
            </button>
          )}
          <button type="button" className="link" onClick={() => onStopTask(t.task_id)}>
            Stop
          </button>
        </div>
      ))}
      {open && canOpen && <p className="thought">{thinking!.text}</p>}
    </div>
  );
}

/** A pull request the agent opened or updated: one plain line that opens it on GitHub. */
function PrCard({ pr }: { pr: WorkItem }) {
  const line = (
    <>
      <Glyph kind="pr" tone={prTone(pr)} />
      <span className="pr-card-title">
        PR #{pr.number} {pr.title}
      </span>
      {pr.url && <Icon name="external" size="sm" />}
    </>
  );
  return pr.url ? (
    <a className="pr-card" data-pr-card href={pr.url} target="_blank" rel="noreferrer">
      {line}
    </a>
  ) : (
    <p className="pr-card" data-pr-card>
      {line}
    </p>
  );
}

interface TranscriptProps {
  session: Session;
  live: Live;
  inspection: SessionInspection | undefined;
  /** The backend says a terminal still holds this session: it continues there, and here once that ends. */
  inTerminal?: boolean;
  /** "Keep this answer": saves an assistant message as a note. */
  onKeep?: (text: string) => void;
  /** The session is archived: it reads as it was, and this brings it back (the message box gives way to a bar). */
  onRestore?: () => void;
  /** Opens a subagent (Agent call id or task id) in the panel's Agents tab. */
  onOpenAgent?: (key: string) => void;
  /** The session's pull requests: one changed during a turn gets a card there. */
  prs: readonly WorkItem[];
  /** The session settings button of the message box (model, effort, mode). */
  settings?: ReactNode;
  /** The effort, said beside the send control. */
  effort?: string | null;
  mode?: { mode: PermissionMode; pick: (mode: PermissionMode) => void };
  /** The name an assistant turn is said under: the agent profile that started the session, else the harness. */
  agentName?: string;
}

export function Transcript({ session, live, inTerminal, onKeep, onRestore, onOpenAgent, prs, settings, effort, mode, agentName }: TranscriptProps) {
  const app = useApp();
  const { messages } = live;
  const [opened, setOpened] = useState<ReadonlySet<string>>(new Set());
  const [atBottom, setAtBottom] = useState(true);
  const [draft, setDraft] = useDraft(session.id);
  const [attached, setAttached] = useState<Attached[]>([]);
  // A session started a moment ago opens with its first message already said (lib/starting.ts).
  const [pending, setPending] = useState<{ text: string; users: number; attachments: number } | null>(() => {
    const first = takeSeed(session.id);
    return first ? { text: first, users: 0, attachments: 0 } : null;
  });
  const [sendError, setSendError] = useState<{ text: string; retry: string } | null>(null);
  const [rewind, setRewind] = useState<{ id: string; at: number; text: string; checkpoint?: Checkpoint | null; preview?: RewindPreview | null; busy?: boolean } | null>(null);
  const [wrapH, setWrapH] = useState(150);
  const scroller = useRef<HTMLDivElement>(null);
  const wrap = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const asks = app.openInbox.filter((i) => i.session_id === session.id && i.kind !== "notice");

  const stored = useMemo(() => new Set(messages.flatMap((m) => (m.id ? [m.id] : []))), [messages]);
  // Counted with the ones let go (live.ts HELD), so a message of yours still shows as arriving when an old one is dropped.
  const users = useMemo(() => live.trimmedUsers + messages.filter((m) => m.role === "user" && m.blocks.some((b) => b.type === "text")).length, [messages, live.trimmedUsers]);
  // The typed message shows at once and gives way to the real one when the transcript delivers it.
  useEffect(() => {
    if (pending && users > pending.users) setPending(null);
  }, [users, pending]);

  const working = inTurn(session) || live.busy || (pending !== null && !sendError);
  // The stored stop record says how it stopped, after a reload too; the live failure covers the moment before the row catches up.
  const stopped = working ? null : openStop(session);
  const failure = working ? null : stopped ? stopText(stopped) : (live.failure ?? (session.state === "failed" ? "The last turn failed" : null));
  const retrying = stopped && retryLine(stopped);
  // The row says it runs again at once; the returned row replaces it until the list is read again.
  const resumeNow = () =>
    void optimistic<Session[], Session>("sessions", (list) => list.map((x) => (x.id === session.id ? { ...x, state: "working" } : x)), api.sessionRetryNow(session.id), (row) => (list) => list.map((x) => (x.id === row.id ? row : x))).catch(app.fail);
  // After a reload the live stream has not said what still runs; the session's row has (`background_tasks`).
  const rowRunning = useMemo(() => rowTasks(session, live.tasks), [session, live.tasks]);
  const hasRunning = Object.values(live.tasks).some((t) => t.status === "running") || rowRunning.length > 0;
  const built = useMemo(() => buildRows(messages, live.aliases, working), [messages, live.aliases, working]);
  const rowList = useMemo(() => {
    const rows = [...withNotices(withPrCards(built.rows, prs, working || hasRunning), live.notices, stored, built.outputs)];
    const at = Date.now();
    if (pending) rows.push({ key: "pending", kind: "user", at, id: null, text: pending.text, pending: true, attachments: pending.attachments });
    // Text being written: a provisional row that the stored message takes over under the same key.
    for (const b of live.blocks) if (b.block === "text" && b.parent_tool_use_id === null && b.text.trim() && !(b.final_uuid && stored.has(b.final_uuid))) rows.push({ key: `s:${b.message_id}:${b.index}`, kind: "text", at, text: b.text, streaming: b.final_uuid === null });
    if (working || live.activity.status === "compacting" || hasRunning) rows.push({ key: "now", kind: "now", at });
    else if (failure) rows.push({ key: "failed", kind: "failed", at });
    return rows;
  }, [built, prs, live.notices, live.blocks, live.activity.status, stored, pending, working, failure, hasRunning]);
  const count = rowList.length;
  // The first assistant row after each message of yours (or at the very start) opens a turn and gets its identity line.
  const turnStarts = useMemo(() => {
    const starts = new Set<string>();
    let open = true;
    for (const r of rowList) {
      if (r.kind === "user") open = true;
      else if (open && (r.kind === "work" || r.kind === "text")) (starts.add(r.key), (open = false));
    }
    return starts;
  }, [rowList]);
  const speaker = agentName ?? HARNESS_LABEL[session.harness];

  // Only the rows near the viewport are in the DOM; a 10k-message transcript costs the same as a short one.
  const rows = useVirtualizer({
    count,
    getScrollElement: () => scroller.current,
    estimateSize: (i) => (rowList[i]?.kind === "text" ? 96 : rowList[i]?.kind === "user" ? 76 : 40),
    getItemKey: (i) => rowList[i]?.key ?? i,
    overscan: 6,
    paddingStart: 24,
    paddingEnd: 24,
  });
  const total = rows.getTotalSize();

  // The message box grows (attachments, the queue, a card to answer): the column keeps clear of it.
  useLayoutEffect(() => {
    const el = wrap.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWrapH(el.offsetHeight));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  // While you are at the bottom you stay there, as rows arrive and as text grows.
  useLayoutEffect(() => {
    const el = scroller.current;
    if (el && stick.current && count > 0) el.scrollTop = el.scrollHeight;
  }, [total, count, wrapH, asks.length]);

  const onScroll = () => {
    const el = scroller.current;
    if (!el) return;
    const bottom = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
    stick.current = bottom;
    setAtBottom(bottom);
    // Scrolled up to the oldest message held: read the earlier ones.
    if (live.trimmed > 0 && messages.length > 0 && el.scrollTop === 0 && el.scrollHeight > el.clientHeight) live.loadEarlier();
  };
  const toggle = useCallback(
    (id: string) =>
      setOpened((prev) => {
        const next = new Set(prev);
        if (!next.delete(id)) next.add(id);
        return next;
      }),
    [],
  );
  const backgroundTask = useCallback((toolUseId: string) => void api.sessionBackgroundTask(session.id, toolUseId).then((ok) => ok || app.notify("It had already finished"), app.fail), [session.id, app.fail]);
  const stopTask = useCallback((taskId: string) => void api.sessionStopTask(session.id, taskId).catch(app.fail), [session.id, app.fail]);

  const deliver = (text: string, files: Attached[] = []) => {
    stick.current = true;
    setSendError(null);
    live.sent();
    // While a turn runs the message waits in the queue, shown above the box; otherwise it shows at once.
    if (!working) setPending({ text, users, attachments: files.length });
    // A "waiting for your reply" notice is answered by replying. Best effort: one that is already gone
    // is fine, and one that stays can still be cleared in the inbox; the send below reports real failures.
    for (const i of app.openInbox) if (i.session_id === session.id && i.kind === "notice") void api.inboxDismiss(i.id).catch(() => {});
    api.sessionSend(session.id, text, files.length ? files.map(({ media_type, data, name }) => ({ media_type, data, name })) : undefined).then(
      (outcome) => outcome.queued && setPending(null),
      (e) => {
        // The message did not go: it is back in the box, and the reason sits above it.
        setPending(null);
        setDraft((now) => now || text);
        setAttached((now) => (now.length ? now : files));
        setSendError({ text: sidecarNotReady(e) ? "The agent is still getting ready" : humanError(e), retry: text });
      },
    );
  };
  const send = () => {
    const text = draft.trim();
    if (!text && attached.length === 0) return;
    setDraft("");
    setAttached([]);
    deliver(text, attached);
  };
  const stop = () => void api.sessionInterrupt(session.id).catch(app.fail);
  // "Compact with instructions" in the breadcrumb hands its command to the message box.
  const active = useActive();
  useEffect(() => {
    if (!active) return;
    const on = (e: Event) => setDraft((now) => (now.startsWith("/compact") ? now : (e as CustomEvent<string>).detail));
    window.addEventListener("cockpit:compose", on);
    return () => window.removeEventListener("cockpit:compose", on);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active]);
  /** The message goes to a copy of this session, which opens: this one stays as it is. */
  const sendToChild = () => {
    const text = draft.trim();
    if (!text) return;
    void api.sessionFork(session.id).then(async (child) => {
      setDraft("");
      await api.sessionSend(child.id, text);
      app.go({ view: "session", id: child.id });
    }, app.fail);
  };
  const copy = (text: string) => void navigator.clipboard.writeText(text).then(() => app.notify("Copied"), app.fail);
  const loadCommands = useCallback(() => api.sessionCommands({ sessionId: session.id }).then((l) => l.commands), [session.id]);

  // ── rewind: pick what to restore to a message of yours ──
  const askRewind = (row: Extract<Row, { kind: "user" }>) => {
    if (!row.id) return;
    const id = row.id;
    setRewind({ id, at: row.at, text: row.text });
    void api.sessionCheckpoints(session.id).then((list) => setRewind((r) => (r?.id === id ? { ...r, checkpoint: list.find((c) => c.message_id === id) ?? null } : r)), app.fail);
    void api.sessionRewindPreview(session.id, id).then((preview) => setRewind((r) => (r?.id === id ? { ...r, preview } : r)), () => setRewind((r) => (r?.id === id ? { ...r, preview: null } : r)));
  };
  const doRewind = (files: boolean, conversation: boolean) => {
    if (!rewind) return;
    const target = rewind;
    setRewind({ ...target, busy: true });
    api.sessionRewind(session.id, target.id, { files, conversation }).then(
      (outcome) => {
        setRewind(null);
        if (outcome.conversation) {
          // The stream cannot take messages back: read the transcript again, and hand the prompt back.
          live.refollow(target.at);
          setDraft(outcome.prompt);
        }
        app.notify(outcome.conversation && outcome.files ? "Conversation and files restored" : outcome.conversation ? "Conversation restored" : "Files restored");
      },
      (e) => (setRewind(null), app.fail(e)),
    );
  };
  const canFiles = Boolean(rewind?.checkpoint?.files && rewind.preview?.can_rewind !== false);
  const canTalk = Boolean(rewind?.checkpoint && rewind.checkpoint.resume_at !== null);


  return (
    <>
      <div className="session-scroll" ref={scroller} onScroll={onScroll}>
        <div className="session-col" style={{ height: total }}>
          {live.trimmed > 0 ? (
            <p className="transcript-earlier">
              <button type="button" className="link" onClick={live.loadEarlier}>
                Load earlier messages
              </button>
            </p>
          ) : live.earlier > 0 && (

            <p className="transcript-earlier">
              The first {Math.max(1, Math.round(live.earlier / (1024 * 1024)))} MB of this conversation are not loaded.
              <button type="button" className="link" onClick={live.loadAll}>
                Load all
              </button>
            </p>
          )}
          {rows.getVirtualItems().map((v) => {
            const row = rowList[v.index]!;
            return (
              <div key={v.key} data-index={v.index} data-row={row.kind} ref={rows.measureElement} className="transcript-row" style={{ transform: `translateY(${v.start}px)` }}>
                {turnStarts.has(row.key) && <TurnHead name={speaker} at={row.at} />}
                {row.kind === "work" ? (

                  <Work row={row} open={opened} onToggle={toggle} tasks={live.tasks} onStopTask={stopTask} onOpenAgent={onOpenAgent} />
                ) : row.kind === "text" ? (
                  <TextRow
                    text={row.text}
                    streaming={row.streaming}
                    actions={
                      row.streaming ? undefined : (
                        <>
                          <IconButton icon="copy" label="Copy" onClick={() => copy(row.text)} />
                          {onKeep && <IconButton icon="bookmark" label="Keep this answer" onClick={() => onKeep(row.text)} />}
                        </>
                      )
                    }
                  />
                ) : row.kind === "user" ? (
                  <UserRow
                    row={row}
                    menu={
                      row.id && !row.pending ? (
                        <Menu
                          label="Message"
                          items={[
                            session.harness === "claude_code" && { label: "Rewind to here", icon: "restore", disabled: working, onSelect: () => askRewind(row) },
                            { label: "New child session from here", icon: "branch", onSelect: () => void api.sessionFork(session.id, row.id!).then((s) => app.go({ view: "session", id: s.id }), app.fail) },
                            { label: "Copy", icon: "copy", onSelect: () => copy(row.text) },
                          ]}
                        />
                      ) : undefined
                    }
                  />
                ) : row.kind === "quiet" ? (
                  <div className="tool">
                    <button type="button" className="tool-head" aria-expanded={opened.has(row.key)} disabled={!row.step.text} onClick={() => toggle(row.key)}>
                      <Icon name={opened.has(row.key) ? "chevron-down" : "chevron-right"} size="sm" />
                      <span className="tool-name">{row.step.name}</span>
                      <span className="tool-summary">{row.step.summary}</span>
                    </button>
                    {opened.has(row.key) && row.step.text && <pre className="code tool-out">{row.step.text}</pre>}
                  </div>
                ) : row.kind === "hook" ? (
                  <div className="tool" data-hook>
                    <button type="button" className="tool-head" aria-expanded={opened.has(row.key)} onClick={() => toggle(row.key)}>
                      <Icon name={opened.has(row.key) ? "chevron-down" : "chevron-right"} size="sm" />
                      <span className="tool-name">Stop hook</span>
                      <span className="tool-summary">{row.reason.split("\n", 1)[0]}</span>
                    </button>
                    {opened.has(row.key) && <pre className="code tool-out">{[row.reason, ...row.thinking].join("\n\n")}</pre>}
                  </div>
                ) : row.kind === "output" ? (
                  <div className="output" data-output>
                    <Markdown source={row.text} />
                  </div>
                ) : row.kind === "pr" ? (
                  <PrCard pr={row.pr} />
                ) : row.kind === "denied" ? (
                  <p className="quiet-row" data-denied title={row.reason}>
                    <Icon name="shield" />
                    <span className="tool-name">Not allowed</span>
                    <span className="tool-summary">{[row.tool, row.subagent && "subagent", row.reason].filter(Boolean).join(" · ")}</span>
                  </p>
                ) : row.kind === "info" ? (
                  <p className="quiet-row" data-info>
                    {row.text}
                  </p>
                ) : row.kind === "alert" ? (
                  <p className="turn-failed" role="alert">
                    <Icon name="alert" />
                    {row.text}
                  </p>
                ) : row.kind === "now" ? (
                  <Now live={live} calls={built.calls} onStopTask={stopTask} onOpenAgent={onOpenAgent} onBackground={session.harness === "claude_code" ? backgroundTask : undefined} working={working || live.activity.status === "compacting"} stored={rowRunning} />
                ) : (
                  <p className="turn-failed" role="alert" data-failed>
                    <Icon name="x-circle" />
                    {failure}
                    {retrying && <span>{retrying}</span>}
                    {retrying ? (
                      <button type="button" className="link" onClick={resumeNow}>
                        Resume now
                      </button>
                    ) : built.lastPrompt && (
                      <button type="button" className="link" onClick={() => deliver(built.lastPrompt!)}>
                        Retry
                      </button>
                    )}
                  </p>
                )}
              </div>
            );
          })}
        </div>
        {asks.length > 0 && (
          <div className="ask-flow">
            {asks.map((i) => (
              <AnswerCard key={i.id} item={i} source={false} />
            ))}
          </div>
        )}
        <div className="composer-room" style={{ "--room": `${wrapH + 56}px` } as CSSProperties} />
        {live.loadError && !live.busy && (
          <p className="load-error" role="alert">
            {live.loadError}
            <button type="button" className="link" onClick={() => live.refollow()}>
              Retry
            </button>
          </p>
        )}
      </div>

      <div className="composer-wrap" ref={wrap}>
        {!atBottom && (
          <button type="button" className="jump" aria-label="Latest" title="Latest" onClick={() => ((stick.current = true), scroller.current && (scroller.current.scrollTop = scroller.current.scrollHeight))}>
            <Icon name="chevron-down" />
          </button>
        )}
        {rewind && (
          <div className="rewind" role="group" aria-label="Rewind" data-rewind>
            <span className="rewind-what">
              <span className="rewind-title">Rewind to “{rewind.text.replace(/\s+/g, " ").slice(0, 60)}”</span>
              {rewind.preview && rewind.preview.files_changed.length > 0 && (
                <span className="rewind-files" title={rewind.preview.files_changed.join("\n")}>
                  {rewind.preview.files_changed.length === 1 ? "1 file" : `${rewind.preview.files_changed.length} files`}
                  <Counts add={rewind.preview.insertions} del={rewind.preview.deletions} />
                </span>
              )}
              {rewind.checkpoint === null && <span className="rewind-files">Nothing to restore here</span>}
            </span>
            <Button busy={rewind.busy} disabled={!canTalk} onClick={() => doRewind(false, true)}>
              Conversation
            </Button>
            <Button busy={rewind.busy} disabled={!canFiles} onClick={() => doRewind(true, false)}>
              Files
            </Button>
            <Button variant="primary" busy={rewind.busy} disabled={!canTalk || !canFiles} onClick={() => doRewind(true, true)}>
              Both
            </Button>
            <IconButton icon="x" label="Cancel" onClick={() => setRewind(null)} />
          </div>
        )}
        {working && live.checklist.length > 0 && <PinnedChecklist todos={live.checklist} />}
        {live.queue.length > 0 && (
          <ul className="queue" aria-label="Queued messages" data-held={live.held || undefined}>
            {live.queue.map((q) => (
              <li key={q.id} className="queued" data-queued>
                <button
                  type="button"
                  className="queued-text"
                  title="Edit"
                  onClick={() => void api.sessionQueueRemove(session.id, q.id).then((ok) => ok && setDraft((now) => now || q.text), app.fail)}
                >
                  {q.text || (q.attachments === 1 ? "1 attachment" : `${q.attachments} attachments`)}
                </button>
                <IconButton icon="arrow-up" label="Send now" onClick={() => void api.sessionQueueSendNow(session.id, q.id).catch(app.fail)} />
                <IconButton icon="x" label="Remove from the queue" onClick={() => void api.sessionQueueRemove(session.id, q.id).catch(app.fail)} />
              </li>
            ))}
          </ul>
        )}
        {sendError && (
          <p className="send-error" role="alert">
            {sendError.text}
            <button type="button" className="link" onClick={() => (setDraft((now) => (now.trim() === sendError.retry ? "" : now)), deliver(sendError.retry))}>
              Retry
            </button>
          </p>
        )}
        {onRestore ? (
          <div className="archived-bar" data-archived>
            <span className="archived-bar-what">Archived. Restore it to continue.</span>
            <Button variant="primary" onClick={onRestore}>
              Restore
            </Button>
          </div>
        ) : (
          <Composer
            value={draft}
            onChange={setDraft}
            onSend={send}
            placeholder={live.suggestion && !working ? live.suggestion : `Message ${HARNESS_LABEL[session.harness]}`}
            working={working}
            onStop={session.origin === "terminal" && !pending && !live.busy ? undefined : stop}
            blocked={inTerminal ? "Open in a terminal. Exit it there to continue here." : undefined}
            commands={session.harness === "claude_code" ? (live.commands ?? loadCommands) : undefined}
            cwd={session.cwd}
            attachments={session.harness !== "opencode" ? attached : undefined}
            onAttachments={session.harness !== "opencode" ? setAttached : undefined}
            onError={app.fail}
            tools={settings}
            end={effort}
            sendMenu={[
              mode && mode.mode !== "plan" && session.harness === "claude_code" && { label: "Send in plan mode", onSelect: () => (mode.pick("plan"), send()) },
              session.harness === "claude_code" && { label: "Send as a new child session", onSelect: sendToChild },
            ].flatMap((i) => (i ? [i] : []))}
            focusOnMount
          />
        )}
      </div>
    </>
  );
}
