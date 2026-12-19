// The one data layer. Every backend call the UI makes goes through `api`.
// `Backend` is the full contract. `real` calls Rust (app/src-tauri); `mock` (src/mock)
// serves the same contract in memory for the browser preview (`bun run dev:mock`).
import { Channel, invoke as tauriInvoke, type InvokeArgs, type InvokeOptions } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { MOCK_MODE } from "./mock/flag";
import { CommandError } from "./lib/errors";
import { mock } from "./mock";
import { rrwReal, type RrwBackend } from "./rrw/api";
import type { UsageWindow } from "./agentsApi";
import type {
  AccountInfo,
  DbChanged,
  Attachment,
  Checkpoint,
  CommandList,
  FileSuggestion,
  LiveEvent,
  LiveState,
  McpServerDetail,
  PromptEntry,
  QueuedMessage,
  RewindOptions,
  RewindOutcome,
  RewindPreview,
  TaskOutput,
  SessionChanges,
  SendOutcome,
  TodoItem,
  AppInfo,
  Artifact,
  ArtifactContent,
  Cleanup,
  Effort,
  GithubStatus,
  InspectUpdate,
  MemoryUsage,
  ModelInfo,
  SessionInspection,
  SettingChange,
  LinkedRepo,
  RepoSetup,
  SetupStep,
  WorktreeSetup,
  NewNote,
  PermissionMode,
  NewProject,
  ProjectPatch,
  ProjectResource,
  ResourceKind,
  SearchHit,
  SessionOwner,
  SessionPlace,
  Place,
  RepoCommands,
  SessionPullRequests,
  SessionTicket,
  WorkRows,
  StartedWork,
  WorkIntent,
  BragAdd,
  BragEdit,
  BragEntry,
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
  LaunchDefaults,
  Harness,
  SyncReport,
  TerminalEvent,
  TerminalInfo,
  WorkItem,
  WorkflowEntry,
  WorkflowRun,
  Automation,
  AutomationEvent,
  AutomationOptions,
  AutomationProposal,
  Workspace,
  AttentionItem,
  NotificationLevel,
  Remedy,
  Subject,
} from "./types";

type Unsubscribe = () => void;

export interface Backend {
  // ── core ──
  appInfo(): Promise<AppInfo>;
  sessionsList(state?: SessionState): Promise<Session[]>;
  sessionsGet(id: string): Promise<Session | null>;
  inboxList(state?: InboxState, kind?: InboxKind): Promise<InboxItem[]>;
  /**
   * Answers an inbox item from anywhere; resolves to the session it unblocked, as it is now (null: no session).
   * `note` is text for the agent: with a denial it is the reason, otherwise it is sent as the next message.
   * `{ type: "allow", session: true }` allows every similar call for the rest of the session.
   */
  inboxAnswer(id: string, answer: InboxAnswer, note?: string): Promise<Session | null>;
  inboxDismiss(id: string): Promise<void>;
  /** Fires when the database changed (any process), with the tables that did. */
  onChange(callback: (change: DbChanged) => void): Unsubscribe;
  /** The native folder picker. `null` when the user cancels. */
  pickFolder(): Promise<string | null>;
  /** The native file picker. `null` when the user cancels. */
  pickFile(): Promise<string | null>;
  /** Dev self-test only: prints a line into the `tauri dev` output. */
  devLog(line: string): Promise<void>;
  /** Memory of the app, its WebKit helpers, the sidecar, agent processes and terminals, right now. Cheap: safe to poll. */
  memoryUsage(): Promise<MemoryUsage>;
  /** Caps how many sessions keep a Claude Code process (0 = no cap). Idle ones over it are closed and resume on their next message. */
  agentLimitSet(maxLive: number): Promise<number>;
  /** Days a chat may sit finished before it is archived on its own (kv `chats.archive_after_days`, default 7); 0 = never. */
  chatArchiveAfterDays(): Promise<number>;
  chatArchiveAfterDaysSet(days: number): Promise<number>;

