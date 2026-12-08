// Home's dashboard, under the message box. In order: what needs you (the attention feed: what blocks agents, answered
// here, then failures and news you have not seen, each linking to its place), what finished while you were away, what is running, the pull requests in play, tickets nobody has started, and the todos written in project notes.
// A section with nothing in it is not drawn at all. Five rows each, then "Show all".
import { useState, type ReactNode } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { AnswerCard } from "../../components/AnswerCard";
import { Section as LayoutSection } from "../../components/layout";
import { Glyph, sessionGlyph, type GlyphKind } from "../../components/glyphs";
import { prefetchSession } from "../../components/shell/Kept";
import { optimistic } from "../../lib/cache";
import { useQuery } from "../../lib/hooks";
import { ago, prTone, routeHash, sessionPr, sessionRoute, sessionTitle } from "../../lib/model";
import { remedyAction, subjectRoute } from "../../lib/remedy";
import type { AttentionItem, Severity, Session, WorkItem } from "../../types";

const SHOWN = 5;
const prPhrase = (pr: WorkItem) =>
  pr.review_decision === "changes_requested" ? "Changes requested" : (pr.unresolved_threads ?? 0) > 0 ? (pr.unresolved_threads === 1 ? "1 open thread" : `${pr.unresolved_threads} open threads`) : pr.needs_attention ? "Checks failed" : pr.review_decision === "approved" ? "Approved" : pr.review_decision === "review_required" ? "In review" : "Open";

function Row({ href, glyph, title, where, end, warm, action }: { href: string; glyph: ReactNode; title: string; where?: string; end?: string; warm?: string; action?: ReactNode }) {
  return (
    <div className="home-row">
      <a className="home-link" href={href} onPointerEnter={warm ? () => prefetchSession(warm) : undefined} onFocus={warm ? () => prefetchSession(warm) : undefined}>
        <span className="pane-glyph">{glyph}</span>
        <span className="home-title">{title}</span>
        {where && <span className="home-where">{where}</span>}
        {end && <span className="home-end">{end}</span>}
      </a>
      {action}
    </div>
  );
}
function Section<T>({ label, rows, render, action }: { label: string; rows: T[]; render: (row: T) => ReactNode; action?: ReactNode }) {
  const [all, setAll] = useState(false);
  if (rows.length === 0) return null;
  return (
    <LayoutSection className="home-section" data-home={label} title={label} count={rows.length} actions={action}>
      {(all ? rows : rows.slice(0, SHOWN)).map(render)}
      {rows.length > SHOWN && !all && (
        <button type="button" className="home-more" onClick={() => setAll(true)}>
          Show all {rows.length}
        </button>
      )}
    </LayoutSection>
  );
}

const SEVERITY_GLYPH: Record<Severity, GlyphKind> = { blocking: "needs", error: "failed", warning: "unread", info: "unread" };

/** One item of the feed that is not answered here: where it happened, why, and its remedy when it has one. */
function AttentionRow({ item }: { item: AttentionItem }) {
  const app = useApp();
  const route = subjectRoute(item.subject, (id) => app.sessions.find((s) => s.id === id)?.work_item_id ?? null) ?? { view: "home" };
  const remedy = item.remedy ? remedyAction(item.remedy) : null;
  return (
    <Row
      href={routeHash(route)}
      glyph={<Glyph kind={SEVERITY_GLYPH[item.severity]} />}
      title={item.title}
      where={item.reason || undefined}
      end={ago(item.created_at)}
      warm={item.subject.kind === "session" ? item.subject.id : undefined}
      action={
        remedy ? (
          <button type="button" className="btn home-start" onClick={remedy.run}>
            {remedy.label}
          </button>
        ) : undefined
      }
    />
  );
}

interface Todo {
  note: string;
  project: string;
  line: number;
  text: string;
}
const OPEN = /^(\s*[-*]\s+)\[ \]\s+(.*)$/;
/** Unchecked checkboxes in the notes of open projects. Read once, kept, and read again when something changes. */
async function loadTodos(projects: WorkItem[]): Promise<Todo[]> {
  const out: Todo[] = [];
  for (const p of projects.slice(0, 12)) {
    const notes = (await api.artifactsList({ work_item_id: p.id })).filter((a) => a.origin === "user" && a.kind === "markdown").slice(0, 8);
    for (const n of notes) {
      const { content } = await api.artifactRead(n.id);
      content.split("\n").forEach((text, line) => {
        const m = OPEN.exec(text);
        if (m) out.push({ note: n.id, project: p.id, line, text: m[2]! });
      });
    }
  }
  return out;
}

