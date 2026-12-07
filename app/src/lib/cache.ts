// What the lists were the last time they were read, kept for the life of the window. A view that comes back draws from
// here on its first frame and asks the backend again behind it (stale-while-revalidate): no blank, no spinner on a revisit.
// A gesture changes the list here first (`optimistic`); the change is laid over whatever the backend says until the call
// settles, then dropped: confirmed by the next read, or simply gone when the call failed (the caller shows the toast).

type Patch = (data: never) => unknown;
interface Entry {
  base: unknown;
  json: string;
  view: unknown;
  overlays: Set<Patch>;
  listeners: Set<() => void>;
  fetch?: () => Promise<unknown>;
}
const entries = new Map<string, Entry>();

function entry(key: string): Entry {
  let e = entries.get(key);
  if (!e) entries.set(key, (e = { base: undefined, json: "", view: undefined, overlays: new Set(), listeners: new Set() }));
  return e;
}
function compute(e: Entry) {
  let view = e.base;
  if (view !== undefined) for (const patch of e.overlays) view = patch(view as never);
  e.view = view;
  e.listeners.forEach((l) => l());
}

export const cached = <T>(key: string): T | undefined => entries.get(key)?.view as T | undefined;
export function subscribe(key: string, listener: () => void) {
  const e = entry(key);
  e.listeners.add(listener);
  return () => void e.listeners.delete(listener);
}
/** What the backend just said. The same answer as last time changes nothing, so a poll that finds no difference redraws nothing. */
export function store(key: string, data: unknown) {
  const e = entry(key);
  const json = JSON.stringify(data);
  if (json === e.json && e.base !== undefined) return;
  e.json = json;
  e.base = data;
  compute(e);
}
export const register = (key: string, fetch: () => Promise<unknown>) => void (entry(key).fetch = fetch);
export const forget = (key: string) => void entries.delete(key);
export function revalidate(key: string): Promise<void> {
  const e = entries.get(key);
  return e?.fetch ? e.fetch().then((data) => store(key, data)) : Promise.resolve();
}

/**
 * Shows `patch` on the list under `key` now, and keeps showing it while `work` runs. When the call succeeds the list is
 * read again and the patch is dropped; when it fails the patch is dropped at once, which is the roll-back.
 * `confirmed` turns the call's answer into the patch shown in between (the real row in place of a stand-in).
 * Returns `work`, so the caller chains its own toast.
 */
export function optimistic<T, R>(key: string, patch: (data: T) => T, work: Promise<R>, confirmed?: (result: R) => (data: T) => T): Promise<R> {
  const e = entry(key);
  let shown = patch as Patch;
  e.overlays.add(shown);
  compute(e);
  const drop = () => {
    if (e.overlays.delete(shown)) compute(e);
  };
  work.then((result) => {
    // What the call answered (a real row for the stand-in) is shown until the list has been read again.
    if (confirmed) {
      e.overlays.delete(shown);
      shown = confirmed(result) as Patch;
      e.overlays.add(shown);
      compute(e);
    }
    return revalidate(key).catch(() => {}).then(drop);
  }, drop);
  return work;
}
