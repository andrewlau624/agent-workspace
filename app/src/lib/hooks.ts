import { createContext, useCallback, useContext, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { api } from "../api";
import { cached, forget, register, store, subscribe } from "./cache";
import { reads } from "./topics";
import type { Topic } from "../types";
import { humanError as message } from "./errors";

/** False inside a session that is kept mounted but is not the one on screen (components/shell/Kept.tsx): its keys and commands sleep. */
export const Active = createContext(true);
export const useActive = () => useContext(Active);

export interface Query<T> {
  data: T | undefined;
  error: string | null;
  reload: () => void;
}


/**
 * Loads `fn` and reloads it whenever the backend reports a change to one of `topics`, the tables `fn` reads (every
 * change when omitted). With a `key` the answer lives in the window's cache
 * (lib/cache.ts): a view that mounts again draws the last answer on its first frame and reads again behind it, and
 * `optimistic` can change it ahead of the backend. Keeps the same reference when nothing changed, so a poll that
 * finds no difference re-renders nothing.
 */
let anonymous = 0;

/** The keys whose load is running, each with whether a change came in meanwhile. */
const inFlight = new Map<string, { again: boolean }>();

/**
 * Runs `load` for `key` unless a load of that key is already running; then it only notes that it is wanted again, and
 * one more load runs when the current one ends. A backend call cannot be cancelled, so starting a new one per change
 * piled slow reads up behind each other (hundreds of blocked threads when changes come faster than a read takes).
 */
export function loadOnce(key: string, load: () => Promise<void>): void {
  const running = inFlight.get(key);
  if (running) {
    running.again = true;
    return;
  }
  const entry = { again: false };
  inFlight.set(key, entry);
  void load().finally(() => {
    inFlight.delete(key);
    if (entry.again) loadOnce(key, load);
  });
}

export function useQuery<T>(fn: () => Promise<T>, deps: readonly unknown[], key?: string, topics?: readonly Topic[]): Query<T> {
  const own = useRef("");
  if (!own.current) own.current = `~${++anonymous}`;
  const k = key ?? own.current;
  const data = useSyncExternalStore(useCallback((l: () => void) => subscribe(k, l), [k]), () => cached<T>(k));
  const [error, setError] = useState<string | null>(null);
  const fnRef = useRef(fn);
  fnRef.current = fn;
  useEffect(() => () => void (key === undefined && forget(own.current)), [key]);

  const reload = useCallback(() => {
    let live = true;
    register(k, () => fnRef.current());
    // At most one load of a key at a time; a change during it means one more load after it (`loadOnce`).
    loadOnce(k, () =>
      fnRef.current().then(
        (next) => {
          store(k, next);
          if (live) setError(null);
        },
        (e) => {
          if (live) setError(message(e));
        },
      ),
    );
    return () => {
      live = false;
    };
  }, [k]);

  useEffect(() => {
    let cancel = reload();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const off = api.onChange((change) => {
      if (!reads(topics, change.topics)) return;
      clearTimeout(timer);
      timer = setTimeout(() => {
        cancel();
        cancel = reload();
      }, 80);
    });
    return () => {
      cancel();
      clearTimeout(timer);
      off();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [...deps, k, topics?.join()]);

  return { data, error, reload };
}

export const isTyping = (t: EventTarget | null) => t instanceof HTMLElement && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName));

/**
 * Single-key shortcuts for the view that is on screen. Ignored while typing, while a
 * modifier is held, and while a dialog is open (dialogs own the keyboard).
 */
export function useKeys(map: Record<string, (() => void) | undefined>, on = true) {
  const ref = useRef(map);
  ref.current = map;
  const enabled = useActive() && on;
  useEffect(() => {
    if (!enabled) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey || isTyping(e.target) || document.querySelector("[data-modal]")) return;
      // Enter on a focused button or link belongs to that control, not to the list.
      if (e.key === "Enter" && e.target instanceof HTMLElement && e.target.closest("button, a")) return;
      const handler = ref.current[e.key];
      if (handler) {
        e.preventDefault();
        handler();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [enabled]);
}

/**
 * j/k (and arrows) selection over a list of `count` rows; Enter opens. With `start` -1 no row is
 * selected until the user moves or picks one (lists whose rows open in place); the first move selects the first row.
 */
export function useListNav(count: number, onOpen?: (index: number) => void, enabled = true, start: 0 | -1 = 0) {
  const [index, setIndex] = useState<number>(start);
  const clamped = count === 0 ? 0 : Math.min(index, count - 1);
  const move = (d: number) => setIndex(Math.max(0, Math.min(count - 1, clamped + d)));
  useKeys(
    {
      j: () => move(1),
      k: () => move(-1),
      ArrowDown: () => move(1),
      ArrowUp: () => move(-1),
      Enter: onOpen && count > 0 && clamped >= 0 ? () => onOpen(clamped) : undefined,
    },
    enabled,
  );
  return [clamped, setIndex] as const;
}

/** Runs an action, surfaces a failure through `onError`, and reports busy state. */
export function useAction(onError: (message: string) => void) {
  const [busy, setBusy] = useState(false);
  const run = useCallback(
    async (fn: () => Promise<unknown>) => {
      setBusy(true);
      try {
        await fn();
      } catch (e) {
        onError(message(e));
      } finally {
        setBusy(false);
      }
    },
    [onError],
  );
  return [run, busy] as const;
}

/** A value kept in localStorage under `key` (JSON). The setter takes a value, or a function of the latest one. */
export function useStored<T>(key: string, initial: T) {
  const [value, setValue] = useState<T>(() => {
    try {
      const raw = localStorage.getItem(key);
      return raw === null ? initial : (JSON.parse(raw) as T);
    } catch {
      return initial;
    }
  });
  const latest = useRef(value);
  const set = useCallback(
    (next: T | ((now: T) => T)) => {
      latest.current = typeof next === "function" ? (next as (now: T) => T)(latest.current) : next;
      setValue(latest.current);
      localStorage.setItem(key, JSON.stringify(latest.current));
    },
    [key],
  );
  return [value, set] as const;
}

const FOCUSABLE = 'a[href], button:not(:disabled), input:not(:disabled), textarea:not(:disabled), select:not(:disabled), [tabindex]:not([tabindex="-1"])';
/** Keeps Tab inside `ref` while it is mounted (dialogs, the palette), and gives focus back to where it was on close. */
export function useFocusTrap(ref: React.RefObject<HTMLElement | null>) {
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Tab" || !ref.current) return;
      const items = [...ref.current.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => el.offsetParent !== null);
      if (items.length === 0) return e.preventDefault();
      const first = items[0]!;
      const last = items[items.length - 1]!;
      const inside = ref.current.contains(document.activeElement);
      if (e.shiftKey ? !inside || document.activeElement === first : !inside || document.activeElement === last) {
        e.preventDefault();
        (e.shiftKey ? last : first).focus();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      previous?.focus?.();
    };
  }, [ref]);
}

/** Commands the palette asks the view on screen to carry out (`viewCommand` in components/CommandPalette.tsx). */
export function useViewCommands(map: Record<string, (() => void) | undefined>) {
  const ref = useRef(map);
  ref.current = map;
  const active = useActive();
  useEffect(() => {
    if (!active) return;
    const on = (e: Event) => ref.current[(e as CustomEvent<string>).detail]?.();
    window.addEventListener("cockpit:command", on);
    return () => window.removeEventListener("cockpit:command", on);
  }, [active]);
}
