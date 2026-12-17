// Home's dashboard, under the message box. In order: what needs you (the attention feed: what blocks agents, answered
// here, then failures and news you have not seen, each linking to its place), what finished while you were away, what is
// running, the pull requests in play, the work to pick up (your issues and pull requests nobody has started, review
// requests, your Linear issues), and the todos written in project notes.
// A section with nothing in it is not drawn at all. Five rows each, then "Show all".
import { useState, type ReactNode } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { AddressAction } from "../../components/AddressAction";
import { AnswerCard } from "../../components/AnswerCard";
import { Section as LayoutSection } from "../../components/layout";
import { Glyph, sessionGlyph, type GlyphKind } from "../../components/glyphs";
import { SessionMenu } from "../../components/SessionMenu";
import { TouchedChip } from "../../components/TouchedChip";
import { prefetchSession } from "../../components/shell/Kept";
import { InlineEdit, Menu } from "../../components/ui";
import { optimistic } from "../../lib/cache";
import { byFreshness, cycleLabel, type Freshness } from "../../lib/freshness";
import { useAction, useQuery } from "../../lib/hooks";
import { INTENT_LABEL, prIntents, startIntent } from "../../lib/intent";
import { ago, groupWhere, homeSplit, openStop, prGroups, prTone, routeHash, runningCallLine, runningRuns, runRoute, sessionRoute, sessionTitle, stopLine, touchedBy } from "../../lib/model";
import { remedyAction, subjectRoute } from "../../lib/remedy";
import { useNow } from "../session/Work";
import type { SourceCandidate } from "../../sourcesApi";
import type { AttentionItem, Severity, Session, WorkItem, WorkflowRun } from "../../types";

const SHOWN = 5;
/** How many recent runs Home reads to find the ones in progress. */
const RUNS = 50;
const prPhrase = (pr: WorkItem) =>
  pr.review_decision === "changes_requested" ? "Changes requested" : (pr.unresolved_threads ?? 0) > 0 ? (pr.unresolved_threads === 1 ? "1 open thread" : `${pr.unresolved_threads} open threads`) : pr.checks_failed > 0 ? "Checks failed" : pr.merge_state === "blocked" ? "Cannot merge yet" : pr.review_decision === "approved" ? "Approved" : pr.review_decision === "review_required" ? "In review" : "Open";

function Row({ href, glyph, title, where, after, end, age, warm, action, menu }: { href: string; glyph: ReactNode; title: string; where?: string; /** A quiet mark after `where`, never clipped by it. */ after?: ReactNode; end?: string; age?: string; warm?: string; action?: ReactNode; /** The row's "…", shown on hover. */ menu?: ReactNode }) {
  return (
    <div className="home-row">
      <a className="home-link" href={href} {...(href.startsWith("http") ? { target: "_blank", rel: "noreferrer" } : {})} onPointerEnter={warm ? () => prefetchSession(warm) : undefined} onFocus={warm ? () => prefetchSession(warm) : undefined}>
        <span className="pane-glyph">{glyph}</span>
        <span className="home-title">{title}</span>
        {where && <span className="home-where">{where}</span>}
        {after}
        {end && <span className="home-end">{end}</span>}
        {age && (
          <span className="home-age" title="Since its last activity">
            {age}
          </span>
        )}
      </a>
      {action}
      {menu}
    </div>
  );
}
/** A session on Home, with the same "…" it has everywhere; "Rename" turns its title into the field. */
function SessionHomeRow({ session, blocked, where, end }: { session: Session; blocked: boolean; where?: string; end?: string }) {
  const app = useApp();
  const [renaming, setRenaming] = useState(false);
  const title = sessionTitle(session, app.prompts);
  // A running session says the call its turn waits on, and for how long, in place of its age.
  const now = useNow(Boolean(session.running_call));
  if (renaming)
    return (
      <div className="home-row">
        <InlineEdit value={title} label="Name" editing onSave={(next) => (setRenaming(false), app.renameSession(session, next))} onCancel={() => setRenaming(false)} />
      </div>
    );
  return <Row href={routeHash(sessionRoute(session))} glyph={<Glyph {...sessionGlyph(session, blocked, app.sessionPrs(session.id), app.sessionFeatureBranch(session.id))} />} title={title} where={where} end={runningCallLine(session, now) ?? end} warm={session.id} action={<SessionMenu session={session} onRename={() => setRenaming(true)} />} />;
}
/** An automation run in progress: its title is the automation, it opens the run (its session, else the automation); its "…" opens the automation. */
function RunHomeRow({ run, where }: { run: WorkflowRun; where?: string }) {
  const app = useApp();
  const menu = <Menu items={[{ label: "Open automation", onSelect: () => app.go({ view: "automations", name: run.workflow }) }]} />;
  return <Row href={routeHash(runRoute(run))} glyph={<Glyph kind="working" />} title={run.workflow} where={where} end={ago(run.started_at)} action={menu} />;
}
/** `older`: rows that went quiet, folded at the end behind "Older (N)"; counted, never dropped. */
function Section<T>({ label, rows, render, action, older = [] }: { label: string; rows: T[]; render: (row: T) => ReactNode; action?: ReactNode; older?: T[] }) {
  const [all, setAll] = useState(false);
  const [showOlder, setShowOlder] = useState(false);
  if (rows.length === 0 && older.length === 0) return null;
  return (
    <LayoutSection className="home-section" data-home={label} title={label} count={rows.length} actions={action}>
      {(all ? rows : rows.slice(0, SHOWN)).map(render)}
      {rows.length > SHOWN && !all && (
        <button type="button" className="home-more" onClick={() => setAll(true)}>
          Show all {rows.length}
        </button>
      )}
      {older.length > 0 && (
        <button type="button" className="home-more" aria-expanded={showOlder} onClick={() => setShowOlder(!showOlder)}>
          {showOlder ? "Hide older" : `Older (${older.length})`}
        </button>
      )}
      {showOlder && older.map(render)}
    </LayoutSection>
  );
}

