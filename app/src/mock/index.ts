// MOCK BACKEND. In-memory, not persisted, not real. Reached only through src/api.ts
// when src/mock/flag.ts says so. Phase 2 deletes a function here as soon as the Rust
// command behind it exists (see app/WIRING.md).
import type { Backend } from "../api";
import type { BragDigest, BragEntry, BragPeriod, InboxItem, Session, TerminalInfo, TranscriptMessage, WorkflowRun } from "../types";
import * as data from "./data";
import { MOCK_MODE } from "./flag";

const delay = <T,>(value: T, ms = 60): Promise<T> => new Promise((r) => setTimeout(() => r(structuredClone(value)), ms));
const nowIso = () => new Date().toISOString().replace(/\.\d+Z$/, "Z");
let seq = 0;
const id = (prefix: string) => `${prefix}-${Date.now().toString(36)}${(seq++).toString(36)}`;

const listeners = new Set<() => void>();
const changed = () => listeners.forEach((l) => l());

const state = {
  sessions: [...data.sessions],
  inbox: [...data.inboxItems],
  // Next to real sessions ("unwired") no invented GitHub items are listed: only ones the user promotes.
  workItems: MOCK_MODE === "all" ? [...data.workItems] : [],
  workspaces: [...data.workspaces],
  proposals: [...data.proposals],
  brag: [...data.bragEntries],
  workflows: [...data.workflows],
  runs: [...data.workflowRuns],
  artifacts: [...data.artifacts],
  transcripts: new Map<string, TranscriptMessage[]>(),
  followers: new Map<string, Set<(m: TranscriptMessage) => void>>(),
  terminals: [] as TerminalInfo[],
  termSinks: new Map<string, Set<(d: string) => void>>(),
  termLines: new Map<string, string>(),
};

/** Sessions created by the mocked start/fork. api.ts merges them into the real list in "unwired" mode. */
export const localSessions: Session[] = [];

function transcript(sessionId: string): TranscriptMessage[] {
  let t = state.transcripts.get(sessionId);
  if (!t) {
    t = data.transcriptFor(sessionId);
    state.transcripts.set(sessionId, t);
  }
  return t;
}

function push(sessionId: string, m: TranscriptMessage) {
  transcript(sessionId).push(m);
  state.followers.get(sessionId)?.forEach((f) => f(m));
}

function need<T>(v: T | undefined, what: string): T {
  if (v === undefined) throw new Error(`mock: no ${what}`);
  return v;
}

const PERIOD_DAYS: Record<BragPeriod, number> = { week: 7, month: 30, quarter: 91 };
const PERIOD_LABEL: Record<BragPeriod, string> = { week: "This week", month: "Last 30 days", quarter: "This quarter" };