  // ── agents ──
  transcriptMessages(sessionId: string): Promise<Message[]>;
  /**
   * The transcript, then every new message as it is written, in batches. With `tail`, only the last
   * `bytes` of a Claude Code transcript file are read first; `onSkipped` is told how many bytes of
   * earlier conversation that left out (0 = none).
   */
  transcriptFollow(sessionId: string, onMessages: (batch: Message[]) => void, tail?: { bytes: number; onSkipped: (bytes: number) => void }): Unsubscribe;
  /** The latest messages only, read from the end of the transcript: for previews. */
  transcriptTail(sessionId: string): Promise<Message[]>;
  /**
   * Sends a message, with images or PDFs; a session the app is not hosting any more is reopened first.
   * While a turn runs the message is queued (`queued: true`) and sent when the turn ends.
   */
  sessionSend(sessionId: string, text: string, attachments?: Attachment[]): Promise<SendOutcome>;
  sessionStart(request: StartSessionRequest): Promise<Session>;
  /** What a new session of `harness` starts with when neither the composer nor its profile chose (Settings). */
  launchDefaults(harness: Harness): Promise<LaunchDefaults>;
  launchDefaultsSet(harness: Harness, defaults: LaunchDefaults): Promise<LaunchDefaults>;
  sessionResume(sessionId: string): Promise<void>;
  /** A copy of the session; with `upToMessageId` (a `Message.id`, Claude Code) the copy ends at that message. */
  sessionFork(sessionId: string, upToMessageId?: string): Promise<Session>;
  sessionInterrupt(sessionId: string): Promise<void>;
  /** Resumes a session with a pending retry now (clears `stop.retry_at`, sends the automatic resume turn). */
  sessionRetryNow(sessionId: string): Promise<Session>;
  sessionPromote(request: PromoteRequest): Promise<WorkItem>;
  /** Derived names by session id: Claude Code's own title (generated or `/rename`d), else the first prompt. `Session.title`, set by the user, wins over it. */
  sessionPrompts(): Promise<Record<string, string>>;
  /** Names a session; null goes back to the derived name. */
  sessionRename(sessionId: string, title: string | null): Promise<Session>;
  /** Puts a session in a project, moves it to another, or (null) makes it a chat of its own. Its artifacts move with it. */
  sessionSetProject(sessionId: string, workItemId: string | null): Promise<Session>;
  /** What the session loaded, what fills its context, what it spent and which tools it ran. No model call. */
  sessionInspect(sessionId: string): Promise<SessionInspection>;
  /** A snapshot now and after every change, and usage / init / compaction events of a running turn in between. */
  sessionInspectFollow(sessionId: string, onUpdate: (update: InspectUpdate) => void): Unsubscribe;
  /** The models Claude Code offers this account. */
  modelsList(): Promise<ModelInfo[]>;
  /** The provider/model ids OpenCode offers (e.g. opencode-go/deepseek-v4.1-flash). */
  opencodeModels(): Promise<string[]>;
  /** The models Codex offers this account (its app-server's model/list). */
  codexModels(): Promise<ModelInfo[]>;
  /** Changes the model: now if the session is open in the app (also mid-turn), else on its next reopen. */
  sessionSetModel(sessionId: string, model: string): Promise<SettingChange>;
  sessionSetPermissionMode(sessionId: string, mode: PermissionMode): Promise<SettingChange>;
  sessionSetEffort(sessionId: string, effort: Effort): Promise<SettingChange>;
  /** Who has the session open: this app, a terminal (with the process id), or nobody. Only `terminal` blocks sending. */
  sessionOwner(sessionId: string): Promise<SessionOwner>;

  // ── parity round: the live session path (see app/WIRING.md) ──
  /** Every live event of the session from now on, in batches: streamed text, activity, limits, subagents, the queue. */
  sessionLiveFollow(sessionId: string, onEvents: (batch: LiveEvent[]) => void): Unsubscribe;
  /** What a view that opens mid-turn missed: the text being streamed, the queue, running tasks. */
  sessionLiveState(sessionId: string): Promise<LiveState>;
  sessionQueue(sessionId: string): Promise<QueuedMessage[]>;
  /** Takes a queued message back. false: it was already sent. */
  sessionQueueRemove(sessionId: string, queueId: string): Promise<boolean>;
  /** Hands a queued message to Claude Code now. Returns its message id, or null when it was no longer queued. */
  sessionQueueSendNow(sessionId: string, queueId: string): Promise<string | null>;
  /** The slash menu: commands, skills and agents of a session, or of a folder before one exists. */
  sessionCommands(target: { sessionId?: string; cwd?: string }): Promise<CommandList>;
  sessionAccount(sessionId?: string): Promise<AccountInfo>;
  /** MCP servers with their tools; null when the session is not open in the app. */
  sessionMcpServers(sessionId: string): Promise<McpServerDetail[] | null>;
  /** The plan's usage windows as the SDK reports them (experimental there: the shape may change; rejects when unavailable). */
  /** Reads the plan's usage through a live session, keeps it, and answers every window's current state. */
  sessionPlanUsage(sessionId: string): Promise<UsageWindow[]>;
  /** Stops one subagent or background task. false: the session is not open in the app. */
  sessionStopTask(sessionId: string, taskId: string): Promise<boolean>;
  /** The end of what a background shell or Monitor wrote (the last 64 KB once it ended). Only the session's own tasks. */
  sessionTaskOutput(sessionId: string, taskId: string): Promise<TaskOutput>;
  /** Moves a running tool call (or all of them) to the background so the turn goes on. */
  sessionBackgroundTask(sessionId: string, toolUseId?: string): Promise<boolean>;
  /** Compacts the conversation now, keeping what `instructions` asks for. */
  sessionCompact(sessionId: string, instructions?: string): Promise<SendOutcome>;
  /** The checklist as it stands (the last TodoWrite list, or the task list). */
  sessionChecklist(sessionId: string): Promise<TodoItem[]>;
  /** The thread of the subagent the `Agent` tool call `toolUseId` ran, from its saved transcript (past turns too). Empty when there is none. */
  sessionSubagentMessages(sessionId: string, toolUseId: string): Promise<Message[]>;
  /** The prompts the session can be rewound to, oldest first. */
  sessionCheckpoints(sessionId: string): Promise<Checkpoint[]>;
  /** What the session's folder has changed against its base branch (uncommitted work and new files included), as diffs. */
  sessionChanges(sessionId: string): Promise<SessionChanges>;
  /** What restoring the files to a prompt would change. Changes nothing. */
  sessionRewindPreview(sessionId: string, messageId: string): Promise<RewindPreview>;
  /** Rewinds files, conversation or both to a prompt. Re-subscribe `transcriptFollow` afterwards. */
  sessionRewind(sessionId: string, messageId: string, options: RewindOptions): Promise<RewindOutcome>;
  /** Files and folders under `cwd` matching `query`, for @ mentions (respects .gitignore). */
  fileSuggest(cwd: string, query: string, limit?: number): Promise<FileSuggestion[]>;
  /** The prompts sent from the app in `cwd`, newest first. */
  promptHistory(cwd: string, query?: string, limit?: number): Promise<PromptEntry[]>;
  /** Projects, sessions, notes and artifacts (titles and bodies), folders and links; archived ones are flagged. */
  search(query: string, limit?: number): Promise<SearchHit[]>;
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
  /** "Run…": a terminal in `cwd` with `command` typed into its shell; `command` is remembered as `repo`'s. */
  terminalRun(cwd: string, repo: string, command: string, cols: number, rows: number): Promise<TerminalInfo>;
  /** What "Run…" offers in the folder `path` of `repo` (`place.repo ?? place.path`): the last command run there, and the folder's package.json scripts and Makefile targets. */
  terminalCommands(repo: string, path: string): Promise<RepoCommands>;
  /** Follows a terminal: the scrollback first, then live output, then one exit. Unsubscribing frees the backend subscription. */
  terminalAttach(terminalId: string, onEvent: (event: TerminalEvent) => void): Unsubscribe;
  terminalWrite(terminalId: string, data: string): Promise<void>;
  terminalResize(terminalId: string, cols: number, rows: number): Promise<void>;
  terminalClose(terminalId: string): Promise<void>;