export function HomeBoard() {
  const app = useApp();
  const project = (id: string | null) => (id ? app.items.find((i) => i.id === id)?.title : undefined);
  const blocked = new Set(app.openInbox.flatMap((i) => (i.session_id ? [i.session_id] : [])));
  const sessionRow = (s: Session, end?: string) => <Row key={s.id} href={routeHash(sessionRoute(s))} glyph={<Glyph {...sessionGlyph(s, blocked.has(s.id), app.items)} />} title={sessionTitle(s, app.prompts)} where={project(s.work_item_id)} end={end} warm={s.id} />;

  // A session the feed already lists (it stopped, it has news) is said once, there.
  const flagged = new Set(app.needsYou.flatMap((i) => (i.subject.kind === "session" ? [i.subject.id] : [])));
  const unseen = app.sessions.filter((s) => s.changed_since_seen && s.state !== "working" && s.state !== "background" && !blocked.has(s.id) && !flagged.has(s.id));
  const running = app.sessions.filter((s) => (s.state === "working" || s.state === "background") && !blocked.has(s.id));
  const answerable = new Map(app.openInbox.map((i) => [i.id, i]));
  const prs = app.items.filter((i) => i.kind === "pr" && i.status === "open").sort((a, b) => Number(b.needs_attention) - Number(a.needs_attention) || b.updated_at.localeCompare(a.updated_at));
  // A ticket nobody has started: no session in it, and none in the project it hangs under.
  const started = new Set(app.sessions.map((s) => s.work_item_id));
  const tickets = app.items.filter((i) => i.kind === "issue" && i.status === "open" && !started.has(i.id) && !(i.parent_id && started.has(i.parent_id))).sort((a, b) => b.updated_at.localeCompare(a.updated_at));
  const projects = app.items.filter((i) => i.source === "manual" && i.status === "open" && !i.parent_id);
  const todos = useQuery(() => loadTodos(projects), [projects.map((p) => p.id).join(" ")], "todos");
  const prHref = (pr: WorkItem) => {
    const s = app.sessions.find((x) => sessionPr(x, app.items)?.id === pr.id);
    return routeHash(s ? sessionRoute(s) : { view: "item", id: pr.parent_id ?? pr.id, tab: `p:${pr.id}` });
  };
  const markAll = () => {
    const ids = unseen.map((s) => s.id);
    optimistic<Session[], unknown>("sessions", (list) => list.map((s) => (ids.includes(s.id) ? { ...s, changed_since_seen: false } : s)), Promise.all(ids.map((id) => api.sessionMarkSeen(id)))).catch(app.fail);
  };
  const tick = (t: Todo) =>
    optimistic<Todo[], unknown>(
      "todos",
      (list) => list.filter((x) => !(x.note === t.note && x.line === t.line)),
      api.artifactRead(t.note).then(({ content }) => {
        const lines = content.split("\n");
        if (OPEN.test(lines[t.line] ?? "")) lines[t.line] = lines[t.line]!.replace("[ ]", "[x]");
        return api.artifactUpdate(t.note, { markdown: lines.join("\n") });
      }),
    ).catch(app.fail);

  return (
    <div className="home-board" data-home-board>
      <Section
        label="Needs you"
        rows={app.needsYou}
        render={(i) => {
          const blocker = i.inbox_item_id ? answerable.get(i.inbox_item_id) : undefined;
          return blocker ? <AnswerCard key={i.key} item={blocker} variant="inline" /> : <AttentionRow key={i.key} item={i} />;
        }}
      />
      <Section
        label="Finished, unseen"
        rows={unseen}
        render={(s) => sessionRow(s, s.state === "failed" ? "Failed" : ago(s.updated_at))}
        action={
          <button type="button" className="home-action" onClick={markAll}>
            Mark all seen
          </button>
        }
      />
      <Section label="Running" rows={running} render={(s) => sessionRow(s, s.state === "background" ? "In the background" : ago(s.started_at))} />
      <Section
        label="Pull requests"
        rows={prs}
        render={(pr) => (
          <Row
            key={pr.id}
            href={prHref(pr)}
            glyph={<Glyph kind="pr" tone={prTone(pr)} />}
            title={pr.title}
            where={pr.repo && pr.number ? `${pr.repo.split("/").pop()} #${pr.number}` : undefined}
            end={prPhrase(pr)}
            action={
              pr.needs_attention ? (
                <button type="button" className="btn home-start" onClick={() => void app.startWork(pr).catch(app.fail)}>
                  Fix checks
                </button>
              ) : undefined
            }
          />
        )}
      />
      <Section
        label="Tickets"
        rows={tickets}
        render={(t) => (
          <Row
            key={t.id}
            href={routeHash({ view: "item", id: t.parent_id ?? t.id })}
            glyph={<Glyph kind={t.changed_since_seen ? "unread" : "idle"} />}
            title={t.title}
            where={t.repo && t.number ? `${t.repo.split("/").pop()} #${t.number}` : undefined}
            action={
              <button type="button" className="btn home-start" onClick={() => void app.startWork(t).catch(app.fail)}>
                Start
              </button>
            }
          />
        )}
      />
      <Section
        label="Todos"
        rows={todos.data ?? []}
        render={(t) => (
          <div key={`${t.note}:${t.line}`} className="home-row">
            <input type="checkbox" className="home-check" aria-label={`Done: ${t.text}`} onChange={() => tick(t)} />
            <a className="home-link" href={routeHash({ view: "item", id: t.project, tab: `a:${t.note}` })}>
              <span className="home-title">{t.text}</span>
              <span className="home-where">{project(t.project)}</span>
            </a>
          </div>
        )}
      />
    </div>
  );
}