function digest(period: BragPeriod): BragDigest {
  const cutoff = Date.now() - PERIOD_DAYS[period] * 86_400_000;
  const entries = state.brag.filter((e) => e.state === "approved" && Date.parse(e.date) >= cutoff);
  const line = (e: BragEntry) => `- **${e.title}** (${e.date}). ${e.impact}${e.links.length ? " " + e.links.map((l) => `[${l.label}](${l.url})`).join(", ") : ""}`;
  const mine = entries.filter((e) => e.credit === "me");
  const delegated = entries.filter((e) => e.credit === "delegated");
  const parts = [`# ${PERIOD_LABEL[period]}`, "", `${entries.length} approved ${entries.length === 1 ? "entry" : "entries"}: ${mine.length} mine, ${delegated.length} delegated.`];
  if (mine.length) parts.push("", "## My work", "", ...mine.map(line));
  if (delegated.length) parts.push("", "## Delegated to agents", "", ...delegated.map(line));
  if (!entries.length) parts.push("", "Nothing approved in this period yet.");
  return { period, label: PERIOD_LABEL[period], entry_count: entries.length, markdown: parts.join("\n") };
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

export const mock: Backend = {
  appInfo: () => delay({ version: "0.1.0", cockpit_home: "(mock data)", db_path: "(mock data)" }),

  sessionsList: (s) => delay(state.sessions.filter((x) => !s || x.state === s).sort((a, b) => b.updated_at.localeCompare(a.updated_at))),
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
  notify: async (req) => {
    const item = state.inbox.find((x) => x.id === req.item_id);
    if (item) item.notified_at = nowIso();
    console.info("[mock notify]", req.title);
  },
  onChange: (cb) => {
    listeners.add(cb);
    return () => listeners.delete(cb);
  },

  transcriptMessages: (sid) => delay(transcript(sid)),
  transcriptFollow: (sid, onMessage) => {
    const set = state.followers.get(sid) ?? new Set();
    state.followers.set(sid, set);
    set.add(onMessage);
    let n = 0;
    const live = state.sessions.find((x) => x.id === sid)?.state === "working";
    const timer = live ? setInterval(() => n < 40 && push(sid, data.nextLiveMessage(sid, n++)), 2500) : undefined;
    return () => {
      set.delete(onMessage);
      if (timer) clearInterval(timer);
    };
  },
  sessionSend: async (sid, text) => {
    push(sid, { id: id("m"), session_id: sid, role: "user", ts: nowIso(), text, tool: null });
    setTimeout(() => push(sid, { id: id("m"), session_id: sid, role: "assistant", ts: nowIso(), text: "Mock reply: sending is not wired to an agent yet (see app/WIRING.md).", tool: null }), 700);
  },
  sessionStart: async (req) => {
    const ses: Session = {
      id: id("ses"), harness: req.harness, origin: "app", state: "working", cwd: req.cwd, repo: null, branch: null,
      title: req.prompt.split("\n")[0]!.slice(0, 60) || "New session", model: req.harness === "opencode" ? "opencode-go/qwen3-coder" : "claude-sonnet-4-5",
      transcript_path: null, work_item_id: req.work_item_id, workspace_id: null, summary: null, started_at: nowIso(), updated_at: nowIso(), ended_at: null,
    };
    state.sessions.unshift(ses);
    localSessions.unshift(ses);
    state.transcripts.set(ses.id, req.prompt ? [{ id: id("m"), session_id: ses.id, role: "user", ts: nowIso(), text: req.prompt, tool: null }] : []);
    changed();
    return structuredClone(ses);
  },
  sessionFork: async (sid) => {
    const src = state.sessions.find((x) => x.id === sid);
    const ses: Session = {
      ...(src ?? { harness: "claude_code", cwd: null, repo: null, branch: null, model: null, transcript_path: null, work_item_id: null, workspace_id: null, summary: null }),
      id: id("ses"), origin: "app", state: "idle", title: `${src?.title ?? "Session"} (fork)`, started_at: nowIso(), updated_at: nowIso(), ended_at: null,
    };
    state.sessions.unshift(ses);
    localSessions.unshift(ses);
    state.transcripts.set(ses.id, transcript(sid).map((m) => ({ ...m, session_id: ses.id })));
    changed();
    return structuredClone(ses);
  },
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

  terminalsList: (sid) => delay(state.terminals.filter((t) => t.session_id === sid)),
  terminalOpen: async (sid) => {
    const n = state.terminals.filter((t) => t.session_id === sid).length + 1;
    const ses = state.sessions.find((x) => x.id === sid);
    const term: TerminalInfo = { id: id("term"), session_id: sid, workspace_id: ses?.workspace_id ?? null, title: `zsh ${n}`, cwd: ses?.cwd ?? null };
    state.terminals.push(term);
    return structuredClone(term);
  },
  terminalAttach: (tid, onData) => {
    const set = state.termSinks.get(tid) ?? new Set();
    state.termSinks.set(tid, set);
    set.add(onData);
    if (!state.termLines.has(tid)) {
      state.termLines.set(tid, "");
      setTimeout(() => onData(`\x1b[2mmock terminal, no PTY attached\x1b[0m\r\n${PROMPT}`), 0);
    }
    return () => set.delete(onData);
  },
  terminalWrite: async (tid, input) => {
    const out = (d: string) => state.termSinks.get(tid)?.forEach((f) => f(d));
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
  },

  workItemsList: () => delay(state.workItems),
  githubSync: async () => {
    await delay(null, 500);
    return { repos: 2, added: 0, updated: state.workItems.filter((w) => w.source === "github").length, synced_at: nowIso() };
  },
  workspacesList: () => delay(state.workspaces),

  workflowsList: () => delay(state.workflows),
  workflowRuns: (name) => delay(state.runs.filter((r) => r.workflow === name)),
  workflowRun: async (name) => {
    const wf = need(state.workflows.find((w) => w.name === name), `workflow ${name}`);
    const r: WorkflowRun = { id: id("r"), workflow: name, status: "running", started_at: nowIso(), ended_at: null, session_id: null, summary: "Started by hand" };
    state.runs.unshift(r);
    wf.last_run = r;
    changed();
    setTimeout(() => {
      Object.assign(r, { status: "ok", ended_at: nowIso(), summary: "Mock run finished" });
      changed();
    }, 2500);
    return structuredClone(r);
  },

  learnProposals: () => delay(state.proposals.filter((p) => p.state === "pending")),
  learnApprove: async (pid, edited) => {
    const p = need(state.proposals.find((x) => x.id === pid), `proposal ${pid}`);
    p.state = "approved";
    if (edited !== undefined) p.diff = edited;
    changed();
  },
  learnReject: async (pid) => {
    need(state.proposals.find((x) => x.id === pid), `proposal ${pid}`).state = "rejected";
    changed();
  },

  skillsReport: () => delay(data.skillsReport),

  bragEntries: () => delay([...state.brag].sort((a, b) => b.date.localeCompare(a.date))),
  bragSetState: async (bid, s) => {
    need(state.brag.find((x) => x.id === bid), `brag entry ${bid}`).state = s;
    changed();
  },
  bragEdit: async (bid, patch) => {
    Object.assign(need(state.brag.find((x) => x.id === bid), `brag entry ${bid}`), patch);
    changed();
  },
  bragDigest: (period) => delay(digest(period)),
  bragExport: (period) => delay(digest(period).markdown),

  artifactsList: (subject) =>
    delay(state.artifacts.filter((a) => (subject.session_id && a.session_id === subject.session_id) || (subject.work_item_id && a.work_item_id === subject.work_item_id))),
  artifactRead: async (aid) => {
    const artifact = need(state.artifacts.find((a) => a.id === aid), `artifact ${aid}`);
    return delay({ artifact, content: data.artifactBodies[aid] ?? "" });
  },
};
