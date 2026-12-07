// The workspace beside the conversation: one panel, a tab per thing the work produced (changes, a pull request)
// or that you opened (terminals, notes, the inspector). Closed until asked for; its width and tab are remembered per session.
import { lazy, Suspense, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../../api";
import { Markdown } from "../../components/Markdown";
import { Empty, Icon, IconButton } from "../../components/ui";
import { useQuery } from "../../lib/hooks";
import { ago, baseName } from "../../lib/model";
import type { FileChange, Message, Session, SessionChanges, SessionInspection, WorkItem } from "../../types";
import type { Place } from "../project/ProjectView";
import { Artifacts } from "./Artifacts";
import { Inspector } from "./Inspector";
import { changeSize } from "./rows";
import { Counts, Diff } from "./Work";

// xterm is fetched the first time a terminal tab opens.
const Terminals = lazy(() => import("./Terminals").then((m) => ({ default: m.Terminals })));

export type Tab = "changes" | "pr" | "terminal" | "notes" | "inspector";
export const TAB_LABEL: Record<Tab, string> = { changes: "Changes", pr: "Pull request", terminal: "Terminal", notes: "Notes", inspector: "Inspector" };

export interface WorkspaceState {
  open: boolean;
  tab: Tab;
  width: number;
}
const key = (sessionId: string) => `cockpit.workspace.${sessionId}`;
const [MIN, MAX, START] = [360, 1100, 560];
export function useWorkspace(sessionId: string) {
  const load = (): WorkspaceState => {
    try {
      const v = JSON.parse(localStorage.getItem(key(sessionId)) ?? "null") as Partial<WorkspaceState> | null;
      return { open: v?.open === true, tab: v?.tab && v.tab in TAB_LABEL ? v.tab : "changes", width: typeof v?.width === "number" ? Math.min(MAX, Math.max(MIN, v.width)) : START };
    } catch {
      return { open: false, tab: "changes", width: START };
    }
  };
  const [state, setState] = useState(load);
  const at = useRef(sessionId);
  if (at.current !== sessionId) ((at.current = sessionId), setState(load()));
  const set = (patch: Partial<WorkspaceState>) =>
    setState((now) => {
      const next = { ...now, ...patch };
      try {
        localStorage.setItem(key(sessionId), JSON.stringify(next));
      } catch {
        /* private mode: not remembered */
      }
      return next;
    });
  return [state, set] as const;
}

/** What the transcript's edits say changed, for a folder that is not a repository (or before git answers). */
function fromTranscript(messages: Message[]): SessionChanges {
  const files = new Map<string, FileChange>();
  for (const m of messages)
    for (const b of m.blocks) {
      if (b.type !== "tool_result" || b.detail?.kind !== "file_change" || b.is_error) continue;
      const d = b.detail;
      const size = changeSize(d);
      const f = files.get(d.file_path) ?? { path: d.file_path, status: d.created ? ("added" as const) : ("modified" as const), insertions: 0, deletions: 0, binary: false, hunks: [] };
      files.set(d.file_path, { ...f, insertions: f.insertions + size.add, deletions: f.deletions + size.del, hunks: [...f.hunks, ...(d.hunks.length || !d.content ? d.hunks : [{ old_start: 0, old_lines: 0, new_start: 1, new_lines: size.add, lines: d.content.replace(/\n$/, "").split("\n").map((l) => `+${l}`) }])] });
    }
  const list = [...files.values()];
  return { is_repo: false, branch: null, base: null, insertions: list.reduce((n, f) => n + f.insertions, 0), deletions: list.reduce((n, f) => n + f.deletions, 0), files: list };
}

/** The session's changes: git's answer for its folder, asked again when a turn ends or an edit lands; the transcript's edits otherwise. */
export function useChanges(session: Session, messages: Message[], turns: number): SessionChanges | null {
  const local = useMemo(() => fromTranscript(messages), [messages]);
  const edits = local.files.length + local.insertions + local.deletions;
  const [git, setGit] = useState<SessionChanges | null>(null);
  useEffect(() => setGit(null), [session.id]);
  useEffect(() => {
    let live = true;
    const t = setTimeout(() => void api.sessionChanges(session.id).then((c) => live && setGit(c), () => live && setGit(null)), 250);
    return () => ((live = false), clearTimeout(t));
  }, [session.id, turns, edits, session.state]);
  const use = git?.is_repo ? git : local;
  return use.files.length > 0 ? use : null;
}

const STATUS: Partial<Record<FileChange["status"], string>> = { added: "new", deleted: "deleted", renamed: "renamed" };
function Changes({ changes }: { changes: SessionChanges | null }) {
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const toggle = (path: string) =>
    setOpen((prev) => {
      const next = new Set(prev);
      if (!next.delete(path)) next.add(path);
      return next;
    });
  if (!changes) return <Empty>No changes yet</Empty>;
  return (
    <div className="changes">
      <p className="changes-total" title={changes.base ? `Compared with ${changes.base}` : undefined}>
        {changes.files.length === 1 ? "1 file" : `${changes.files.length} files`}
        <Counts add={changes.insertions} del={changes.deletions} />
      </p>
      {changes.files.map((f) => {
        const shown = open.has(f.path);
        const dir = f.path.includes("/") ? f.path.slice(0, f.path.lastIndexOf("/")) : "";
        return (
          <section key={f.path} className="change" data-change>
            <button type="button" className="change-head" aria-expanded={shown} title={f.path} onClick={() => toggle(f.path)}>
              <Icon name={shown ? "chevron-down" : "chevron-right"} size={13} />
              <span className="change-name">{baseName(f.path)}</span>
              <span className="change-dir">{[STATUS[f.status], dir].filter(Boolean).join(" · ")}</span>
              <Counts add={f.insertions} del={f.deletions} />
            </button>
            {shown && (f.hunks.length > 0 ? <Diff hunks={f.hunks} /> : <p className="change-none">{f.binary ? "Binary file" : "No preview"}</p>)}
          </section>
        );
      })}
    </div>
  );
}

const REVIEW: Record<string, string> = { approved: "Approved", changes_requested: "Changes requested", review_required: "Review required" };
const TALK = new Set(["review_comment", "review", "bot_review", "comment"]);
/** The pull request on the session's branch: its state, its checks, what reviewers said. */
function PullRequest({ pr, projectId }: { pr: WorkItem; projectId: string }) {
  const checks = useQuery(() => api.workItemChecks(projectId), [projectId, pr.updated_at]);
  const activity = useQuery(() => api.projectActivity(projectId, 100), [projectId, pr.updated_at]);
  const runs = (checks.data ?? []).filter((c) => c.work_item_id === pr.id);
  const said = (activity.data ?? []).filter((a) => a.work_item_id === pr.id && TALK.has(a.kind) && a.body.trim());
  const state = pr.upstream_state ?? "open";
  return (
    <div className="prx" data-pr-tab>
      <h3 className="prx-title">{pr.title}</h3>
      <p className="prx-meta">
        <span className="prx-state" data-state={state}>
          <Icon name="pr" size={13} />
          {state.charAt(0).toUpperCase() + state.slice(1)}
        </span>
        {pr.review_decision && REVIEW[pr.review_decision] && <span>{REVIEW[pr.review_decision]}</span>}
        {pr.base_ref && pr.head_ref && (
          <span className="prx-refs">
            {pr.base_ref} ← {pr.head_ref}
          </span>
        )}
        {pr.url && (
          <a className="link" href={pr.url} target="_blank" rel="noreferrer">
            #{pr.number}
          </a>
        )}
      </p>
      {runs.length > 0 && (
        <ul className="prx-list" aria-label="Checks">
          {runs.map((c) => (
            <li key={c.name} className="prx-check" data-state={c.failed ? "failed" : c.status !== "completed" ? "running" : "ok"}>
              <Icon name={c.failed ? "x-circle" : c.status !== "completed" ? "clock" : "check-circle"} size={14} />
              {c.url ? (
                <a className="prx-name" href={c.url} target="_blank" rel="noreferrer">
                  {c.name}
                </a>
              ) : (
                <span className="prx-name">{c.name}</span>
              )}
            </li>
          ))}
        </ul>
      )}
      {said.length > 0 && (
        <ul className="prx-list" aria-label="Review">
          {said.map((a) => (
            <li key={a.id} className="prx-say" data-open={a.needs_attention || undefined}>
              <p className="prx-who">
                <span className="prx-author">{a.author ?? "Reviewer"}</span>
                {a.path && (
                  <span className="prx-where" title={a.path}>
                    {baseName(a.path)}
                    {a.line ? `:${a.line}` : ""}
                  </span>
                )}
                <span className="prx-when">{ago(a.occurred_at)}</span>
              </p>
              <Markdown className="prx-body" source={a.body} />
            </li>
          ))}
        </ul>
      )}
      {checks.data && activity.data && runs.length === 0 && said.length === 0 && <Empty>No checks or reviews yet</Empty>}
    </div>
  );
}

interface WorkspaceProps {
  session: Session;
  places?: Place[];
  state: WorkspaceState;
  /** The tabs there is something to show for, in order. */
  tabs: Tab[];
  onChange: (patch: Partial<WorkspaceState>) => void;
  inspection: SessionInspection | undefined;
  unshaped: number;
  changes: SessionChanges | null;
  pr?: WorkItem;
}

export function Workspace({ session, places, state, tabs, onChange, inspection, unshaped, changes, pr }: WorkspaceProps) {
  const tab = tabs.includes(state.tab) ? state.tab : tabs[0]!;
  const drag = useRef<{ x: number; width: number } | null>(null);
  const clamp = (w: number) => Math.round(Math.min(MAX, Math.max(MIN, w)));
  return (
    <aside className="side-panel workspace" style={{ width: state.width }} data-workspace data-tab={tab}>
      <div
        className="workspace-grip"
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize the workspace"
        aria-valuenow={state.width}
        aria-valuemin={MIN}
        aria-valuemax={MAX}
        tabIndex={0}
        onPointerDown={(e) => ((drag.current = { x: e.clientX, width: state.width }), e.currentTarget.setPointerCapture(e.pointerId))}
        onPointerMove={(e) => drag.current && onChange({ width: clamp(drag.current.width + drag.current.x - e.clientX) })}
        onPointerUp={() => (drag.current = null)}
        onKeyDown={(e) => {
          if (e.key === "ArrowLeft" || e.key === "ArrowRight") (e.preventDefault(), onChange({ width: clamp(state.width + (e.key === "ArrowLeft" ? 40 : -40)) }));
        }}
      />
      <div className="workspace-tabs" role="tablist" aria-label="Workspace">
        {tabs.map((t) => (
          <button key={t} type="button" role="tab" aria-selected={t === tab} className="workspace-tab" onClick={() => onChange({ tab: t })}>
            {t === "pr" && pr?.number ? `Pull request #${pr.number}` : TAB_LABEL[t]}
          </button>
        ))}
        <span className="tabstrip-end">
          <IconButton icon="x" label="Close the workspace" onClick={() => onChange({ open: false })} />
        </span>
      </div>
      {tab === "terminal" ? (
        <Suspense fallback={null}>
          <Terminals session={session} places={places} />
        </Suspense>
      ) : tab === "notes" ? (
        <Artifacts session={session} />
      ) : tab === "inspector" ? (
        <Inspector inspection={inspection} unshaped={unshaped} />
      ) : (
        <div className="side-panel-body" role="tabpanel">
          {tab === "pr" && pr ? <PullRequest pr={pr} projectId={session.work_item_id ?? pr.parent_id ?? pr.id} /> : <Changes changes={changes} />}
        </div>
      )}
    </aside>
  );
}
