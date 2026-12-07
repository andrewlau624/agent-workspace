import DOMPurify from "dompurify";
import { marked } from "marked";
import { memo, useEffect, useMemo, useRef } from "react";
import { currentTheme } from "../lib/theme";

const FENCE = /```mermaid\n([\s\S]*?)```/g;
const WIKILINK = /\[\[([a-z0-9-]+)\]\]/g;
let diagramSeq = 0;

/** A wiki page's title by its slug, or null when there is no such page. */
export type WikiTitles = (slug: string) => string | null;

/**
 * Wiki pages name each other as [[slug]]. With `wiki`, a known page becomes a link to `#wiki-page:<slug>` (the Wiki
 * view opens it); anywhere else, or for an unknown page, the slug is said as words. A raw [[slug]] never shows.
 */
function resolveWikilinks(source: string, wiki?: WikiTitles): string {
  return source.replace(WIKILINK, (_, slug: string) => {
    const title = wiki?.(slug);
    return title ? `[${title}](#wiki-page:${slug})` : slug.replace(/-/g, " ");
  });
}

/** Transcript and artifact text is agent output: always sanitized before it reaches the DOM. */
function toHtml(source: string, wiki?: WikiTitles): string {
  const withSlots = resolveWikilinks(source, wiki).replace(FENCE, (_, code: string) => `<div class="diagram" data-diagram="${encodeURIComponent(code)}"></div>`);
  return DOMPurify.sanitize(marked.parse(withSlots, { async: false, gfm: true, breaks: false }), { ADD_ATTR: ["data-diagram"] });
}

async function renderDiagrams(root: HTMLElement) {
  const slots = [...root.querySelectorAll<HTMLElement>("[data-diagram]:not([data-done])")];
  if (!slots.length) return;
  // Mermaid is ~1 MB of JS: it is fetched only here, the first time a diagram is on screen.
  const { default: mermaid } = await import("mermaid");
  mermaid.initialize({ startOnLoad: false, securityLevel: "strict", theme: currentTheme() === "dark" ? "dark" : "neutral", fontFamily: "IBM Plex Sans, system-ui, sans-serif" });
  for (const slot of slots) {
    slot.dataset.done = "1";
    const code = decodeURIComponent(slot.dataset.diagram ?? "");
    try {
      const { svg } = await mermaid.render(`diagram-${diagramSeq++}`, code);
      slot.innerHTML = svg;
    } catch (e) {
      slot.classList.add("diagram-failed");
      slot.textContent = `Diagram could not be rendered: ${e instanceof Error ? e.message : String(e)}\n\n${code}`;
    }
  }
}

export const hasDiagram = (source: string) => source.includes("```mermaid");

export const Markdown = memo(function Markdown({ source, className = "", wiki }: { source: string; className?: string; wiki?: WikiTitles }) {
  const ref = useRef<HTMLDivElement>(null);
  const html = useMemo(() => toHtml(source, wiki), [source, wiki]);

  useEffect(() => {
    if (ref.current && hasDiagram(source)) void renderDiagrams(ref.current);
  }, [html, source]);
  return <div ref={ref} className={`md ${className}`} dangerouslySetInnerHTML={{ __html: html }} />;
});