  /** Projects, pinned first. Issues and pull requests attached to a project are included, with `parent_id` set: hide those from the board. */
  workItemsList(): Promise<WorkItem[]>;
  /** A new project. With `github_url` the project is that issue or pull request. */
  projectCreate(project: NewProject): Promise<WorkItem>;
  /** Rename, describe, pin, mark done or reopen. Absent fields stay as they are. */
  projectUpdate(workItemId: string, patch: ProjectPatch): Promise<WorkItem>;
  /** Deletes the project with its resources and artifacts. Its sessions stay, as chats. */
  projectDelete(workItemId: string): Promise<void>;
  projectResources(workItemId: string): Promise<ProjectResource[]>;
  /** Adds a folder, file, url, github (issue / pull request URL) or repo (the clone's folder) to a project. */
  projectResourceAdd(workItemId: string, kind: ResourceKind, value: string, label?: string, primary?: boolean): Promise<ProjectResource>;
  projectResourceRemove(resourceId: string): Promise<void>;
  /** Makes a folder or repository the place the project's sessions start. */
  projectResourceSetPrimary(resourceId: string): Promise<void>;
  /** Adds a repository (its clone) the project also works in; it gets a worktree on the project's branch. */
  projectAddRepo(workItemId: string, folder: string): Promise<ProjectResource>;
  /** Where a new session of the project would run. Creates nothing. */
  projectPlace(workItemId: string): Promise<SessionPlace>;
  /** Every folder a new session of the project can run in: its worktrees, folders and repos, its sessions' folders, and every worktree git lists for those repos. */
  projectPlaces(workItemId: string): Promise<Place[]>;
  /** The session's own places, its own first: its folders, its project's, its child sessions', and their repos' main checkouts. Not the other worktrees git lists for those repos (other chats' checkouts). */
  sessionPlaces(sessionId: string): Promise<Place[]>;
  /** Where a terminal of the session can open: `sessionPlaces` plus its pull requests' clones and the worktree on each one's head branch, carrying it; its own first, then its pull requests'. No other worktree. */
  sessionTerminalPlaces(sessionId: string): Promise<Place[]>;
  /** The session's pull requests: the tracked ones whose head is the branch of one of its places, and its project's. The one on its own folder first, then the most recently updated. */
  sessionPullRequests(sessionId: string): Promise<WorkItem[]>;
  /** `sessionPullRequests` of each session, by id: what lists of sessions mark their rows with. */
  sessionsPullRequests(sessionIds: string[]): Promise<SessionPullRequests[]>;
  /** The Linear tickets of these chats outside projects (found in the background), by session then identifier. */
  sessionsTickets(sessionIds: string[]): Promise<SessionTicket[]>;
  /** Each tracked pull request's and issue's one home row, the other chats that touched it, and the rows' tickets. */
  workRows(): Promise<WorkRows>;
  /** Comments, reviews, bot reviews, check runs and state changes on the project's pull requests and issues, newest first. */
  /** The user looked at the project: what was said so far stops asking for attention. */
  projectMarkSeen(workItemId: string): Promise<void>;
  /** The user opened the session: its unseen dot clears. */
  sessionMarkSeen(sessionId: string): Promise<void>;
  /** The "needs attention" feed: what needs the user first, then by weight, newest first. */
  attentionList(): Promise<AttentionItem[]>;
  /** The user has this place open: its feed items are seen (a session's and a project's own unseen dot too). */
  attentionMarkSeen(subject: Subject): Promise<void>;
  /** Clears these items (`AttentionItem.key`) from the feed until they happen again. One that blocks an agent is answered, not dismissed: it fails. */
  attentionDismiss(keys: string[]): Promise<void>;
  /** Which news gets a macOS banner (Settings → Notifications). */
  notificationLevel(): Promise<NotificationLevel>;
  notificationLevelSet(level: NotificationLevel): Promise<NotificationLevel>;
  /** Picks a project up: worktrees (a pull request's on its head branch), then a session whose first prompt explains the ticket. Idempotent. */
  /** `intent` null: the project's session as it is (a new one explains, or reviews a review request). With an intent its prompt goes to the session on the pull request's branch, else the project's latest one, else a new one. */
  workItemStart(workItemId: string, intent?: WorkIntent | null): Promise<StartedWork>;
  /** Removes every worktree of the project; ones with uncommitted work are kept and reported unless `force`. */
  workItemCleanup(workItemId: string, force: boolean): Promise<Cleanup>;
  /** Links the repository cloned at `folder` (owner/name comes from its origin remote). */
  repoAdd(folder: string): Promise<LinkedRepo>;
  repoList(): Promise<LinkedRepo[]>;
  /** Stops polling `owner/name`. Projects, sessions and worktrees made from it stay. */
  repoRemove(repo: string): Promise<void>;
  /** Linked repos with their last sync and its error, and the state of the last sync as a whole. */
  githubStatus(): Promise<GithubStatus>;
  /** The repo's setup recipe; no steps when it has none. */
  repoSetupGet(repo: string): Promise<RepoSetup>;
  /** Replaces the repo's recipe. An empty step is refused. */
  repoSetupSet(repo: string, steps: SetupStep[]): Promise<RepoSetup>;
  /** How the setup went in each worktree of the project. */
  worktreeSetups(workItemId: string): Promise<WorktreeSetup[]>;
  /** Queues a worktree's setup again (refused while it is pending or running). */
  worktreeSetupRetry(workspaceId: string): Promise<WorktreeSetup>;
  /** Creates the item's worktree, or returns the one it already has. */
  workItemCreateWorktree(request: ItemWorktreeRequest): Promise<Workspace>;
  /** The current check runs of the project's pull requests, running ones included. */
  /** The project itself when it is a pull request, plus the pull requests on its sessions' branches. */
  githubSync(): Promise<SyncReport>;
  workspacesList(workItemId?: string): Promise<Workspace[]>;
  workspaceCreate(request: CreateWorktreeRequest): Promise<Workspace>;
  /** Refuses a worktree with uncommitted work unless `force`. */
  workspaceRemove(idOrPath: string, force: boolean): Promise<Workspace>;

