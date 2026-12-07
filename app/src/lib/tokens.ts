// The few measures script needs as numbers (drag limits, the terminal's font size) are read from the design tokens in
// styles/tokens.css, so a size is written once. Read them when needed, not at import time: the stylesheet may not be
// applied yet while modules load.
export const cssVar = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();
/** A px token as a number (`--panel-w` → 480). */
export const tokenPx = (name: string) => parseFloat(cssVar(name)) || 0;
