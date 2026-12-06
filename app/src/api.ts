// The one data layer. Every backend call the UI makes goes through `api`.
// `Backend` is the full contract. `real` calls Rust (app/src-tauri); `mock` (src/mock)
// serves the same contract in memory for the browser preview (`bun run dev:mock`).
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { MOCK_MODE } from "./mock/flag";
import { mock } from "./mock";
import type {
  AppInfo,
  Artifact,
  ArtifactContent,
  BragAdd,
  BragEdit,
  BragEntry,
  Canvas,
  CanvasNodeKind,
  Check,
  BragPeriod,
  BragStatus,
  BragWeek,
  CreateWorktreeRequest,
  InboxAnswer,
  InboxItem,
  InboxKind,
  InboxState,
  Learnings,
  Message,
  ItemWorktreeRequest,
  PromoteRequest,
  Session,
  SessionState,
  SkillInvocation,
  SkillRating,
  SkillsReport,
  StartSessionRequest,
  SyncReport,
  TerminalEvent,
  TerminalInfo,
  WorkItem,
  WorkflowEntry,
  WorkflowRun,
  Workspace,
} from "./types";

type Unsubscribe = () => void;

export interface Backend {
  // ── core ──
  appInfo(): Promise<AppInfo>;
  sessionsList(state?: SessionState): Promise<Session[]>;
  sessionsGet(id: string): Promise<Session | null>;
  inboxList(state?: InboxState, kind?: InboxKind): Promise<InboxItem[]>;
  inboxAnswer(id: string, answer: InboxAnswer): Promise<void>;
  inboxDismiss(id: string): Promise<void>;
  // A work item's canvas (cockpit_core::canvas), drawn by views/project/Canvas.tsx.
  canvasLoad(workItemId: string): Promise<Canvas>;
  canvasPlace(nodeId: string, x: number, y: number, w: number, h: number): Promise<void>;
  /** Adds a note or link node; resolves to its id. */
  canvasAdd(workItemId: string, kind: CanvasNodeKind, text: string, x: number, y: number): Promise<string>;
  canvasSetText(nodeId: string, text: string): Promise<void>;
  canvasRemove(nodeId: string): Promise<void>;
  /** Resolves to the new edge's id. */
  canvasConnect(fromNode: string, toNode: string): Promise<string>;
  canvasDisconnect(edgeId: string): Promise<void>;
  /** Fires when the database changed (any process). */
  onChange(callback: () => void): Unsubscribe;
  /** The native folder picker. `null` when the user cancels. */
  pickFolder(): Promise<string | null>;
  /** Dev self-test only: prints a line into the `tauri dev` output. */
  devLog(line: string): Promise<void>;

  // ── agents ──
  transcriptMessages(sessionId: string): Promise<Message[]>;
  /** The whole transcript, then every new message as it is written, in batches. */
  transcriptFollow(sessionId: string, onMessages: (batch: Message[]) => void): Unsubscribe;
  /** Sends a message; a session the app is not hosting any more is reopened first. */
  sessionSend(sessionId: string, text: string): Promise<void>;
  sessionStart(request: StartSessionRequest): Promise<Session>;
  sessionResume(sessionId: string): Promise<void>;
  sessionFork(sessionId: string): Promise<Session>;
  sessionInterrupt(sessionId: string): Promise<void>;
  sessionPromote(request: PromoteRequest): Promise<WorkItem>;
  /** First prompts of the sessions that have no title, by session id: what such a session is called. */
  sessionPrompts(): Promise<Record<string, string>>;
  /** Archives or restores a session or a project. Archived things leave the default lists. */
  archiveSet(kind: "session" | "item", id: string, archived: boolean): Promise<void>;
  archivedSessions(): Promise<Session[]>;
  archivedWorkItems(): Promise<WorkItem[]>;
  /** Rows removed from "Recent": entry key → when. */
  recentsHidden(): Promise<Record<string, string>>;
  recentHide(key: string): Promise<void>;

  /** Terminals started in `cwd` (null = the home directory, where a session without a folder gets its terminals). */
  terminalsList(cwd: string | null): Promise<TerminalInfo[]>;
  terminalOpen(cwd: string | null, cols: number, rows: number): Promise<TerminalInfo>;
  /** Follows a terminal: the scrollback first, then live output, then one exit. Unsubscribing frees the backend subscription. */
  terminalAttach(terminalId: string, onEvent: (event: TerminalEvent) => void): Unsubscribe;
  terminalWrite(terminalId: string, data: string): Promise<void>;
  terminalResize(terminalId: string, cols: number, rows: number): Promise<void>;
  terminalClose(terminalId: string): Promise<void>;