  workflowsList(): Promise<WorkflowEntry[]>;
  workflowsValidate(): Promise<WorkflowEntry[]>;
  /** "Run now": resolves when the run has finished; it is listed as running meanwhile. With `workItemId` it runs on that project, issue or pull request. */
  workflowRun(name: string, workItemId?: string): Promise<WorkflowRun>;
  /** Newest first. */
  workflowRuns(name: string): Promise<WorkflowRun[]>;
  /** Runs of every automation, newest first (the Automations screen's "Recent"). */
  runsRecent(limit?: number): Promise<WorkflowRun[]>;
  /** A project's automation runs, newest first: rows for its Activity. */
  projectRuns(workItemId: string, limit?: number): Promise<WorkflowRun[]>;
  /** The library that ships with the app (installed or not), then the user's own automations. */
  automationsList(): Promise<Automation[]>;
  /** The switch and the scope chooser. Writes the library file on first use; returns the list again. */
  automationEnable(name: string, on: boolean, options?: AutomationOptions): Promise<Automation[]>;
  /** Un-pauses an automation that paused itself after failing. */
  automationResume(name: string): Promise<Automation[]>;
  /** The automation's Events tab: every event it saw and what became of it, newest first. */
  automationEvents(name: string, limit?: number): Promise<AutomationEvent[]>;
  /** Plain words in, a decision card in the inbox out. Created only when that card is answered "Add". */
  automationPropose(description: string): Promise<AutomationProposal>;

