import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { CYCLE_EVENT } from "../../lib/modes";
import { Icon } from "../../components/ui";
import { isTyping } from "../../lib/hooks";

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
  /** Quiet controls on the left of the bottom row (folder, model, context meter). */
  tools?: ReactNode;
  focusOnMount?: boolean;
}

/**
 * The floating message box. Enter sends, Shift+Enter is a new line. While a turn runs, Esc twice or ⌘. stops it.
 * Typing anywhere on the page lands here: no letter is ever a shortcut while a message box is on screen.
 */
export function Composer({ value, onChange, onSend, placeholder, working, onStop, busy, blocked, tools, focusOnMount }: ComposerProps) {
  const input = useRef<HTMLTextAreaElement>(null);
  const escAt = useRef(0);

  useEffect(() => {
    if (focusOnMount) input.current?.focus();
  }, [focusOnMount]);

  // The box is as tall as its text, wrapped lines included.
  useLayoutEffect(() => {
    const el = input.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight}px`;
  }, [value]);

  const stop = useRef(onStop);
  stop.current = working ? onStop : undefined;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (document.querySelector("[data-modal]")) return;
      if ((e.metaKey || e.ctrlKey) && e.key === ".") return void (stop.current && (e.preventDefault(), stop.current()));
      if (e.key === "Escape" && stop.current && (!isTyping(e.target) || e.target === input.current)) {
        if (Date.now() - escAt.current < 700) (e.preventDefault(), stop.current());
        escAt.current = Date.now();
        return;
      }
      // A printable key pressed with nothing focused belongs to the message.
      if (e.metaKey || e.ctrlKey || e.altKey || e.isComposing || e.key.length !== 1 || isTyping(e.target) || !input.current) return;
      // An answer card keeps its own keys; Space on a focused control presses that control.
      if (e.target instanceof HTMLElement && (e.target.closest("[data-ask], .menu-pop") || (e.key === " " && e.target.closest("button, a, [role='button'], [role='tab']")))) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      const key = e.key;
      onChange((now) => now + key);
      input.current.focus();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return (
    <form
      className="composer"
      data-composer
      onSubmit={(e) => {
        e.preventDefault();
        onSend();
      }}
      onClick={(e) => e.target === e.currentTarget && input.current?.focus()}
    >
      {blocked ? (
        <p className="composer-note">{blocked}</p>
      ) : (
        <textarea
          ref={input}
          className="composer-input"
          rows={1}
          placeholder={placeholder}
          aria-label="Message"
          value={value}
          onChange={(e) => onChange(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              onSend();
            } else if (e.key === "Tab" && e.shiftKey) {
              // As in Claude Code: the next permission mode (ModeMenu listens).
              e.preventDefault();
              window.dispatchEvent(new Event(CYCLE_EVENT));
            } else if (e.key === "Escape" && !working) e.currentTarget.blur();
          }}
        />
      )}
      <div className="composer-row">
        <span className="composer-tools">{tools}</span>
        {working && onStop && (
          <button type="button" className="round-btn stop" aria-label="Stop" title="Stop" onClick={onStop}>
            <Icon name="stop" size={14} />
          </button>
        )}
        {!blocked && (
          <button type="submit" className="round-btn send" aria-label="Send" title="Send" disabled={!value.trim() || busy}>
            <Icon name="arrow-up" size={16} />
          </button>
        )}
      </div>
    </form>
  );
}
