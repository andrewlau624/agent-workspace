// MOCK BACKEND. In-memory, not persisted, not real. It serves the browser preview only
// (`bun run dev:mock`, or VITE_COCKPIT_MOCK=all): inside the app src/api.ts never reaches it.
import type { Backend } from "../api";
import type { BragEntry, BragPeriod, Canvas, CanvasNode, InboxItem, Message, Session, TerminalInfo, WorkflowRun } from "../types";
import * as data from "./data";

const delay = <T,>(value: T, ms = 60): Promise<T> => new Promise((r) => setTimeout(() => r(structuredClone(value)), ms));
const nowIso = () => new Date().toISOString().replace(/\.\d+Z$/, "Z");
let seq = 0;
const id = (prefix: string) => `${prefix}-${Date.now().toString(36)}${(seq++).toString(36)}`;

const listeners = new Set<() => void>();
const changed = () => listeners.forEach((l) => l());

const state = {
  sessions: [...data.sessions],
  inbox: [...data.inboxItems],
  workItems: [...data.workItems],
  workspaces: [...data.workspaces],
  learnings: structuredClone(data.learnings),
  brag: [...data.bragEntries],
  invocations: [...data.skillInvocations],
  workflows: [...data.workflows],
  runs: [...data.workflowRuns],
  artifacts: [...data.artifacts],
  transcripts: new Map<string, Message[]>(),
  followers: new Map<string, Set<(batch: Message[]) => void>>(),
  terminals: [] as TerminalInfo[],
  termSinks: new Map<string, Set<(d: string) => void>>(),
  termLines: new Map<string, string>(),
  termLogs: new Map<string, string>(), // what the backend would keep as scrollback
};

function transcript(sessionId: string): Message[] {
  let t = state.transcripts.get(sessionId);
  if (!t) {
    t = data.transcriptFor(sessionId);
    state.transcripts.set(sessionId, t);
  }
  return t;
}

const said = (sessionId: string, role: Message["role"], text: string): Message => ({ id: id("m"), session_id: sessionId, role, blocks: [{ type: "text", text }], timestamp: nowIso() });

function push(sessionId: string, m: Message) {
  transcript(sessionId).push(m);
  state.followers.get(sessionId)?.forEach((f) => f([m]));
}

function need<T>(v: T | undefined, what: string): T {
  if (v === undefined) throw new Error(`mock: no ${what}`);
  return v;
}

const PERIOD_DAYS: Record<BragPeriod, number> = { week: 7, month: 30, quarter: 91 };
const PERIOD_LABEL: Record<BragPeriod, string> = { week: "This week", month: "Last 30 days", quarter: "This quarter" };

function brag(bid: string): BragEntry {
  return need(state.brag.find((x) => x.id === bid), `brag entry ${bid}`);
}

/** A stand-in for the real export (cockpit_insight::brag::export::render_md), which groups by section. */
function bragDocument(period: BragPeriod): string {
  const cutoff = Date.now() - PERIOD_DAYS[period] * 86_400_000;
  const entries = state.brag.filter((e) => e.status === "approved" && Date.parse(e.date) >= cutoff);
  const line = (e: BragEntry) => `- **${e.title}** (${e.date}). ${[e.problem, e.action, e.result].filter(Boolean).join(" ")}${e.links.length ? " " + e.links.map((l) => `<${l}>`).join(", ") : ""}`;
  const mine = entries.filter((e) => e.credited === "own");
  const delegated = entries.filter((e) => e.credited === "delegated");
  const parts = [`# ${PERIOD_LABEL[period]}`, "", `${entries.length} ${entries.length === 1 ? "entry" : "entries"}: ${mine.length} mine, ${delegated.length} delegated.`];
  if (mine.length) parts.push("", "## My work", "", ...mine.map(line));
  if (delegated.length) parts.push("", "## Delegated to agents", "", ...delegated.map(line));
  if (!entries.length) parts.push("", "Nothing recorded in this period yet.");
  return parts.join("\n");
}

const PROMPT = "\x1b[38;5;69m~/workspace\x1b[0m $ ";
function termReply(line: string): string {
  const cmd = line.trim();
  if (!cmd) return "";
  if (cmd === "ls") return "README.md  package.json  src  tests\r\n";
  if (cmd === "git status") return "On branch main\r\nnothing to commit, working tree clean\r\n";
  if (cmd === "clear") return "\x1b[2J\x1b[H";
  return `mock terminal: '${cmd}' was not run (PTY arrives with cockpit-ops)\r\n`;
}

