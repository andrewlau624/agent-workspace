# App wiring: what is real, what is mocked

Every backend call the UI makes is a function on `api` in `src/api.ts` (interface `Backend`).
Inside the app `api` is `real`: every function calls a Tauri command, and no function is stubbed or falls back to a mock.
`src/mock/` implements the same interface in memory and answers only in the browser preview:

| How it runs | Who answers |
|---|---|
| `bun tauri dev`, the built `.app` | Rust, always. |
| `bun run dev:mock` (or any run outside Tauri, or `VITE_COCKPIT_MOCK=all`) | `src/mock`, for everything. |

Shapes in `src/types.ts` mirror the Rust serde structs by hand; there is no adapter layer on either side.
Commands are thin (parse → service → shape) and live in one module per backend crate under `src-tauri/src/`.

## Commands

| Module | api.ts → Tauri command | Service |
|---|---|---|
| `commands.rs` (core) | `appInfo` → `app_info`; `sessionsList` → `sessions_list`; `sessionsGet` → `sessions_get`; `inboxList` → `inbox_list`; `inboxAnswer` → `inbox_answer`; `inboxDismiss` → `inbox_dismiss` | `SessionService`, `InboxService`; answers go through `AgentService::answer_inbox` (see Inbox) |
| | `canvasLoad/Place/Add/SetText/Remove/Connect/Disconnect` → `canvas_*` | `cockpit_core::canvas::CanvasService`, drawn by `views/project/Canvas.tsx` (a project's Canvas tab) |
| | `onChange` → event `cockpit://db-changed` | `watch.rs` polls `PRAGMA data_version` every 250 ms |
| | `pickFolder` → dialog plugin `open({ directory: true })`; `devLog` → `dev_log` (self-test only) | |
| `agents.rs` | `transcriptFollow` → `transcript_follow` + `transcript_unfollow`; `transcriptMessages` → `transcript_messages` | `AgentService::follow` (Claude Code transcript tail, so terminal sessions are live too) or `messages` + `subscribe` (OpenCode). One `ipc::Channel` carries the history and then the live tail, in batches of `Message`. |
| | `sessionStart`, `sessionSend`, `sessionResume`, `sessionFork`, `sessionInterrupt` → `session_*` | `AgentService::{start, send, resume, fork, interrupt}`. A fork gets its own row with `parent_session_id`. |
| | `sessionPrompts` → `session_prompts` | `AgentService::first_prompt` for every session without a title (Claude Code transcripts; cached in the app). The UI names such a session by it. |
| | `archiveSet` → `archive_set`; `archivedSessions` → `archived_sessions`; `recentsHidden` / `recentHide` → `recents_hidden` / `recent_hide` | `cockpit_core::archive::ArchiveService` (`archived_at` on sessions and work items, migration 003; `sessions_list` and `work_items_list` leave archived rows out). "Remove from recents" is a `kv` entry (`recents.hidden`: entry key → time); the row returns once it changes after that. |
| | `artifactsList` → `artifacts_list`; `artifactRead` → `artifact_read` | SQL read of core's `artifacts` table (no crate has a reader) + the file. A work item's artifacts include the ones its sessions published. |
| `ops.rs` | `terminalOpen/List/Write/Resize/Close` → `terminal_*`; `terminalAttach` → `terminal_attach` + `terminal_detach` | `TerminalService` (one, managed). Attach sends the scrollback, then raw bytes over an `ipc::Channel`; a hidden terminal has no subscription. Terminals belong to a folder, not a session. |
| | `workflowsList`, `workflowsValidate`, `workflowRun`, `workflowRuns` | `WorkflowService`, `SchedulerService` |
| | `githubSync` → `github_sync` | `GithubService::sync` |
| | `workspacesList`, `workspaceCreate`, `workspaceRemove` | `WorkspaceService` |
| | `workItemsList`, `sessionPromote`, `workItemCreateWorktree`, `workItemChecks` → `work_item_checks` | `cockpit_ops::work_items::WorkItemService` (`checks`: a pull request's CI checks, latest conclusion per check, from `github_events`) |
| | `archivedWorkItems` → `archived_work_items`; `workItemPullRequests` → `work_item_pull_requests` | `WorkItemService::list_archived`, `pull_requests` (the item itself when it is a PR, plus PRs whose head branch is a branch of the item's sessions or worktrees) |
| `learn.rs` | `learnList` → `learn_list`, `learnApply`, `learnDismiss`, `learnUndo`; `learnProposals` (pending proposals in full) | `LearnService::learnings`, `approve`, `reject`, `undo` |
| `insight.rs` | `skillsReport`, `skillsInvocations`, `skillsRate` | `TelemetryService` |
| | `bragEntries`, `bragSetStatus`, `bragEdit`, `bragAdd`, `bragDigestWeek`, `bragExport` | `BragService` |

## New session

"New" (sidebar, a board column's "+ New", `c`, palette) opens the native folder picker and starts a Claude Code session in the folder picked;
it lands in the session view with the message box focused. A project's "+" tab does the same inside the project. Cancelling does nothing. The palette also lists the last five
folders used ("New session in …", derived from app-started sessions) and "New OpenCode session…".
On a project (work item) that has a worktree, the session starts there without asking, and takes the workspace's repo and branch.
The session is opened without a first message, so it starts idle. Not verified: OpenCode sessions (the folder flow is the same code).

## Inbox

`inbox_answer` always goes through `AgentService::answer_inbox`, so an agent waiting on the item is unblocked at once
(the agents bridge, `spawn_bridge()`, also picks up answers written by the CLI). Dismissing cancels the request for the agent.

| kind | payload read | answer written |
|---|---|---|
| permission | `tool_name`, `input`, `can_always_allow`, `answerable` | `{"type":"allow","always"?}` / `{"type":"deny"}` (`cockpit_agents::types::Reply`) |
| question | `questions[]` (`key`, `question`, `options[].label`, `multi_select`, `allow_custom`), `answerable` | `{"type":"answers","answers":{key: label \| [labels] \| text}}` |
| decision | `options: string[]` | `{"choice":"…"}` (handed to the agent as is by the MCP tool) |
| notice | `notification_type` (set by the harness hook when a session is waiting for input) | dismissed |

The inbox, the sidebar badge and the macOS banners are only for what a running session is blocked on: `blocksSession()`
in `views/InboxView.tsx` (permission, question, decision, or a notice with a `session_id` and `notification_type`), mirrored
by `heading()` in `cockpit_ops::notify`. Other rows in `inbox_items` (an MCP `notify`, old digests) are never shown.
Brag entries need no approval (the Brag tab's "This week" is `bragDigestWeek`, a read), and a failed workflow run stays
on its run row in the Workflows tab.

`answerable: false` (a terminal session with no waiting hook) shows the item without answer buttons.

## Learnings

Learnings never enter the inbox. `learn::process` (the drain job, = `cockpit learn process`) writes one-rule changes as
it makes them, one git commit each in the profile repo; a rewritten, retired or new skill and a new hook wait. The policy
is `[learn] auto_apply = "delta" | "all" | "none"` in `<cockpit home>/config.toml` (default `"delta"`).
`views/LearningsView.tsx` lists what waits (Apply / Dismiss) above what was applied, newest first; a row opens to its
diff, and "…" → Undo takes an applied change back (`cockpit learn undo <id>`: git revert in the profile repo, `rm` in
the lessons store, the previous text for other files, the branch for a structural change).

## Background loop (`background.rs`)

The app is the daemon while it is open. One thread wakes every 2 s; deadlines are wall-clock times, so whatever came
due while the Mac slept runs on the first pass after wake. Each job runs on its own thread, never two of the same at once,
and failures go to the `errors` table.

| Job | Every | What |
|---|---|---|
| notify | 2 s | `NotifyService::drain` with the ops crate's `OsascriptNotifier`: one macOS banner per open inbox item a session is blocked on, not yet announced |
| tick | 30 s | `ops::tick`: scheduler pass; due workflow runs start on their own threads |
| github | 30 s | `ops::github_poll`: `GithubService::sync` (no repos configured: nothing) |
| drain | 5 min (first after 1 min) | `learn::process`, then `insight::process` (`skills ingest`, `brag process`). These call a model. |
| collect | 30 min (first after 3 min) | `insight::collect` (`brag collect`, `skills outcomes`; `gh`, read-only) |

## Environment (`boot.rs`)

- `PATH`: a GUI app starts with launchd's PATH, so `~/.local/bin`, `~/.bun/bin`, `~/.cargo/bin`, `/opt/homebrew/bin` and
  `/usr/local/bin` are appended before anything runs (`claude`, `gh`, `git`, `bun`). A tool installed elsewhere is not found.
- Claude sidecar: `tauri dev` uses the repo's `sidecar/claude` (found by the agents crate). The built `.app` carries only
  `index.ts`, `package.json` and `bun.lock` (`Contents/Resources/claude-sidecar`); on start it copies them to
  `<cockpit home>/sidecar/claude`, runs `bun install --production --frozen-lockfile` there in the background if the SDK is
  missing (about 450 MB, mostly the SDK's Claude Code binary), and sets `COCKPIT_SIDECAR_DIR`. `COCKPIT_SIDECAR_DIR` set by
  the user wins. Starting a session before that install finishes fails with "sidecar dependencies are not installed".
- The sidecar is stopped on app exit; its sessions stay resumable.

## Still stubbed, limited or not verified

- Notification click-through: the banner comes from `osascript`, is attributed to Script Editor and cannot open the inbox
  item. That needs UNUserNotificationCenter in a signed bundle behind the ops `Notifier` trait.
- Workflows whose steps call the `cockpit` CLI (agent steps, `run: cockpit …`) need `cockpit` on PATH (`scripts/install.sh`);
  the app does not bundle the CLI.
- Rewording a waiting learning is CLI only (`cockpit learn approve <id> --text`); the Learnings page applies it as proposed.
- Skill ratings attach to one recorded run of a skill, not to the skill.
- A PR work item with no recorded GitHub event needs a branch name to get a worktree.
- A project's "Pull requests" list is the work item itself when it is a PR; pull requests opened from an issue or a manual project are not linked to it in the schema.
- A canvas box is as tall as what it shows, up to its stored height; dragging its corner stores a new width and height (`canvas_place`).
- Not exercised in the real app: OpenCode sessions, GitHub sync against configured repos, worktree creation, questions
  (`AskUserQuestion`) and decisions answered from the inbox, brag/skills edit actions.

## Screens

| Route | View | What it shows |
|---|---|---|
| `#/work` | `views/WorkView.tsx` | The board: one card per piece of work, in Needs you / Running / Idle / Done |
| `#/item/<id>[/<tab>]` | `views/project/ProjectView.tsx` | A project: tab strip with Dashboard, Canvas, and one tab per opened session (`s:<id>`) or artifact (`a:<id>`). Open tabs are kept per project in `localStorage` (`cockpit.tabs.<id>`); the canvas viewport in `cockpit.canvas.<id>`. |
| `#/session/<id>` | `views/SessionView.tsx` | A session with no project, full screen. A session that has a project is redirected to its tab. |
| `#/inbox`, `#/skills`, `#/brag`, `#/workflows`, `#/learnings`, `#/archived` | `views/*View.tsx` | One heading, plain lists. The inbox holds only what blocks a running session (`blocksSession`); Archived restores what "Archive" put away. |

Keyboard shortcuts are listed only in the palette (⌘K → "Keyboard shortcuts"); each view exports its own list (`*_SHORTCUTS`).

## Dev self-test

```
COCKPIT_HOME=<tmp> COCKPIT_PROFILE_DIR=<tmp> \
VITE_COCKPIT_SELFTEST=session,permission,terminal,learning,skills,brag,workflows,fork,canvas,project,question,archive \
VITE_COCKPIT_SELFTEST_DIR=<empty tmp folder> VITE_COCKPIT_SELFTEST_FLOW=<workflow name> VITE_COCKPIT_SELFTEST_ITEM=<work item id> bun tauri dev --no-watch
```

loads `src/dev/selftest.ts` (dev builds only). It drives the real window through its own key, click and input handlers and
prints what the DOM shows as `[selftest] SELFTEST …` lines in the `tauri dev` output. The native folder picker cannot be
driven, so the `session` step calls the handler the picker feeds (`startSessionIn`) with the folder. `learning`, `skills`,
`brag` and `workflows` expect data seeded with the CLI on the same `COCKPIT_HOME` first (`skills ingest`, `brag collect`,
a workflow file). `learning` expects one applied rule and one waiting proposal: two `cockpit learn add` (a code preference,
and a procedure of three steps, which becomes a new skill) + `cockpit learn process`, run with the same `COCKPIT_PROFILE_DIR`
and `COCKPIT_CLAUDE_DIR` as the app. `project` opens the work item `VITE_COCKPIT_SELFTEST_ITEM` from the board, runs a real
session and a fork in it, edits its canvas and reloads the page; it expects that item (and, once it has sessions, two `artifacts` rows)
to be inserted into the database from outside. `question` answers the first open question in the inbox. `archive` archives and restores a seeded loose session and the item, removes a row from Recent, and closes the item's session tabs. Do not edit files under `src/` while it runs: Vite reloads the page
and the steps start again.