  /** Pending proposals, oldest first. */
  /** The Learnings page: proposals that wait (oldest first) and applied changes (newest first). */
  learnList(): Promise<Learnings>;
  /** Applies a proposal that waits. */
  learnApply(id: string): Promise<void>;
  /** Drops a proposal that waits. */
  learnDismiss(id: string): Promise<void>;
  /** Takes an applied change back out of its target. */
  /** What the undo left in place (a registry rule file), or null. */
  learnUndo(id: string): Promise<string | null>;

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

  /** Artifacts of a session, of a project (its sessions' included), or with neither: all of them. */
  artifactsList(subject: { session_id?: string; work_item_id?: string }): Promise<Artifact[]>;
  artifactRead(id: string): Promise<ArtifactContent>;
  /** A note of the user's own, in a project, kept from a session, or neither. */
  noteCreate(note: NewNote): Promise<Artifact>;
  /** Changes the title and/or replaces the body of any artifact, the agent's included. */
  artifactUpdate(id: string, patch: { title?: string; markdown?: string }): Promise<Artifact>;
  /** Moves an artifact into a project, or (null) out of any. */
  artifactSetProject(id: string, workItemId: string | null): Promise<Artifact>;
  artifactDelete(id: string): Promise<void>;
}

const DB_CHANGED = "cockpit://db-changed"; // app/src-tauri/src/types.rs

/** A command rejects with its message, or with `{ message, remedy }` when the error says what to do (`CmdError`, src-tauri/src/types.rs). */
const isCmdError = (e: unknown): e is { message: string; remedy: Remedy } => !!e && typeof e === "object" && typeof (e as { message?: unknown }).message === "string" && typeof (e as { remedy?: unknown }).remedy === "object";
function invoke<T>(cmd: string, args?: InvokeArgs, options?: InvokeOptions): Promise<T> {
  return tauriInvoke<T>(cmd, args, options).catch((e: unknown) => {
    throw isCmdError(e) ? new CommandError(e.message, e.remedy) : e;
  });
}

/** A terminal view acknowledges output this often; the backend's window is 1 MB (`VIEW_WINDOW` in src-tauri/src/ops.rs). */
const TERMINAL_ACK_BYTES = 128 * 1024;

