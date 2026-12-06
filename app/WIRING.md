# App wiring: what is real, what is mocked

Every backend call the UI makes is a function on `api` in `src/api.ts` (interface `Backend`).
Inside the app `api` is `real`: every function calls a Tauri command, and no function is stubbed or falls back to a mock.
`src/mock/` implements the same interface in memory and answers only in the browser preview:

| How it runs | Who answers |
|---|---|
| `bun tauri dev`, the built `.app` | Rust, always. |
| `bun run dev:mock` (or any run outside Tauri, or `VITE_COCKPIT_MOCK=all`) | `src/mock`, for everything. Panels show a dashed `mock` tag. |

Shapes in `src/types.ts` mirror the Rust serde structs by hand; there is no adapter layer on either side.
Commands are thin (parse → service → shape) and live in one module per backend crate under `src-tauri/src/`.

## Commands

| Module | api.ts → Tauri command | Service |
|---|---|---|
| `commands.rs` (core) | `appInfo` → `app_info`; `sessionsList` → `sessions_list`; `sessionsGet` → `sessions_get`; `inboxList` → `inbox_list`; `inboxAnswer` → `inbox_answer`; `inboxDismiss` → `inbox_dismiss` | `SessionService`, `InboxService`; answers go through `AgentService::answer_inbox` (see Inbox) |
| | `canvasLoad/Place/Add/SetText/Remove/Connect/Disconnect` → `canvas_*` | `cockpit_core::canvas::CanvasService`. No view uses them yet. |
| | `onChange` → event `cockpit://db-changed` | `watch.rs` polls `PRAGMA data_version` every 250 ms |
| | `pickFolder` → dialog plugin `open({ directory: true })`; `devLog` → `dev_log` (self-test only) | |
| `agents.rs` | `transcriptFollow` → `transcript_follow` + `transcript_unfollow`; `transcriptMessages` → `transcript_messages` | `AgentService::follow` (Claude Code transcript tail, so terminal sessions are live too) or `messages` + `subscribe` (OpenCode). One `ipc::Channel` carries the history and then the live tail, in batches of `Message`. |
| | `sessionStart`, `sessionSend`, `sessionResume`, `sessionFork`, `sessionInterrupt` → `session_*` | `AgentService::{start, send, resume, fork, interrupt}`. A fork gets its own row with `parent_session_id`. |
| | `artifactsList` → `artifacts_list`; `artifactRead` → `artifact_read` | SQL read of core's `artifacts` table (no crate has a reader) + the file |
| `ops.rs` | `terminalOpen/List/Write/Resize/Close` → `terminal_*`; `terminalAttach` → `terminal_attach` + `terminal_detach` | `TerminalService` (one, managed). Attach sends the scrollback, then raw bytes over an `ipc::Channel`; a hidden terminal has no subscription. Terminals belong to a folder, not a session. |
| | `workflowsList`, `workflowsValidate`, `workflowRun`, `workflowRuns` | `WorkflowService`, `SchedulerService` |
| | `githubSync` → `github_sync` | `GithubService::sync` |
| | `workspacesList`, `workspaceCreate`, `workspaceRemove` | `WorkspaceService` |
| | `workItemsList`, `sessionPromote`, `workItemCreateWorktree` | `cockpit_ops::work_items::WorkItemService` |
| `learn.rs` | `learnProposals`, `learnProposal`, `learnApprove(id, text?)`, `learnReject` | `LearnService` |
| `insight.rs` | `skillsReport`, `skillsInvocations`, `skillsRate` | `TelemetryService` |
| | `bragEntries`, `bragSetStatus`, `bragEdit`, `bragAdd`, `bragDigestWeek`, `bragExport` | `BragService` |

## New session

"New session" (button, `c`, palette) opens the native folder picker and starts a Claude Code session in the folder picked;
it lands in the session view with the message box focused. Cancelling does nothing. The palette also lists the last five
folders used ("New session in …", derived from app-started sessions) and "New OpenCode session…".
On a work item that has a worktree, the session starts there without asking, and takes the workspace's repo and branch.
The session is opened without a first message, so it starts idle. Not verified: OpenCode sessions (the folder flow is the same code).

## Inbox

`inbox_answer` always goes through `AgentService::answer_inbox`, so an agent waiting on the item is unblocked at once
(the agents bridge, `spawn_bridge()`, also picks up answers written by the CLI). Dismissing cancels the request for the agent.

| kind | payload read | answer written |
|---|---|---|
| permission | `tool_name`, `input`, `can_always_allow`, `answerable` | `{"type":"allow","always"?}` / `{"type":"deny"}` (`cockpit_agents::types::Reply`) |
| question | `questions[]` (`key`, `question`, `options[].label`, `multi_select`, `allow_custom`), `answerable` | `{"type":"answers","answers":{key: label \| [labels] \| text}}` |
| decision | `options: string[]` | `{"choice":"…"}` (handed to the agent as is by the MCP tool) |
| learning | `proposal_id`, `diff`, `quote`, … (shown in the Learnings lane) | `{"decision":"approve"\|"reject","text"?}`, then `learn::apply_answered` (= `cockpit learn apply-answered`). Dismiss = reject. |
| digest | body | `{"approve":"all"}`, then `insight::apply_digests` |
| notice | none | dismissed |

`answerable: false` (a terminal session with no waiting hook) shows the item without answer buttons.

## Background loop (`background.rs`)

The app is the daemon while it is open. One thread wakes every 2 s; deadlines are wall-clock times, so whatever came
due while the Mac slept runs on the first pass after wake. Each job runs on its own thread, never two of the same at once,
and failures go to the `errors` table.

| Job | Every | What |
|---|---|---|
| notify | 2 s | `NotifyService::drain` with the ops crate's `OsascriptNotifier`: one macOS banner per open inbox item not yet announced |
| tick | 30 s | `ops::tick`: scheduler pass; due workflow runs start on their own threads |
| github | 30 s | `ops::github_poll`: `GithubService::sync` (no repos configured: nothing) |
| drain | 5 min (first after 1 min) | `learn::process`, then `insight::process` (`brag digest --apply`, `skills ingest`, `brag process`). These call a model. |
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
- Editing a learning proposal is approve-with-text and only for non-structural, single-line proposals (learn crate rule).
- Skill ratings attach to one recorded run of a skill, not to the skill.
- A PR work item with no recorded GitHub event needs a branch name to get a worktree.
- The canvas commands have no UI.
- Not exercised in the real app: OpenCode sessions, GitHub sync against configured repos, worktree creation, questions
  (`AskUserQuestion`) and decisions answered from the inbox, brag/skills edit actions.

## Dev self-test

```
COCKPIT_HOME=<tmp> COCKPIT_PROFILE_DIR=<tmp> \
VITE_COCKPIT_SELFTEST=session,permission,terminal,learning,skills,brag,workflows,fork,canvas \
VITE_COCKPIT_SELFTEST_DIR=<empty tmp folder> VITE_COCKPIT_SELFTEST_FLOW=<workflow name> bun tauri dev --no-watch
```

loads `src/dev/selftest.ts` (dev builds only). It drives the real window through its own key, click and input handlers and
prints what the DOM shows as `[selftest] SELFTEST …` lines in the `tauri dev` output. The native folder picker cannot be
driven, so the `session` step calls the handler the picker feeds (`startSessionIn`) with the folder. `learning`, `skills`,
`brag` and `workflows` expect data seeded with the CLI on the same `COCKPIT_HOME` first (`cockpit learn add` + `process`,
`skills ingest`, `brag collect`, a workflow file). Do not edit files under `src/` while it runs: Vite reloads the page
and the steps start again.
