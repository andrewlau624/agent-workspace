// A project's wiki: its page tree on the left, the page on the right, an ask box under it, and where the wiki is
// written from. Generate writes it (a model run), Refresh rewrites only stale pages; both report progress through
// `onWikiProgress`. Pages are artifacts of the project, so "Place on canvas" puts one on its Canvas.
import { useEffect, useMemo, useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Markdown } from "../../components/Markdown";
import { Button, Empty, Icon, Menu, QueryError } from "../../components/ui";
import { useQuery } from "../../lib/hooks";
import { ago } from "../../lib/model";
import type { WikiNode } from "../../rrw/types";
import type { WorkItem } from "../../types";

interface Row extends WikiNode {
  depth: number;
}

/** The tree as the flat rows the nav shows, parents before their children. */
function rowsOf(nodes: WikiNode[], depth = 0): Row[] {
  return nodes.flatMap((n) => [{ ...n, depth }, ...rowsOf(n.children, depth + 1)]);
}

export function Wiki({ item }: { item: WorkItem }) {
  const app = useApp();
  const status = useQuery(() => api.wikiStatus(item.id), [item.id], `wiki:status:${item.id}`);
  const tree = useQuery(() => api.wikiTree(item.id), [item.id], `wiki:tree:${item.id}`);
  const [picked, setPicked] = useState<string | null>(null);
  const rows = useMemo(() => rowsOf(tree.data ?? []), [tree.data]);
  const current = picked ?? rows[0]?.slug ?? null;
  const page = useQuery(() => (current ? api.wikiPage(item.id, current) : Promise.resolve(null)), [item.id, current], `wiki:page:${item.id}:${current ?? ""}`);
  const [question, setQuestion] = useState("");
  const [answer, setAnswer] = useState<{ answer: string; citations: { page: string | null; title: string | null; file: string | null }[] } | null>(null);
  const [progress, setProgress] = useState<string | null>(null);
  const st = status.data;
  const generating = st?.status === "generating" || progress !== null;

  useEffect(() => {
    const off = api.onWikiProgress((p) => {
      if (p.work_item_id !== item.id) return;
      setProgress(p.phase === "finished" ? null : p.label);
      if (p.phase === "finished") {
        status.reload();
        tree.reload();
        page.reload();
      }
    });
    return off;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [item.id]);

  const reload = () => (status.reload(), tree.reload(), page.reload());
  const generate = (full = false) =>
    void api.wikiGenerate({ work_item_id: item.id, full }).then(reload, (e) => {
      setProgress(null);
      app.fail(e);
    });
  const ask = () =>
    question.trim() &&
    void api.wikiAsk(item.id, question.trim()).then((a) => setAnswer({ answer: a.answer, citations: a.citations }), app.fail);
  const place = (slug: string) =>
    void api
      .wikiPlace(item.id, slug, 80 + Math.round(Math.random() * 240), 80 + Math.round(Math.random() * 160))
      .then(() => app.notify("Placed on the canvas", { label: "Open Canvas", run: () => app.go({ view: "item", id: item.id, tab: "canvas" }) }), app.fail);
  const remove = () =>
    window.confirm("Remove this project's wiki? Its pages, artifacts and canvas boxes go.") &&
    void api.wikiDelete(item.id).then(() => (setPicked(null), setAnswer(null), reload()), app.fail);

  const state = progress ?? (!st || st.status === "empty" ? "Not generated" : st.status === "generating" ? "Generating" : st.status === "failed" ? "Failed" : st.stale ? "Out of date" : `Synced ${st.synced_at ? ago(st.synced_at) : "just now"}`);
  const stale = st?.stale || (st?.stale_pages.length ?? 0) > 0;

  // Pages name each other as [[slug]]: shown as links that open the page here.
  const linked = (markdown: string) => markdown.replace(/\[\[([a-z0-9-]+)\]\]/g, (whole, slug: string) => { const to = rows.find((r) => r.slug === slug); return to ? `[${to.title}](#wiki-page:${slug})` : whole; });
  const follow = (e: React.MouseEvent) => {
    const slug = (e.target as HTMLElement).closest("a")?.getAttribute("href")?.split("#wiki-page:")[1];
    if (!slug) return;
    e.preventDefault();
    setPicked(slug);
  };
  return (
    <div className="wiki" data-wiki onClickCapture={follow}>
      <nav className="wiki-tree" aria-label="Wiki pages">
        <div className="wiki-status">
          <span data-stale={stale || undefined} title={st?.error ?? undefined}>
            {state}
          </span>
          <Button onClick={() => generate(false)} busy={generating} disabled={generating}>
            {st?.status === "ready" || st?.status === "generating" ? "Refresh" : "Generate"}
          </Button>
          <Menu
            label="Wiki"
            items={[
              { label: "Rebuild every page", icon: "refresh", disabled: generating, onSelect: () => generate(true) },
              { label: "Remove the wiki", icon: "trash", danger: true, disabled: generating, onSelect: remove },
            ]}
          />
        </div>
        {st && st.status !== "empty" && (
          <p className="set-note wiki-meta">
            {[st.synced_at && st.stale ? `Written ${ago(st.synced_at)}` : null, `${st.page_count} ${st.page_count === 1 ? "page" : "pages"}`, st.stale_pages.length > 0 ? `${st.stale_pages.length} out of date` : null, st.cost_usd > 0 ? `$${st.cost_usd.toFixed(2)}` : null].filter(Boolean).join(" · ")}
          </p>
        )}
        <QueryError error={status.error ?? tree.error} retry={reload} />
        {st?.status === "failed" && st.error && <p className="load-error">{st.error}</p>}
        {rows.map((p) => (
          <button
            key={p.slug}
            type="button"
            className="wiki-page-row"
            data-child={p.depth > 0 || undefined}
            data-stale={p.stale || undefined}
            aria-current={p.slug === current ? "page" : undefined}
            style={p.depth > 0 ? ({ "--depth": p.depth } as React.CSSProperties) : undefined}
            onClick={() => setPicked(p.slug)}
          >
            <span className="wiki-page-title">{p.title}</span>
          </button>
        ))}
        {!rows.length && st && st.status !== "empty" && <p className="pane-empty">No pages yet</p>}
        {st && st.sources.length > 0 && (
          <div className="wiki-sources" title="The wiki is written from these, each at the version the pages have">
            <span className="wiki-section-label">Written from</span>
            {st.sources.map((s) => (
              <span key={s.key} className="wiki-source" data-covered={s.covered || undefined} title={s.path ?? s.version}>
                {s.label}
              </span>
            ))}
          </div>
        )}
      </nav>
      <div className="wiki-main">
        <div className="wiki-page">
          {page.data ? (
            <article className="article">
              <header className="wiki-page-head">
                <h1 className="page-title">{page.data.title}</h1>
                <span className="wiki-page-actions">
                  {page.data.stale && <span className="tag" data-stale>Out of date</span>}
                  <Button variant="ghost" icon="canvas" onClick={() => void place(page.data!.slug)}>
                    Place on canvas
                  </Button>
                </span>
              </header>
              {page.data.sources.length > 0 && <p className="wiki-page-sources">{page.data.sources.join(" · ")}</p>}
              <Markdown source={linked(page.data.markdown)} />
            </article>
          ) : (
            <Empty>
              {generating ? "Writing the wiki…" : "The wiki is written from this project's repositories, notes, sessions and pull requests. Generate it to start."}
            </Empty>
          )}
          {answer && (
            <article className="article wiki-answer">
              <Markdown source={linked(answer.answer)} />
              {answer.citations.length > 0 && (
                <p className="wiki-cites">
                  From
                  {answer.citations.map((c, i) => (
                    <button key={i} type="button" className="link" onClick={() => c.page && setPicked(c.page)} disabled={!c.page}>
                      {c.title ?? c.file ?? c.page}
                    </button>
                  ))}
                </p>
              )}
            </article>
          )}
        </div>
        <form
          className="wiki-ask"
          onSubmit={(e) => {
            e.preventDefault();
            ask();
          }}
        >
          <Icon name="search" />
          <input className="input" aria-label="Ask the wiki" placeholder="Ask about this project" value={question} onChange={(e) => setQuestion(e.target.value)} disabled={!rows.length} />
          {answer && (
            <button type="button" className="link" onClick={() => (setAnswer(null), setQuestion(""))}>
              Clear
            </button>
          )}
        </form>
      </div>
    </div>
  );
}