const real: Backend = {
  // ── core (src-tauri/src/commands.rs) ──
  appInfo: () => invoke("app_info"),
  sessionsList: (state) => invoke("sessions_list", { state: state ?? null, limit: null }),
  sessionsGet: (id) => invoke("sessions_get", { id }),
  inboxList: (state, kind) => invoke("inbox_list", { state: state ?? null, kind: kind ?? null }),
  inboxAnswer: (id, answer, note) => invoke("inbox_answer", { id, answer, note: note ?? null }),
  sessionRename: (sessionId, title) => invoke("session_rename", { sessionId, title }),
  sessionSetProject: (sessionId, workItemId) => invoke("session_set_project", { sessionId, workItemId }),
  search: (query, limit) => invoke("search", { query, limit: limit ?? null }),
  noteCreate: (note) => invoke("artifact_create", { note }),
  artifactUpdate: (id, patch) => invoke("artifact_update", { id, title: patch.title ?? null, markdown: patch.markdown ?? null }),
  artifactSetProject: (id, workItemId) => invoke("artifact_set_project", { id, workItemId }),
  artifactDelete: (id) => invoke("artifact_delete", { id }),
  inboxDismiss: (id) => invoke("inbox_dismiss", { id }),
  onChange: (callback) => {
    const pending = listen<DbChanged>(DB_CHANGED, (e) => callback(e.payload));
    return () => void pending.then((off) => off());
  },
  pickFolder: () => openDialog({ directory: true, multiple: false, title: "Open a folder for the new session" }),
  pickFile: () => openDialog({ directory: false, multiple: false, title: "Add a file" }),
  devLog: (line) => invoke("dev_log", { line }),
  memoryUsage: () => invoke("memory_usage"),
  agentLimitSet: (maxLive) => invoke("agent_limit_set", { maxLive }),
  chatArchiveAfterDays: () => invoke("chat_archive_after_days"),
  chatArchiveAfterDaysSet: (days) => invoke("chat_archive_after_days_set", { days }),

  // ── agents (src-tauri/src/agents.rs) ──
  transcriptMessages: (sessionId) => invoke("transcript_messages", { sessionId }),
  transcriptTail: (sessionId) => invoke("transcript_tail", { sessionId }),
  transcriptFollow: (sessionId, onMessages, tail) => {
    const onMessagesChannel = new Channel<Message[]>(onMessages);
    const started = invoke<number>("transcript_follow", { sessionId, tailBytes: tail?.bytes ?? null, onMessages: onMessagesChannel });
    void started.then((skipped) => tail?.onSkipped(skipped), () => {});
    started.catch((e) => console.error("transcript_follow failed", e));
    // Unfollow only after the follow is registered, or a quick unmount would leave it running.
    return () => void started.finally(() => invoke("transcript_unfollow", { channelId: onMessagesChannel.id }));
  },
  sessionSend: (sessionId, text, attachments) => invoke("session_send", { sessionId, text, attachments: attachments ?? null }),
  sessionLiveFollow: (sessionId, onEvents) => {
    const onEventsChannel = new Channel<LiveEvent[]>(onEvents);
    const started = invoke("session_live_follow", { sessionId, onEvents: onEventsChannel });
    started.catch((e) => console.error("session_live_follow", e));
    return () => void started.finally(() => invoke("session_live_unfollow", { channelId: onEventsChannel.id }));
  },
  sessionLiveState: (sessionId) => invoke("session_live_state", { sessionId }),
  sessionQueue: (sessionId) => invoke("session_queue", { sessionId }),
  sessionQueueRemove: (sessionId, queueId) => invoke("session_queue_remove", { sessionId, queueId }),
  sessionQueueSendNow: (sessionId, queueId) => invoke("session_queue_send_now", { sessionId, queueId }),
  sessionCommands: (target) => invoke("session_commands", { sessionId: target.sessionId ?? null, cwd: target.cwd ?? null }),
  sessionAccount: (sessionId) => invoke("session_account", { sessionId: sessionId ?? null }),
  sessionMcpServers: (sessionId) => invoke("session_mcp_servers", { sessionId }),
  sessionPlanUsage: (sessionId) => invoke("session_plan_usage", { sessionId }),
  sessionStopTask: (sessionId, taskId) => invoke("session_stop_task", { sessionId, taskId }),
  sessionTaskOutput: (sessionId, taskId) => invoke("session_task_output", { sessionId, taskId }),
  sessionBackgroundTask: (sessionId, toolUseId) => invoke("session_background_task", { sessionId, toolUseId: toolUseId ?? null }),
  sessionCompact: (sessionId, instructions) => invoke("session_compact", { sessionId, instructions: instructions ?? null }),
  sessionChecklist: (sessionId) => invoke("session_checklist", { sessionId }),
  sessionSubagentMessages: (sessionId, toolUseId) => invoke("session_subagent_messages", { sessionId, toolUseId }),
  sessionCheckpoints: (sessionId) => invoke("session_checkpoints", { sessionId }),
  sessionChanges: (sessionId) => invoke("session_changes", { sessionId }),
  sessionRewindPreview: (sessionId, messageId) => invoke("session_rewind_preview", { sessionId, messageId }),
  sessionRewind: (sessionId, messageId, options) => invoke("session_rewind", { sessionId, messageId, options }),
  fileSuggest: (cwd, query, limit) => invoke("file_suggest", { cwd, query, limit: limit ?? null }),
  promptHistory: (cwd, query, limit) => invoke("prompt_history", { cwd, query: query ?? null, limit: limit ?? null }),
  sessionPrompts: () => invoke("session_prompts"),
  sessionOwner: (sessionId) => invoke("session_owner", { sessionId }),
  // ── inspector (src-tauri/src/inspect.rs) ──
  sessionInspect: (sessionId) => invoke("session_inspect", { sessionId }),
  sessionInspectFollow: (sessionId, onUpdate) => {
    const onUpdateChannel = new Channel<InspectUpdate>(onUpdate);
    const started = invoke("session_inspect_follow", { sessionId, onUpdate: onUpdateChannel });
    started.catch((e) => console.error("session_inspect_follow failed", e));
    // Unfollow only after the follow is registered, or a quick unmount would leave it running.
    return () => void started.finally(() => invoke("session_inspect_unfollow", { channelId: onUpdateChannel.id }));
  },
  modelsList: () => invoke("models_list"),
  opencodeModels: () => invoke("opencode_models"),
  codexModels: () => invoke("codex_models"),
  sessionSetModel: (sessionId, model) => invoke("session_set_model", { sessionId, model }),
  sessionSetPermissionMode: (sessionId, mode) => invoke("session_set_permission_mode", { sessionId, mode }),
  sessionSetEffort: (sessionId, effort) => invoke("session_set_effort", { sessionId, effort }),
  archiveSet: (kind, id, archived) => invoke("archive_set", { kind, id, archived }),
  archivedSessions: () => invoke("archived_sessions"),
  archivedWorkItems: () => invoke("archived_work_items"),
  recentsHidden: () => invoke("recents_hidden"),
  recentHide: (key) => invoke("recent_hide", { key }),
  sessionStart: (request) => invoke("session_start", { request }),
  launchDefaults: (harness) => invoke("launch_defaults", { harness }),
  launchDefaultsSet: (harness, defaults) => invoke("launch_defaults_set", { harness, defaults }),
  sessionResume: (sessionId) => invoke("session_resume", { sessionId }),
  sessionFork: (sessionId, upToMessageId) => invoke("session_fork", { sessionId, upToMessageId: upToMessageId ?? null }),
  sessionInterrupt: (sessionId) => invoke("session_interrupt", { sessionId }),
  sessionRetryNow: (sessionId) => invoke("session_retry_now", { sessionId }),
  artifactsList: (subject) => invoke("artifacts_list", { sessionId: subject.session_id ?? null, workItemId: subject.work_item_id ?? null }),
  artifactRead: (id) => invoke("artifact_read", { id }),

  // ── ops (src-tauri/src/ops.rs) ──
  sessionPromote: (request) => invoke("session_promote", { request }),
  terminalsList: (cwd) => invoke("terminals_list", { cwd }),
  terminalOpen: (cwd, cols, rows) => invoke("terminal_open", { cwd, cols, rows }),
  terminalRun: (cwd, repo, command, cols, rows) => invoke("terminal_run", { cwd, repo, command, cols, rows }),
  terminalCommands: (repo, path) => invoke("terminal_commands", { repo, path }),
  terminalAttach: (id, onEvent) => {
    // Output arrives as raw bytes (ArrayBuffer), the exit as the JSON of TerminalEvent::Exit.
    // Processed bytes are reported back in steps (`terminal_ack`), not once per message.
    let unacked = 0;
    let live = true;
    const ack = (bytes: number) => {
      unacked += bytes;
      if (!live || unacked < TERMINAL_ACK_BYTES) return;
      const report = unacked;
      unacked = 0;
      void attached.then((attachment) => invoke("terminal_ack", { attachment, bytes: report })).catch(() => {});
    };
    const onEventChannel = new Channel<ArrayBuffer | Extract<TerminalEvent, { type: "exit" }>>((m) =>
      onEvent(m instanceof ArrayBuffer ? { type: "output", bytes: new Uint8Array(m), done: () => ack(m.byteLength) } : m),
    );
    const attached = invoke<number>("terminal_attach", { id, onEvent: onEventChannel });
    // A terminal that cannot be attached says so in its own screen instead of staying blank.
    attached.catch((e) => onEvent({ type: "output", bytes: new TextEncoder().encode(`\r\nCould not attach to this terminal: ${String(e)}\r\n`), done: () => {} }));
    return () => {
      live = false;
      onEventChannel.onmessage = () => {};
      // Best effort on the way out: the attach failed (already reported) or the terminal is gone.
      void attached.then((attachment) => invoke("terminal_detach", { attachment })).catch(() => {});
    };
  },
  terminalWrite: (id, data) => invoke("terminal_write", { id, data }),
  terminalResize: (id, cols, rows) => invoke("terminal_resize", { id, cols, rows }),
  terminalClose: (id) => invoke("terminal_close", { id }),
  workItemsList: () => invoke("work_items_list"),
  projectCreate: (project) => invoke("project_create", { project }),
  projectUpdate: (workItemId, patch) => invoke("project_update", { workItemId, patch }),
  projectDelete: (workItemId) => invoke("project_delete", { workItemId }),
  projectResources: (workItemId) => invoke("project_resources", { workItemId }),
  projectResourceAdd: (workItemId, kind, value, label, primary) => invoke("project_resource_add", { workItemId, kind, value, label: label ?? null, primary: primary ?? null }),
  projectResourceRemove: (resourceId) => invoke("project_resource_remove", { resourceId }),
  projectResourceSetPrimary: (resourceId) => invoke("project_resource_set_primary", { resourceId }),
  projectAddRepo: (workItemId, folder) => invoke("project_add_repo", { workItemId, folder }),
  projectPlace: (workItemId) => invoke("project_place", { workItemId }),
  projectPlaces: (workItemId) => invoke("project_places", { workItemId }),
  sessionPlaces: (sessionId) => invoke("session_places", { sessionId }),
  sessionTerminalPlaces: (sessionId) => invoke("session_terminal_places", { sessionId }),
  sessionPullRequests: (sessionId) => invoke("session_pull_requests", { sessionId }),
  sessionsPullRequests: (sessionIds) => invoke("sessions_pull_requests", { sessionIds }),
  sessionsTickets: (sessionIds) => invoke("sessions_tickets", { sessionIds }),
  workRows: () => invoke("work_rows"),
  projectMarkSeen: (workItemId) => invoke("work_item_mark_seen", { workItemId }),
  sessionMarkSeen: (sessionId) => invoke("session_mark_seen", { sessionId }),
  attentionList: () => invoke("attention_list"),
  attentionMarkSeen: (subject) => invoke("attention_mark_seen", { subject }),
  attentionDismiss: (keys) => invoke("attention_dismiss", { keys }),
  notificationLevel: () => invoke("notification_level"),
  notificationLevelSet: (level) => invoke("notification_level_set", { level }),
  workItemStart: (workItemId, intent) => invoke("work_item_start", { workItemId, intent: intent ?? null }),
  workItemCleanup: (workItemId, force) => invoke("work_item_cleanup", { workItemId, force }),
  repoAdd: (folder) => invoke("repo_add", { folder }),
  repoList: () => invoke("repo_list"),
  repoRemove: (repo) => invoke("repo_remove", { repo }),
  githubStatus: () => invoke("github_status"),
  repoSetupGet: (repo) => invoke("repo_setup_get", { repo }),
  repoSetupSet: (repo, steps) => invoke("repo_setup_set", { repo, steps }),
  worktreeSetups: (workItemId) => invoke("worktree_setups", { workItemId }),
  worktreeSetupRetry: (workspaceId) => invoke("worktree_setup_retry", { workspaceId }),
  workItemCreateWorktree: (request) => invoke("work_item_create_worktree", { request }),
  githubSync: () => invoke("github_sync"),
  workspacesList: (workItemId) => invoke("workspaces_list", { workItemId: workItemId ?? null }),
  workspaceCreate: (request) => invoke("workspace_create", { request }),
  workspaceRemove: (idOrPath, force) => invoke("workspace_remove", { idOrPath, force }),
  workflowsList: () => invoke("workflows_list"),
  workflowsValidate: () => invoke("workflows_validate"),
  workflowRun: (name, workItemId) => invoke("workflow_run", { name, workItemId: workItemId ?? null }),
  workflowRuns: (name) => invoke("workflow_runs", { name, workItemId: null, limit: null }),
  runsRecent: (limit) => invoke("workflow_runs", { name: null, workItemId: null, limit: limit ?? null }),
  projectRuns: (workItemId, limit) => invoke("workflow_runs", { name: null, workItemId, limit: limit ?? null }),
  automationsList: () => invoke("automations_list"),
  automationEnable: (name, on, options) => invoke("automation_enable", { name, on, options: options ?? null }),
  automationResume: (name) => invoke("automation_resume", { name }),
  automationEvents: (name, limit) => invoke("automation_events", { name, limit: limit ?? null }),
  automationPropose: (description) => invoke("automation_propose", { description }),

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
  // ── wiki (src-tauri/src/rrw.rs) ──
  ...rrwReal,
  // ── profiles, connectors, children (./agentsApi.ts) ──
  ...agentsReal,
  // ── connector controls (./connectorControlsApi.ts) ──
  ...connectorControlsReal,
  // ── connected sources and Generate (./sourcesApi.ts) ──
  ...sourcesReal,
  // ── app updates (./updateApi.ts) ──
  ...updateReal,
};

