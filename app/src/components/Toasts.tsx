import { useCallback, useEffect, useRef, useState } from "react";
import { humanError, remedyOf } from "../lib/errors";
import { remedyAction } from "../lib/remedy";
import { Icon } from "./ui";

export interface Toast {
  id: number;
  text: string;
  tone: "error" | "info";
  action?: { label: string; run: () => void };
  /** Runs when the toast leaves without its action having been taken (an undoable action commits here). */
  onExpire?: () => void;
  /** null: it stays until it is dismissed or its action is taken. */
  ms: number | null;
}

export interface Toaster {
  /** A rejected command, said in one short line. The same line is not stacked twice. An error that says what to
   * do about it (a remedy) carries that as its action and stays until it is taken or dismissed. */
  fail: (error: unknown) => void;
  /** A quiet confirmation, optionally with one action (Undo, Open). */
  notify: (text: string, action?: Toast["action"]) => void;
  /** Says `text` with Undo for five seconds, then runs `commit`. Undo means it never ran. */
  later: (text: string, commit: () => Promise<unknown>, onUndo?: () => void) => void;
}

let seq = 0;
const UNDO_MS = 5000;

export function useToasts(): [Toast[], Toaster, (id: number, acted?: boolean) => void] {
  const [toasts, setToasts] = useState<Toast[]>([]);
  const live = useRef<Toast[]>([]);
  live.current = toasts;
  const dismiss = useCallback((id: number, acted = false) => {
    const toast = live.current.find((t) => t.id === id);
    if (!toast) return;
    live.current = live.current.filter((t) => t.id !== id);
    setToasts(live.current);
    if (!acted) toast.onExpire?.();
  }, []);
  const push = useCallback((t: Omit<Toast, "id">) => {
    if (live.current.some((x) => x.text === t.text && x.tone === t.tone && !x.onExpire)) return;
    // A toast pushed out by newer ones still commits what it was holding.
    live.current.slice(0, -3).forEach((old) => old.onExpire?.());
    live.current = [...live.current.slice(-3), { ...t, id: ++seq }];
    setToasts(live.current);
  }, []);
  const fail = useCallback(function report(error: unknown) {
    const remedy = remedyOf(error);
    push(remedy ? { text: humanError(error), tone: "error", action: remedyAction(remedy, report), ms: null } : { text: humanError(error), tone: "error", ms: 8000 });
  }, [push]);
  const notify = useCallback((text: string, action?: Toast["action"]) => push({ text, tone: "info", action, ms: action ? 6000 : 3000 }), [push]);
  const later = useCallback(
    (text: string, commit: () => Promise<unknown>, onUndo?: () => void) => push({ text, tone: "info", ms: UNDO_MS, action: { label: "Undo", run: () => onUndo?.() }, onExpire: () => void commit().catch((e) => (onUndo?.(), fail(e))) }),
    [push, fail],
  );
  // Anything still waiting to commit when the window goes away is committed, not lost.
  useEffect(() => {
    const flush = () => live.current.forEach((t) => t.onExpire?.());
    window.addEventListener("pagehide", flush);
    return () => window.removeEventListener("pagehide", flush);
  }, []);
  const api = useRef<Toaster>({ fail, notify, later });
  return [toasts, api.current, dismiss];
}

function ToastRow({ toast, onDismiss }: { toast: Toast; onDismiss: (id: number, acted?: boolean) => void }) {
  useEffect(() => {
    if (toast.ms === null) return;
    const timer = setTimeout(() => onDismiss(toast.id), toast.ms);
    return () => clearTimeout(timer);
  }, [toast.id, toast.ms, onDismiss]);
  return (
    <div className={`toast toast-${toast.tone}`} role={toast.tone === "error" ? "alert" : "status"}>
      {toast.tone === "error" && <Icon name="alert" />}
      <span className="toast-text">{toast.text}</span>
      {toast.action && (
        <button type="button" className="toast-action" onClick={() => (toast.action!.run(), onDismiss(toast.id, true))}>
          {toast.action.label}
        </button>
      )}
      {toast.tone === "error" && (
        <button type="button" className="toast-x" aria-label="Dismiss" onClick={() => onDismiss(toast.id)}>
          <Icon name="x" />
        </button>
      )}
    </div>
  );
}

export function Toasts({ toasts, onDismiss }: { toasts: Toast[]; onDismiss: (id: number, acted?: boolean) => void }) {
  if (toasts.length === 0) return null;
  return (
    <div className="toasts">
      {toasts.map((t) => (
        <ToastRow key={t.id} toast={t} onDismiss={onDismiss} />
      ))}
    </div>
  );
}