/** One row of "To pick up": an issue or pull request of yours nobody works on, or one of your Linear issues. */
type Pickup = { kind: "item"; item: WorkItem } | { kind: "linear"; issue: SourceCandidate };

/** What "To pick up" orders by: a Linear ticket's cycle and last change, an item's last activity. */
function pickupFreshness(p: Pickup): Freshness {
  return p.kind === "item" ? { phase: null, at: p.item.activity_at, stale: p.item.stale } : { phase: p.issue.cycle_phase, at: p.issue.updated_at, stale: p.issue.stale };
}

/** Start on a Linear issue: a project named after it, the issue as its source, then a session that explains it. */
function LinearStart({ issue }: { issue: SourceCandidate }) {
  const app = useApp();
  const [act, busy] = useAction(app.fail);
  const start = () =>
    act(async () => {
      const project = optimistic<WorkItem[], WorkItem>("items", (list) => list, api.projectCreate({ title: issue.title }), (made) => (list) => [made, ...list.filter((i) => i.id !== made.id)]);
      const made = await project;
      await api.projectSourceAdd(made.id, issue.url, issue.title, issue.state ?? undefined);
      await app.startWork(made.id, "explain");
    });
  return (
    <button type="button" className="btn home-start" disabled={busy} aria-busy={busy || undefined} onClick={() => void start()}>
      {INTENT_LABEL.explain}
    </button>
  );
}

const SEVERITY_GLYPH: Record<Severity, GlyphKind> = { blocking: "needs", error: "failed", warning: "unread", info: "unread" };

/** Clears feed items until they happen again; the feed reads itself again when the table changes. */
const dismiss = (keys: string[], fail: (e: unknown) => void) => void api.attentionDismiss(keys).catch(fail);

