import { useRef, useState, type ReactNode } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Page } from "../../components/layout";
import { AddressAction } from "../../components/AddressAction";
import { AnswerCard } from "../../components/AnswerCard";
import { Markdown } from "../../components/Markdown";
import { NoteEditor } from "../../components/NoteEditor";
import { Empty, Icon, InlineEdit, Menu, QueryError, StateMark, type IconName } from "../../components/ui";
import { optimistic } from "../../lib/cache";
import { useAction, useQuery } from "../../lib/hooks";
import { parseRef } from "../../lib/refs";
import { ago, baseName, groupWhere, sessionMark, sessionTitle, touchedBy, type Entry } from "../../lib/model";
import { Glyph } from "../../components/glyphs";
import { TouchedChip } from "../../components/TouchedChip";
import type { ActivityItem, ProjectPatch, ProjectResource, ResourceKind } from "../../types";
import type { Artifact, Session, WorkItem } from "../../types";
import "../../styles/project.css";
import { AddSource, isSource, prText, Sources, useResolveLinear, type PrState } from "./Sources";
import { connectorName } from "../../components/brandMarks";
import { ConnectorDialog } from "../settings/ConnectorPicker";

const FAILED = new Set(["failure", "failed", "timed_out", "action_required", "startup_failure"]);
const PASSED = new Set(["success", "passed"]);
const ACTIVITY_SHOWN = 8;
const MOVE_TARGETS = 8;
const open = (url: string) => window.open(url, "_blank", "noreferrer");

/** A field that appears where the thing it edits stands. Enter submits, Esc leaves. `keep`: it stays for the next entry. */
function Field({ initial = "", label, placeholder, className, keep, onSubmit, onClose }: { initial?: string; label: string; placeholder?: string; className: string; keep?: boolean; onSubmit: (text: string) => void; onClose: () => void }) {
  const [text, setText] = useState(initial);
  const left = useRef(false);
  const submit = () => {
    const value = text.trim();
    if (value && value !== initial.trim()) onSubmit(value);
  };
  const leave = (save: boolean) => {
    if (left.current) return;
    left.current = true;
    if (save) submit();
    onClose();
  };
  return (
    <input
      className={className}
      aria-label={label}
      placeholder={placeholder}
      autoFocus
      value={text}
      onClick={(e) => e.stopPropagation()}
      onFocus={(e) => e.currentTarget.select()}
      onChange={(e) => setText(e.target.value)}
      onBlur={() => (keep ? !text.trim() && leave(false) : leave(true))}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          if (keep) (submit(), setText(""));
          else leave(true);
        } else if (e.key === "Escape") (e.stopPropagation(), leave(false));
      }}
    />
  );
}