/** Canvases grow on every load, the way the backend's do: the item, its sessions (a fork hangs off its parent), their artifacts. */
const canvases = new Map<string, Canvas>();
function canvasOf(workItemId: string): Canvas {
  const c = canvases.get(workItemId) ?? { work_item_id: workItemId, nodes: [], edges: [] };
  canvases.set(workItemId, c);
  const SIZE = { item: [0, 300, 140], session: [420, 340, 220], artifact: [880, 340, 260] } as const;
  const ensure = (kind: "item" | "session" | "artifact", ref: string, from: string | null) => {
    let node = c.nodes.find((n) => n.kind === kind && n.ref_id === ref);
    if (!node) {
      const [x, w, h] = SIZE[kind];
      const column = c.nodes.filter((n) => n.kind === kind);
      node = { id: id("cn"), kind, ref_id: ref, text: "", x, y: column.length ? Math.max(...column.map((n) => n.y + n.h)) + 40 : 0, w, h };
      c.nodes.push(node);
      if (from) c.edges.push({ id: id("ce"), from_node: from, to_node: node.id, origin: "auto" });
    }
    return node.id;
  };
  const item = ensure("item", workItemId, null);
  const own = state.sessions.filter((s) => s.work_item_id === workItemId).sort((a, b) => a.started_at.localeCompare(b.started_at));
  const nodeOfSession = new Map<string, string>();
  for (const s of own) {
    const parent = data.forkOf[s.id];
    nodeOfSession.set(s.id, ensure("session", s.id, (parent && nodeOfSession.get(parent)) || item));
  }
  for (const a of state.artifacts.filter((a) => a.work_item_id === workItemId || (a.session_id && nodeOfSession.has(a.session_id)))) ensure("artifact", a.id, (a.session_id && nodeOfSession.get(a.session_id)) || item);
  return c;
}
/** Archived ids (sessions and work items) and rows removed from Recent; the first is seeded so the Archived page has content. */
const archived = new Map<string, string>([["session:ses-deps", new Date(Date.now() - 3 * 86_400_000).toISOString()]]);
const hiddenRecents: Record<string, string> = {};
const live = (kind: "session" | "item", id: string) => !archived.has(`${kind}:${id}`);
const nodeOf = (nodeId: string): CanvasNode => need([...canvases.values()].flatMap((c) => c.nodes).find((n) => n.id === nodeId), `canvas node ${nodeId}`);

