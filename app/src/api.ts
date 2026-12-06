// The one data layer. Every backend call the UI makes goes through `api`.
// `Backend` is the full contract; `real` holds what Rust serves today, `mock`
// (src/mock) holds all of it. Phase 2: implement a function in `real`, add its name
// to WIRED, delete it from WIRING.md. Nothing else in the UI changes.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { MOCK_MODE } from "./mock/flag";
import { localSessions, mock } from "./mock";
import type {
  AppInfo,
  Artifact,
  ArtifactContent,
  BragDigest,
  BragEntry,
  BragPeriod,
  BragState,
  GithubSyncResult,
  InboxAnswer,
  InboxItem,
  InboxKind,
  InboxState,
  LearnProposal,
  NotifyRequest,
  PromoteRequest,
  Session,
  SessionState,
  SkillsReport,
  StartSessionRequest,
  TerminalInfo,
  TranscriptMessage,
  WorkItem,
  Workflow,
  WorkflowRun,
  Workspace,
} from "./types";

type Unsubscribe = () => void;

export interface Backend {
  // ── wired to Rust (cockpit-core) ──
  appInfo(): Promise<AppInfo>;
  sessionsList(state?: SessionState): Promise<Session[]>;
  sessionsGet(id: string): Promise<Session | null>;
  inboxList(state?: InboxState, kind?: InboxKind): Promise<InboxItem[]>;
  inboxAnswer(id: string, answer: InboxAnswer): Promise<void>;
  inboxDismiss(id: string): Promise<void>;
  /** Stub in Rust for now: logs and marks the item notified. */
  notify(request: NotifyRequest): Promise<void>;
  /** Fires when the database changed (any process). */
  onChange(callback: () => void): Unsubscribe;

  // ── not wired yet: mock-backed, shapes in app/WIRING.md ──
  transcriptMessages(sessionId: string): Promise<TranscriptMessage[]>;
  transcriptFollow(sessionId: string, onMessage: (m: TranscriptMessage) => void): Unsubscribe;
  sessionSend(sessionId: string, text: string): Promise<void>;
  sessionStart(request: StartSessionRequest): Promise<Session>;
  sessionFork(sessionId: string): Promise<Session>;
  sessionInterrupt(sessionId: string): Promise<void>;
  sessionPromote(request: PromoteRequest): Promise<WorkItem>;

  terminalsList(sessionId: string): Promise<TerminalInfo[]>;
  terminalOpen(sessionId: string): Promise<TerminalInfo>;
  terminalAttach(terminalId: string, onData: (data: string) => void): Unsubscribe;
  terminalWrite(terminalId: string, data: string): Promise<void>;
  terminalResize(terminalId: string, cols: number, rows: number): Promise<void>;
  terminalClose(terminalId: string): Promise<void>;

  workItemsList(): Promise<WorkItem[]>;
  githubSync(): Promise<GithubSyncResult>;
  workspacesList(): Promise<Workspace[]>;

  workflowsList(): Promise<Workflow[]>;
  workflowRun(name: string): Promise<WorkflowRun>;
  workflowRuns(name: string): Promise<WorkflowRun[]>;

  learnProposals(): Promise<LearnProposal[]>;
  learnApprove(id: string, edited?: string): Promise<void>;
  learnReject(id: string): Promise<void>;

  skillsReport(): Promise<SkillsReport>;

  bragEntries(): Promise<BragEntry[]>;
  bragSetState(id: string, state: BragState): Promise<void>;
  bragEdit(id: string, patch: { title: string; impact: string }): Promise<void>;
  bragDigest(period: BragPeriod): Promise<BragDigest>;
  bragExport(period: BragPeriod): Promise<string>;

  artifactsList(subject: { session_id?: string; work_item_id?: string }): Promise<Artifact[]>;
  artifactRead(id: string): Promise<ArtifactContent>;
}

/** Functions served by Rust today. Everything else is mock-backed. */
const WIRED = ["appInfo", "sessionsList", "sessionsGet", "inboxList", "inboxAnswer", "inboxDismiss", "notify", "onChange"] as const;
type Wired = (typeof WIRED)[number];

const DB_CHANGED = "cockpit://db-changed"; // app/src-tauri/src/types.rs

const real: Pick<Backend, Wired> = {
  appInfo: () => invoke("app_info"),
  sessionsList: (state) => invoke("sessions_list", { state: state ?? null, limit: null }),
  sessionsGet: (id) => invoke("sessions_get", { id }),
  inboxList: (state, kind) => invoke("inbox_list", { state: state ?? null, kind: kind ?? null }),
  inboxAnswer: (id, answer) => invoke("inbox_answer", { id, answer }),
  inboxDismiss: (id) => invoke("inbox_dismiss", { id }),
  notify: (request) => invoke("notify", { request }),
  onChange: (callback) => {
    const pending = listen(DB_CHANGED, () => callback());
    return () => void pending.then((off) => off());
  },
};

function notWired(name: string) {
  return () => {
    throw new Error(`api.${name} is not wired to the backend yet (app/WIRING.md)`);
  };
}

function assemble(): Backend {
  if (MOCK_MODE === "all") return mock;
  const rest = MOCK_MODE === "unwired" ? mock : (Object.fromEntries(Object.keys(mock).map((k) => [k, notWired(k)])) as unknown as Backend);
  const merged: Backend = { ...rest, ...real };
  if (MOCK_MODE === "unwired") {
    // Phase-1 glue, delete with the mocks: sessions made by the mocked start/fork do not
    // exist in SQLite, so they are folded into the real list, and mock mutations also refresh.
    merged.sessionsList = async (state) => [...localSessions.filter((s) => !state || s.state === state), ...(await real.sessionsList(state))];
    merged.sessionsGet = async (id) => localSessions.find((s) => s.id === id) ?? real.sessionsGet(id);
    merged.onChange = (cb) => {
      const a = real.onChange(cb);
      const b = mock.onChange(cb);
      return () => (a(), b());
    };
  }
  return merged;
}

export const api: Backend = assemble();

/** True when `name` is answered by the mock module in this run (drives the "mock" tags in the UI). */
export function isMocked(name: keyof Backend): boolean {
  if (MOCK_MODE === "all") return true;
  return MOCK_MODE === "unwired" && !(WIRED as readonly string[]).includes(name);
}
