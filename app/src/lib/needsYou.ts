// Moving through what needs the user (`AppState.needsYou`) from the keyboard: one place at a time, in the feed's order.
import type { AttentionItem, Subject } from "../types";
import { sameSubject, subjectKey } from "./remedy";

/** `top`: the first place of the feed. `next` / `previous`: the place after or before the one on screen. */
export type NeedsYouStep = "top" | "next" | "previous";

/** Each place that has something needing the user, once, in the order of its first item. */
export function needsYouPlaces(items: readonly AttentionItem[]): Subject[] {
  const seen = new Set<string>();
  const places: Subject[] = [];
  for (const item of items) {
    const key = subjectKey(item.subject);
    if (seen.has(key)) continue;
    seen.add(key);
    places.push(item.subject);
  }
  return places;
}

/** Where `step` leads from `here` (the place on screen, `shownSubject`), wrapping around at either end. From a place
 *  that is not listed, `next` is the first and `previous` the last. `null` when nothing needs the user. */
export function stepPlace(places: readonly Subject[], here: Subject | null, step: NeedsYouStep): Subject | null {
  if (places.length === 0) return null;
  const at = here ? places.findIndex((p) => sameSubject(p, here)) : -1;
  switch (step) {
    case "top":
      return places[0]!;
    case "next":
      return places[at < 0 ? 0 : (at + 1) % places.length]!;
    case "previous":
      return places[at < 0 ? places.length - 1 : (at - 1 + places.length) % places.length]!;
    default: {
      const unknown: never = step;
      throw new Error(`unknown step ${String(unknown)}`);
    }
  }
}