/** One item of the feed that is not answered here: where it happened, why, and its remedy when it has one. */
function AttentionRow({ item }: { item: AttentionItem }) {
  const app = useApp();
  const route = subjectRoute(item.subject, (id) => app.sessions.find((s) => s.id === id)?.work_item_id ?? null) ?? { view: "home" };
  const remedy = item.remedy ? remedyAction(item.remedy, app.fail) : null;
  return (
    <Row
      href={routeHash(route)}
      glyph={<Glyph kind={SEVERITY_GLYPH[item.severity]} />}
      title={item.title}
      where={item.reason || undefined}
      end={ago(item.created_at)}
      warm={item.subject.kind === "session" ? item.subject.id : undefined}
      menu={<Menu items={[{ label: "Dismiss", onSelect: () => dismiss([item.key], app.fail) }]} />}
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
  const runs = useQuery(() => api.runsRecent(RUNS), []);
  const blocked = new Set(app.openInbox.flatMap((i) => (i.session_id ? [i.session_id] : [])));
  const sessionRow = (s: Session, end?: string) => <SessionHomeRow key={s.id} session={s} blocked={blocked.has(s.id)} where={project(s.work_item_id)} end={end} />;

  // How it stopped, when it stopped on its own; else when it finished.
  const unseenEnd = (s: Session) => {
    const stop = openStop(s);
    return stop ? stopLine(stop) : s.state === "failed" ? "Failed" : ago(s.updated_at);
  };
  // A session the feed already lists (it stopped, it has news) is said once, there.
  const flagged = new Set(app.needsYou.flatMap((i) => (i.subject.kind === "session" ? [i.subject.id] : [])));
  const { running, unseen } = homeSplit(app.sessions, blocked, flagged);
  const answerable = new Map(app.openInbox.map((i) => [i.id, i]));
  // To pick up: the GitHub cards nobody has started (your issues and pull requests, and the ones whose review you were asked for), then your Linear issues.
  const pickup = app.entries.filter((e) => e.group === "pickup" && e.item).map((e) => e.item!);
  const waitingIds = new Set(pickup.map((i) => i.id));
  const linear = useQuery(() => api.sourceCandidates("linear"), [], "linear-candidates");
  const toPickUp = byFreshness<Pickup>([...pickup.map((item) => ({ kind: "item" as const, item })), ...(linear.data ?? []).map((issue) => ({ kind: "linear" as const, issue }))], pickupFreshness);
  // One row per home (a chat, a project, a pull request of its own): its open pull requests and tickets together.
  // A row whose pull requests all went quiet, with none needing the user, folds under "Older".
  const groups = prGroups(app.entries).filter((g) => !g.prs.every((p) => waitingIds.has(p.item.id)));
  const quiet = (g: (typeof groups)[number]) => g.prs.every((p) => p.item.stale && !p.item.needs_attention);
  const prs = groups.filter((g) => !quiet(g));
  const olderPrs = groups.filter(quiet);
  const projects = app.items.filter((i) => i.source === "manual" && i.status === "open" && !i.parent_id);
  const todos = useQuery(() => loadTodos(projects), [projects.map((p) => p.id).join(" ")], "todos");
  const prHref = (pr: WorkItem) => {
    // The session whose own folder is on its branch, else any session it is one of.
    const s = app.sessions.find((x) => app.sessionPrs(x.id)[0]?.id === pr.id) ?? app.sessions.find((x) => app.sessionPrs(x.id).some((p) => p.id === pr.id));
    return routeHash(s ? sessionRoute(s) : { view: "item", id: pr.parent_id ?? pr.id, tab: `p:${pr.id}` });
  };
  // What "Clear" dismisses: everything in "Needs you" except what an agent waits on (answered, not cleared).
  const clearable = app.needsYou.filter((i) => i.severity !== "blocking").map((i) => i.key);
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
        action={
          clearable.length > 0 ? (
            <button type="button" className="home-action" onClick={() => dismiss(clearable, app.fail)}>
              {clearable.length === app.needsYou.length ? "Clear all" : `Clear ${clearable.length}`}
            </button>
          ) : undefined
        }
      />
      <Section
        label="Finished, unseen"
        rows={unseen}
        render={(s) => sessionRow(s, unseenEnd(s))}
        action={
          <button type="button" className="home-action" onClick={markAll}>
            Mark all seen
          </button>
        }
      />
      <Section
        label="Running"
        rows={[...running.map((session) => ({ session })), ...runningRuns(runs.data ?? [], running).map((run) => ({ run }))]}
        render={(row) => ("session" in row ? sessionRow(row.session, row.session.state === "background" ? "In the background" : ago(row.session.started_at)) : <RunHomeRow key={row.run.id} run={row.run} where={project(row.run.work_item_id)} />)}
      />
      <Section
        label="Pull requests"
        rows={prs}
        older={olderPrs}
        render={({ entry, prs: parts }) => {
          const pr = parts[0]!.item;
          // A pull request that is its own row reads as before; a chat's or project's row names them all.
          const alone = parts.length === 1 && entry.item?.id === pr.id;
          const latest = parts.map((p) => p.item.activity_at).sort().at(-1);
          return (
            <Row
              key={entry.key}
              href={alone ? prHref(pr) : routeHash(entry.route)}
              glyph={<Glyph kind="pr" tone={prTone(pr)} />}
              title={alone ? pr.title : entry.title}
              where={groupWhere(entry, parts)}
              after={<TouchedChip names={touchedBy(parts, app.sessions, app.prompts)} />}
              end={prPhrase(pr)}
              age={latest ? ago(latest) : undefined}
              action={prIntents(pr)[0] ? <AddressAction itemId={pr.id} intent={prIntents(pr)[0]!} className="btn home-start" /> : undefined}
              menu={<Menu items={parts.map(({ item }) => item.url && { label: parts.length === 1 ? "Open on GitHub" : `Open #${item.number} on GitHub`, icon: "external" as const, onSelect: () => window.open(item.url!, "_blank", "noreferrer") })} />}
            />
          );
        }}
      />
      <Section
        label="To pick up"
        rows={toPickUp.fresh}
        older={toPickUp.older}
        render={(p) =>
          p.kind === "item" ? (
            <Row
              key={p.item.id}
              href={routeHash({ view: "item", id: p.item.id })}
              glyph={<Glyph kind={p.item.kind === "pr" ? "pr" : p.item.changed_since_seen ? "unread" : "idle"} />}
              title={p.item.title}
              where={p.item.repo && p.item.number ? `${p.item.repo.split("/").pop()} #${p.item.number}` : undefined}
              end={p.item.role === "review" ? "Review requested" : undefined}
              age={ago(p.item.activity_at)}
              action={<AddressAction itemId={p.item.id} intent={startIntent(p.item.role)} label={p.item.role === "review" ? INTENT_LABEL.review : "Start"} className="btn home-start" />}
            />
          ) : (
            <Row
              key={p.issue.url}
              href={p.issue.url}
              glyph={<Glyph kind="idle" />}
              title={p.issue.title}
              where={[p.issue.identifier, cycleLabel(p.issue.cycle, p.issue.cycle_phase)].filter(Boolean).join(" · ")}
              end={p.issue.state ?? undefined}
              age={p.issue.updated_at ? ago(p.issue.updated_at) : undefined}
              action={<LinearStart issue={p.issue} />}
            />
          )
        }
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
