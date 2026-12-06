# App wiring: what is real, what is mocked

Every backend call the UI makes is a function on `api` in `src/api.ts` (interface `Backend`).
`src/mock/` implements the whole interface in memory. One flag picks who answers:

| `VITE_COCKPIT_MOCK` | Meaning |
|---|---|
| `unwired` (default in the app) | Functions in `WIRED` (api.ts) call Rust; everything in the table below is served by `src/mock`. |
| `all` (forced outside Tauri, e.g. `bun run dev:mock`) | No backend. Everything is mock, including sessions and inbox. |
| `off` | Nothing is mocked. An unwired function throws `api.X is not wired`. |

In `unwired` mode the mocked work-item list starts empty, so no invented GitHub items sit next to real sessions;
screens that are mock from top to bottom (Skills, Brag, Workflows, Learnings, transcript, terminals) keep their demo data.

Panels fed by a mocked function show a dashed `mock` tag (`<MockTag of="fn">`); it disappears once the function is wired.

## Wired now (cockpit-core)

| api.ts | Tauri command (`src-tauri/src/commands.rs`) | Core call |
|---|---|---|
| `appInfo()` | `app_info` | `paths::home`, `paths::db_path` |
| `sessionsList(state?)` | `sessions_list { state, limit }` (limit defaults to 500) | `SessionService::list` |
| `sessionsGet(id)` | `sessions_get { id }` | `SessionService::get` |
| `inboxList(state?, kind?)` | `inbox_list { state, kind }` | `InboxService::list` |
| `inboxAnswer(id, answer)` | `inbox_answer { id, answer }` | `InboxService::answer` |
| `inboxDismiss(id)` | `inbox_dismiss { id }` | `InboxService::dismiss` |
| `notify(request)` | `notify { request }` **stub**: `eprintln!` + `InboxService::mark_notified` | ops replaces the body with the real sender |
| `onChange(cb)` | event `cockpit://db-changed` | `src-tauri/src/watch.rs` polls `PRAGMA data_version` every 250 ms on one held connection |

Notifications: `useInboxNotifier` (`src/lib/hooks.ts`) calls `api.notify` once per open inbox item whose `notified_at` is null.

## To do in phase 2

To wire a function: add the Tauri command, implement it in `real` in `api.ts`, add its name to `WIRED`,
delete it from `src/mock/index.ts` and from this table. No view changes.
When the last one is gone, delete `src/mock/`, `localSessions` and the "Phase-1 glue" block in `assemble()`.

All shapes are in `src/types.ts`, part 2 ("assumed shapes"). They are guesses made before the owning crates existed;
where the real struct differs, change `types.ts` and let `tsc` find the call sites.

