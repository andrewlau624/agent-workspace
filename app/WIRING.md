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
| | `onChange` → event `cockpit://db-changed` | `watch.rs` polls `PRAGMA data_version` every 250 ms |
| | `pickFolder` → dialog plugin `open({ directory: true })`; `devLog` → `dev_log` (self-test only) | |
| `memory.rs` | `memoryUsage` → `memory_usage`; `agentLimitSet` → `agent_limit_set` | Settings → Memory. `memory_usage`: `phys_footprint` of the app, its WebKit helpers (the processes macOS holds the app responsible for), the sidecar, what the sidecar started, and the terminals; one syscall per process. `agent_limit_set` stores the cap on live agent sessions (`kv` key `agents.max_live`, default 4, 0 = none) and sends it to the sidecar (`limits`), which hibernates the session idle longest; `send` resumes it in place. See `docs/audit/memory.md`. |
| `maintenance.rs` | (none: the `prune` job in `background.rs`, daily) | Deletes `events` older than 90 days, `errors` older than 30 days or beyond the newest 5,000, `github_cache` rows not asked for in 30 days. |
| `agents.rs` | `transcriptFollow` → `transcript_follow` + `transcript_unfollow`; `transcriptMessages` → `transcript_messages`; `transcriptTail` → `transcript_tail` | `AgentService::follow` (Claude Code transcript tail, so terminal sessions are live too) or `messages` + `subscribe` (OpenCode). One `ipc::Channel` carries the history and then the live tail, in batches of `Message`. The transcript view passes `tail_bytes` (16 MB): a larger file opens at its end and the command answers how many bytes were left out ("Load all" follows from the start). `transcript_tail` reads the last 512 KB only. The file is read in 2 MB pieces, never whole. A Claude Code session the app has (a row, or open in the sidecar) whose transcript Claude Code has not written yet answers `[]` from `transcript_messages`/`transcript_tail` (and the follow waits for the file); only an unknown id fails with "no Claude Code transcript". |
| | `sessionStart`, `sessionSend`, `sessionResume`, `sessionFork`, `sessionInterrupt` → `session_*` | `session_start` resolves the folder (a workspace, or the project's place via `ops::project_place_for_session`) and the project brief, then calls `cockpit_agents::profiles::start` (the profile's options over `AgentService::start`); the others call `AgentService::{send_message, resume, fork / fork_at, interrupt}`. A fork gets its own row with `parent_session_id`. |
| | `sessionRetryNow` → `session_retry_now` | `AgentService::retry_now`: resumes a session whose retry is pending (`Session.stop.retry_at`) now. The background loop resumes due ones every 15 s (`AgentService::retry_due`). |
| | `sessionPrompts` → `session_prompts` | `AgentService::first_prompt` for every session without a title (Claude Code transcripts; cached in the app). The UI names such a session by it. |
| | `archiveSet` → `archive_set`; `archivedSessions` → `archived_sessions`; `recentsHidden` / `recentHide` → `recents_hidden` / `recent_hide` | `cockpit_core::archive::ArchiveService` (`archived_at` on sessions and work items, migration 003; `sessions_list` and `work_items_list` leave archived rows out). "Remove from recents" is a `kv` entry (`recents.hidden`: entry key → time); the row returns once it changes after that. Archiving a work item finishes it (`WorkItemService::finish`): its worktrees are removed, ones with uncommitted work or a working session kept and reported as an inbox notice (`payload.source = "work_item_cleanup"`); GitHub sync does the same when all of a project's issues and pull requests merge or close, and unarchives on reopen. |
| | `artifactsList` → `artifacts_list`; `artifactRead` → `artifact_read` | SQL read of core's `artifacts` table (no crate has a reader) + the file. A work item's artifacts include the ones its sessions published. |
| `ops.rs` | `terminalOpen/List/Write/Resize/Close` → `terminal_*`; `terminalAttach` → `terminal_attach` + `terminal_detach` + `terminal_ack` | `TerminalService` (one, managed). Attach sends the scrollback, then raw bytes over an `ipc::Channel`; a hidden terminal has no subscription. Flow control: the view acknowledges what xterm has drawn, the forwarder sends at most 1 MB ahead of that; a view silent for 2 s is skipped and redrawn from the scrollback when it answers. Terminals belong to a folder, not a session. |
| | `terminalRun` → `terminal_run`; `terminalCommands` → `terminal_commands` | "Run…" (`views/session/RunInPlaces.tsx`): `TerminalService::run` opens the login shell in the place and types the command into it (output stays in that terminal, the shell stays); `TerminalCommandService` remembers the last command per repo (`terminal_commands`, ops migration 008; key `place.repo`, else the folder's path) and suggests the folder's `package.json` scripts (run by its `packageManager`, else npm) and the targets `make -pRrq` lists. A broken `package.json` or failing `make` is an `errors` row; the rest is still offered. |
| | `sessionTerminalPlaces` → `session_terminal_places` | `PlaceService::for_terminal`: the chat's own places only. Its folders (own, project's worktrees, folders and repos, child sessions') and their repos' main checkouts, plus the clone of each of its pull requests' repos and the worktree on each PR's head branch (`git worktree list`, so the user's own), carrying `pull_request`; no other worktree git lists for those repos, and no other linked repo. Own folder first, then its PRs'. The Terminal tab's "+" and the session menu's "Open terminal in" list them in sets (this chat, pull requests, folders); tabs are titled by place; two terminals can be shown side by side. |
| | `workflowsList`, `workflowsValidate`, `workflowRun`, `workflowRuns` | `WorkflowService`, `SchedulerService` |
| | `automationEvents(name, limit?)` → `automation_events` | `WorkflowService::events` (`service/events.rs`, `automation_events`, ops migration 010): the automation page's Events tab (`views/WorkflowsView.tsx`, a `Segmented` Runs / Events), newest first. One row per (automation, event): a GitHub event, a clock occurrence, a connector item, a run by hand, a failed connector check. `outcome` fired / skipped / queued / dropped / failed / expired with a typed `reason` (`EventReason`) and `detail`; session and cost come from the event's run (or the session a message went to). Written by `due` (paused, not in its projects, hourly cap, daily budget; queued and superseded from `SchedulerService::tick`; missed occurrences as one row), `launch` (fired, or dropped when the item's lock is held), `finish` (the run's end), `answered` (expired / dismissed), `resume_automation` (events that waited through a pause: dropped). |
| | `automationsList` → `Automation.cost` | `WorkflowService::cost_series`: spend per local day over 30 days from `workflow_runs.cost_usd`; the list pane draws it as a sparkline next to the state word, the page says "$x in 30 days". |
| | `githubSync` → `github_sync` | `GithubService::sync` |
| | `workspacesList`, `workspaceCreate`, `workspaceRemove` | `WorkspaceService` |
| | `workItemsList`, `sessionPromote`, `workItemCreateWorktree`, `workItemChecks` → `work_item_checks` | `cockpit_ops::work_items::WorkItemService` (`checks`: a pull request's CI checks, one per GitHub check run of the head commit, from `pr_checks`) |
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

Answer cards are for what a running session is blocked on: `blocksSession()` in `components/AnswerCard.tsx` (permission,
question, decision, or a notice with a `session_id` and `notification_type`). Everything else that needs the user comes
through the attention feed (below); an MCP `notify` is an `agent_notice` item there, as heavy as its `level`.
Brag entries need no approval (the Activity page's "This week" is `bragDigestWeek`, a read).

### Attention (`attention.rs`, `cockpit_core::attention`, `cockpit_ops::attention`)

One feed of everything that needs the user, read by Home's "Needs you", the Home rail dot, the Dock badge and the banners.
It stores no news: each item is read from the table that holds the fact (`AttentionSource`s): open inbox items (learnings
and digests excepted), session stop records whose cause is not `user_interrupt` and that are not acknowledged (not while
`background`), a project's failed checks / requested changes / open review threads / comments since last looked, the latest
failed run of an automation per issue or folder, GitHub sync failures, connectors that need sign-in or fail (the cached
`connectors_list`), sessions whose turn has waited 5 minutes or more on one foreground command (`command_held`, `info`:
`cockpit_agents::timing::HeldCallSource` over `Session.running_call`; gone when the call returns), and the `errors` rows of
the last 7 days as `problem`s (one per origin, place and message, with a `remedy`). The app adds connector health and held
commands (`attention::with_app_sources`); `App.tsx` reads the feed again every 30 s while any session has a `running_call`,
since a held command becomes news with time, not with a write.

- `attentionList(): Promise<AttentionItem[]>` → `attention_list`: `{ key, kind, subject, title, reason, severity, created_at, seen_at, needs_you, inbox_item_id, remedy }`, what needs the user first, then by severity, newest first. `needs_you`: unseen, or `blocking` until answered.
- `attentionMarkSeen(subject: Subject): Promise<void>` → `attention_mark_seen`: the user has that place open; for a session or project it also clears the row's own unseen dot. `App.tsx` calls it only for the place actually on screen (`shownSubject` in `lib/remedy.ts`): a session (also as a project's tab), a project's overview or pull request tab, an automation, Settings → Repositories / Connectors, Home (app-wide news). A session tab never marks its project seen.
- `attentionDismiss(keys: string[]): Promise<void>` → `attention_dismiss`: Home's "Needs you" row "…" → Dismiss, and the section's "Clear all" / "Clear N" (every item but the blocking ones). Each key leaves the feed until it happens again (`attention_dismissed`, core migration 012: hidden while `created_at` ≤ `dismissed_at`). A blocking item (an agent waits on it) or a key the feed does not list fails.
- Seen state is per place (`attention_seen`, core migration 008): an item is seen when its place was opened after it happened. Lasting conditions are dated from when they began (a sync failing since its last success), so they stay seen while they last. So is a `problem` that repeats unchanged: one item per origin, place and message, dated from its first time this week.
- Banners: `NotifyService::drain` (every 2 s in the app, and the CLI daemon) shows one for every unseen item that is not `info`, created after the first pass, once per unseen episode (a failure that recurs banners again only after the user looked), as far as the user's level lets it (below). An item the level holds back is marked announced all the same, so raising the level does not replay old news.
- `notificationLevel(): Promise<NotificationLevel>` → `notification_level`; `notificationLevelSet(level): Promise<NotificationLevel>` → `notification_level_set`: Settings → Notifications → Banners (`AttentionService::notification_level`, `kv` key `attention.notification_level`, read by `drain` on every pass). `off`: no banners; `needs_me`: only `blocking` items (an agent waits for an answer); `everything` (default, and what a store without the key means): every item but `info`, as before the setting existed. The Dock badge counts `needs_you` at every level. An unknown stored value fails the read and the drain.
- Keyboard (`App.tsx` `goNeedsYou`, `lib/needsYou.ts`): "Go to what needs you" (⌘⇧I) opens the place of the feed's first `needs_you` item; ⌥⌘↓ / ⌥⌘↑ open the next / previous place, one place per subject in the feed's order (`needsYouPlaces`), counted from the place on screen (`shownSubject`) and wrapping around. The place is `subjectRoute`'s, Home for the app. With nothing needing the user a toast says so. Also in the palette and the View menu.
- Errors with a remedy: a command whose error carries `cockpit_core::remedy::Actionable` rejects with `{ message, remedy }` (else the plain string); `api.ts` turns it into a `CommandError`, and the toast offers the remedy (`lib/remedy.ts`) and stays until taken or dismissed. `link_repository` opens Settings → Repositories naming the repo (`#/settings/repositories/<owner/name>`); `pause_connector` turns the connector off everywhere (`connectorPause`); `sign_in_connector` opens Settings → Connectors and runs the sign-in (`lib/connectorSignIn.ts`); `open_connectors` opens Settings → Connectors. A new session's place problems are recorded on the session and reach the user as a "Needs you" item with the same remedy; nothing is drawn over the session.

`answerable: false` (a terminal session with no waiting hook) shows the item without answer buttons.

## Learnings

Learnings never enter the inbox. `learn::process` (the drain job, = `cockpit learn process`) writes one-rule changes as
it makes them, one git commit each in the profile repo; a rewritten, retired or new skill and a new hook wait. The policy
is `[learn] auto_apply = "delta" | "all" | "none"` in `<cockpit home>/config.toml` (default `"delta"`).
`views/LearningsView.tsx` lists what waits (Apply / Dismiss) above what was applied, newest first; a row opens to its
diff, and "…" → Undo takes an applied change back (`cockpit learn undo <id>`: git revert in the profile repo, `rm` in
the lessons store, the previous text for other files, the branch for a structural change).

A rule learned in a session an automation started (a workflow, convention or "never do" rule; not code or explanation
style, and an active skill still wins) goes to that automation: `TargetKind::Automation`, one line in the
`## Learned corrections` section at the end of the workflow file's `prompt: |` block (`cockpit_learn::automation`).
Learn cannot read ops' tables, so it asks through core's `cockpit_core::automation::Automations`, implemented by ops'
`workflows::WorkflowHost` (`sources::session_source` → the workflow file and its step; `Workflow::parse` as the check)
and handed over by `learn.rs` and the CLI. The lookup runs when the queue is drained, not in the hook. Every write to a
workflow file passes the check first; a refused change waits on the Learnings page with the reason. A `run:` or
`review:` automation, or a prompt that is not a `|` block, is not a target. A skill linked from another checkout takes
one-rule changes through the link; a structural change to it is refused (it would branch the repo behind the link).

## Background loop (`background.rs`)

The app is the daemon while it is open. One thread wakes every 2 s; deadlines are wall-clock times, so whatever came
due while the Mac slept runs on the first pass after wake. Each job runs on its own thread, never two of the same at once,
and failures go to the `errors` table.

| Job | Every | What |
|---|---|---|
| notify | 2 s | `NotifyService::drain` with the ops crate's `OsascriptNotifier`: one macOS banner per attention item worth one at the user's `NotificationLevel`, not yet announced; then the Dock badge (count of `needs_you`) when it changed |
| tick | 30 s | `ops::tick`: scheduler pass; due workflow runs start on their own threads |
| github | 30 s | first pass only: `work_graph::warm` (reads Home's grouping once so each chat's own branch is cached, below); `chat_links::refresh`; `ops::github_poll`: `GithubService::sync` (no repos configured: nothing); then `check_watches::settle` (below) |
| drain | 5 min (first after 1 min) | `learn::process`, then `insight::process` (`skills ingest`, `brag process`). These call a model. |
| collect | 30 min (first after 3 min) | `insight::collect` (`brag collect`, `skills outcomes`; `gh`, read-only) |
| setup | 5 s | `ops::setup_pass`: `RepoSetupService::run_pending` runs the queued worktree setups one after another (first pass: `fail_interrupted` fails the ones left running when the app quit) |

### Waiting on CI (`check_watches.rs`, `cockpit_agents::check_watch`)

An agent waiting on a pull request's checks calls the cockpit MCP tool `watch_checks(pr)` instead of polling `gh`, then
goes on or ends its turn. The tool writes a `check_watches` row (agents crate, migration 010: session, `owner/name`,
number, canonical URL, `created_at`; calling it again re-arms it). After every GitHub poll the app's
`check_watches::settle` reads each watch, asks ops `WorkItemService::checks_outcome(repo, number, created_at)` and, for
an outcome with news (`ChecksOutcome::news`), calls `AgentService::settle_check_watch`: the watch is deleted (unless
re-armed since it was read), a `Notice` next-turn note names the pull request and the outcome, and the session gets a
turn ("News about the CI checks you are watching (see the note).") the same way a parent hears from its children:
queued behind a running turn, a turn of its own when it rests, and with its next turn when it is stopped, done, in a
terminal or on another harness.

- Outcomes: `Finished(ChecksSummary)` once no check is queued or running: the names that failed, were cancelled, skipped, neutral, stale, still running or not recognised, and the pull request's `merge_state`. Check runs and commit statuses (`/commits/<sha>/status`: Vercel, Buildkite, CircleCI, Jenkins) are both read. Only every check `Passed` with a `Clean` or `HasHooks` merge state of the head commit (`work_items.merge_state_sha` = `head_sha`) is "finished and passed (N of N)"; anything else lists each group. Every check passed but the merge state not known yet (`Unknown`, or read for another commit, or GraphQL failed) is `Running`: the watch waits; `Ended` when the pull
  request closed or merged; `NotFollowed` when its repository is not linked, or a sync since the watch did not track it.
  `Running` (a check not completed, or none reported yet) and `NotReadYet` wait.
- Only checks read by a sync that started after the watch count (`github_repos.last_ok_at > created_at`), so the
  previous commit's finished checks never answer a watch made right after a push. `last_ok_at` moves at most once a
  minute on an unchanged repo, so the first answer can take up to about 90 s.
- Not built: a UI for watches, and a pull request whose repository has no CI at all waits until it closes.

## Environment (`boot.rs`)

- `PATH`: a GUI app starts with launchd's PATH, so `~/.local/bin`, `~/.bun/bin`, `~/.cargo/bin`, `/opt/homebrew/bin` and
  `/usr/local/bin` are appended before anything runs (`claude`, `gh`, `git`, `bun`). A tool installed elsewhere is not found.
- Claude sidecar: `tauri dev` runs the repo's `sidecar/claude/index.ts` under bun (found by the agents crate). The built
  `.app` carries it compiled into one executable, `Contents/MacOS/cockpit-sidecar` (`bun build --compile`,
  `app/scripts/build-binaries.sh`, `bundle.externalBin`), and sets `COCKPIT_SIDECAR_BIN` to it; it needs no bun and no
  `node_modules`. It does not carry the Agent SDK's own Claude Code binary: `COCKPIT_CLAUDE_PATH` is set to the user's
  `claude` found on that PATH. Either variable set by the user wins.
- `cockpit` CLI (`cli_sync.rs`): the bundle also carries `Contents/MacOS/cockpit`; on launch it replaces
  `~/.local/bin/cockpit` (copy beside it, rename over) when that is older or does not answer `--version`, or is missing
  while the Claude Code hooks name it. Failures go to the errors table (origin `cli-sync`).
- Updates (`updates.rs`): checked on launch and every six hours in a release build; state in Settings › About
  (`update_state`, `update_check`, `update_install`, `update_restart_now`, event `cockpit://update`). An installed update
  restarts the app once no hosted session is working or running background tasks (`AgentService::busy_hosted_count`,
  looked at every 5 s); phase `installed` carries `busy_sessions` until then, and "Restart now" skips the wait.
- The sidecar is stopped on app exit; its sessions stay resumable.

## New in audit round

All are members of `Backend` in `src/api.ts` (real + mock); types are in `src/types.ts`. A GitHub issue or pull request attached to a project is a `WorkItem` with `parent_id` set: hide those from the board and show them through `projectResources`.

### Projects (`ops.rs`)

- `workItemsList(): Promise<WorkItem[]>` (changed): projects, pinned first, with `description`, `pinned_at`, `upstream_state`, `role`, `head_ref`, `head_sha`, `base_ref`, `review_decision`, `unresolved_threads`, `parent_id`, `needs_attention`. `role: "review"` = the user's review was requested.
- `projectCreate(project: NewProject): Promise<WorkItem>` → `project_create`: a new project; `folder` becomes its primary folder, `github_url` makes the project that issue or pull request.
- `projectUpdate(workItemId: string, patch: ProjectPatch): Promise<WorkItem>` → `project_update`: rename, describe, pin, mark done (`done: true`) or reopen (`done: false`).
- `projectDelete(workItemId: string): Promise<void>` → `project_delete`: deletes the project, its resources and artifacts; its sessions stay as chats.
- `projectResources(workItemId: string): Promise<ProjectResource[]>` → `project_resources`: folders, files, links, repos and linked issues / pull requests (each with state, head branch, review decision, unresolved threads, check counts). The project's own ticket has id `self:<id>`.
- `projectResourceAdd(workItemId: string, kind: ResourceKind, value: string, label?: string, primary?: boolean): Promise<ProjectResource>` → `project_resource_add`: adds one; `github` takes an issue / pull request URL and attaches it (several pull requests per project are fine).
- `projectResourceRemove(resourceId: string): Promise<void>` → `project_resource_remove`: removes or detaches one; a detached pull request becomes its own card again and is not re-linked by sync.
- `projectResourceSetPrimary(resourceId: string): Promise<void>` → `project_resource_set_primary`: the folder or repo new sessions start in.
- `projectAddRepo(workItemId: string, folder: string): Promise<ProjectResource>` → `project_add_repo`: another repository the project works in; it gets a worktree on the same branch and is passed to sessions as an additional directory.
- `projectPlace(workItemId: string): Promise<SessionPlace>` → `project_place`: where a new session of the project would run (cwd, additional dirs, branch); creates nothing.
- `projectActivity(workItemId: string, limit?: number): Promise<ActivityItem[]>` → `work_item_activity`: comments, reviews, bot reviews, check runs, merged / closed / reopened, across all the project's pull requests, newest first, each with `needs_attention` and the pull request it is about.
- `projectMarkSeen(workItemId: string): Promise<void>` → `work_item_mark_seen`: clears "said since you last looked" attention.
- `workItemChecks(workItemId): Promise<Check[]>` (changed shape): current check runs of every pull request in the project, running ones included, `outcome` (`CheckOutcome`: passed, failed, cancelled, skipped, neutral, stale, running, unrecognized) and `failed` (outcome is failed) decided by the backend; one row per GitHub check run, so two runs of one name are both listed.
- `workItemStart(workItemId: string, intent?: WorkIntent | null): Promise<StartedWork>` → `work_item_start`: fetch, a worktree per repo (a pull request's on its head branch, an issue's on `cockpit/<n>-<slug>`), then a session whose first prompt is the intent's (`explain`: `/explain <url>`; `review` for a review request). Without an intent, calling it again returns the same session with nothing sent (`created_session: false`, `prompted: false`). With an intent (`fix_checks`, `address_review`, ...; `workItemId` may be a pull request inside the project) the prompt is built from the item's data (failing checks, review state and reviewers' comments) and goes to the project's session on the pull request's branch, else its most recent user session (`SessionMessenger`, queued behind a running turn), else a new session. `AddressAction` is the one button for it; activity rows carry `intent` while unresolved. Workflows with `workspace: item_worktree` whose worktree a live user session holds hand their prompt to that session instead of starting a second agent there.
- `workItemCleanup(workItemId: string, force: boolean): Promise<Cleanup>` → `work_item_cleanup`: removes all the project's worktrees; ones with uncommitted work are kept and listed with the reason unless `force`.
- `sessionPromote(request: PromoteRequest)` (changed): `work_item_id` puts the session in an existing project instead of creating one.
- `sessionStart(request)` (changed): with `work_item_id` and no `cwd` the session starts in the project's place; `additional_dirs?: string[]` adds folders.

### Sessions, notes, search (`agents.rs`, `commands.rs`)

- `sessionRename(sessionId: string, title: string | null): Promise<Session>` → `session_rename`: the user's name for a session; null goes back to the derived name.
- `sessionPrompts(): Promise<Record<string, string>>` (changed): derived names: Claude Code's own title, else the first prompt. Display `session.title ?? prompts[id]`.
- `sessionSetProject(sessionId: string, workItemId: string | null): Promise<Session>` → `session_set_project`: attach, move or detach; the session's artifacts follow. Joining a project (here, `session_promote`, and `session_start` with a project) runs `ProjectSources::session_joined` in the background: it links the GitHub repos of the session's places, then attaches the project's PRs and issues. A session that joins after it started (here and `session_promote`, not `session_start`) then gets the project brief (`WorkItemService::brief_joined_session`: the text a session started in the project gets, for where it runs now, with the `link_to_project` instruction) as its next-turn note; nothing wakes it, the note goes with its next message.
- `sessionOwner(sessionId: string): Promise<SessionOwner>` → `session_owner`: `app`, `terminal` (with pid: "running in your terminal", sending is refused with that message) or `none`. Sending to a session nobody owns resumes it in place under the same id; nothing forks implicitly. `sessionFork` stays the only way to fork.
- `inboxAnswer(id: string, answer: InboxAnswer, note?: string): Promise<Session | null>` (changed): answers from any screen and resolves to the unblocked session's state; `note` is sent to the agent with the answer; `{ type: "allow", session: true }` allows all similar calls for this session.
- `search(query: string, limit?: number): Promise<SearchHit[]>` → `search`: projects, sessions, notes / artifacts (titles and bodies), resources; archived ones included and flagged; `target` is a `NavTarget`.
- `artifactsList(subject)` (changed): `{}` lists all; artifacts carry `origin: "agent" | "user"` and `updated_at`, and live under the cockpit home (`projects/<id>/artifacts`), not in a worktree.
- `noteCreate(note: NewNote): Promise<Artifact>` → `artifact_create`: a note the user wrote, in a project, kept from a session, or neither.
- `artifactUpdate(id: string, patch: { title?: string; markdown?: string }): Promise<Artifact>` → `artifact_update`: edits any artifact, an agent's included.
- `artifactSetProject(id: string, workItemId: string | null): Promise<Artifact>` → `artifact_set_project`: moves an artifact between projects.
- `artifactDelete(id: string): Promise<void>` → `artifact_delete`.

### GitHub (`ops.rs`)

- `repoAdd(folder: string): Promise<LinkedRepo>` → `repo_add`: links the clone at `folder` (owner/name from its origin). No config file editing.
- `repoList(): Promise<LinkedRepo[]>` → `repo_list`.
- `repoRemove(repo: string): Promise<void>` → `repo_remove`: stops polling `owner/name`; projects and worktrees stay.
- `githubStatus(): Promise<GithubStatus>` → `github_status`: per-repo last sync, last error and open-item count, the gh login, and the error that stopped the last sync as a whole.
- Setup recipe (`cockpit_ops::repo_setup`, ops migration 009; stored in the app's DB keyed by repo as `Workspace::repo` names it, never in the repo): steps in order, each `run` (the app runs it in each new worktree of the repo) or `tell` (a session in the repo is told it at start).
  - `repoSetupGet(repo)` → `repo_setup_get`, `repoSetupSet(repo, steps)` → `repo_setup_set` (empty step refused). Settings → Repositories, a repo's "…" → "Setup recipe" (`views/settings/RepoSetup.tsx`). "Suggest from repo" adds `terminalCommands` (the "Run…" suggestions: package.json scripts, Makefile targets) as `tell` steps; the user switches the ones to run.
  - `WorkspaceService::create` queues the `run` steps for a worktree it cuts (never the user's own worktree); `remove` forgets the setup. The background `setup` job runs them with `$SHELL -c` in the worktree (login-shell env captured at boot), 15 min per step, every step whatever the last did: `ok`, `partial` or `failed`, with a 16 KB output tail. A failed or partial setup is a problem (`record_problem`, origin `worktree.setup`) on the project and the newest live session in the worktree, with remedy `retry_setup` ("Retry setup" → `worktreeSetupRetry`).
  - `worktreeSetups(workItemId)` → `worktree_setups`; `worktreeSetupRetry(workspaceId)` → `worktree_setup_retry` (refused while pending or running). The project overview's "Worktree setup" section (`views/project/WorktreeSetups.tsx`) shows each worktree's state, its log and "Run again"; it reloads on the `worktree_setups` topic.
  - At session start, `tell` steps and how the `run` steps went in that worktree go into the start context: a project session through `WorkItemService::session_brief`, for its repo and its project's other worktrees; a session outside a project through `ProjectContext::repo_notes` (`ProjectHost`: the place's repo, else the repo `cwd` is in).
- `githubSync(): Promise<SyncReport>` (changed): only open issues / pull requests (authored, assigned, review-requested) are tracked; tracked ones that close or merge turn done; `errors` lists repos that failed.
- `workflowRun(name: string, workItemId?: string): Promise<WorkflowRun>` (changed): "Run now" for a GitHub-triggered workflow, on the chosen project.
- `GithubEventKind` gains `merged | closed | reopened`. Inline review comments that arrive together start one workflow run per pull request, not one per comment.

### Unseen (`commands.rs`, `ops.rs`)

- `Session.changed_since_seen`: a turn ended (finished, blocked, failed) or the agent published an artifact after the user last opened the session (`sessions.changed_at > seen_at`). In every session list and get.
- `sessionMarkSeen(sessionId: string): Promise<void>` → `session_mark_seen`: the user opened it; does not move `updated_at`.
- `WorkItem.changed_since_seen`: any GitHub event (comment, review, check result, merged / closed / reopened) on the project's issues and pull requests after the user last opened it; events older than the project are not news. Cleared by `projectMarkSeen` → `work_item_mark_seen`, like `needs_attention`'s "said since you last looked".
- `workItemStart` names the session after the ticket.
- The catch-up report (`cockpit catch-up`, `cockpit mark-seen`) is CLI only; the app has no command for it.
- The dot is the `unseen` state mark (`lib/model.ts`, `.mark-unseen`), not a second one. One mark per row, first of: needs you (accent), failed, running (also `background`), unseen (ink). A project shows the mark of its own news or of any of its sessions. `App.tsx` calls `attentionMarkSeen` for the place on screen while the window is focused (see Attention).

### Inspector and model control (`inspect.rs`)

- `sessionInspect(sessionId: string): Promise<SessionInspection>` → `session_inspect`: context, usage per turn and total, what was loaded (memory files, skills, MCP, hooks, subagents) and tools; every section lists what it could not fill in `unavailable` with the reason.
- `sessionInspectFollow(sessionId: string, onUpdate: (update: InspectUpdate) => void): Unsubscribe` → `session_inspect_follow` / `session_inspect_unfollow`: a snapshot now and on every change (terminal sessions too), with usage / init / compaction events of an app-driven turn in between.
- `modelsList(): Promise<ModelInfo[]>` → `models_list`: the models to offer in a picker. Each `value → resolved_model` is kept (`model_aliases`), so facts measured under a model id are found by the alias a profile pins.
- `opencodeModels(): Promise<string[]>` → `opencode_models`: `opencode models --verbose`; the list prices in its metadata are kept for the model facts (see Routing).
- `sessionSetModel(sessionId: string, model: string): Promise<SettingChange>` → `session_set_model`: `applied: "live"` when the app hosts the session (also mid-turn), else `"next_resume"`; persisted per session.
- `sessionSetPermissionMode(sessionId: string, mode: PermissionMode): Promise<SettingChange>` → `session_set_permission_mode`: same rule; `mode` is snake_case (`accept_edits`).
- `sessionSetEffort(sessionId: string, effort: Effort): Promise<SettingChange>` → `session_set_effort`: same rule.

## Still stubbed, limited or not verified

- Notification click-through: the banner comes from `osascript`, is attributed to Script Editor and cannot open the item's
  place. That needs UNUserNotificationCenter in a signed bundle behind the ops `Notifier` trait (a new dependency,
  `objc2-user-notifications`, plus a delegate; it does not work in an unbundled `tauri dev`), so it is not built.
- Workflows whose steps call the `cockpit` CLI (agent steps, `run: cockpit …`) need `cockpit` on PATH (`scripts/install.sh`);
  the app does not bundle the CLI.
- Rewording a waiting learning is CLI only (`cockpit learn approve <id> --text`); the Learnings page applies it as proposed.
- Skill ratings attach to one recorded run of a skill, not to the skill.
- A PR work item with no recorded GitHub event needs a branch name to get a worktree.
- A project's pull requests and tickets are `project_resources` rows. One joins the project when it is attached by hand, when an agent of a session of the project adds it (the cockpit MCP `link_to_project` tool → `cockpit item link` → `WorkItemService::link_for_session`), or when GitHub sync finds a pull request on the branch of the project's worktree or of a worktree one of its sessions works in.
- Not exercised in the real app: OpenCode sessions, GitHub sync against configured repos, worktree creation, questions
  (`AskUserQuestion`) and decisions answered from the inbox, brag/skills edit actions.

## Screens

Structure: `docs/audit/ia-decision.md`; look: `docs/DESIGN.md`. Routes are hashes (`lib/model.ts`): `#/home`, `#/work`,
`#/item/<project>/<tab>` (tab: `dashboard` default, `wiki`, `new`, `s:<session>`, `a:<note>`), `#/session/<id>`
(a chat in no project), `#/automations/<name>`, `#/agents|skills|learnings|activity|done`, `#/settings/<section>`.
Old addresses (`inbox`, `reviews`, `wiki`, `workflows`, `archived`) are rewritten.

- `components/shell/registry.tsx` maps an area to its main view; `Rail.tsx` is the sidebar; `TitleBar.tsx` the bar.
- `components/shell/Kept.tsx` draws sessions (it, not the route's view, mounts `SessionView`) and keeps six of them.
- `lib/cache.ts`: `useQuery(fn, deps, key)` reads through it; `optimistic(key, patch, call, confirmed?)` for gestures.
- `views/session/panel/registry.tsx` lists the panel tabs.
- Placeholders with no backend yet, each a typed module re-exported from `api.ts` / `types.ts`: `api/profiles.ts`
  (More → Agents), `api/connectors.ts` (Settings → Connectors), `api/wiki.ts` (project → Wiki, keyed by project id), `api/reviews.ts` (findings under Pull request).
- `Session.parent_session_id` nests child sessions; the session DTO does not send it yet.
- `Session.started_by: StartedBy | null` (`cockpit_core::types::StartedBy`: `user | project | cli | child | fork | automation | terminal`;
  null for a session recorded before the app kept it) and `Session.sleep: { cause: "idle" | "cap", since } | null`
  (`cockpit_core::lifecycle::SleepRecord`: the app closed the process to save memory; cleared once it works again). In
  every session list and get. `lib/model.ts` reads them: `sleeping(s)` (`sleep` set and `state` idle; a failed or done
  session keeps saying that), `originOf` / `ORIGIN_LABEL` / `originLine`, `SLEEP_CAUSE_LABEL`.
  - Header (`views/SessionView.tsx`): a quiet origin note ("Started by you", "From a project", "Child of <parent title>"
    linking the parent, "Forked from …", "From an automation", "From a terminal", "From the CLI", "Unknown origin") and,
    while sleeping, "Sleeping — reopens when you send" with the cause in its tooltip.
  - Rows (`components/glyphs.tsx` `sessionGlyph`): a sleeping session's glyph is `sleeping` (the idle dot, hollow) in place
    of idle; its row line (`sessionNote`) says "Sleeping" when nothing else does.
  - The sidebar's Chats head (`Rail.tsx`) has a "Show chats from" menu: All, or one origin the chats have; kept in
    `localStorage` (`cockpit.chats.origin`).
- `src-tauri/src/menu.rs` still says "Close Tab" / "Reopen Closed Tab" and has no Work item.

## Window and menu bar

- `tauri.conf.json`: `titleBarStyle: "Overlay"`, `hiddenTitle`, `trafficLightPosition`. The window buttons sit in the sidebar's top row (`.side-head`); with the sidebar closed the tab strip and a loose session's top line leave room for them (`--lights`, set while `<html data-chrome="overlay">`: macOS, not full screen).
- `lib/native.ts` (before React): the top 40 px drag the window where no control sits (`startDragging`), a double click there zooms it (`toggleMaximize`); the system context menu only on fields and selectable text; no page zoom; nothing drags out unless it is `draggable`. The rest is CSS at the top of `styles/app.css` (no overscroll, no selection on chrome, arrow cursor, instant press states, system scrollbars).
- `src-tauri/src/menu.rs`: the menu bar. Items with an id emit `menu` with that id; `App.tsx` `command(id)` runs it, the same function its key handler calls (a keystroke heard by both runs once). Ids: `new-chat` ⌘N, `new-session` ⌘T, `new-project` ⌘⇧N, `open-folder` ⌘O, `close-tab` ⌘W, `reopen-tab` ⌘⇧T, `search` ⌘F / ⌘K, `settings` ⌘,, `toggle-sidebar` ⌘B, `back` ⌘[, `forward` ⌘], `needs-you` ⌘⇧I, `needs-you-next` ⌥⌘↓, `needs-you-previous` ⌥⌘↑ (see Attention), and `tab-1`…`tab-9` (keys only). Ids `App.tsx` does not know go to the view on screen (`useViewCommands`).

Keyboard shortcuts are listed only in the palette (⌘K → "Keyboard shortcuts"); each view exports its own list (`*_SHORTCUTS`).

## Dev self-test

```
COCKPIT_HOME=<tmp> COCKPIT_PROFILE_DIR=<tmp> \
VITE_COCKPIT_SELFTEST=session,permission,terminal,learning,skills,brag,workflows,fork,project,question,archive \
VITE_COCKPIT_SELFTEST_DIR=<empty tmp folder> VITE_COCKPIT_SELFTEST_FLOW=<workflow name> VITE_COCKPIT_SELFTEST_ITEM=<work item id> bun tauri dev --no-watch
```

loads `src/dev/selftest.ts` (dev builds only). It drives the real window through its own key, click and input handlers and
prints what the DOM shows as `[selftest] SELFTEST …` lines in the `tauri dev` output. The native folder picker cannot be
driven, so the `session` step calls the handler the picker feeds (`startSessionIn`) with the folder. `learning`, `skills`,
`brag` and `workflows` expect data seeded with the CLI on the same `COCKPIT_HOME` first (`skills ingest`, `brag collect`,
a workflow file). `learning` expects one applied rule and one waiting proposal: two `cockpit learn add` (a code preference,
and a procedure of three steps, which becomes a new skill) + `cockpit learn process`, run with the same `COCKPIT_PROFILE_DIR`
and `COCKPIT_CLAUDE_DIR` as the app. `project` opens the work item `VITE_COCKPIT_SELFTEST_ITEM` from the board, runs a real
session and a fork in it, and opens two session tabs; it expects that item (and, once it has sessions, two `artifacts` rows)
to be inserted into the database from outside. `question` answers the first open question in the inbox. `archive` archives and restores a seeded loose session and the item, removes a row from Recent, and closes the item's session tabs. Do not edit files under `src/` while it runs: Vite reloads the page
and the steps start again.

## Parity round

Backend for `docs/audit/parity.md` P0. Types are in `src/liveTypes.ts` (re-exported from `src/types.ts`),
commands in `src-tauri/src/agents.rs`, logic in `crates/agents` (`live.rs`, `service/live.rs`, `compose/`),
the SDK side in `sidecar/claude/index.ts` + `stream.ts`. Every function below has a mock (`src/mock/live.ts`;
the header of that file lists which prompt text triggers which sequence).

What changed under existing calls:

- Sessions now run with Claude Code's own system prompt. Before, the SDK sent none (measured: no "System prompt"
  category in `getContextUsage`, 3.1k tokens with the preset). Settings sources are named: user, project, local.
- `sessionSend` returns `SendOutcome` and **queues while a turn runs** (it used to push straight to the CLI).
- `Block` of type `tool_result` may carry `detail` (see 5). `Reply` `allow` takes `mode` and `suggestions`.
- `transcriptFollow` / `transcriptMessages` leave out what a conversation rewind abandoned.

### 0. One event channel

```ts
api.sessionLiveFollow(sessionId: string, onEvents: (batch: LiveEvent[]) => void): Unsubscribe
api.sessionLiveState(sessionId: string): Promise<LiveState>   // { live, busy, streaming: delta[], queue, queue_held, tasks: task_started[], permission_mode }
```

`LiveEvent` is a union on `kind` (full list with fields: `src/liveTypes.ts`). Events arrive from the moment of
subscribing, nothing is replayed: call `sessionLiveState` once after subscribing to pick up a turn already running.
An SDK message nobody shaped arrives as `{ kind: "other", sdk_type, raw }`: count these in the Inspector, never drop them.
Which SDK type becomes what is the table `SDK_COVERAGE` in `crates/agents/src/live.rs`; its test reads the installed
`sdk.d.ts` and fails when the SDK adds a type with no decision (41 types: 27 forwarded, 9 shaped, 5 ignored with a reason).

### 1. Streaming

```ts
{ kind: "block_start", message_id, index, block: "text" | "thinking" | "tool_use", tool_use_id, tool_name, parent_tool_use_id }
{ kind: "delta", message_id, index, block, text, parent_tool_use_id }      // append text; one per block per ~40 ms
{ kind: "block_final", message_id, index, uuid, parent_tool_use_id }       // uuid === Message.id of the stored message
{ kind: "stream_end", message_id, stop_reason, output_tokens, parent_tool_use_id }
applyStream(blocks: StreamedBlock[], event: LiveEvent, stored?: ReadonlySet<string>): StreamedBlock[]
```

Use: keep `StreamedBlock[]` in state, fold every event with `applyStream`, pass the set of `Message.id`s already in
the transcript as `stored`. Draw the remaining blocks after the stored messages as provisional rows (text and
thinking grow; a `tool_use` block is "calling <tool_name>"). A block is dropped exactly when its stored message is on
screen, so nothing shows twice. `parent_tool_use_id !== null` is a subagent's stream: draw it under that Agent call or skip it.

### 2. Activity line

```ts
{ kind: "status", status: "compacting" | "requesting" | null, permission_mode: PermissionMode | null, compact_result, compact_error }
{ kind: "api_retry", attempt, max_retries, retry_delay_ms, error_status, error }
{ kind: "thinking_tokens", estimated_tokens, estimated_tokens_delta }
{ kind: "tool_progress", tool_use_id, tool_name, elapsed_time_seconds, task_id, ... }
{ kind: "rate_limit", status: "allowed" | "allowed_warning" | "rejected", rate_limit_type, resets_at /* unix s */, utilization /* 0..1 */, raw }
{ kind: "assistant_error", error, text }      // authentication_failed | billing_error | rate_limit | overloaded | ...
{ kind: "auth_status", is_authenticating, output, error }
{ kind: "turn_result", ok, subtype, terminal_reason, api_error_status, errors, permission_denials, local_command, ... }
{ kind: "permission_denied", tool_name, tool_use_id, agent_id, decision_reason, message }   // auto / don't-ask refusals
{ kind: "hook" | "notification" | "informational" | "model_refusal" | "session_writes_lost" | ... }
```

Use: one line where the dots are. `status.status` "compacting" → "Compacting…"; `api_retry` → "Retrying 3/10 in 8s";
`thinking_tokens` → "Thinking · 2.1k tokens"; a running tool → its `block_start` (`tool_use`) or `task_started`, with
the elapsed time counted in the UI (the CLI sent no `tool_progress` for a 12 s Bash call in testing; it is forwarded
when it comes). `status.permission_mode` non-null = the mode changed, whoever changed it: update the mode chip (the
backend stores it too). `turn_result` with `ok: false` names the cause: show `terminal_reason` / `errors` /
`assistant_error.text` instead of "The last turn failed". `rate_limit` `rejected` → alert row with the reset time.

### 3. Permission requests and plan approval

A permission inbox item's `payload` now also carries `PermissionPayload`:
`request_kind: "tool" | "plan"`, `plan` (Markdown), `plan_file_path`, `suggestions: PermissionSuggestion[]`
(each with a ready `label`, e.g. "Always allow Bash(npm test:*) in this project (just you)"), `agent_id` (a subagent
asks), `display_name`, `decision_reason`, `blocked_path`, `tool_use_id`, `mcp_server`, `default_to_no`.

```ts
api.inboxAnswer(id, { type: "allow", mode: "accept_edits" | "auto" | "default" })   // approve a plan and pick what happens next
api.inboxAnswer(id, { type: "deny", message: "feedback" })                        // keep planning
api.inboxAnswer(id, { type: "allow", suggestions: [0] })                          // allow and save suggestion 0 only
```

Use: `request_kind === "plan"` → the plan card (render `plan`, three approve buttons, "Keep planning" with a note).
Otherwise label the "always allow" choices from `suggestions[i].label`; show "asked by a subagent" when `agent_id` is set.

### 4. Slash menu, command output, account, MCP

```ts
api.sessionCommands(target: { sessionId?: string; cwd?: string }): Promise<CommandList>   // { commands: SlashCommand[], agents: AgentInfo[], skills: string[], source }
api.sessionAccount(sessionId?: string): Promise<AccountInfo>
api.sessionMcpServers(sessionId: string): Promise<McpServerDetail[] | null>     // null: session not open in the app
api.sessionPlanUsage(sessionId: string): Promise<UsageWindow[]>                 // reads usage() through a live session, keeps it app-wide (see Routing); rejects when unavailable
api.modelsList()                                                                  // unchanged
{ kind: "local_command_output", content /* Markdown */, uuid }
{ kind: "commands_changed", commands: SlashCommand[] }
```

Use: `/` at position 0 opens a menu over `commands` (name, `argument_hint`, description; `builtin: false` = skill or
plugin command). Before a session exists pass `{ cwd }` (first call per folder starts a short-lived process: 1–2 s,
then cached). Sending `/context`, `/cost`, `/compact …` is a normal `sessionSend`; what it prints arrives as
`local_command_output`: draw it as an assistant-style row. Its `turn_result` has `local_command` set.

### 5. Tool results

```ts
type ToolDetail =
  | { kind: "file_change", file_path, created, hunks: DiffHunk[], old_string, new_string, content }
  | { kind: "todos", todos: TodoItem[] } | { kind: "task_change", id, content, status }
  | { kind: "command", stdout, stderr, interrupted, background_task_id } | { kind: "other", raw }
api.sessionChecklist(sessionId: string): Promise<TodoItem[]>    // { id, content, status: "pending" | "in_progress" | "completed", active_form }
```

Use: a `tool_result` block with `detail.kind === "file_change"` renders `hunks` as a diff (`lines` start with " ", "-",
"+"; `created` → show `content`). The pinned checklist is `sessionChecklist`, refetched when a message with a
TodoWrite / TaskCreate / TaskUpdate call or result arrives.

### 6. Subagents and background tasks

```ts
{ kind: "task_started", task_id, tool_use_id, description, subagent_type, task_type, is_backgrounded, prompt }
{ kind: "task_progress", task_id, tool_use_id, description, usage: { total_tokens, tool_uses, duration_ms }, last_tool_name, summary }
{ kind: "task_updated", task_id, patch: { status, error, is_backgrounded, ... } }
{ kind: "task_notification", task_id, tool_use_id, status: "completed" | "failed" | "stopped", summary, output_file, usage }
{ kind: "background_tasks_changed", tasks: BackgroundTask[] }
{ kind: "tool_running", call: { tool_use_id, tool, input, started_at_ms } | null }   // the main thread's oldest foreground call, once it has run 5 s
{ kind: "subagent_message", parent_tool_use_id, agent_id, subagent_type, message: Message }
api.sessionStopTask(sessionId: string, taskId: string): Promise<boolean>
api.sessionBackgroundTask(sessionId: string, toolUseId?: string): Promise<boolean>
```

Use: join on `tool_use_id` to the Agent / Bash tool row: "description · 7 tools · 31k · 1m20s" plus `summary`.
`subagent_message`s nest under the Agent row with the same `parent_tool_use_id`. A "Running" list is every
`task_started` without a `task_notification` (or `sessionLiveState().tasks` on open), each with Stop.
An interrupt no longer kills background tasks; they are stopped one by one.
`tool_running` comes from the sidecar's `ToolClock` (`measure.ts`; not a subagent's call, not one sent to the background)
and is kept on the session row as `Session.running_call` (`{ tool_use_id, tool, summary, started_at }`, cleared when the call
returns, the turn ends or the session stops): Home's Running row and the sidebar line say "Bash · 12m · gh run watch…"
(`runningCallLine`, ticking).

### 7. Composer

```ts
api.sessionSend(sessionId: string, text: string, attachments?: Attachment[]): Promise<SendOutcome>   // Attachment { media_type, data /* base64 */, name? }; SendOutcome { queued, queue_id, uuid }
StartSessionRequest.attachments?: Attachment[]
api.sessionQueue(sessionId): Promise<QueuedMessage[]>          // { id, text, attachments, queued_at }
api.sessionQueueRemove(sessionId, queueId): Promise<boolean>
api.sessionQueueSendNow(sessionId, queueId): Promise<string | null>
{ kind: "queue_changed", items: QueuedMessage[], held }  { kind: "queue_delivered", id, uuid, text }
api.fileSuggest(cwd: string, query: string, limit?: number): Promise<FileSuggestion[]>    // { path, is_dir }
api.promptHistory(cwd: string, query?: string, limit?: number): Promise<PromptEntry[]>    // { text, session_id, created_at }
```

Use: images (png, jpeg, gif, webp) and PDFs only. `queued: true` → show the message as a dimmed row above the
composer from `queue_changed` (Remove, Send now); it becomes a normal message at `queue_delivered`. `held: true`
after an interrupt: the queue waits until the next turn ends or "Send now". Editing a queued message = remove + put
the text back. `@` opens `fileSuggest(session.cwd, textAfterAt)`; insert `@path` (Claude Code expands it). Up on an
empty box walks `promptHistory(session.cwd)` (prompts sent from the app only).

### 8. Compact

```ts
api.sessionCompact(sessionId: string, instructions?: string): Promise<SendOutcome>
```

Use: a menu item with an optional focus line. Progress is `status` "compacting", then `compact_result`
("failed" + `compact_error` is an alert row), and the existing `compacted` inspect event with the token counts.

### 9. Rewind

```ts
api.sessionCheckpoints(sessionId: string): Promise<Checkpoint[]>     // { message_id, prompt, timestamp, files, resume_at }
api.sessionRewindPreview(sessionId: string, messageId: string): Promise<RewindPreview>   // { can_rewind, error, files_changed, insertions, deletions }
api.sessionRewind(sessionId: string, messageId: string, options: { files: boolean; conversation: boolean }): Promise<RewindOutcome>   // { files, conversation, prompt }
api.sessionFork(sessionId: string, upToMessageId?: string): Promise<Session>   // "branch from here"
```

Use: `message_id` is the `Message.id` of a user prompt. Hover a prompt → preview ("3 files, +40 −12") → Restore code /
Restore conversation / Both. Offer "files" only when `checkpoint.files`, "conversation" only when `resume_at` is not
null (the first prompt cannot be rewound past). After a conversation rewind **unsubscribe and call `transcriptFollow`
again** (the stream cannot take messages back), and put `outcome.prompt` in the composer. Same session, same id.

### Not possible through the SDK (not faked)

- Thinking that the model does not summarize, and live tool input (`input_json_delta` is not forwarded).
- Taking back a message Claude Code already has (`queue_delivered` is final); mid-turn steering beyond "Send now".
- `/btw`, "summarize from here", listing permission rules or hooks from the live session, MCP sign-in, `/login`.
- File suggestions and prompt history come from the app, not the SDK; history has no terminal prompts.
- Rewinding files to a prompt sent before checkpointing was on (`files: false`), or the conversation past its first prompt.
- A todo/task list only exists when the session has those tools; the test account's sessions had none.

## Reviews, wiki

Recording (verify runs with step screenshots) was removed by the owner's call; migration `ops_rrw` 3 drops its tables.

Wired: the project Wiki tab (`views/project/Wiki.tsx`), the Pull request panel (analysis, findings, review, dismiss,
post, send to the agent; `views/session/panel/PullRequest.tsx`). Rust: `crates/ops/src/{reviews,wiki}/` (services, stores, types),
`crates/ops/src/headless.rs` (the read-only budgeted model call they share), `src-tauri/src/rrw.rs` (commands).
TypeScript: `src/rrw/types.ts` (types, re-exported from `src/api.ts`), `src/rrw/api.ts` (`RrwBackend`, merged into
`Backend`, so everything below is `api.<name>`), `src/rrw/mock.ts`. Tables live in their own migration namespace
(`ops_rrw`, `crates/ops/migrations/rrw/`). The same services are on the CLI: `cockpit review|wiki …`.

Rules that hold everywhere here:

- Every model call is headless `claude -p`, read-only (`--permission-mode dontAsk`, only Read/Grep/Glob allowed, write tools
  disallowed), has a `--max-budget-usd`, and saves no transcript (`--no-session-persistence`).
- Nothing writes to GitHub except `reviewPost`. No automation, background job or other command calls it.
- Costs are what `claude` reports (`total_cost_usd`) and are stored per review and wiki.

### Reviews and PR analysis

A review is one two-pass run over a pull request (`repo` + `pr_number`, diff through `gh`) or a local branch (a folder,
diff against its base, uncommitted work included). Pass 1 lists candidate findings; pass 2, a fresh session, confirms or
drops each. All candidates are stored: `validated: true` means pass 2 confirmed it, `validation_note` says why either way
(show unconfirmed ones dimmed or behind a filter). Findings belong to a target (`target_key`), so they carry over between
reviews of the same pull request or branch.

Incremental by sha: a later review of the same target examines only `last reviewed head..current head` (GitHub compare API
for a pull request, `git diff` for a folder) and is told what was already raised. Same head again: no model call, summary
"Nothing new since the last review". `full: true` reviews everything again.

| `api.` | Signature | Notes |
| --- | --- | --- |
| `reviewRun` | `(request: ReviewRequest) => Promise<Review>` | Blocks for minutes. A model/`gh` failure resolves with `status: "failed"` and `error`; only a request that names nothing reviewable rejects. While it runs the row is `running` in `reviewsList`. Defaults: both passes `sonnet`, $2.00 for the two together. |
| `reviewsList` | `(filter?: ReviewFilter) => Promise<Review[]>` | Newest first; filter by `work_item_id`, `session_id`, `repo`, `pr_number`, `limit` (50). |
| `reviewFindings` | `(reviewId: string, wholeTarget?: boolean) => Promise<Finding[]>` | `wholeTarget`: every finding ever raised on that pull request or branch. |
| `reviewDismiss` / `reviewReopen` | `(findingIds: string[]) => Promise<Finding[]>` | Rejects for a `posted` finding. |
| `reviewSendToAgent` | `(findingIds: string[], sessionId?: string) => Promise<AddressRequest>` | Sends one message (the findings with file, lines, explanation, suggested fix) into the review's `session_id`, or `sessionId`; then state `sent_to_agent`. Rejects when no session is known or the send fails (state unchanged). |
| `reviewPost` | `(findingIds: string[]) => Promise<PostOutcome>` | The only GitHub write: one pull request review of kind COMMENT on the last reviewed commit, one line comment per finding (`start_line`..`line`, side RIGHT), body ends with the agent marker. If GitHub refuses the line comments (a line outside the diff), the findings go into the review body and `inline` is false. Then state `posted` with `posted_url`. Rejects for a local-branch review and for findings already posted. |
| `prDetails` | `(repo: string, number: number, analyze?: boolean) => Promise<PrDetails>` | `gh pr view`: title, state, draft, author, `base_ref` ← `head_ref`, head sha, files with +/−, totals, checks (check runs and commit statuses in one shape). `analysis` (summary, risk + reason, what to check) is cached per head sha; `analyze: true` generates a missing one (one `haiku` call over the diff, $0.40 cap, about a cent). Call without `analyze` first to paint, then with it. Refuses an item tracked as an issue (`<repo>#<n> is an issue, not a pull request`) without calling `gh`; issues open in the issue view (`views/project/Issue.tsx`). A failed `gh` call reads as what to do (`GhFailure`: not signed in → `gh auth login`; not found or no access; an issue; rate limited), classified from gh's exit status 4 and GitHub's HTTP status / rate-limit headers for that number, and is logged to `errors` with gh's own words. |
| `prDiff` | `(repo: string, number: number) => Promise<FileChange[]>` | `gh pr diff` split into files with hunks (`cockpit_core::patch`, the parser the Changes tab uses) for the PR view's Files tab. Refuses a tracked issue like `prDetails`; failures are classified and logged the same way. "Viewed" on a file is the UI's own mark in localStorage, per head commit. |
| `prReview` | `(repo, number, event: ReviewEvent, body) => Promise<void>` | `ReviewService::submit_review` → `gh pr review --comment / --approve / --request-changes`, body on stdin (`--body-file -`). Writes to GitHub: the Conversation tab's review box calls it only after a confirm naming `repo #n`, then reads the PR again and runs `githubSync`. A comment or request for changes needs a body. |
| `prRerunFailed` | `(repo, number) => Promise<number>` | `ReviewService::rerun_failed_checks`: `gh pr view` for the head sha, `gh run list --commit <sha> --json databaseId,status,conclusion`, then `gh run rerun <id> --failed` for each completed run concluded `failure` / `timed_out` / `startup_failure`; resolves with how many. Rejects when there is none (a failing status from another CI). Behind a confirm on the Checks tab. |
| `prMerge` | `(repo, number, method: MergeMethod, auto, headSha) => Promise<void>` | `ReviewService::merge` → `gh pr merge --squash/--merge/--rebase --match-head-commit <sha> [--auto]`. The merge box (`PrMergeBox.tsx`) offers it from the synced `mergeable` / `merge_state` / `is_draft` on the work item (GraphQL, with the review state), method remembered per repo, behind a confirm. |
| `prChange` | `(repo, number, change: PrChange) => Promise<void>` | `ReviewService::change` → `gh pr update-branch / ready / close / reopen`, behind a confirm. Conflicts are not resolved here: "Resolve with agent" is the `resolve_conflicts` work intent. |
| `onReviewFinished` | `(cb: (review: Review) => void) => Unsubscribe` | Event `cockpit://review-finished`. |

### Wiki

One wiki per project (work item), `work_item_id` everywhere. It is written from everything the project holds:

- its repos and folders (resources of kind `repo` and `folder`; with none attached, the project's worktrees), each with a
  label (the folder's name) that page sources use: `<label>/<path>`, folders ending in `/`;
- its notes and artifacts (`note:<slug>`, the file's name), wiki pages themselves excluded;
- its sessions' titles and summaries (`sessions`) and its pull requests (`prs`).

So a project with no repo (school work, Q&A) still gets a wiki from its notes and sessions. Pages: overview, architecture
across the repositories, one page per repository and per key module under architecture, how to run and test, data model,
glossary, and `current-work` (open pull requests and sessions) when there are any; Markdown with ```` ```mermaid ```` blocks
and `[[slug]]` links. At most 30 pages per project.

Pages are project artifacts. Each written page is an artifact of kind `wiki` (`ArtifactKind` gained `"wiki"`), stored at
`<home>/projects/<id>/artifacts/wiki/<slug>.md`: it is in `artifactsList({ work_item_id })`, opens with
`artifactRead(page.artifact_id)`, and keeps its id across rewrites. A list of the user's own notes should filter
`kind !== "wiki"`.

- Generate: one planning call, then one call per page, three at a time, all `haiku` by default; $3.00 per run by default.
  The model runs in a scratch folder holding the notes and a `current-work.md`, with the repos readable (`--add-dir`).
- Staleness is per source. A page records the version of each source it was written from (`source_state`): the repo's
  commit, the note's `updated_at`, a fingerprint of session titles and summaries or of pull request states. A page is
  stale when a file it names changed between its commit and the repo's HEAD (`git diff --name-only`), when its note
  changed, when the fingerprint changed, or when a source it names is gone. `WikiState.sources` lists the sources as they
  are now, with `covered: false` for one no page is written from.
- Refresh (the same call on an existing wiki): only stale pages are rewritten; with none stale and every source covered
  no model is called. A source added to the project (a repo moved in, a new note) or taken out of it makes the refresh
  plan again, keeping the slugs that still fit: unchanged pages are kept, pages whose sources are gone are removed with
  their artifacts (`report.removed`). A page that failed (budget, model error) stays stale (`report.failed`).
  `full: true` plans from scratch and rewrites everything.
- Deleting a project deletes its wiki (rows cascade; page artifacts and files go with the project's artifacts).
  `wikiDelete` removes just the wiki.
- Sessions read the wiki through the MCP tool `wiki_search { query, page? }` on the cockpit server (matching pages with
  the matching passage; `page: <slug>` returns one page in full). It is scoped to the session's project: it runs
  `cockpit wiki search|page --session <id>` in the session's folder, and the CLI takes the session's project, else the
  project whose folder, repo or worktree that folder is in. CLI: `cockpit wiki generate|status|tree|page|search|ask|delete`
  with `--item <project>`, `--session <id>` or `--dir <folder>`.

| `api.` | Signature | Notes |
| --- | --- | --- |
| `wikiGenerate` | `(request: WikiRequest) => Promise<WikiReport>` | `request.work_item_id`. Generate or refresh; resolves when done (first run: minutes). Rejects when that project's wiki is already being generated, or the project has nothing to write from. `written`, `kept`, `removed`, `failed`. |
| `wikiStatus` | `(projectId: string) => Promise<WikiState>` | `status` (`empty` before the first run), `synced_at`, `stale`, `stale_pages`, `sources`, `page_count`, `cost_usd`, `error`. |
| `wikiList` | `() => Promise<WikiState[]>` | Every project with a wiki. |
| `wikiTree` | `(projectId: string) => Promise<WikiNode[]>` | Nested by `parent_slug`, in plan order; no bodies; each node has `artifact_id`. |
| `wikiPage` | `(projectId: string, slug: string) => Promise<WikiPage>` | Body, `sources`, `source_state`, `artifact_id`, `stale`. |
| `wikiSearch` | `(projectId: string, query: string, limit?: number) => Promise<WikiHit[]>` | Word matching over stored pages; no model. |
| `wikiAsk` | `(projectId: string, question: string) => Promise<WikiAnswer>` | One `haiku` call ($0.40 cap) over the best-matching pages, free to read the code and notes; `citations` are wiki pages (`page`, `title`) or sources (`file`: `<label>/<path>` or `note:<slug>`). |
| `wikiDelete` | `(projectId: string) => Promise<void>` | Removes the wiki: pages, their artifacts and files. |
| `onWikiProgress` | `(cb: (p: WikiProgress) => void) => Unsubscribe` | Event `cockpit://wiki-progress` (`work_item_id`): "Planning", "Writing 3/12", "Wrote 12 of 12 pages", "Wiki up to date". |

### Mock (`src/rrw/mock.ts`)

- Reviews: two reviews of `acme/ledger-api#431` (`wi-431`, session `ses-keyset`; the second incremental) and one clean
  local-branch review for `wi-88`. Four findings covering every state and both `validated` values. `reviewRun` takes
  1.8 s: incremental says "Nothing new since the last review", `full: true` adds one finding. `reviewPost` returns a fake
  review URL. `prDetails` has a cached analysis for #431; other numbers get one after `analyze: true` (1.2 s).
- Wiki: eight pages for project `wi-431` (repo `ledger-api`, one note, sessions, pull requests as sources), with Mermaid
  flowchart, sequence, state and ER diagrams and a `current-work` page; `invoices-module` is stale, and `wikiGenerate`
  rewrites it (0.7 s per page). Other projects are `empty`. Page `artifact_id`s are `wiki-<slug>`; the main mock's
  artifact list does not hold them.

### Verified, and not

Real runs (temp `COCKPIT_HOME`): a project wiki over two throwaway repos and a note (three pages, the overview and architecture pages spanning both
repos), a second run that called no model, a refresh after a commit in one repo that rewrote exactly the two pages naming
the changed file and kept the third, and a two-page wiki of a project with two notes and no repo, with search; a two-pass review of a branch with three planted bugs
and an incremental re-review; `prDetails` with analysis on a public pull request. Not verified: `reviewPost` against real
GitHub (a fake `gh` only); a pull request review end to end against real GitHub (fake `gh` only); every Tauri command inside the running app (they compile; the services under them are tested); `wikiAsk` on a real
project (tested with a fake model only).

## Profiles, connectors, children

Wired: More → Agents (`views/agents/`), the composer's agent and connector chips (`views/home/Start.tsx`), the session
breadcrumb's connectors and agent tag (`views/SessionView.tsx`), Settings → Connectors (`views/settings/Connectors.tsx`) and
the project Overview's Connectors section (`views/project/Dashboard.tsx`). Every connector switch below Settings is one
component, `ConnectorPicker` (`views/settings/ConnectorPicker.tsx`, rows in `lib/connectorPicker.ts`): see "Connector controls". Types, the contract (`AgentsBackend`, merged into `Backend`) and the
real calls are in `src/agentsApi.ts`; the mock is `src/mock/agents.ts`; Rust is `src-tauri/src/{profiles,connectors,children}.rs`
over `crates/agents/src/{profiles,connectors,children}`. All types are re-exported from `api.ts`.
No new event: every change lands in the database, so `onChange` (`cockpit://db-changed`) is the refresh signal. Connector
changes are the exception (the Claude CLI owns that state): refetch `connectorsList` after add or remove.

### Agent profiles (`profiles.rs`)

A profile is a row in the app database (`agent_profiles`). Nothing is written under `~/.claude`; a profile reaches Claude
Code only as Agent SDK options of the session it starts.

```ts
profilesList(): Promise<ProfileEntry[]>                    // profiles_list: user order; each with last_session + session_count
profileGet(id: string): Promise<Profile>                   // profile_get
profileCreate(input: ProfileInput): Promise<Profile>       // profile_create: appended last; rejects a blank name
profileUpdate(id: string, input: ProfileInput): Promise<Profile>   // profile_update: replaces every editable field
profileDuplicate(id: string): Promise<Profile>             // profile_duplicate: "<name> copy", right after the original, builtin_key null
profileDelete(id: string): Promise<void>                   // profile_delete: its sessions stay and keep its name
profilesReorder(ids: string[]): Promise<Profile[]>         // profiles_reorder: named ids first in this order, the rest after
profilesRestoreDefaults(): Promise<Profile[]>              // profiles_restore_defaults: adds back deleted starters only
sessionProfile(sessionId: string): Promise<SessionProfile | null>  // session_profile: what the session was given, frozen at start
sessionStart(request: StartSessionRequest): Promise<Session>       // changed: request.profile_id?: string | null
```

- `ProfileInput`: `name`, `avatar: { emoji, color }` (colour is a seed string, no images), `description`, `prompt_append`,
  `harness`, `model | null`, `effort | null`, `thinking: "adaptive" | "off" | null`, `permission_mode | null`,
  `allowed_tools: string[]`, `disallowed_tools: string[]`, `mcp_servers: string[] | null`, `skills: string[]`,
  `folder: "project" | "worktree" | "scratch" | "ask"`. `Profile` adds `id`, `builtin_key`, `position`, timestamps.
- Starters, seeded once per database and free to edit or delete: General (no changes), Reviewer (effort high; `Edit`, `Write`,
  `NotebookEdit` removed), Explainer (same tools removed; prefers the `explain` skill), Quick (`haiku`, thinking off).
- How a profile is applied (option names checked against `sdk.d.ts` 0.3.337): `prompt_append` plus a "skills to prefer" line →
  `systemPrompt: { type: "preset", preset: "claude_code", append }`; `model` → `model`; `effort` → `effort`;
  `thinking: "off"` → `thinking: { type: "disabled" }`; `permission_mode` → `permissionMode`; `allowed_tools` →
  `allowedTools` (run without asking); `disallowed_tools` → `disallowedTools` (removed). `mcp_servers: [...]` means "only
  these": every other server name the last `connectorsList` saw is added to `disallowedTools` as `mcp__<name>`; the
  cockpit's own server is never removed. `null` leaves every configured server on.
- `request.model` and `request.permission_mode`, when not null, win over the profile's. `request.harness` is used as sent:
  prefill it from the profile. `folder` is a hint the new-session UI resolves into `cwd` / `workspace_id`; the backend does
  not act on it.
- The session records its profile (`session_profiles`, with the applied options). Editing or deleting the profile later
  changes nothing for it, and a reopened session gets the same appended prompt, tools and thinking back.
- `ProfileEntry.last_session`: `{ session_id, state, title, line, updated_at }` of the newest unarchived session started
  from it. `line` is that session's last agent message (`sessions.summary`, filled when `sessionPrompts` runs), null until read.
- OpenCode profiles: only `model` applies as an option; `prompt_append` is put in front of the first prompt. Not run for real.
- Mock: the four starters in memory with full CRUD, duplicate, reorder and restore; `sessionStart` with `profile_id`
  records it, so `profilesList().last_session` and `sessionProfile` answer.

### Connectors (`connectors.rs`)

MCP servers are whatever the Claude CLI says they are. Listing runs `claude mcp list` (and `claude mcp get <name>` per
server for the scope); adding and removing run `claude mcp add` / `claude mcp remove` and only when their command is
called. The app never reads or writes `~/.claude.json`, `~/.claude/*` or `.mcp.json` itself. GitHub is `gh auth status`.

```ts
connectorsList(cwd?: string | null, scopes?: boolean): Promise<ConnectorList>   // connectors_list; scopes default true
connectorsCached(): Promise<ConnectorList | null>                               // connectors_cached: last cwd=null list, a file read
connectorPause(name: string, paused: boolean): Promise<ConnectorPolicy>         // connector_pause (connectorControlsApi.ts)
connectorGet(name: string, cwd?: string | null): Promise<ConnectorDetail>       // connector_get
connectorsCatalog(cwd?: string | null): Promise<CatalogEntry[]>                 // connectors_catalog
connectorAdd(request: AddConnector, cwd?: string | null): Promise<ConnectorChange>          // connector_add
connectorAddKnown(id: string, scope?: ConnectorScope | null, cwd?: string | null): Promise<ConnectorChange>  // connector_add_known
connectorRemove(name: string, scope?: ConnectorScope | null, cwd?: string | null): Promise<ConnectorChange>  // connector_remove
connectorGithub(): Promise<GithubConnector>                                     // connector_github
connectorSignIn(name: string, cwd?: string | null): Promise<ConnectorSignIn>   // connector_sign_in
connectorSignInStatus(name: string): Promise<ConnectorSignIn | null>           // connector_sign_in_status
```

- `cwd` is the project folder the CLI runs in (`~` is expanded). Project and local servers only show from their project;
  `null` runs in the cockpit home and shows the user's own.
- `ConnectorList`: `{ connectors, github, catalog, cwd, checked_at }`. `catalog` is the `CatalogEntry[]` list (with
  `installed`) worked out from the same CLI run, so the Connectors page needs no second `claude mcp list`.
- **Cache.** Every `connectorsList(null)` also writes `~/.cockpit/connectors.json` (`$COCKPIT_HOME`); `connectorsCached()`
  reads it back (null before the first list or when it no longer parses). The page draws from the window cache, else
  this file, at once, and runs the real list behind it. It is a file, not the database, on purpose (see below).
- **Why the page stayed empty (fixed).** The page loaded through `useQuery`, which restarts its call on every database
  change and drops the one in flight. `claude mcp list` takes 7 to 30 s with ~30 servers (and `scopes: true` added one
  `claude mcp get` per server), and the list itself rewrote every `connector_names` row, which woke the watcher and
  restarted it again. Now: the page asks `scopes: false`, one call is in flight at a time and a result is reused for
  5 minutes (`views/settings/Connectors.tsx`), and `remember` writes only new or changed rows. Parsing was not the bug:
  a captured real output is a test (`real_cli_output_gives_every_server`).
- **Pause.** `connectorPause(name, true)` adds the name to the global connector policy's `off` (app database only; the
  CLI's state is untouched, spike B0). New sessions get it in `deniedMcpServers`; reopened sessions read the paused list
  at reopen (`reopen_params` = what the session itself left out + what is paused now), so Resume reaches them too.
  Running sessions keep the server until they hibernate or restart. The page reads the paused list with
  `connectorPolicyGet({ kind: "global" }).off` and shows the cost from `connectorsMemory()` in the row's ⋯ menu.
  `cockpit` cannot be paused. Any connector can be paused, local or remote (a claude.ai one too). Narrower levels are
  switched with `ConnectorPicker` (below). `Connector`: `name`, `target` (command or URL; URL query
  values, bearer tokens and secret-named values are masked), `transport`, `health` (`connected | needs_auth | failed |
  pending | not_checked | disabled | unknown`), `status_text` (the CLI's own words), `scope` (`local | project | user |
  other`, null when unknown), `scope_text`, `catalog_id`, `superseded_by` (a server the user added while the claude.ai
  connector of the same catalogue entry is listed too: that one's name; a failing one says so on its row and in its
  attention item). `pending` is a `.mcp.json` server not yet approved; `not_checked`
  is the CLI declining to start servers in a folder the user has not trusted. `other` is a claude.ai connector, a plugin's or
  a managed server: it cannot be added or removed here.
- The list takes seconds (the CLI health-checks every server; 5 s for four servers here). Show a loading state; do not poll.
- `AddConnector`: `{ name, transport, target, args?, env?, headers?, scope? }`. Scope defaults to **project** (the project's
  `.mcp.json`); `user` (everywhere) must be asked for. Project and local scope reject without `cwd`. Every rejection is the
  CLI's own message (for example `MCP server x already exists in project config`).
- `ConnectorChange`: `{ name, scope, command, message }`: the command that ran (secrets masked) and what the CLI printed.
- `CatalogEntry`: `id`, `name`, `kind: "mcp" | "cli"`, `description`, `unlocks: string[]`, `transport`, `target`, `args`,
  `add_command` (for display), `needs`, `docs_url`, `verified`, `claude_ai_name`, `installed`, `installed_as`.
  `claude_ai_name` is the exact name `claude mcp list` gives the service's claude.ai connector (Linear, Slack, Notion);
  a listed server of that name is the entry (`catalog_id`), so the entry is `installed` (`installed_as` that name) and is
  not suggested again. No name matching beyond that equality. Entries: GitHub (`cli`: no MCP
  server, `gh auth login`), Linear, Slack, Sentry, Playwright, Context7, Figma, Notion. `verified: false` (Linear, Slack,
  Figma) means the URL is from the vendor's documentation and was not checked from this machine.
- `GithubConnector`: `{ installed, authenticated, account, host, scopes, accounts, message }`. Tokens are never read.
- **Sign-in.** `connectorSignIn(name)` starts `claude mcp login <name>` (`ConnectorService::login`) as a background job
  (`connectors::signin::SignInService`, kept in memory per connector) with its own 5-minute limit (`SIGN_IN_TIMEOUT`), not
  the 90 s of the other CLI calls: the CLI opens the browser and returns when the user is done. It answers at once with
  `ConnectorSignIn { name, state, message, started_at, finished_at, reconnected, reconnect_failed }`, `state` =
  `running | signed_in | failed | timed_out` (a timeout is the typed `CliTimedOut`, not text); a second start while one
  runs rejects. Once signed in, every live Claude Code session whose `mcp_status` shows the server `needs-auth` or
  `failed` reconnects it (`mcp_reconnect`, as `session_connector_reconnect`), and the list is read again so the cache and
  the attention item catch up. The app polls `connectorSignInStatus` (`lib/connectorSignIn.ts`, every second). Settings →
  Connectors' Sign in, the picker's Sign in and the attention item's remedy all run it, claude.ai connectors included
  (the CLI signs those in too). `ConnectorDetail.login_command` and `claude mcp logout <name>` stay commands to copy.
- **Known limits (no typed source).** Health on this page is read from the words of `claude mcp list` (`health_of`):
  neither `list` nor `get` has JSON output (Claude Code 2.1.332), and the SDK's typed `McpServerStatus.status` exists
  only inside a running session (the session picker uses it). There is no typed signal for a server that cannot register
  an OAuth client itself (no dynamic client registration; `McpServerStatus` has only an `error` string), so "add with a
  client ID" (`claude mcp add --client-id`) is not offered.
- **Linear reads** (`cockpit_ops::project_sources::linear`: Home's Linear candidates, a pasted Linear source's title, a
  project's Generate, chat tickets) go through the Linear connector. Before a run they check the cached list
  (`CachedLinear` in `src-tauri/src/connectors.rs`, the best server of catalogue entry `linear`): needs sign-in, failing
  or missing skips the run with an `Actionable` error (`sign_in_connector` / `open_connectors`). The run's answer has a
  typed `available`; when it is false the read fails the same way, and nothing is cached (no "not found" marker, no empty
  list). The background ticket pass records such a failure once as a `problem` and stops.
- Mock: claude.ai Linear, Gmail, Slack, Notion (needs sign-in), a failing local `slack` superseded by claude.ai Slack,
  Context7, Playwright (paused), a failing custom server and a signed-in GitHub in memory; a sign-in runs 2 s, then the
  connector is connected; add and remove change the list and answer with the command string;
  a duplicate name, a bad name and a missing folder reject with the real messages. The list waits 1.5 s.

### Connector controls (`connector_controls.rs`)

Contract and calls: `src/connectorControlsApi.ts`; mock `src/mock/connectorControls.ts`; Rust over
`crates/agents/src/connectors/{policy,live,usage,memory,preflight}`. Levels, most specific first: session, agent (its
`mcp_servers` "only these" list, plus a profile policy), project, everywhere (the pause). A connector reaches a session
only if no level switches it off; off means not started (`deniedMcpServers`).

- `ConnectorPicker(target)`, one component for every level. `target`: `global` (pause), `project` (`connectorPolicySet`
  on `{ kind: "project" }`), `profile` (the agent editor's draft `mcp_servers`, saved with the profile; null = every
  connector), `draft` (the composer's `connectors_off`, sent with `sessionStart`), `session` (`sessionConnectorSet`, live
  when the session is open here, else at its reopen; Reconnect is `sessionConnectorReconnect`, offered only for
  `failed`). A connector that needs sign-in has Sign in at every level instead (`connectorSignIn`, see Connectors). Non-session rows come from
  one `connectorsResolve` asked with that level's ids only, so a row switched off by a broader level shows why and has no
  switch. Each row shows its cost and, outside a session, `connectorUsage` (calls in 30 days).
- Mounted: the composer's "Connectors" chip (`views/home/Start.tsx`, a dialog), a Claude Code session header's connector
  chip (`SessionConnectorsChip`: marks of what it has, used first; when one failed or needs sign-in, that in words), the
  project Overview's Connectors section (reads `connectorPolicyGet` for its line; the dialog resolves), the agent editor's
  Connectors section (`views/agents/index.tsx`, opened on demand: resolving runs `claude mcp list`). Settings →
  Connectors keeps its own rows (pause in each row's ⋯ menu, usage in Show details).
- Preflight: the composer runs `connectorsPreflight(profile.mcp_servers, folder)` for the chosen agent and shows each
  connector that is not ready as a chip; clicking copies the fixing command (`claude mcp login …`, `gh auth login`).
- A connector that cannot connect is one attention item per connector (`ConnectorHealthSource`, from the last
  `connectors_list`), with a "Turn off <name>" remedy (`pause_connector`); not one per session it failed in. The session
  header shows the same failure live from `sessionConnectors`, in the warning tone, with "Turn off" first.
- Connector triggers: an installed automation whose trigger is `connector` shows whether its connector is ready
  (`triggerSources`) and "Check now" (`triggerCheck(name, 0, true)`: one model run that lists and starts nothing) in
  `views/WorkflowsView.tsx`. There is no trigger builder: automations are files (or `automationPropose`).
- Not used by the UI: `connectorUsers` and per-tool switches (`tools_off`).

### Automation files: schedule, preflight, action (`cockpit_ops::workflows::types`)

No new commands; the page shows them from `Workflow` (`automationsList`).
- `schedule:` an RFC 5545 rule (`"FREQ=WEEKLY;INTERVAL=2;BYDAY=MO;BYHOUR=9"`, or `{ rrule, start }`), apart from
  `trigger:`: alone (the trigger defaults to `manual`) or next to a `github` trigger. Parsed into `Recurrence`
  (`scheduler/types.rs`); `SchedulerService::tick` runs its clock (`Clock::Rule`) beside the GitHub part. `every` / `at`
  triggers are unchanged and still their own clock; no file on disk changes.
- `preflight:` a shell command (in the run's folder) or `{ check: clone | worktree }`. A failure is a `skipped` run and
  event (`EventReason::Preflight`): no session, not counted toward the pause, a connector item stays new.
- `action:` `new_session` (default), `project_session` (the user's live session on the event's project) or
  `{ session: <id> }`: the prompt goes to that session through the host's `SessionMessenger`, as the item_worktree
  hand-off does. The run links no session of its own; its event links the one reached.
- Run failures carry `FailureKind` (`workflow_runs.failure`): only `step` counts toward the auto-pause; `rate_limit`,
  `budget`, `missing_clone`, `workspace` (raised as `EnvironmentError` where the place is prepared) do not. A run row
  shows "…, not counted toward pausing".

### Child sessions (`children.rs`)

A session can start children: each is an ordinary session in its own git worktree of the parent's repository (ops'
`WorkspaceService`, under `<home>/worktrees/<repo>/child-…`), on a new branch `child/<task words>-<id>` cut from the
parent's current branch, with `sessions.parent_session_id` set and the parent's project. The parent's uncommitted changes
are not in the child's worktree.

```ts
childSpawn(request: NewChild): Promise<ChildSession>                  // child_spawn: starts now, no decision card
childrenList(parentSessionId: string): Promise<ChildSession[]>        // children_list: oldest first
sessionLinks(): Promise<SessionLink[]>                                // session_links: the nesting, to join with sessionsList
childrenStop(parentSessionId: string): Promise<string[]>              // children_stop: interrupts children at work
childRemoveWorktree(childId: string, force?: boolean): Promise<ChildSession>   // child_remove_worktree
childrenSettings(): Promise<ChildSettings>                            // children_settings
childrenSetSettings(settings: ChildSettings): Promise<ChildSettings>  // children_set_settings
```

- `NewChild`: `{ parent_session_id, task, profile? }` (`profile` is a profile id or name; without one the child uses the
  parent's harness and no preset).
- `ChildSession`: `id`, `parent_session_id`, `session_id | null`, `task`, `profile_id`, `profile_name`, `state`
  (`awaiting_approval | queued | starting | started | denied | failed`), `workspace_id`, `worktree_path`, `branch`, `error`,
  `worktree_removed`, `session_state` (the child session's own `SessionState`), `title`, `result` (the child's last message,
  from `sessions.summary`), `archived`, timestamps. A child is finished when `state` is `started` and `session_state` is
  `idle`, `done` or `failed`.
- The cap: `ChildSettings.max_children` (default 3, 1 to 8) children of one parent may be waiting to start or at work
  (`working` or `waiting`) at once. One more rejects with: `this session already has 3 child sessions running or waiting to
  start, and the limit is 3. Wait for one to finish (list_child_sessions shows them), or raise "Child sessions at once" in
  Agent Cockpit's Settings → New sessions.` That row (with "Child sessions run as" and "Ask before starting one") is
  `childrenSettings` / `childrenSetSettings` in `views/SettingsView.tsx`. A child whose turn ended frees its slot. Nothing queues past the cap.
- `SessionLink`: `{ session_id, parent_session_id, kind: "child" | "fork" | null, child_ids, profile_id, profile_name }`,
  for every session that has a parent, children or a profile. `sessionsList` is unchanged: join by `session_id` to indent
  children under their parent and to show each session's agent. A fork (`sessionFork`) is `kind: "fork"`.
- The agent's side: the cockpit MCP server has `spawn_session(prompt, profile?)` and `list_child_sessions()` (whose
  description tells the agent it is woken by its children's news, so not to poll it). With
  `ChildSettings.require_approval` (default true) `spawn_session` first files a decision card (`kind: "decision"`, payload
  `{ tool: "spawn_session", question, options: ["Start it", "Don't start it"], context: <the task>, profile }`, answered
  like any decision with `{"choice": "Start it"}`); the child shows as `awaiting_approval`, then `queued`. The app starts
  queued children within about 2 s (a loop in `children.rs`), and the tool answers with the child's session id, branch and
  worktree. The cap is checked before the user is asked. Denied or dismissed: `denied`, nothing starts.
- News to the parent (`AgentService::follow_up`, `tell`): a child that finishes its turn or stops adds a `child` next-turn
  note on the parent naming the outcome and the pull requests the child (and its children) acted on (`session_pr_links`,
  its transcript read first). A resting parent is woken with a turn ("News about your child sessions (see the note)."),
  as the check watch does; a working one gets it queued. A child that could not be started (`run::start_or_fail`, and
  abandoned starts) is marked failed, recorded as an `errors` row (origin `children.start`) with the parent as its
  session and project, and the parent is told the same way.
- Cleanup: when a child session is archived (`archiveSet("session", id, true)`), the same loop removes its worktree and
  sets `worktree_removed`. A worktree with uncommitted work is kept and the reason is put in `error`; it is not retried
  until `childRemoveWorktree(id, true)`: the session's Agents panel offers "Remove worktree anyway" (after a confirm) on
  such a child (`keptWorktree` in `lib/model.ts`). The branch is kept either way. `childSpawn` has no UI: children are
  started by the agent's `spawn_session`.
- Not built: queueing past the cap (it is an error instead), "only the parent notifies" (children notify like any session),
  and stopping children automatically when the parent is interrupted (call `childrenStop`).
- Mock: `childSpawn` creates a mock session in a made-up worktree path and enforces the cap with the same message;
  `sessionLinks`, `childrenList`, `childrenStop`, `childRemoveWorktree` and the settings work in memory. There is no mock of
  the agent calling `spawn_session`.

- Why a child runs its model: `ChildSession.model_choice` `{ source: agent | user | profile | default | routed, window?, used_percent? }`
  (see Routing). The Agents panel's child rows show a chip only for `routed`, `agent` and `user` (`choiceChip` in `lib/routing.ts`).
  The decision card's payload also carries `profile`, `harness`, `model` and `model_choice`; its answer's `run_as` may name
  another agent (`profile_id` or `like_parent`) and/or another model (`harness` + `model`, picked on the card's Model menu).

### Routing (`routing.rs`, `cockpit_agents::routing`)

Near the plan's usage limit, a child session that nobody chose a model for runs on the user's first fallback model
(cheaper, usually slower, e.g. DeepSeek on OpenCode). Everything is decided from data; nothing matches model names.

```ts
routingState(): Promise<RoutingState>                                 // routing_state: usage windows, threshold, active, fallbacks + facts, guidance
routingSettings(): Promise<RoutingSettings>                           // routing_settings
routingSetSettings(settings: RoutingSettings): Promise<RoutingSettings>  // routing_set_settings
modelFacts(): Promise<ModelFacts[]>                                   // model_facts: every model used or priced, cheapest measured first
```

- Model facts (`ModelFactsService`, table `model_turns`): every turn's per-model share, as the harness reports it
  (`UsageEvent::models`). Claude Code: the sidecar diffs the result's cumulative `modelUsage` from the previous result
  (cost and tokens; totals that went down started over) and times each streamed response from `message_start` to
  `message_stop` (`sidecar/claude/measure.ts`, `StreamState.takeGenerated`). OpenCode: each `session.step.started`/`ended`
  pair (model, dispatch time, `cost`, `tokens`), summed per turn. Codex: not measured (its events name no model per turn and
  report no cost). Speed is output tokens per second over the timed responses; cost is all that was paid per million output
  tokens (input and cache included) over the turns that reported a cost. A model never used reads its OpenCode list price
  (`model_prices`, from `opencode models --verbose`); otherwise it is "not measured yet". Rows: Settings → Usage's model
  table, the fallback rows, the composer's model menu (`hint`), the spawn card's Model menu, and `list_agents`.
- Turn timings (`timing::TurnTimingService`, tables `turn_timings` and `tool_timings`): where each hosted turn's time
  went, from the turn's `UsageEvent` (`duration_ms`, `duration_api_ms`, `num_turns`, `interrupted`, `tools`). Claude
  Code: the sidecar times each tool call from the assistant message with its `tool_use` to the user message with its
  `tool_result` (`sidecar/claude/measure.ts`, `ToolClock`); a call still running when the turn ends is kept as
  unfinished. A turn's `tool_ms` is the wall time the main thread's calls cover (overlaps once). Codex: duration only.
  Terminal sessions are not timed. Read with `cockpit sessions timings [--hours N] [--json]`; no screen shows it yet.
  Held turns: every hosted Claude Code session is told to run waits in the background (`launch::WAITING_GUIDANCE`,
  ahead of its profile's appended text; harnesses without background tasks are not told). Before each learn drain
  (`background.rs` "drain", `learn::process`) the app copies each session's foreground commands of a minute or more
  (`TurnTimingService::held_calls`: `Capability::Runs`, main thread, not backgrounded) into /learn as one `measured`
  candidate per session (`LearnService::capture_held_turns`, `held-turn:<session>`), which is distilled and routed like
  a correction. Retention: 90 days (`maintenance.rs`).
- Usage windows (`UsageWindowService`, table `usage_windows`): the latest state of each window (`five_hour`, `seven_day`, …:
  `used_percent` 0…100, `resets_at`, `status`, `is_using_overage`), written by every session's `rate_limit_event`
  (`LiveEvent::RateLimit`, in `AgentService::apply`) and every `sessionPlanUsage` read. A window past its reset time reads
  as reset. The rail's ring still reads `lib/usage.ts`, fed by `sessionPlanUsage`'s answer.
- Setting (`RoutingService`, `agent_settings` keys `routing.prefer_fallback_at` (default 80) and `routing.fallback_models`
  (ordered `ModelRef`s, default empty = off)). Active when an installed fallback exists and some window is at or above
  the threshold. `ChildService::runtime`: a model named by the agent or the user always wins; else, when active, the first
  installed fallback that can take the request (on the harness asked for, if any; one that cannot take its images is
  skipped); else the profile's model, else the harness default. The choice is recorded on the child (`model_source`,
  `routed_window`, `routed_percent`) and told to the agent in `spawn_session`'s reply.
- The agent's side: `list_agents` gives each profile's `model_facts`, `usage`, and `routing` (`prefer_fallback_at_percent`,
  `active`, `fallback_models` with facts, `guidance`: one sentence, e.g. "Usage is at 86% of the 5-hour window (resets
  15:40): prefer the fallback models below…", or "Stay on the current provider."). In-process subagents (the Agent tool)
  run on Claude only: the SDK's `AgentInput.model` takes `sonnet | opus | haiku | fable`, so the guidance sends fallback work
  through `spawn_session`; each Claude profile's subagent description ends with its model's measured facts.
- Settings → Usage (`views/settings/Usage.tsx`): a meter per window, "Switch child sessions to cheaper models at [80%]",
  the ordered fallback list (add from installed OpenCode/Codex models cheapest first, reorder, remove; one-click
  suggestions while empty), and the table of models used.
- Mock: `MOCK_USAGE` (5-hour at 86%), `FACTS`, a DeepSeek fallback, and two children of `ses-retry` (one routed, one the
  agent's pick) in `mock/agents.ts`; the `ses-dark` spawn card names its agent and model.

CLI, for checking without the app: `cockpit sessions profiles …`, `cockpit sessions connectors …`,
`cockpit sessions children spawn|list|links|drain|settings|remove-worktree`, and `cockpit sessions start --profile <id or name>`.

## Work graph (`work_graph.rs`, `cockpit_ops::work_graph`, `cockpit_core::session_links`)

How tickets, pull requests, chats and projects group. Only typed relations count; similar titles, a ticket id in a branch
name or the same branch name in two repos never do.

- Links: `cockpit_core::session_links::SessionLinkService` owns `session_pr_links` (a chat acted on a PR: the agents
  crate writes its transcript's `pr-link` records with `LinkSource::Transcript`; a user link is `LinkSource::User`;
  `detach` takes one off for good, unless the user links it again). Ops reads them through it.
- Home rows: `WorkGraphService::home(item)` gives every tracked PR and issue exactly one home row (`HomeRule`, first that
  applies): attached to a project (`Member`); the earliest chat that acted on it, or that chat's project or parent's home
  (`SessionLink`; a workflow run's session is never a row); its head checked out in a chat's own folder off the default
  branch (`OwnPlace`); the home of the tracked PR it is stacked on (`Stack`); else itself (`Itself`). Other chats that
  acted on it are `also_touched`, never merged. Rule 3 reads `PlaceService::own_feature_branch(cwd)`: one `git rev-parse`
  per folder, cached for the process until the checkout's `HEAD` or its repo's `origin/HEAD` or `config` changes. Measured
  (ignored test `rows_timing`, 300 chats, 6 repos × 4 worktrees): 17 s per read before, now about 2 s for the first read
  of a launch (warmed by the background `github` job) and 24 ms release / 46 ms debug after that.

```ts
workRows(): Promise<WorkRows>   // work_rows: each tracked PR's/issue's home (RowKey, HomeRule, also_touched) and the rows' tickets
```

- UI: `buildEntries` (`lib/model.ts`) folds each PR and issue into its home row (`parts`, `tickets`). Home's "Pull
  requests" lists one row per home with its refs and tickets (`groupWhere`) and a quiet chat mark (`TouchedChip`) whose
  tooltip names the other chats. A chat's crumb gets a 🔗#N chip for each PR it touched whose home is another row,
  linking there (`touchedElsewhere`). The project overview shows its own row first (`GroupRow` in `Dashboard.tsx`): the
  PRs homed there, each opening its tab, its tickets, and its chat count.
- Mock: `sessionLinks` in `mock/data.ts` (ses-release-ci opened #512 and #77; ses-retry opened #415; ses-flaky touched
  both) and `mockWorkRows` in `mock/index.ts`.

Graph and fixes (CLI and MCP; the app has no screen for them yet):

- `WorkGraphService::graph(anchor, depth)` (`work_graph/graph.rs`): anchor is a session, a project, a URL (GitHub PR or
  issue, Linear ticket, through `refs::parse`), a (repo, branch) or a folder; depth 1 or 2. Returns `WorkGraph { anchor,
  home, nodes, edges, ambiguities }`. Node kinds `project, session, pr, issue, linear_issue, branch, worktree, repo, run`;
  relations `in_project, member_of, acted_on, head_of, stacked_on, closes, attached_to, child_of, fork_of, run_for, ran_in,
  worktree_of, at`; sources `user, agent, transcript, github, linear, git`. Ambiguities: `several_chats`, `many_repos`,
  `untracked`, `same_branch_name`, each with the rule applied. Not emitted yet: `fork_of` (the child/fork split is in the
  agents crate), `closes` and `attached_to` (no stored source).
- `WorkGraphService::link` / `unlink` (`work_graph/links.rs`) for the three pairs a user may change, each through its
  owner: chat ↔ project (`WorkItemService::promote` / `SessionService::set_work_item(None)`), PR, issue or Linear ticket ↔
  project (`add_resource` / `remove_resource`), chat ↔ PR (`SessionLinkService::record` with `User` / `detach`).
  `row_list(include_done)`: every Home row with its chats, PRs, tickets and whether it is live.
- CLI: `cockpit item graph (--session|--project|--url|--repo --branch|--path) [--depth 1|2] [--json]`,
  `cockpit item rows [--include-done] [--json]`, `cockpit item relate|unlink` with exactly two of `--session`,
  `--project`, `--url` `[--json]`.
- MCP tools on the cockpit server (`crates/agents/src/mcp/server.rs`), which run the CLI as `link_to_project` does:
  `work_graph { session_id?, project_id?, url?, repo?, branch?, path?, depth?: "one"|"two" }` (no anchor: the calling
  chat), `work_rows { include_done? }`, `work_link { a, b, reason }` and `work_unlink { a, b, reason }`, where each end is
  `{ session_id | project_id | url }`. Link and unlink refuse other pairs before asking, then post a decision card ("Link
  them" / "Don't link", "Unlink them" / "Keep the link") with the agent's reason, wait, and write only on approval. They
  return `{ applied, edge, inbox_item, declined }`, and a headless automation run is refused.
- Agent: the built-in **Work Mapper** (`work_mapper`, 🔗, cyan, sonnet, medium effort, read-only: edit tools disallowed,
  offered as a subagent). Its system prompt is `crates/agents/src/profiles/work_mapper.md`. It came with roster 4, so
  `ProfileService::seed` appends it once to a database seeded at roster 3 or earlier; deleting it is final until
  "Restore defaults".