const backend: Backend = MOCK_MODE === "all" ? mock : real;

/**
 * DEV ONLY (never in a build): proves the interface does not wait for the backend. `localStorage["cockpit.dev.delay"]`
 * holds every call back that many milliseconds; `localStorage["cockpit.dev.fail"]` is a pattern of call names that are
 * rejected instead. `window.__calls` lists the calls made, so a walk can show a revisit read nothing again.
 */
function slowed(b: Backend): Backend {
  const calls: string[] = ((window as unknown as { __calls?: string[] }).__calls = []);
  return new Proxy(b, {
    get(target, name: string) {
      const f = (target as unknown as Record<string, unknown>)[name];
      if (typeof f !== "function") return f;
      return (...args: unknown[]) => {
        calls.push(name);
        const delay = Number(localStorage.getItem("cockpit.dev.delay") ?? 0);
        const fail = localStorage.getItem("cockpit.dev.fail");
        // Subscriptions answer with their "stop" at once; only calls that answer later can be held back.
        if ((!delay && !fail) || /^on[A-Z]|Follow$|Attach$/.test(name)) return (f as (...a: unknown[]) => unknown).apply(target, args);
        return new Promise((r) => setTimeout(r, delay)).then(() => (fail && new RegExp(fail).test(name) ? Promise.reject(new Error("The backend refused (dev switch)")) : (f as (...a: unknown[]) => unknown).apply(target, args)));
      };
    },
  });
}

