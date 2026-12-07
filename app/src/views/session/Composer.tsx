import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api } from "../../api";
import { CYCLE_EVENT } from "../../lib/modes";
import { Icon, Menu, type MenuItem } from "../../components/ui";
import { isTyping, useActive } from "../../lib/hooks";
import type { Attachment, FileSuggestion, SlashCommand } from "../../types";

// What was typed and not yet sent, by session (or draft) key. It survives a tab switch and a failed send; it is not stored.
const drafts = new Map<string, string>();
export function useDraft(key: string) {
  const [draft, setDraft] = useState(() => drafts.get(key) ?? "");
  const set = (next: string | ((now: string) => string)) =>
    setDraft((now) => {
      const value = typeof next === "function" ? next(now) : next;
      if (value) drafts.set(key, value);
      else drafts.delete(key);
      return value;
    });
  return [draft, set] as const;
}
/** Puts text back in a message box that is not on screen (a start that failed after the window had moved on). */
export const putDraft = (key: string, text: string) => void drafts.set(key, text);

/** An image or PDF waiting to be sent, with what its thumbnail shows. */
export interface Attached extends Attachment {
  url: string;
}
const ACCEPT = ["image/png", "image/jpeg", "image/gif", "image/webp", "application/pdf"];
const read = (file: File) =>
  new Promise<Attached>((resolve, reject) => {
    const r = new FileReader();
    r.onerror = () => reject(r.error);
    r.onload = () => resolve({ media_type: file.type, data: String(r.result).split(",", 2)[1] ?? "", name: file.name || null, url: String(r.result) });
    r.readAsDataURL(file);
  });

/** Letters of `q` in order inside `text`; earlier and closer together ranks higher. Null: no match. */
export function fuzzy(q: string, text: string): number | null {
  if (!q) return 0;
  const [needle, hay] = [q.toLowerCase(), text.toLowerCase()];
  const at = hay.indexOf(needle);
  if (at >= 0) return at;
  let [i, score] = [0, 100];
  for (const ch of needle) {
    const next = hay.indexOf(ch, i);
    if (next < 0) return null;
    score += next - i;
    i = next + 1;
  }
  return score;
}

interface Option {
  key: string;
  label: string;
  hint?: string;
  note?: string;
  /** What the token being typed becomes. */
  insert: string;
  /** Enter sends at once (a command that takes nothing). */
  run?: boolean;
  /** A folder: stay in the menu and go deeper. */
  keep?: boolean;
}

interface ComposerProps {
  value: string;
  onChange: (next: string | ((now: string) => string)) => void;
  onSend: () => void;
  placeholder: string;
  /** A turn is in progress: Stop is offered next to Send. */
  working?: boolean;
  onStop?: () => void;
  /** Sending is in flight. */
  busy?: boolean;
  /** One quiet line in place of the field: the session cannot take a message from here right now. */
  blocked?: string;
  /** Quiet controls on the left of the bottom row, after attach: session settings, then where and who (folder, project, agent). */
  tools?: ReactNode;
  /** A quiet word left of the send control: the effort. */
  end?: ReactNode;
  /** Other ways to send, behind the chevron of the send control. */
  sendMenu?: MenuItem[];
  focusOnMount?: boolean;
  /** "/" opens these: commands and skills. Asked for the first time "/" is typed. */
  commands?: SlashCommand[] | (() => Promise<SlashCommand[]>);
  /** The folder "@" completes files from and "↑" recalls prompts of. Undefined: neither. */
  cwd?: string | null;
  /** Images and PDFs to send with the message: paste, drop or attach. Undefined: not offered. */
  attachments?: Attached[];
  onAttachments?: (next: (now: Attached[]) => Attached[]) => void;
  onError?: (e: unknown) => void;
}

/**
 * The floating message box. Enter sends, Shift+Enter is a new line. While a turn runs, Esc twice or ⌘. stops it.
 * Typing anywhere on the page lands here: no letter is ever a shortcut while a message box is on screen.
 */
