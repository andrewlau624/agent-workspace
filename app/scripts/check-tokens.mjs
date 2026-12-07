#!/usr/bin/env node
// Fails the build when a design value is written by hand instead of taken from app/src/styles/tokens.css.
// `bun run build` runs this first. Prints file:line for every violation and exits 1 if there is any.
//
// What counts as a raw value (outside tokens.css):
//   CSS (*.css)   a non-zero px or rem length; a hex colour in a declaration; a numeric font-weight
//                 (`font-weight: 600`, or a number leading a `font:` shorthand).
//   TSX (*.tsx)   a px/rem length or a hex colour inside a string or template literal; a numeric fontWeight;
//                 a number literal given to a length key of an object (style objects: width, padding, fontSize…);
//                 a number literal given to a `width`, `height` or `size` JSX attribute.
// Allowed everywhere: 0, %, fr, vw/vh, em/ch, unitless numbers (line-height in CSS is still policed by review:
// use --lh-*), durations, and numbers that are not lengths.
//
// SVG geometry is not a CSS value. viewBox, d, points, cx/cy/r, x/y, rx/ry, x1…y2, strokeWidth and dash arrays are
// never inspected (they are coordinates in the icon's own grid). `width`/`height` attributes are geometry on SVG shape
// elements (rect, image, use, pattern, mask, foreignObject, filter…), so they are skipped there. The outer <svg> takes
// its rendered size from CSS (.icon-sm/md/lg), never from a number. Canvas world coordinates (node.x, ASK_W…) are data
// held in variables, not literals, so they pass by construction.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../src/", import.meta.url));

// Explicit exceptions: [file (relative to app/src), regex the offending line must match, reason]. Keep this at ≤ 5.
const EXCEPTIONS = [
  // (none)
];

const SVG_GEOMETRY = /^(rect|image|use|pattern|mask|clipPath|foreignObject|filter|fe[A-Z]\w*|marker|symbol)$/;
const LENGTH_KEYS =
  "width|height|minWidth|maxWidth|minHeight|maxHeight|padding|paddingTop|paddingRight|paddingBottom|paddingLeft|paddingInline|paddingBlock|margin|marginTop|marginRight|marginBottom|marginLeft|marginInline|marginBlock|gap|rowGap|columnGap|top|right|bottom|left|inset|fontSize|lineHeight|letterSpacing|borderRadius|borderWidth|flexBasis|outlineOffset|outlineWidth";

const RAW_LEN = /(?<![\w.#-])(-?(?:\d+\.?\d*|\.\d+))(px|rem)\b/g;
const HEX = /#(?:[0-9a-fA-F]{3,4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})\b/g;

function walk(dir, out = []) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) walk(p, out);
    else if (/\.(css|tsx)$/.test(name) && name !== "tokens.css") out.push(p);
  }
  return out;
}

/** Blanks comments while keeping line breaks, so line numbers still match. */
function stripComments(text, css) {
  const re = css ? /\/\*[\s\S]*?\*\//g : /\/\*[\s\S]*?\*\/|(?<![:"'`\\])\/\/[^\n]*/g;
  return text.replace(re, (m) => m.replace(/[^\n]/g, " "));
}

const nonZero = (n) => Number(n) !== 0;
const violations = [];
const report = (file, text, index, what) => {
  const line = text.slice(0, index).split("\n").length;
  const src = text.split("\n")[line - 1];
  const rel = relative(root, file).split(sep).join("/");
  if (EXCEPTIONS.some(([f, re]) => f === rel && re.test(src))) return;
  violations.push(`src/${rel}:${line}  ${what}  │ ${src.trim().slice(0, 140)}`);
};

function checkCss(file, raw) {
  const text = stripComments(raw, true);
  for (const m of text.matchAll(RAW_LEN)) if (nonZero(m[1])) report(file, raw, m.index, `raw ${m[0]}`);
  // Hex only inside a declaration value (after a colon, before ; or }), so #id selectors never trip it.
  for (const d of text.matchAll(/:[^;{}]*/g)) for (const h of d[0].matchAll(HEX)) report(file, raw, d.index + h.index, `hex ${h[0]}`);
  for (const m of text.matchAll(/font-weight\s*:\s*\d/g)) report(file, raw, m.index, "numeric font-weight");
  for (const m of text.matchAll(/(?<![\w-])font\s*:\s*\d/g)) report(file, raw, m.index, "numeric weight in font shorthand");
}

function tagBefore(text, index) {
  const open = text.lastIndexOf("<", index);
  const m = /^<([A-Za-z][\w.]*)/.exec(text.slice(open, open + 40));
  return m ? m[1] : "";
}

function checkTsx(file, raw) {
  const text = stripComments(raw, false);
  // Strings and templates: lengths and hex colours.
  for (const s of text.matchAll(/"(?:[^"\\\n]|\\.)*"|'(?:[^'\\\n]|\\.)*'|`(?:[^`\\]|\\.)*`/g)) {
    for (const m of s[0].matchAll(RAW_LEN)) if (nonZero(m[1])) report(file, raw, s.index + m.index, `raw ${m[0]}`);
    const hex = /^["'`]#(?:[0-9a-fA-F]{3,4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})["'`]$/.test(s[0]) ? [s[0].slice(1, -1)] : [];
    for (const h of s[0].matchAll(/(?:^["'`]|[\s(,:])(#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8}))\b(?=[\s),;"'`]|$)/g)) hex.push(h[1]);
    for (const h of new Set(hex)) report(file, raw, s.index, `hex ${h}`);
  }
  for (const m of text.matchAll(/fontWeight\s*:\s*["'`]?\d/g)) report(file, raw, m.index, "numeric fontWeight");
  for (const m of text.matchAll(new RegExp(`(?<![\\w.])(${LENGTH_KEYS})\\s*:\\s*(-?(?:\\d+\\.?\\d*|\\.\\d+))(?![\\w.])`, "g")))
    if (nonZero(m[2])) report(file, raw, m.index, `number ${m[0]} becomes px`);
  for (const m of text.matchAll(/\s(width|height|size)=(?:\{\s*(-?[\d.]+)\s*\}|"(-?[\d.]+)")/g)) {
    if (!nonZero(m[2] ?? m[3])) continue;
    if (SVG_GEOMETRY.test(tagBefore(text, m.index))) continue;
    report(file, raw, m.index + 1, `number ${m[0].trim()} becomes px`);
  }
}

for (const file of walk(root)) {
  const raw = readFileSync(file, "utf8");
  if (file.endsWith(".css")) {
    checkCss(file, raw);
    // An unclosed block silently swallows every rule after it.
    const depth = raw.replace(/\/\*[\s\S]*?\*\//g, "").split("").reduce((d, c) => (d < 0 ? d : c === "{" ? d + 1 : c === "}" ? d - 1 : d), 0);
    if (depth !== 0) violations.push(`src/${relative(root, file)}  unbalanced braces (${depth > 0 ? "a block is never closed" : "a stray }"})`);
  }
  else checkTsx(file, raw);
}

if (EXCEPTIONS.length > 5) violations.push(`scripts/check-tokens.mjs  the exception list has ${EXCEPTIONS.length} entries; the limit is 5`);
if (violations.length) {
  console.error(`check-tokens: ${violations.length} raw value(s) outside app/src/styles/tokens.css\n`);
  for (const v of violations) console.error(v);
  console.error("\nUse a token from app/src/styles/tokens.css (add one there if the scale truly lacks it).");
  process.exit(1);
}
console.log("check-tokens: ok");