/** Inside the app every call goes to Rust. The mock answers only in the browser preview. The dev wrapper needs a
 * browser window; `bun test` also reports DEV (Bun 1.5+) but has none, so tests get the plain backend. */
export const api: Backend = import.meta.env.DEV && typeof window !== "undefined" ? slowed(backend) : backend;

/** The wiki (src/rrw/api.ts) are part of the contract. */
export interface Backend extends RrwBackend {}
export type * from "./rrw/types";

// Profiles, connectors, children: the contract and types live in ./agentsApi.ts and are part of `Backend`.
import { agentsReal, type AgentsBackend } from "./agentsApi";
export interface Backend extends AgentsBackend {}
export type * from "./agentsApi";

// Connector controls: the contract and types live in ./connectorControlsApi.ts and are part of `Backend`.
import { connectorControlsReal, type ConnectorControlsBackend } from "./connectorControlsApi";
export interface Backend extends ConnectorControlsBackend {}
export type * from "./connectorControlsApi";

// Connected sources and Generate: the contract and types live in ./sourcesApi.ts and are part of `Backend`.
import { sourcesReal, type SourcesBackend } from "./sourcesApi";
export interface Backend extends SourcesBackend {}
export type * from "./sourcesApi";

// App updates: the contract and types live in ./updateApi.ts and are part of `Backend`.
import { updateReal, type UpdateBackend } from "./updateApi";
export interface Backend extends UpdateBackend {}
export type * from "./updateApi";

// Areas that own their file (the adoption spec under docs/audit §5.1): appended lines only.