interface PrRow {
  key: string;
  title: string;
  tip: string;
  url: string | null;
  repo: string | null;
  number: number | null;
  state: PrState;
}
const prTitle = (repo: string | null, number: number | null, title: string) => (repo ? `${baseName(repo)}${number ? ` #${number}` : ""}` : title);
const prOfResource = (r: ProjectResource): PrRow => ({ key: r.id, title: prTitle(r.item!.repo, r.item!.number, r.item!.title), tip: r.item!.title, url: r.value, repo: r.item!.repo, number: r.item!.number, state: r.item! });
function prOfItem(pr: WorkItem): PrRow {
  const p = pr;
  const state: PrState = { upstream_state: pr.status === "merged" ? "merged" : pr.status === "closed" ? "closed" : "open", review_decision: p.review_decision ?? null, unresolved_threads: p.unresolved_threads ?? null, checks_total: 0, checks_failed: 0, checks_passed: 0, checks_running: 0, merge_state: p.merge_state ?? null };
  return { key: pr.id, title: prTitle(pr.repo, pr.number, pr.title), tip: pr.title, url: pr.url, repo: pr.repo, number: pr.number, state };
}

const RESOURCE_ICON: Record<ResourceKind, IconName> = { folder: "folder", file: "file", url: "link", github: "issue", repo: "branch", linear: "issue" };
function resourceLabel(r: ProjectResource): string {
  if (r.label) return r.label;
  if (r.item) return `${prTitle(r.item.repo, r.item.number, "")} ${r.item.title}`.trim();
  const ref = r.kind === "github" ? parseRef(r.value) : null;
  if (ref?.kind === "github_pr" || ref?.kind === "github_issue") return `${baseName(ref.repo)} #${ref.number}`;
  return r.kind === "url" ? r.value.replace(/^https?:\/\/(www\.)?/, "").replace(/\/+$/, "") : baseName(r.value);
}

/** Who did what, as a title: "alice requested changes", "CI failed: build", "bob commented". */
function activityTitle(a: ActivityItem): string {
  const who = a.author ?? "Someone";
  const state = a.state?.toLowerCase() ?? "";
  switch (a.kind) {
    case "check":
      return `${FAILED.has(state) ? "CI failed" : PASSED.has(state) ? "CI passed" : "CI"}${a.name ? `: ${a.name}` : ""}`;
    case "review":
    case "bot_review":
      return `${who} ${state === "changes_requested" ? "requested changes" : state === "approved" ? "approved" : "reviewed"}`;
    case "review_requested":
      return `${who} asked for a review`;
    case "merged":
    case "closed":
    case "reopened":
      return `${who} ${a.kind}`;
    default:
      return `${who} commented`;
  }
}
/** A one-line summary without its markdown marks. */
const plain = (text: string) => text.replace(/[*_`#>]+/g, "").replace(/\s+/g, " ").trim();
const firstLine = (text: string) => text.split("\n").find((l) => l.trim())?.trim() ?? "";

/** The project's row as Home groups it (`work_rows`): the pull requests and issues whose home is here (attached ones, and
 * the ones its chats acted on first), its chats and its tickets, each pull request opening in its tab. */
function GroupRow({ entry, onOpen }: { entry: Entry; onOpen: (tab: string) => void }) {
  const app = useApp();
  const chats = entry.sessions.length;
  return (
    <ul className="list" aria-label="Its pull requests, chats and tickets">
      <li className="row row-static">
        <span className="row-icon">
          <Glyph kind="pr" />
        </span>
        <span className="row-main">
          <span className="row-title">
            {entry.parts.map((p, n) => (
              <span key={p.item.id}>
                {n > 0 && ", "}
                <button type="button" className="link" title={p.item.title} onClick={() => onOpen(`p:${p.item.id}`)}>
                  {groupWhere({ ...entry, tickets: [] }, [p])}
                </button>
              </span>
            ))}
            {entry.tickets.map((t) => (
              <span key={t.url}>
                {" · "}
                <a className="link" href={t.url} target="_blank" rel="noreferrer" title={[t.title, t.state].filter(Boolean).join(" · ")}>
                  {t.identifier ?? t.title}
                </a>
              </span>
            ))}
          </span>
        </span>
        <TouchedChip names={touchedBy(entry.parts, app.sessions, app.prompts)} />
        <span className="row-end">{chats === 1 ? "1 chat" : `${chats} chats`}</span>
      </li>
    </ul>
  );
}

/** The project at a glance: what waits for you first, then plain lists where a click goes there. */
export function Dashboard({ item, sessions, artifacts, onOpen, onCleanup, onDelete, actions, children }: { actions?: ReactNode; item: WorkItem; sessions: Session[]; artifacts: Artifact[]; onOpen: (tab: string) => void; /** Present when the project is finished and still has worktrees. */ onCleanup?: () => void; onDelete: () => void; children?: ReactNode }) {
  const app = useApp();
  const project = item;
  const [act, busy] = useAction(app.fail);
  const resources = useQuery(() => api.projectResources(item.id), [item.id], `resources:${item.id}`);
  const activity = useQuery(() => api.projectActivity(item.id), [item.id], `activity:${item.id}`, ["work_items", "github_events", "pr_checks", "project_resources"]);
  // The session tree (children under their parent) and the findings of its latest reviews.
  const links = useQuery(() => api.sessionLinks(), [], "session-links");
  const reviews = useQuery(() => api.reviewsList({ work_item_id: item.id, limit: 50 }), [item.id], `project-reviews:${item.id}`);
  const checks = useQuery(() => api.workItemChecks(item.id), [item.id], `checks:${item.id}`);
  // Only when the resources cannot be read: the pull requests the item itself knows of.
  const fallback = useQuery(() => (resources.error ? api.workItemPullRequests(item.id) : Promise.resolve<WorkItem[]>([])), [item.id, !!resources.error]);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [addingSource, setAddingSource] = useState(false);
  const [composing, setComposing] = useState(false);
  const [connectors, setConnectors] = useState(false);
  // What this project's sessions start without: a database read (the full list is asked for only when editing).
  const connectorPolicy = useQuery(() => api.connectorPolicyGet({ kind: "project", work_item_id: item.id }), [item.id, connectors]);
  const [removed, setRemoved] = useState<string[]>([]);
  const [shown, setShown] = useState(ACTIVITY_SHOWN);

  const waiting = app.openInbox.filter((i) => i.work_item_id === item.id || sessions.some((s) => s.id === i.session_id));
  const blocked = new Set(waiting.map((i) => i.session_id));
  const others = app.items
    .filter((i) => i.id !== item.id && i.status === "open")
    .sort((a, b) => b.updated_at.localeCompare(a.updated_at))
    .slice(0, MOVE_TARGETS);
  const listed = (resources.data ?? []).filter((r) => !removed.includes(r.id));
  const linkOf = new Map((links.data ?? []).map((l) => [l.session_id, l]));
  const parentOf = (s: Session) => linkOf.get(s.id)?.parent_session_id ?? s.parent_session_id ?? null;
  const childrenOf = (id: string) => sessions.filter((x) => parentOf(x) === id);
  const roots = sessions.filter((x) => {
    const parent = parentOf(x);
    return !parent || !sessions.some((y) => y.id === parent);
  });
  const tree: { session: Session; depth: number }[] = [];
  const walk = (s: Session, depth: number) => {
    tree.push({ session: s, depth });
    childrenOf(s.id).forEach((k) => walk(k, depth + 1));
  };
  roots.forEach((r) => walk(r, 0));
  const findingsOf = new Map<string, number>();
  for (const r of reviews.data ?? []) {
    const key = `${r.repo}#${r.pr_number}`;
    if (r.status === "done" && r.finding_count > 0 && !findingsOf.has(key)) findingsOf.set(key, r.finding_count);
  }
  const sources = listed.filter(isSource);
  useResolveLinear(item.id, sources, resources.reload, app.fail);
  // Wiki pages live in the Wiki tab.
  const notes = artifacts.filter((a) => a.kind !== "wiki");
  const places = listed.filter((r) => !isSource(r));
  const prs = resources.error ? (fallback.data ?? []).map(prOfItem) : listed.filter((r) => r.kind === "github" && r.item?.kind === "pr").map(prOfResource);
  // Checks that say something: the failed ones and the ones still running. Passed ones are the pull request's "Checks passed".
  const loud = (checks.data ?? []).filter((c) => c.failed || c.status !== "completed");
  const feed = [...(activity.data ?? [])].sort((a, b) => b.occurred_at.localeCompare(a.occurred_at));
  const loadError = resources.error ?? activity.error ?? checks.error;
  // What the work is about, as its tickets say it: the project's own, then the issues attached to it. Other people wrote it.
  const tickets = [item, ...app.items.filter((i) => i.parent_id === item.id && i.kind === "issue")].filter((t) => t.body?.trim());
  // Its row on Home: what is grouped here.
  const group = app.entries.find((e) => e.key === `item:${item.id}`);

  const update = (patch: ProjectPatch) => app.updateProject(item, patch);
  // A note, an artifact or a link goes to another project: it leaves this list at once.
  const moveArtifact = (a: Artifact, to: WorkItem) =>
    void optimistic<Artifact[], unknown>(`artifacts:${item.id}`, (list) => list.filter((x) => x.id !== a.id), api.artifactSetProject(a.id, to.id)).then(() => app.notify(`Moved to ${to.title}`, { label: "Undo", run: () => void api.artifactSetProject(a.id, item.id).catch(app.fail) }), app.fail);
  const moveResource = (r: ProjectResource, to: WorkItem) =>
    void optimistic<ProjectResource[], unknown>(`resources:${item.id}`, (list) => list.filter((x) => x.id !== r.id), api.projectResourceAdd(to.id, r.kind, r.value).then(() => api.projectResourceRemove(r.id))).then(() => app.notify(`Moved to ${to.title}`), app.fail);
  const addFolder = (kind: "folder" | "repo" | "file") => act(async () => {
    const path = kind === "file" ? await api.pickFile() : await api.pickFolder();
    if (!path) return;
    // A repository gets a worktree on the project's branch and is passed to its sessions; a folder or file is only listed.
    await (kind === "repo" ? api.projectAddRepo(item.id, path) : api.projectResourceAdd(item.id, kind, path));
    resources.reload();
  });
  const removeResource = (r: ProjectResource) => {
    const back = () => setRemoved((now) => now.filter((id) => id !== r.id));
    setRemoved((now) => [...now, r.id]);
    app.later("Removed", () => api.projectResourceRemove(r.id).then(resources.reload), back);
  };

  return (
    <Page
      title={<InlineEdit as="h1" className="page-title" label="Rename" value={item.title} onSave={(title) => update({ title })} />}
      actions={
        <>
          {actions}
          <Menu
            items={[
              { label: "Add a source…", icon: "link", onSelect: () => setAddingSource(true) },
              { label: "Add a folder…", icon: "folder", onSelect: () => addFolder("folder") },
              { label: "Add a repository…", icon: "branch", onSelect: () => addFolder("repo") },
              { label: "Add a file…", icon: "file", onSelect: () => addFolder("file") },
              item.url && { label: "Open on GitHub", icon: "external", section: "Project", onSelect: () => open(item.url!) },
              { label: project.pinned_at ? "Unpin" : "Pin", section: item.url ? undefined : "Project", icon: "pin", onSelect: () => update({ pinned: !project.pinned_at }) },
              { label: item.status === "done" ? "Reopen" : "Mark done", icon: item.status === "done" ? "restore" : "check", onSelect: () => update({ done: item.status !== "done" }) },
              onCleanup && { label: "Remove worktrees", icon: "trash", onSelect: onCleanup },
              { label: "Archive", icon: "archive", onSelect: () => app.archive({ key: `item:${item.id}`, route: { view: "item", id: item.id }, item, sessions }) },
              { label: "Delete project", icon: "trash", danger: true, onSelect: onDelete },
            ]}
          />
        </>
      }
    >
      <InlineEdit as="p" className="dash-desc" label="Description" placeholder="Add a description" value={project.description ?? ""} onSave={(description) => update({ description })} />
      <div className="dash">
        {group && (group.parts.length > 0 || group.tickets.length > 0) && <GroupRow entry={group} onOpen={onOpen} />}
        {tickets.map((t) => (
          <section key={t.id} className="section" aria-label="Ticket">
            <h2 className="section-title">{t.id === item.id ? "Ticket" : prTitle(t.repo, t.number, t.title)}</h2>
            <Markdown source={t.body!} />
          </section>
        ))}
        {children}
        {waiting.length > 0 && (
          <section className="section" aria-label="Needs you">
            {waiting.map((i) => (
              <AnswerCard key={i.id} item={i} />
            ))}
          </section>
        )}

        <section className="section">
          <div className="section-head">
            <h2 className="section-title">Sessions</h2>
            <button type="button" className="quiet-add" onClick={() => app.newChat(item.id)}>
              <Icon name="plus" />
              New session
            </button>
          </div>
          <ul className="list">
            {tree.map(({ session: s, depth }) => (
              <li key={s.id} className="row dash-session" data-child={depth > 0 || undefined} style={depth > 0 ? ({ "--depth": depth } as React.CSSProperties) : undefined} onClick={() => onOpen(`s:${s.id}`)}>
                <span className="row-icon">
                  <StateMark mark={sessionMark(s, blocked.has(s.id))} space />
                </span>
                <span className="row-main">
                  {renaming === s.id ? (
                    <Field className="inline-edit-input" label="Rename" initial={s.title ?? ""} placeholder={sessionTitle(s, app.prompts)} onSubmit={(title) => app.renameSession(s, title)} onClose={() => setRenaming(null)} />
                  ) : (
                    <span className="row-title">{sessionTitle(s, app.prompts)}</span>
                  )}
                  {s.summary && <span className="row-meta">{plain(s.summary)}</span>}
                </span>
                <span className="row-end">{ago(s.updated_at)}</span>
                <Menu
                  items={[
                    { label: "Rename", icon: "edit", onSelect: () => setRenaming(s.id) },
                    { label: "Move out of project", icon: "move", onSelect: () => app.moveSession(s, null) },
                    { label: "Archive", icon: "archive", onSelect: () => app.archive({ key: `session:${s.id}`, route: { view: "session", id: s.id }, item: null, sessions: [s] }) },
                    ...others.map((p, n) => ({ label: p.title, section: n === 0 ? "Move to" : undefined, onSelect: () => app.moveSession(s, p.id) })),
                  ]}
                />
              </li>
            ))}
          </ul>
          {sessions.length === 0 && <Empty>No sessions yet</Empty>}
        </section>


        <Sources sources={sources} findings={(repo, n) => findingsOf.get(`${repo}#${n}`) ?? 0} onOpenPr={(id) => onOpen(`p:${id}`)} onRemove={removeResource} onAdd={() => setAddingSource(true)} />
        {addingSource && <AddSource projectId={item.id} linked={sources} onAdded={resources.reload} onClose={() => setAddingSource(false)} />}

        {places.length > 0 && (
        <section className="section">
          <div className="section-head">
            <h2 className="section-title">Folders and files</h2>
            <Menu
              icon="plus"
              label="Add a folder or file"
              items={[
                { label: "Folder", icon: "folder", onSelect: () => addFolder("folder") },
                { label: "Repository", icon: "branch", onSelect: () => addFolder("repo") },
                { label: "File", icon: "file", onSelect: () => addFolder("file") },
              ]}
            />
          </div>
          {places.length > 0 && (
            <ul className="list">
              {places.map((r) => {
                const url = r.kind === "url" || r.kind === "github" ? r.value : null;
                return (
                  <li key={r.id} className={`row ${url ? "" : "row-static"}`} title={r.value} onClick={() => url && open(url)}>
                    <span className="row-icon">
                      <Icon name={r.item?.kind === "pr" ? "pr" : RESOURCE_ICON[r.kind]} />
                    </span>
                    <span className="row-main">
                      <span className="row-title">{resourceLabel(r)}</span>
                    </span>
                    {(r.kind === "folder" || r.kind === "repo") && r.is_primary && <span className="row-end">Primary</span>}
                    <Menu
                      items={[
                        (r.kind === "folder" || r.kind === "repo") && !r.is_primary && { label: "Make primary", icon: "check", onSelect: () => act(async () => (await api.projectResourceSetPrimary(r.id), resources.reload())) },
                        url && { label: "Open", icon: "external", onSelect: () => open(url) },
                        ...(r.kind === "url" || r.kind === "github" ? others.map((p, n) => ({ label: p.title, section: n === 0 ? "Move to" : undefined, onSelect: () => moveResource(r, p) })) : []),
                        { label: "Remove", icon: "trash", danger: true, onSelect: () => removeResource(r) },
                      ]}
                    />
                  </li>
                );
              })}
            </ul>
          )}
        </section>
        )}

        <section className="section" aria-label="Connectors">
          <div className="section-head">
            <h2 className="section-title">Connectors</h2>
            <button type="button" className="quiet-add" onClick={() => setConnectors(true)}>
              <Icon name="edit" />
              Edit
            </button>
          </div>
          <QueryError error={connectorPolicy.error} retry={connectorPolicy.reload} />
          {connectorPolicy.data && <p className="dash-desc">{connectorPolicy.data.off.length ? `Sessions here start without ${connectorPolicy.data.off.map(connectorName).join(", ")}` : "Sessions here start with every connector that is not paused"}</p>}
          {connectors && <ConnectorDialog title={`Connectors for ${item.title}`} target={{ kind: "project", workItemId: item.id, cwd: places.find((r) => r.is_primary && (r.kind === "folder" || r.kind === "repo"))?.value ?? null }} onClose={() => setConnectors(false)} />}
        </section>

        <section className="section">
          <div className="section-head">
            <h2 className="section-title">Notes and artifacts</h2>
            {!composing && (
              <button type="button" className="quiet-add" onClick={() => setComposing(true)}>
                <Icon name="plus" />
                New note
              </button>
            )}
          </div>
          {composing && (
            <NoteEditor
              title=""
              markdown=""
              busy={busy}
              onCancel={() => setComposing(false)}
              onSave={(title, markdown) =>
                {
                  // The note is listed before it is stored; it opens once it has its id.
                  const now = new Date().toISOString();
                  const row = { id: `new:${now}`, work_item_id: item.id, session_id: null, title: title || "Note", kind: "markdown", path: "", origin: "user", created_at: now, updated_at: now } as Artifact;
                  setComposing(false);
                  optimistic<Artifact[], Artifact>(`artifacts:${item.id}`, (list) => [row, ...list], api.noteCreate({ work_item_id: item.id, session_id: null, title, markdown })).then((note) => onOpen(`a:${note.id}`), app.fail);
                }
              }
            />
          )}
          {notes.length > 0 ? (
            <ul className="list">
              {notes.map((a) => (
                <li key={a.id} className="row dash-artifact" onClick={() => !a.id.startsWith("new:") && onOpen(`a:${a.id}`)}>
                  <span className="row-icon">
                    <Icon name={a.kind === "wiki" ? "book" : "file"} />
                  </span>
                  <span className="row-main">
                    <span className="row-title">{a.title}</span>
                    {a.kind === "wiki" && <span className="row-meta">Wiki page</span>}
                  </span>
                  <span className="row-end">{ago(a.created_at)}</span>
                  {others.length > 0 && <Menu items={others.map((p, n) => ({ label: p.title, section: n === 0 ? "Move to" : undefined, onSelect: () => moveArtifact(a, p) }))} />}
                </li>
              ))}
            </ul>
          ) : (
            !composing && <Empty>No notes yet</Empty>
          )}
        </section>

        <QueryError error={loadError} retry={() => (resources.reload(), activity.reload(), checks.reload(), fallback.reload())} />

        {resources.error && prs.length > 0 && (
          <section className="section">
            <h2 className="section-title">Pull requests</h2>
            <ul className="list">
              {prs.map((pr) => (
                <li key={pr.key} className={`row dash-pr ${pr.url ? "" : "row-static"}`} onClick={() => pr.url && open(pr.url)}>
                  <span className="row-icon">
                    <StateMark mark={pr.state.checks_failed > 0 ? "failed" : pr.state.checks_running > 0 ? "running" : "ready"} space />
                  </span>
                  <span className="row-main">
                    <span className="row-title" title={pr.tip}>
                      {pr.title}
                    </span>
                    {(findingsOf.get(`${pr.repo}#${pr.number}`) ?? 0) > 0 && <span className="row-meta">{findingsOf.get(`${pr.repo}#${pr.number}`)} findings</span>}
                  </span>
                  <span className="row-end">{prText(pr.state)}</span>
                </li>
              ))}
            </ul>
          </section>
        )}

        {loud.length > 0 && (
          <section className="section">
            <h2 className="section-title">Checks</h2>
            <ul className="list">
              {loud.map((c) => (
                <li key={`${c.work_item_id}:${c.name}`} className={`row dash-check ${c.url ? "" : "row-static"}`} onClick={() => c.url && open(c.url)}>
                  <span className="row-icon">
                    <StateMark mark={c.failed ? "failed" : "running"} space />
                  </span>
                  <span className="row-main">
                    <span className="row-title">{c.name}</span>
                  </span>
                  {c.failed && <AddressAction itemId={c.work_item_id} intent="fix_checks" />}
                  <span className="row-end">{c.failed ? "Failed" : "Running"}</span>
                </li>
              ))}
            </ul>
          </section>
        )}

        {feed.length > 0 && (
          <section className="section">
            <h2 className="section-title">Activity</h2>
            <ul className="list">
              {feed.slice(0, shown).map((a) => (
                <li key={a.id} className={`row ${a.url ? "" : "row-static"}`} title={prTitle(a.repo, a.number, a.item_title)} onClick={() => a.url && open(a.url)}>
                  <span className="row-main">
                    <span className="row-title">{activityTitle(a)}</span>
                    {firstLine(a.body) && <span className="row-meta">{firstLine(a.body)}</span>}
                  </span>
                  {a.intent && <AddressAction itemId={a.work_item_id} intent={a.intent} />}
                  <span className="row-end">{ago(a.occurred_at)}</span>
                </li>
              ))}
            </ul>
            {feed.length > shown && (
              <button type="button" className="link dash-more" onClick={() => setShown(feed.length)}>
                Show more
              </button>
            )}
          </section>
        )}
      </div>
    </Page>
  );
}