export function Composer({ value, onChange, onSend, placeholder, working, onStop, busy, blocked, tools, end, sendMenu, focusOnMount, commands, cwd, attachments, onAttachments, onError }: ComposerProps) {
  const input = useRef<HTMLTextAreaElement>(null);
  const picker = useRef<HTMLInputElement>(null);
  const escAt = useRef(0);
  const [caret, setCaret] = useState(value.length);
  const [index, setIndex] = useState(0);
  const [closedFor, setClosedFor] = useState<string | null>(null);
  const [loaded, setLoaded] = useState<SlashCommand[] | null>(null);
  const [files, setFiles] = useState<{ q: string; list: FileSuggestion[] } | null>(null);
  const [dragging, setDragging] = useState(false);
  const history = useRef<{ list: string[] | null; at: number }>({ list: null, at: -1 });

  // On mount, and again each time a kept session comes back to the screen.
  const onScreen = useActive();
  useEffect(() => {
    if (focusOnMount && onScreen) input.current?.focus();
  }, [focusOnMount, onScreen]);

  // The box is as tall as its text, wrapped lines included.
  useLayoutEffect(() => {
    const el = input.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight}px`;
  }, [value]);

  // ── the menu: "/" at the start, "@" before the caret ──
  const before = value.slice(0, Math.min(caret, value.length));
  const slash = commands && /^\/[\w:.-]*$/.test(before) ? before.slice(1) : null;
  const mention = cwd !== undefined && slash === null ? (before.match(/(?:^|\s)@([^\s@]*)$/)?.[1] ?? null) : null;
  const commandList = Array.isArray(commands) ? commands : loaded;
  useEffect(() => {
    if (slash === null || typeof commands !== "function" || loaded) return;
    let live = true;
    void commands().then((list) => live && setLoaded(list), () => {});
    return () => void (live = false);
  }, [slash === null, commands, loaded]);
  useEffect(() => {
    if (mention === null || cwd === undefined) return setFiles(null);
    let live = true;
    const t = setTimeout(() => void api.fileSuggest(cwd ?? "", mention, 12).then((list) => live && setFiles({ q: mention, list }), () => {}), 60);
    return () => ((live = false), clearTimeout(t));
  }, [mention, cwd]);

  const options = useMemo<Option[]>(() => {
    if (slash !== null)
      return (commandList ?? [])
        .flatMap((c) => {
          const score = [c.name, ...c.aliases].map((n) => fuzzy(slash, n)).filter((s): s is number => s !== null);
          return score.length ? [{ c, score: Math.min(...score) }] : [];
        })
        .sort((a, b) => a.score - b.score || Number(b.c.builtin) - Number(a.c.builtin) || a.c.name.localeCompare(b.c.name))
        .slice(0, 50)
        .map(({ c }) => ({ key: c.name, label: `/${c.name}`, hint: c.argument_hint || undefined, note: c.description, insert: `/${c.name} `, run: !c.argument_hint }));
    if (mention !== null && files) return files.list.map((f) => ({ key: f.path, label: f.path, insert: `@${f.path}${f.is_dir ? "" : " "}`, keep: f.is_dir }));
    return [];
  }, [slash, mention, commandList, files]);
  const token = slash !== null ? `/${slash}` : mention !== null ? `@${mention}` : null;
  const menuOpen = token !== null && closedFor !== token && options.length > 0 && !blocked;
  useEffect(() => setIndex(0), [token]);
  const active = Math.min(index, options.length - 1);

  const accept = (o: Option, send: boolean) => {
    const start = before.length - (token?.length ?? 0);
    const next = value.slice(0, start) + o.insert + value.slice(before.length).replace(/^\s+/, "");
    onChange(next);
    const at = start + o.insert.length;
    setCaret(at);
    if (!o.keep) setClosedFor(null);
    requestAnimationFrame(() => (input.current?.focus(), input.current?.setSelectionRange(at, at)));
    if (send && o.run && next.trim() === o.insert.trim()) requestAnimationFrame(() => input.current?.form?.requestSubmit());
  };

  // ── ↑ recalls what was sent from this folder ──
  const recall = (dir: 1 | -1) => {
    const h = history.current;
    const show = (at: number) => {
      h.at = at;
      const text = at < 0 ? "" : h.list![at]!;
      onChange(text);
      setCaret(text.length);
    };
    if (h.list === null) {
      if (dir < 0) return;
      void api.promptHistory(cwd ?? "", undefined, 100).then((list) => {
        h.list = [...new Set(list.map((p) => p.text))];
        if (h.list.length > 0) show(0);
      }, () => {});
      return;
    }
    const at = h.at + dir;
    if (at >= -1 && at < h.list.length) show(at);
  };
  const recalled = history.current.at >= 0 && history.current.list?.[history.current.at] === value;

  // ── images and PDFs ──
  const attach = (list: Iterable<File>) => {
    const ok = [...list].filter((f) => ACCEPT.includes(f.type));
    if (ok.length === 0 || !onAttachments) return false;
    void Promise.all(ok.map(read)).then((read) => onAttachments((now) => [...now, ...read]), onError);
    return true;
  };

  const stop = useRef(onStop);
  stop.current = working ? onStop : undefined;
  useEffect(() => {
    if (!onScreen) return;
    const onKey = (e: KeyboardEvent) => {
      if (document.querySelector("[data-modal]")) return;
      if ((e.metaKey || e.ctrlKey) && e.key === ".") return void (stop.current && (e.preventDefault(), stop.current()));
      if (e.key === "Escape" && stop.current && (!isTyping(e.target) || e.target === input.current)) {
        if (input.current?.dataset.menu) return;
        if (Date.now() - escAt.current < 700) (e.preventDefault(), stop.current());
        escAt.current = Date.now();
        return;
      }
      // A printable key pressed with nothing focused belongs to the message.
      if (e.metaKey || e.ctrlKey || e.altKey || e.isComposing || e.key.length !== 1 || isTyping(e.target) || !input.current) return;
      // An answer card keeps its own keys; Space on a focused control presses that control.
      if (e.target instanceof HTMLElement && (e.target.closest("[data-ask], .menu-pop") || (e.key === " " && e.target.closest("button, a, [role='button'], [role='tab'], [role='separator']")))) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      const key = e.key;
      onChange((now) => now + key);
      input.current.focus();
      requestAnimationFrame(() => input.current && setCaret(input.current.value.length));
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [onScreen]);

  const canSend = (value.trim().length > 0 || (attachments?.length ?? 0) > 0) && !busy;
  return (
    <form
      className="composer"
      data-composer
      data-drop={dragging || undefined}
      onSubmit={(e) => {
        e.preventDefault();
        if (!canSend) return;
        history.current = { list: null, at: -1 };
        onSend();
      }}
      onClick={(e) => e.target === e.currentTarget && input.current?.focus()}
      onDragOver={(e) => onAttachments && e.dataTransfer.types.includes("Files") && (e.preventDefault(), setDragging(true))}
      onDragLeave={() => setDragging(false)}
      onDrop={(e) => {
        setDragging(false);
        if (attach(e.dataTransfer.files)) e.preventDefault();
      }}
    >
      {menuOpen && (
        <div className="composer-menu" role="listbox" aria-label={slash !== null ? "Commands" : "Files"} id="composer-menu">
          {options.map((o, i) => (
            <div
              key={o.key}
              role="option"
              id={`composer-option-${i}`}
              aria-selected={i === active}
              className="composer-option"
              ref={i === active ? (el) => el?.scrollIntoView({ block: "nearest" }) : undefined}
              onMouseDown={(e) => (e.preventDefault(), accept(o, true))}
              onMouseEnter={() => setIndex(i)}
            >
              <span className="composer-option-name">{o.label}</span>
              {o.hint && <span className="composer-option-hint">{o.hint}</span>}
              {o.note && <span className="composer-option-note">{o.note}</span>}
            </div>
          ))}
        </div>
      )}
      {attachments && attachments.length > 0 && (
        <div className="attach-row">
          {attachments.map((a, i) => (
            <span key={i} className="attach" title={a.name ?? undefined} data-attachment>
              {a.media_type.startsWith("image/") ? <img src={a.url} alt={a.name ?? "Image"} /> : <Icon name="file" size={16} />}
              <button type="button" className="attach-x" aria-label={`Remove ${a.name ?? "attachment"}`} onClick={() => onAttachments?.((now) => now.filter((_, n) => n !== i))}>
                <Icon name="x" size={11} />
              </button>
            </span>
          ))}
        </div>
      )}
      {blocked ? (
        <p className="composer-note">{blocked}</p>
      ) : (
        <textarea
          ref={input}
          className="composer-input"
          rows={1}
          placeholder={placeholder}
          aria-label="Message"
          role="combobox"
          aria-expanded={menuOpen}
          aria-controls={menuOpen ? "composer-menu" : undefined}
          aria-activedescendant={menuOpen ? `composer-option-${active}` : undefined}
          aria-autocomplete="list"
          data-menu={menuOpen || undefined}
          value={value}
          onChange={(e) => (onChange(e.target.value), setCaret(e.target.selectionStart), setClosedFor(null))}
          onSelect={(e) => setCaret(e.currentTarget.selectionStart)}
          onPaste={(e) => {
            if (e.clipboardData.files.length > 0 && attach(e.clipboardData.files)) e.preventDefault();
          }}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return;
            if (menuOpen) {
              if (e.key === "ArrowDown" || e.key === "ArrowUp") return (e.preventDefault(), setIndex((active + (e.key === "ArrowDown" ? 1 : -1) + options.length) % options.length));
              if (e.key === "Enter" || e.key === "Tab") {
                if (e.shiftKey) return;
                e.preventDefault();
                return accept(options[active]!, e.key === "Enter");
              }
              if (e.key === "Escape") return (e.preventDefault(), e.stopPropagation(), setClosedFor(token));
            }
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              e.currentTarget.form?.requestSubmit();
            } else if (e.key === "Tab" && e.shiftKey) {
              // As in Claude Code: the next permission mode (ModeMenu listens).
              e.preventDefault();
              window.dispatchEvent(new Event(CYCLE_EVENT));
            } else if (e.key === "ArrowUp" && cwd !== undefined && (value === "" || recalled)) {
              e.preventDefault();
              recall(1);
            } else if (e.key === "ArrowDown" && recalled) {
              e.preventDefault();
              recall(-1);
            } else if (e.key === "Escape" && !working) e.currentTarget.blur();
          }}
        />
      )}
      <div className="composer-row">
        <span className="composer-tools">
          {onAttachments && !blocked && (
            <>
              <button type="button" className="icon-btn composer-attach" aria-label="Attach an image or PDF" title="Attach an image or PDF" onClick={() => picker.current?.click()}>
                <Icon name="plus" size={16} />
              </button>
              <input ref={picker} type="file" hidden multiple accept={ACCEPT.join(",")} onChange={(e) => (e.target.files && attach(e.target.files), (e.target.value = ""))} />
            </>
          )}
          {tools}
        </span>
        {end && <span className="composer-end">{end}</span>}
        {working && onStop && (
          <button type="button" className="round-btn stop" aria-label="Stop" title="Stop" onClick={onStop}>
            <Icon name="stop" size={14} />
          </button>
        )}
        {!blocked && (
          <span className="send-pill" data-disabled={!canSend || undefined}>
            <button type="submit" className="send-go send" aria-label={working ? "Queue the message" : "Send"} title={working ? "Queue" : "Send"} disabled={!canSend}>
              <Icon name="arrow-up" size={16} stroke={1.75} />
            </button>
            {sendMenu && sendMenu.length > 0 && <Menu icon="chevron-down" label="More ways to send" items={sendMenu.map((i) => ({ ...i, disabled: i.disabled || !canSend }))} />}
          </span>
        )}
      </div>
    </form>
  );
}
