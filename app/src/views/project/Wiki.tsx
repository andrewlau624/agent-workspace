// A project's wiki: its pages on the left, the page on the right, an ask box under it. The backend is not wired yet
// (api/wiki.ts): until it is, the view says so and shows where things will be.
import { useState } from "react";
import { useApp } from "../../App";
import { wikiApi } from "../../api";
import { Markdown } from "../../components/Markdown";
import { Button, Empty } from "../../components/ui";
import { useQuery } from "../../lib/hooks";
import { ago } from "../../lib/model";
import type { WorkItem } from "../../types";

export function Wiki({ item }: { item: WorkItem }) {
  const app = useApp();
  const status = useQuery(() => wikiApi.status(item.id), [item.id], `wiki:status:${item.id}`);
  const pages = useQuery(() => wikiApi.pages(item.id), [item.id], `wiki:pages:${item.id}`);
  const [picked, setPicked] = useState<string | null>(null);
  const list = pages.data ?? [];
  const current = picked ?? list[0]?.id ?? null;
  const page = useQuery(() => (current ? wikiApi.page(item.id, current) : Promise.resolve(null)), [item.id, current], `wiki:page:${item.id}:${current ?? ""}`);
  const [question, setQuestion] = useState("");
  const [answer, setAnswer] = useState<string | null>(null);
  const generate = () => void wikiApi.generate(item.id).then(() => (status.reload(), pages.reload()), app.fail);
  const ask = () => question.trim() && void wikiApi.ask(item.id, question.trim()).then((a) => setAnswer(a.markdown), app.fail);
  const st = status.data;
  const sections = [...new Set(list.map((p) => p.section))];

  return (
    <div className="wiki" data-wiki>
      <nav className="wiki-tree" aria-label="Wiki pages">
        <div className="wiki-status">
          <span data-stale={(st?.commits_behind ?? 0) > 0 || undefined}>{!st?.generated_at ? "Not generated" : st.generating ? "Generating" : st.commits_behind > 0 ? "Out of date" : `Synced ${ago(st.generated_at)}`}</span>
          <Button onClick={generate} busy={st?.generating}>
            {st?.generated_at ? "Refresh" : "Generate"}
          </Button>
        </div>
        {sections.map((section) => (
          <div key={section} className="wiki-section">
            <span className="wiki-section-label">{section}</span>
            {list
              .filter((p) => p.section === section)
              .map((p) => (
                <button key={p.id} type="button" className="wiki-page-row" data-child={p.parent_id ? true : undefined} aria-current={p.id === current ? "page" : undefined} onClick={() => setPicked(p.id)}>
                  {p.title}
                </button>
              ))}
          </div>
        ))}
      </nav>
      <div className="wiki-main">
        <div className="wiki-page">
          {page.data ? (
            <article className="article">
              <h1 className="page-title">{page.data.title}</h1>
              <Markdown source={page.data.markdown} />
            </article>
          ) : (
            <Empty>The wiki is written from this project's repositories. It has not been generated yet.</Empty>
          )}
          {answer && (
            <article className="article wiki-answer">
              <Markdown source={answer} />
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
          <input className="input" aria-label="Ask the wiki" placeholder="Ask about this project" value={question} onChange={(e) => setQuestion(e.target.value)} disabled={list.length === 0} />
        </form>
      </div>
    </div>
  );
}
