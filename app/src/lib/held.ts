// Inbox items whose answer is being held for Undo: hidden everywhere at once, back everywhere if undone.
import { useSyncExternalStore } from "react";

let held: ReadonlySet<string> = new Set();
const listeners = new Set<() => void>();
const set = (next: Set<string>) => {
  held = next;
  listeners.forEach((l) => l());
};
export const hold = (id: string) => set(new Set(held).add(id));
export const release = (id: string) => {
  const next = new Set(held);
  if (next.delete(id)) set(next);
};
const subscribe = (l: () => void) => (listeners.add(l), () => void listeners.delete(l));
export const useHeld = () => useSyncExternalStore(subscribe, () => held);