| api.ts function | Returns / takes (types.ts) | Expected owner | Assumptions worth checking |
|---|---|---|---|
| `transcriptMessages(sessionId)` | `TranscriptMessage[]` | agents | One row per message; a tool call is its own row with `tool: ToolCall` (`name, summary, input, output, status: running\|ok\|error, duration_ms`) and empty `text`. `text` is markdown. |
| `transcriptFollow(sessionId, onMessage)` | unsubscribe fn; pushes `TranscriptMessage` | agents | Expected as a `tauri::ipc::Channel` or event per session. Messages are de-duplicated by `id`. No "message updated" event is assumed (a running tool call that finishes would need one). |
| `sessionSend(sessionId, text)` | `void` | agents | Resolves when accepted; the reply arrives through `transcriptFollow`. |
| `sessionStart(request)` | `StartSessionRequest { harness, cwd: string\|null, prompt, work_item_id: string\|null }` → `Session` | agents | `cwd: null` means "no folder". The returned row is already in SQLite. |
| `sessionFork(sessionId)` | `Session` | agents | Also used for "continue here" on a terminal-origin session. |
| `sessionInterrupt(sessionId)` | `void` | agents | |
| `sessionPromote(request)` | `PromoteRequest { session_id, title, to_worktree }` → `WorkItem` | ops | Creates a manual work item and sets `sessions.work_item_id`. |
| `terminalsList(sessionId)` | `TerminalInfo[] { id, session_id, workspace_id, title, cwd }` | ops | Terminals are listed per session; the PTY's cwd is the session's workspace. |
| `terminalOpen(sessionId)` | `TerminalInfo` | ops | |
| `terminalAttach(terminalId, onData)` | unsubscribe fn; `onData(data: string)` | ops | Output as UTF-8 strings, already batched (spec §3.4: 4–16 ms over `ipc::Channel`). If it arrives as bytes, change the callback to `Uint8Array`; xterm's `write` accepts both. |
| `terminalWrite(terminalId, data)` | `void` | ops | Raw keystrokes from xterm `onData`. |
| `terminalResize(terminalId, cols, rows)` | `void` | ops | |
| `terminalClose(terminalId)` | `void` | ops | |
| `workItemsList()` | `WorkItem[]` (mirrors the `work_items` table) | ops | `kind: "issue"\|"pr"\|null`, `status: "open"\|"closed"\|"merged"\|"done"` as in the column comments of `001_core.sql`. |
| `githubSync()` | `GithubSyncResult { repos, added, updated, synced_at }` | ops | |
| `workspacesList()` | `Workspace[]` (mirrors the `workspaces` table) | ops | Defined and mocked; no view reads it yet. |
| `workflowsList()` | `Workflow[] { name, trigger, agent, checkin, enabled, next_run, last_run }` | ops | `trigger` is one of `{every}`, `{at, days}`, `{github, repos}` (spec §4). `next_run` null for GitHub triggers. |
| `workflowRun(name)` | `WorkflowRun` | ops | "Run now". |
| `workflowRuns(name)` | `WorkflowRun[] { id, workflow, status: running\|ok\|failed\|waiting\|skipped, started_at, ended_at, session_id, summary }` | ops | Newest first. |
| `learnProposals()` | `LearnProposal[]` (pending only) | learn | `diff` is a unified-diff body: each line starts with `+`, `-` or a space. `quote` is the user's words; `quote_session_id` links to the session. `tier: delta\|structural`, `op: add\|edit\|merge\|delete`. |
| `learnApprove(id, edited?)` | `void` | learn | `edited` is the full diff text after the user changed it. |
| `learnReject(id)` | `void` | learn | |
| `skillsReport()` | `SkillsReport { generated_at, skills: SkillStat[], unused_30d: UnusedSkill[] }` | insight | `weekly_uses`: 8 numbers, oldest first, last = current week. `correction_rate` / `prev_correction_rate`: 0..1 over the last 4 weeks and the 4 before. |
| `bragEntries()` | `BragEntry[]` | insight | `state: candidate\|approved\|hidden`, `credit: me\|delegated`, `confidence` 0..1, `date` as `YYYY-MM-DD`. |
| `bragSetState(id, state)` | `void` | insight | approve / hide / restore. |
| `bragEdit(id, { title, impact })` | `void` | insight | |
| `bragDigest(period)` | `BragDigest { period: week\|month\|quarter, label, entry_count, markdown }` | insight | |
| `bragExport(period)` | `string` (markdown) | insight | The UI copies it or downloads it as a blob. Writing a file from Rust (save dialog) would be better in the bundled app. |
| `artifactsList({ session_id?, work_item_id? })` | `Artifact[]` (mirrors the `artifacts` table) | agents (MCP `publish_artifact`) | |
| `artifactRead(id)` | `ArtifactContent { artifact, content }` | agents | `kind: "mermaid"` content is raw mermaid; markdown may contain ```` ```mermaid ```` fences. |

## Inbox payloads (real rows, assumed keys)

`inbox_items.payload` and `.answer` are free JSON in core. The UI reads and writes these keys (`InboxPayload`, `InboxAnswer` in types.ts);
an item with none of them still renders its title and body and can be dismissed.

| kind | payload read | answer written |
|---|---|---|
| question | `options: string[]` (first 4 shown, keys 1–4), `allow_text` (default true) | `{ "choice": "<option>" }` or `{ "text": "..." }` |
| decision | `options: string[]` | `{ "choice": "<option>" }` |
| permission | `tool`, `input` | `{ "decision": "allow" \| "deny" }` |
| digest | `markdown` | `{ "decision": "approve" }` |
| notice | none | dismissed, no answer |
| learning | `op`, `target`, `diff`, `quote` (shown in the Learnings lane next to learn proposals) | `{ "decision": "approve" \| "reject", "edited"?: "..." }` |

Whoever answers an agent (agents crate) has to read `answer` in these shapes or tell us the ones it wants.

## Dev self-test

`VITE_COCKPIT_SELFTEST=1 COCKPIT_HOME=<tmp> bun tauri dev` loads `src/dev/selftest.ts` (dev builds only). It drives the real
window through its own key and click handlers and prints what the DOM shows as `[notify stub] SELFTEST …` lines in the
`tauri dev` output. It expects an open `question` item titled "Which database…" with options and an open `permission` item.