  workItemsList(): Promise<WorkItem[]>;
  /** Creates the item's worktree, or returns the one it already has. */
  workItemCreateWorktree(request: ItemWorktreeRequest): Promise<Workspace>;
  /** A pull request's CI checks, each with its latest conclusion. */
  workItemChecks(workItemId: string): Promise<Check[]>;
  /** The project itself when it is a pull request, plus the pull requests on its sessions' branches. */
  workItemPullRequests(workItemId: string): Promise<WorkItem[]>;
  githubSync(): Promise<SyncReport>;
  workspacesList(workItemId?: string): Promise<Workspace[]>;
  workspaceCreate(request: CreateWorktreeRequest): Promise<Workspace>;
  /** Refuses a worktree with uncommitted work unless `force`. */
  workspaceRemove(idOrPath: string, force: boolean): Promise<Workspace>;

  workflowsList(): Promise<WorkflowEntry[]>;
  workflowsValidate(): Promise<WorkflowEntry[]>;
  /** "Run now": resolves when the run has finished; it is listed as running meanwhile. */
  workflowRun(name: string): Promise<WorkflowRun>;
  /** Newest first. */
  workflowRuns(name: string): Promise<WorkflowRun[]>;

  /** Pending proposals, oldest first. */
  /** The Learnings page: proposals that wait (oldest first) and applied changes (newest first). */
  learnList(): Promise<Learnings>;
  /** Applies a proposal that waits. */
  learnApply(id: string): Promise<void>;
  /** Drops a proposal that waits. */
  learnDismiss(id: string): Promise<void>;
  /** Takes an applied change back out of its target. */
  learnUndo(id: string): Promise<void>;

  skillsReport(): Promise<SkillsReport>;
  /** Recent invocations, newest first. */
  skillsInvocations(skill?: string, limit?: number): Promise<SkillInvocation[]>;
  /** A new rating of the same invocation replaces the old one. */
  skillsRate(invocationId: string, rating: SkillRating): Promise<void>;

  /** Oldest first. */
  bragEntries(status?: BragStatus): Promise<BragEntry[]>;
  bragSetStatus(id: string, status: BragStatus): Promise<void>;
  bragEdit(id: string, edit: BragEdit): Promise<BragEntry>;
  /** A manual entry, stored approved. */
  bragAdd(entry: BragAdd): Promise<BragEntry>;
  /** This week's entries, hidden ones left out: the Brag tab's weekly rollup. Reads only. */
  bragDigestWeek(): Promise<BragWeek>;
  /** The brag document (markdown) for the period containing today; hidden entries are left out. */
  bragExport(period: BragPeriod): Promise<string>;

  artifactsList(subject: { session_id?: string; work_item_id?: string }): Promise<Artifact[]>;
  artifactRead(id: string): Promise<ArtifactContent>;
}

const DB_CHANGED = "cockpit://db-changed"; // app/src-tauri/src/types.rs

