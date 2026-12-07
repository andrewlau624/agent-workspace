// A project's wiki: its page tree on the left, the page on the right. Nothing else on screen: refreshing is in the
// header's Generate menu, asking, rebuilding and removing are behind the page's quiet "…", and a stale page is only a
// dot. Progress arrives through `onWikiProgress`. Pages are artifacts of the project, so they can go on its Canvas.
import { useCallback, useEffect, useMemo, useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Markdown } from "../../components/Markdown";
import { Glyph } from "../../components/glyphs";
import { Empty, Icon, Menu, QueryError } from "../../components/ui";
import { useQuery } from "../../lib/hooks";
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
  const [asking, setAsking] = useState(false);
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


  // Pages name each other as [[slug]]: shown as links that open the page here.
  const titles = useCallback((slug: string) => rows.find((r) => r.slug === slug)?.title ?? null, [rows]);
  const follow = (e: React.MouseEvent) => {
    const slug = (e.target as HTMLElement).closest("a")?.getAttribute("href")?.split("#wiki-page:")[1];
    if (!slug) return;
    e.preventDefault();
    setPicked(slug);
  };
  return (
    <div className="wiki" data-wiki onClickCapture={follow}>
      <nav className="wiki-tree" aria-label="Wiki pages">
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
      </nav>
      <div className="wiki-main">
        <div className="wiki-page">
          {page.data ? (
            <article className="article">
              <header className="wiki-page-head">
                <h1 className="page-title" data-stale={page.data.stale || undefined} title={page.data.stale ? "Out of date" : undefined}>
                  {page.data.title}
                </h1>
                <span className="wiki-page-actions">
                  {generating && (
                    <span className="generate-busy" role="status">
                      <Glyph kind="step-running" />
                      {progress ?? "Writing wiki…"}
                    </span>
                  )}
                  <Menu
                    label="Wiki"
                    items={[
                      { label: "Ask the wiki", icon: "search", disabled: !rows.length, onSelect: () => setAsking(true) },
                      { label: "Place on canvas", icon: "canvas", onSelect: () => place(page.data!.slug) },
                      { label: "Rebuild every page", icon: "refresh", disabled: generating, onSelect: () => generate(true) },
                      { label: "Remove the wiki", icon: "trash", danger: true, disabled: generating, onSelect: remove },
                    ]}
                  />
                </span>
              </header>
              <Markdown source={page.data.markdown} wiki={titles} />
            </article>
          ) : (
            <Empty>
              {generating ? (progress ?? "Writing the wiki…") : "No pages yet"}
            </Empty>
          )}
          {answer && (
            <article className="article wiki-answer">
              <Markdown source={answer.answer} wiki={titles} />

              {answer.citations.length > 0 && (
                <p className="wiki-cites">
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
        {(asking || answer) && (
        <form
          className="wiki-ask"
          onSubmit={(e) => {
            e.preventDefault();
            ask();
          }}
        >
          <Icon name="search" />
          <input
            className="input"
            aria-label="Ask the wiki"
            placeholder="Ask about this project"
            value={question}
            autoFocus
            onChange={(e) => setQuestion(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && (setAnswer(null), setQuestion(""), setAsking(false))}
          />
          <button type="button" className="link" onClick={() => (setAnswer(null), setQuestion(""), setAsking(false))}>
            Close
          </button>
        </form>
        )}
      </div>
    </div>
  );
}