export const mock: Backend = {
  appInfo: () => delay({ version: "0.1.0", cockpit_home: "(mock data)", db_path: "(mock data)" }),

  sessionsList: (s) => delay(state.sessions.filter((x) => (!s || x.state === s) && live("session", x.id) && (!x.work_item_id || live("item", x.work_item_id))).sort((a, b) => b.updated_at.localeCompare(a.updated_at))),
  sessionsGet: (sid) => delay(state.sessions.find((x) => x.id === sid) ?? null),
  inboxList: (s, kind) => delay(state.inbox.filter((x) => (!s || x.state === s) && (!kind || x.kind === kind)).sort((a, b) => a.created_at.localeCompare(b.created_at))),
  inboxAnswer: async (iid, answer) => {
    const item = need(state.inbox.find((x) => x.id === iid && x.state === "open"), `open inbox item ${iid}`);
    Object.assign(item, { state: "answered", answer, answered_at: nowIso() } satisfies Partial<InboxItem>);
    changed();
  },
  inboxDismiss: async (iid) => {
    const item = need(state.inbox.find((x) => x.id === iid && x.state === "open"), `open inbox item ${iid}`);
    Object.assign(item, { state: "dismissed", answered_at: nowIso() } satisfies Partial<InboxItem>);
    changed();
  },
  canvasLoad: async (wid) => structuredClone(canvasOf(wid)),
  canvasPlace: async (nid, x, y, w, h) => void Object.assign(nodeOf(nid), { x, y, w, h }),
  canvasAdd: async (wid, kind, text, x, y) => {
    const node: CanvasNode = { id: id("cn"), kind, ref_id: null, text, x, y, w: 260, h: 140 };
    canvasOf(wid).nodes.push(node);
    return node.id;
  },
  canvasSetText: async (nid, text) => void (nodeOf(nid).text = text),
  canvasRemove: async (nid) => {
    for (const c of canvases.values()) Object.assign(c, { nodes: c.nodes.filter((n) => n.id !== nid), edges: c.edges.filter((e) => e.from_node !== nid && e.to_node !== nid) });
  },
  canvasConnect: async (from_node, to_node) => {
    const edge = { id: id("ce"), from_node, to_node, origin: "user" as const };
    need([...canvases.values()].find((c) => c.nodes.some((n) => n.id === from_node)), `canvas node ${from_node}`).edges.push(edge);
    return edge.id;
  },
  canvasDisconnect: async (eid) => {
    for (const c of canvases.values()) c.edges = c.edges.filter((e) => e.id !== eid);
  },
  onChange: (cb) => {
    listeners.add(cb);
    return () => listeners.delete(cb);
  },
  pickFolder: async () => window.prompt("Folder for the new session (the browser preview has no folder picker)", "~/code/my-repo")?.trim() || null,
  devLog: async (line) => console.info(line),

  transcriptMessages: (sid) => delay(transcript(sid)),
  transcriptFollow: (sid, onMessages) => {
    const set = state.followers.get(sid) ?? new Set();
    state.followers.set(sid, set);
    set.add(onMessages);
    setTimeout(() => set.has(onMessages) && onMessages(structuredClone(transcript(sid))), 60);
    let n = 0;
    const live = state.sessions.find((x) => x.id === sid)?.state === "working";
    const timer = live ? setInterval(() => n < 40 && push(sid, data.nextLiveMessage(sid, n++)), 2500) : undefined;
    return () => {
      set.delete(onMessages);
      if (timer) clearInterval(timer);
    };
  },
  sessionSend: async (sid, text) => {
    push(sid, said(sid, "user", text));
    setTimeout(() => push(sid, said(sid, "assistant", "Mock reply: the browser preview has no agent behind it.")), 700);
  },
  sessionStart: async (req) => {
    const ses: Session = {
      id: id("ses"), harness: req.harness, origin: "app", state: "working", cwd: req.cwd, repo: null, branch: null,
      title: null, model: req.model ?? (req.harness === "opencode" ? "opencode-go/qwen3-coder" : "claude-sonnet-4-5"),
      transcript_path: null, work_item_id: req.work_item_id, workspace_id: req.workspace_id, summary: null, started_at: nowIso(), updated_at: nowIso(), ended_at: null,
    };
    state.sessions.unshift(ses);
    state.transcripts.set(ses.id, req.prompt ? [said(ses.id, "user", req.prompt)] : []);
    changed();
    return structuredClone(ses);
  },
  sessionFork: async (sid) => {
    const src = state.sessions.find((x) => x.id === sid);
    const ses: Session = {
      ...(src ?? { harness: "claude_code", cwd: null, repo: null, branch: null, model: null, transcript_path: null, work_item_id: null, workspace_id: null, summary: null }),
      id: id("ses"), origin: "app", state: "idle", title: src?.title ? `${src.title} (fork)` : null, started_at: nowIso(), updated_at: nowIso(), ended_at: null,
    };
    state.sessions.unshift(ses);
    data.forkOf[ses.id] = sid;
    state.transcripts.set(ses.id, transcript(sid).map((m) => ({ ...m, session_id: ses.id })));
    changed();
    return structuredClone(ses);
  },
  sessionPrompts: async () => {
    // A session started here is named by the first thing typed into it, as the backend names it from its transcript.
    const typed = state.sessions.filter((x) => !x.title).flatMap((x) => {
      const first = transcript(x.id).find((m) => m.role === "user")?.blocks.find((b) => b.type === "text");
      return first && first.type === "text" ? [[x.id, first.text] as const] : [];
    });
    return { ...Object.fromEntries(typed), ...data.prompts };
  },
  sessionResume: async () => {},
  sessionInterrupt: async (sid) => {
    const ses = state.sessions.find((x) => x.id === sid);
    if (ses) Object.assign(ses, { state: "idle", updated_at: nowIso() });
    changed();
  },
  sessionPromote: async (req) => {
    const item = { id: id("wi"), source: "manual" as const, kind: null, title: req.title, url: null, repo: null, number: null, status: "open" as const, created_at: nowIso(), updated_at: nowIso() };
    state.workItems.unshift(item);
    const ses = state.sessions.find((x) => x.id === req.session_id);
    if (ses) ses.work_item_id = item.id;
    changed();
    return structuredClone(item);
  },

  terminalsList: (cwd) => delay(state.terminals.filter((t) => t.cwd === (cwd ?? "~"))),
  terminalOpen: async (cwd, cols, rows) => {
    const term: TerminalInfo = { id: id("term"), cwd: cwd ?? "~", cmd: null, cols, rows, running: true };
    state.terminals.push(term);
    state.termLines.set(term.id, "");
    state.termLogs.set(term.id, `\x1b[2mmock terminal, no PTY attached\x1b[0m\r\n${PROMPT}`);
    return structuredClone(term);
  },
  terminalAttach: (tid, onEvent) => {
    const bytes = new TextEncoder();
    const sink = (d: string) => onEvent({ type: "output", bytes: bytes.encode(d) });
    const set = state.termSinks.get(tid) ?? new Set();
    state.termSinks.set(tid, set);
    set.add(sink);
    setTimeout(() => set.has(sink) && sink(state.termLogs.get(tid) ?? ""), 0);
    return () => set.delete(sink);
  },
  terminalWrite: async (tid, input) => {
    const out = (d: string) => {
      state.termLogs.set(tid, (state.termLogs.get(tid) ?? "") + d);
      state.termSinks.get(tid)?.forEach((f) => f(d));
    };
    let line = state.termLines.get(tid) ?? "";
    for (const ch of input) {
      if (ch === "\r") {
        out("\r\n" + termReply(line) + PROMPT);
        line = "";
      } else if (ch === "\x7f") {
        if (line) {
          line = line.slice(0, -1);
          out("\b \b");
        }
      } else if (ch >= " ") {
        line += ch;
        out(ch);
      }
    }
    state.termLines.set(tid, line);
  },
  terminalResize: async () => {},
  terminalClose: async (tid) => {
    state.terminals = state.terminals.filter((t) => t.id !== tid);
    state.termSinks.delete(tid);
    state.termLines.delete(tid);
    state.termLogs.delete(tid);
  },

  workItemsList: () => delay(state.workItems.filter((w) => live("item", w.id))),
  archivedWorkItems: () => delay(state.workItems.filter((w) => !live("item", w.id))),
  archivedSessions: () => delay(state.sessions.filter((x) => !live("session", x.id))),
  archiveSet: async (kind, id, on) => {
    if (on) archived.set(`${kind}:${id}`, new Date().toISOString());
    else archived.delete(`${kind}:${id}`);
    changed();
  },
  recentsHidden: () => delay({ ...hiddenRecents }),
  recentHide: async (key) => {
    hiddenRecents[key] = new Date().toISOString();
    changed();
  },
  workItemPullRequests: (wid) => delay(state.workItems.filter((w) => w.kind === "pr" && (w.id === wid || data.prOf[w.id] === wid))),
  workItemChecks: (wid) => delay(data.checks[wid] ?? []),
  workItemCreateWorktree: async (req) => {
    const item = need(state.workItems.find((w) => w.id === req.work_item_id), `work item ${req.work_item_id}`);
    const existing = state.workspaces.find((w) => w.work_item_id === item.id && w.kind === "worktree");
    if (existing) return structuredClone(existing);
    const ws = { id: id("ws"), kind: "worktree" as const, path: `~/.cockpit/worktrees/${item.id}`, repo: item.repo, branch: req.branch ?? `cockpit/${item.number ?? item.id}`, work_item_id: item.id, created_at: nowIso() };
    state.workspaces.push(ws);
    changed();
    return structuredClone(ws);
  },
  githubSync: async () => {
    await delay(null, 500);
    return { repos: 2, requests: 6, not_modified: 5, within_poll_interval: 0, work_items: state.workItems.filter((w) => w.source === "github").length, new_events: 0, ignored_own: 0 };
  },
  workspacesList: (itemId) => delay(state.workspaces.filter((w) => !itemId || w.work_item_id === itemId)),
  workspaceCreate: async (req) => {
    const ws = { id: id("ws"), kind: "worktree" as const, path: `~/.cockpit/worktrees/${req.branch ?? req.work_item_id}`, repo: null, branch: req.branch, work_item_id: req.work_item_id, created_at: nowIso() };
    state.workspaces.push(ws);
    changed();
    return structuredClone(ws);
  },
  workspaceRemove: async (idOrPath) => {
    const ws = need(state.workspaces.find((w) => w.id === idOrPath || w.path === idOrPath), `workspace ${idOrPath}`);
    state.workspaces = state.workspaces.filter((w) => w !== ws);
    changed();
    return structuredClone(ws);
  },

  workflowsList: () => delay(state.workflows),
  workflowsValidate: () => delay(state.workflows.map((e) => ({ ...e, last_run: null }))),
  workflowRuns: (name) => delay(state.runs.filter((r) => r.workflow === name)),
  workflowRun: (name) => {
    const entry = need(state.workflows.find((e) => e.workflow?.name === name), `workflow ${name}`);
    const r: WorkflowRun = { id: id("r"), workflow: name, reason: { type: "manual" }, status: "running", pid: null, session_id: null, event_id: null, cwd: null, output_tail: "", error: null, started_at: nowIso(), finished_at: null };
    state.runs.unshift(r);
    entry.last_run = r;
    if (entry.state) entry.state.running_run_id = r.id;
    changed();
    // Like the backend: resolves when the run has finished.
    return new Promise((resolve) =>
      setTimeout(() => {
        Object.assign(r, { status: "succeeded", finished_at: nowIso(), output_tail: "Mock run finished" });
        if (entry.state) entry.state.running_run_id = null;
        changed();
        resolve(structuredClone(r));
      }, 2500),
    );
  },

  learnList: () => delay(state.learnings),
  learnApply: async (cid) => {
    const c = need(state.learnings.waiting.find((x) => x.id === cid), `proposal ${cid}`);
    state.learnings.waiting = state.learnings.waiting.filter((x) => x !== c);
    state.learnings.applied.unshift({ ...c, error: null, at: nowIso() });
    changed();
  },
  learnDismiss: async (cid) => {
    need(state.learnings.waiting.find((x) => x.id === cid), `proposal ${cid}`);
    state.learnings.waiting = state.learnings.waiting.filter((x) => x.id !== cid);
    changed();
  },
  learnUndo: async (cid) => {
    need(state.learnings.applied.find((x) => x.id === cid), `proposal ${cid}`);
    state.learnings.applied = state.learnings.applied.filter((x) => x.id !== cid);
    changed();
  },

  skillsReport: () =>
    delay({
      ...data.skillsReport,
      skills: data.skillsReport.skills.map((s) => {
        const signals = state.invocations.filter((i) => i.skill === s.skill).flatMap((i) => i.signals);
        return { ...s, thumbs_up: s.thumbs_up + signals.filter((k) => k === "rating_up").length, thumbs_down: s.thumbs_down + signals.filter((k) => k === "rating_down").length };
      }),
    }),
  skillsInvocations: (skill, limit = 20) => delay(state.invocations.filter((i) => !skill || i.skill === skill).sort((a, b) => b.started_at.localeCompare(a.started_at)).slice(0, limit)),
  skillsRate: async (invocationId, rating) => {
    const inv = need(state.invocations.find((i) => i.id === invocationId), `invocation ${invocationId}`);
    inv.signals = [...inv.signals.filter((k) => k !== "rating_up" && k !== "rating_down"), rating === "up" ? "rating_up" : "rating_down"];
    changed();
  },

  bragEntries: (status) => delay(state.brag.filter((e) => !status || e.status === status).sort((a, b) => a.date.localeCompare(b.date))),
  bragSetStatus: async (bid, status) => {
    Object.assign(brag(bid), { status, updated_at: nowIso() });
    changed();
  },
  bragEdit: async (bid, edit) => {
    if (edit.title !== undefined && !edit.title.trim()) throw new Error("an entry needs a title");
    const entry = Object.assign(brag(bid), edit, { updated_at: nowIso() });
    changed();
    return structuredClone(entry);
  },
  bragAdd: async (add) => {
    if (!add.title.trim()) throw new Error("an entry needs a title");
    const entry: BragEntry = {
      id: id("br"), source_ref: `manual:${id("m")}`, source: "manual", date: add.date ?? nowIso().slice(0, 10), title: add.title, problem: add.problem ?? "", action: add.action ?? "", result: add.result ?? "",
      links: add.links ?? [], tags: add.tags ?? [], repo: add.repo ?? null, confidence: 1, credited: "own", status: "approved", session_id: null, created_at: nowIso(), updated_at: nowIso(),
    };
    state.brag.push(entry);
    changed();
    return structuredClone(entry);
  },
  // A stand-in for the real week (Monday to Sunday): the last seven days.
  bragDigestWeek: () => {
    const from = new Date(Date.now() - 6 * 86_400_000).toISOString().slice(0, 10);
    return delay({ from, to: nowIso().slice(0, 10), entries: state.brag.filter((e) => e.status === "approved" && e.date >= from).sort((a, b) => a.date.localeCompare(b.date)) });
  },
  bragExport: (period) => delay(bragDocument(period)),

  artifactsList: (subject) =>
    delay(
      state.artifacts.filter(
        (a) => (subject.session_id && a.session_id === subject.session_id) || (subject.work_item_id && (a.work_item_id === subject.work_item_id || state.sessions.some((x) => x.id === a.session_id && x.work_item_id === subject.work_item_id))),
      ),
    ),
  artifactRead: async (aid) => {
    const artifact = need(state.artifacts.find((a) => a.id === aid), `artifact ${aid}`);
    return delay({ artifact, content: data.artifactBodies[aid] ?? "" });
  },
};