const real: Backend = {
  // ── core (src-tauri/src/commands.rs) ──
  appInfo: () => invoke("app_info"),
  sessionsList: (state) => invoke("sessions_list", { state: state ?? null, limit: null }),
  sessionsGet: (id) => invoke("sessions_get", { id }),
  inboxList: (state, kind) => invoke("inbox_list", { state: state ?? null, kind: kind ?? null }),
  inboxAnswer: (id, answer) => invoke("inbox_answer", { id, answer }),
  inboxDismiss: (id) => invoke("inbox_dismiss", { id }),
  canvasLoad: (workItemId) => invoke("canvas_load", { workItemId }),
  canvasPlace: (nodeId, x, y, w, h) => invoke("canvas_place", { nodeId, x, y, w, h }),
  canvasAdd: (workItemId, kind, text, x, y) => invoke("canvas_add", { workItemId, kind, text, x, y }),
  canvasSetText: (nodeId, text) => invoke("canvas_set_text", { nodeId, text }),
  canvasRemove: (nodeId) => invoke("canvas_remove", { nodeId }),
  canvasConnect: (fromNode, toNode) => invoke("canvas_connect", { fromNode, toNode }),
  canvasDisconnect: (edgeId) => invoke("canvas_disconnect", { edgeId }),
  onChange: (callback) => {
    const pending = listen(DB_CHANGED, () => callback());
    return () => void pending.then((off) => off());
  },
  pickFolder: () => openDialog({ directory: true, multiple: false, title: "Open a folder for the new session" }),
  devLog: (line) => invoke("dev_log", { line }),

  // ── agents (src-tauri/src/agents.rs) ──
  transcriptMessages: (sessionId) => invoke("transcript_messages", { sessionId }),
  transcriptFollow: (sessionId, onMessages) => {
    const onMessagesChannel = new Channel<Message[]>(onMessages);
    const started = invoke("transcript_follow", { sessionId, onMessages: onMessagesChannel });
    started.catch((e) => console.error("transcript_follow failed", e));
    // Unfollow only after the follow is registered, or a quick unmount would leave it running.
    return () => void started.finally(() => invoke("transcript_unfollow", { channelId: onMessagesChannel.id }));
  },
  sessionSend: (sessionId, text) => invoke("session_send", { sessionId, text }),
  sessionPrompts: () => invoke("session_prompts"),
  archiveSet: (kind, id, archived) => invoke("archive_set", { kind, id, archived }),
  archivedSessions: () => invoke("archived_sessions"),
  archivedWorkItems: () => invoke("archived_work_items"),
  recentsHidden: () => invoke("recents_hidden"),
  recentHide: (key) => invoke("recent_hide", { key }),
  sessionStart: (request) => invoke("session_start", { request }),
  sessionResume: (sessionId) => invoke("session_resume", { sessionId }),
  sessionFork: (sessionId) => invoke("session_fork", { sessionId }),
  sessionInterrupt: (sessionId) => invoke("session_interrupt", { sessionId }),
  artifactsList: (subject) => invoke("artifacts_list", { sessionId: subject.session_id ?? null, workItemId: subject.work_item_id ?? null }),
  artifactRead: (id) => invoke("artifact_read", { id }),

  // ── ops (src-tauri/src/ops.rs) ──
  sessionPromote: (request) => invoke("session_promote", { request }),
  terminalsList: (cwd) => invoke("terminals_list", { cwd }),
  terminalOpen: (cwd, cols, rows) => invoke("terminal_open", { cwd, cols, rows }),
  terminalAttach: (id, onEvent) => {
    // Output arrives as raw bytes (ArrayBuffer), the exit as the JSON of TerminalEvent::Exit.
    const onEventChannel = new Channel<ArrayBuffer | Extract<TerminalEvent, { type: "exit" }>>((m) =>
      onEvent(m instanceof ArrayBuffer ? { type: "output", bytes: new Uint8Array(m) } : m),
    );
    const attached = invoke<number>("terminal_attach", { id, onEvent: onEventChannel });
    attached.catch((e) => console.error("terminal_attach failed", e));
    return () => {
      onEventChannel.onmessage = () => {};
      void attached.then((attachment) => invoke("terminal_detach", { attachment })).catch(() => {});
    };
  },
  terminalWrite: (id, data) => invoke("terminal_write", { id, data }),
  terminalResize: (id, cols, rows) => invoke("terminal_resize", { id, cols, rows }),
  terminalClose: (id) => invoke("terminal_close", { id }),
  workItemsList: () => invoke("work_items_list"),
  workItemChecks: (workItemId) => invoke("work_item_checks", { workItemId }),
  workItemPullRequests: (workItemId) => invoke("work_item_pull_requests", { workItemId }),
  workItemCreateWorktree: (request) => invoke("work_item_create_worktree", { request }),
  githubSync: () => invoke("github_sync"),
  workspacesList: (workItemId) => invoke("workspaces_list", { workItemId: workItemId ?? null }),
  workspaceCreate: (request) => invoke("workspace_create", { request }),
  workspaceRemove: (idOrPath, force) => invoke("workspace_remove", { idOrPath, force }),
  workflowsList: () => invoke("workflows_list"),
  workflowsValidate: () => invoke("workflows_validate"),
  workflowRun: (name) => invoke("workflow_run", { name }),
  workflowRuns: (name) => invoke("workflow_runs", { name, limit: null }),

  // ── learn (src-tauri/src/learn.rs) ──
  learnList: () => invoke("learn_list"),
  learnApply: (id) => invoke("learn_apply", { id }),
  learnDismiss: (id) => invoke("learn_dismiss", { id }),
  learnUndo: (id) => invoke("learn_undo", { id }),

  // ── insight (src-tauri/src/insight.rs) ──
  skillsReport: () => invoke("skills_report"),
  skillsInvocations: (skill, limit) => invoke("skills_invocations", { skill: skill ?? null, limit: limit ?? null }),
  skillsRate: async (invocation, rating) => void (await invoke("skills_rate", { invocation, rating })),
  bragEntries: (status) => invoke("brag_entries", { status: status ?? null }),
  bragSetStatus: (id, status) => invoke("brag_set_status", { id, status }),
  bragEdit: (id, edit) => invoke("brag_edit", { id, edit }),
  bragAdd: (entry) => invoke("brag_add", { entry }),
  bragDigestWeek: () => invoke("brag_digest_week"),
  bragExport: (period) => invoke("brag_export", { period }),
};

/** Inside the app every call goes to Rust. The mock answers only in the browser preview. */
export const api: Backend = MOCK_MODE === "all" ? mock : real;
