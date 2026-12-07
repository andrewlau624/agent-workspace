// A panel tab's own actions, listed in the panel's "…" (views/session/Workspace.tsx) instead of a row of buttons
// that the panel's width would cut off.
import { createContext, useContext, useEffect, useRef } from "react";
import type { MenuItem } from "../../../components/ui";

export const PanelMenu = createContext<((items: MenuItem[] | null) => void) | null>(null);

/** Puts `items` in the panel's "…" while the tab is open. False outside the panel: the caller shows them itself. */
export function usePanelMenu(items: MenuItem[]): boolean {
  const set = useContext(PanelMenu);
  const latest = useRef(items);
  latest.current = items;
  // Handed over again only when what the menu shows changes, so a re-render does not loop through the panel.
  const shape = items.map((i) => `${i.label}|${i.icon ?? ""}|${i.disabled ? 1 : 0}|${i.danger ? 1 : 0}|${i.section ?? ""}`).join("\n");
  useEffect(() => {
    set?.(latest.current.map((item, n) => ({ ...item, onSelect: () => latest.current[n]?.onSelect() })));
  }, [set, shape]);
  useEffect(() => (set ? () => set(null) : undefined), [set]);
  return set !== null;
}
