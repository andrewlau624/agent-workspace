# Audit: the GitHub ticket / PR cycle

Date: 2026-12-06. Scope: linking repos → sync → pick up a ticket → work → review loop → merge → next day.

Verdict: the owner is right. The backend has most of the parts (sync, events, worktrees, workflows, artifacts),
but nothing joins them. In the real app today you cannot get from "an issue assigned to me" to "an agent working
on it in a worktree with an explainer" without editing a TOML file by hand, and for an existing PR you cannot
get a worktree at all.

Status (checked on main 8d1f9f1): the worktree gap is fixed. `workItemCreateWorktree` → `WorkItemService::create_worktree`
(`crates/ops/src/work_items/service.rs`) checks out a PR's head branch; repos are linked from the app, not TOML.
The per-item P1 list below was not re-checked line by line.

## How this was checked

- Code reading of `crates/ops`, `crates/agents`, `app/src-tauri/src`, `app/src`, `sidecar/claude`, `workflows/`, `skills/`.
- CLI runs (`target/debug/cockpit`) on a fresh `COCKPIT_HOME` against the real repo `cs169/fa26-team-15-chip-10.5`
  (open PR #41, assigned issues #37 and #32), read-only `gh`, plus a throwaway clone for worktrees.
- Not done: clicking through the mock preview. The Chrome extension was not connected and `vite --port 1431`
  failed on the `vite:command-lock` plugin (another vite was running). UI statements below come from the React
  code and from the existing mock screenshots, not from live clicks. Nothing was run in the real Tauri window.
- Not run: a real `pr-feedback` / `ci-fix` agent run (it would act on a real PR).

Measured on the real repo:

| Command | Result |
|---|---|
| `cockpit github sync` with no config | `Error: no repos configured; add [github] repos = [...] to <home>/config.toml` |
| first sync, one repo | 8 requests, **25 work items: 3 open, 22 closed or merged**, **0 events** |
| second sync | 8 requests, 8 × 304 |
| GitHub's own view of PR #41 | head `andrew/live-ratings`, checks `build: SUCCESS`, `pronto: SUCCESS`, 1 comment |
| Cockpit's view of PR #41 after sync | no head branch, no checks, no comments (`github_events` is empty) |
| `cockpit workspace create --item <PR #41>` | worktree on a **new** branch `cockpit/41-live-rating-updates-with-turbo-streams-r` cut from `main`, not the PR's branch |
| `cockpit artifact publish --item …` inside a worktree | file lands in `<worktree>/.cockpit/artifacts/`; `git status` shows `?? .cockpit/` |
| `cockpit workspace remove <id>` after that | `Error: … has uncommitted changes (.cockpit/artifacts/…); commit them or pass --force` |
| `cockpit workflow validate workflows/*.yaml` | all 5 ok |
| `cockpit workflow run ci-fix` (what "Run now" does) | fails: `{{check.name}} has no value for this run` |

## Step by step

Status: **works** = end to end in the real app; **backend only** = service/CLI exists, no UI or not connected; **missing** = not built.

| # | Step | Status | Evidence |
|---|---|---|---|
| 1a | Link a repo to poll | backend only (hand-edit TOML) | Only `[github] repos` in `config.toml` (`crates/ops/src/config.rs:18-33`). No Tauri command reads or writes config; no settings screen in `app/src/App.tsx:219-227`. |
| 1b | Map a repo to its local clone | backend only (hand-edit TOML) | `[workspaces.repos]` (`config.rs:41-43`). The UI's only hint is an error banner quoting the TOML line (`work_items/service.rs:98`). |
| 1c | Sync issues/PRs I created or am assigned | works, once 1a is done by hand | `github/service.rs:112-135`; background job every 30 s (`app/src-tauri/src/background.rs:59`). Verified by CLI. |
| 1d | Manual "Sync GitHub" | works but mute | Palette only (`components/CommandPalette.tsx:74`); the `SyncReport` is thrown away, and with no repos it returns zeros silently (`service.rs:98-100`). |
| 1e | See them on the board | works, badly | Cards appear (`lib/model.ts:80-100`). Open tickets with no session sit in "Idle" among everything else; every closed/merged item from history fills "Done" (22 of 25 on the test repo). |
| 1f | PRs where my review is requested | missing | Only an event is emitted, no work item (`service.rs:143-158`: `work_item_id` is `None` unless I authored it). No workflow uses `review_requested`. Nothing on the board. |
| 2a | Ticket → project | works | A work item is the project; the card opens `ProjectView`. |
| 2b | Issue → worktree + branch | backend only until 1b | Menu → "Create worktree" (`WorkView.tsx:41`, `ProjectView.tsx:191`) → `create_worktree` → fails with the TOML error unless the clone is mapped. With a mapping it works (verified by CLI: `cockpit/37-…` from `origin/main`). |
| 2c | Existing PR → worktree on its head branch | **broken** | Head branch is read only from `github_events` (`work_items/store.rs:76-88`); events older than the first sync are dropped (`service.rs:250`), so a PR that exists when you link the repo has none → "the head branch of pull request … is not known yet" (`work_items/service.rs:103`). The UI sends `branch: null` and has no field for it. |
| 2d | First session starts with ticket context | missing | "New session" starts with `prompt: ""` (`App.tsx:83`); `session_start` only writes `work_item_id` on the row (`app/src-tauri/src/agents.rs:169-171`). The agent is told nothing: no URL, no number, no env var (`sidecar/claude/index.ts:212-218` sets only `COCKPIT_SESSION_ID`). |
| 2e | Without a worktree, where does the session start | friction | `startSession` opens the native folder picker (`App.tsx:95-96`); the user has to find the clone by hand, and the session then runs on the main checkout. |
| 2f | `/explain` triggered on pickup | missing | The skill exists (`skills/explain/SKILL.md`) and is installed by `scripts/install.sh:37-44`. Nothing in `crates/` or `app/` invokes it. Its step 2 says "the issue or pull request linked to this session", which the session cannot know (2d). |
| 2g | Explainer lands in the project | works if the agent publishes | `publish_artifact` resolves the session's work item (`crates/agents/src/mcp/server.rs:119-122`); Dashboard lists it (`ProjectView.tsx:78-95`). Depends on the `cockpit` MCP server being registered by `install.sh:46-47`; not checked inside an app session. |
| 3a | Several sessions on one project | works | "+" tab (`ProjectView.tsx:185`), tabs persisted per project. |
| 3b | Terminals in the worktree | works, session-bound | Terminals belong to the session's `cwd` (`views/session/Terminals.tsx:74,84`), which is the worktree. There is no terminal on a project that has no session yet. |
| 3c | Notes | works (canvas only) | Canvas note/link boxes (`views/project/Canvas.tsx:365-378`). Not on the Dashboard. |
| 3d | Shared documents | missing | Only agent-published artifacts; the user cannot add or edit a document. |
| 3e | Link related PRs/tickets to the project | missing | No link table. `pull_requests` matches PRs by head branch through events (`work_items/store.rs:41-53`), so it has the same "no events yet" hole, and an issue's PR shows as a second, separate card on the board. `WIRING.md:109` admits this. |
| 3f | PR status and checks in the project | partial | One line per PR (`ProjectView.tsx:14-33`). Only *completed* checks that finished *after* the first sync (`service.rs:191,250`). No "running", no review decision, no mergeable state. |
| 3g | Review comments in the project | missing | Events are stored (`service.rs:168-243`) but no command or view reads `github_events`. Only `cockpit github events`. |
| 3h | The ticket itself (body, comments) in the project | missing | `work_items` has no body column; the Dashboard shows the title only. "Open on GitHub" is the only way to read the ticket. |
| 4a | Review / bot / CI events arrive | backend only | Stored on poll. No inbox item, no badge, no banner, no card change (`blocksSession` only admits session-blocking items, `WIRING.md:58-60`). |
| 4b | A workflow acts on them | backend only, opt-in by `cp` | `pr-feedback.yaml`, `ci-fix.yaml` are not installed (`install.sh:52-56`), need 1b, need `cockpit` on PATH. No UI to enable them. "Run now" on them always fails (needs an event). |
| 4c | Greptile/CodeRabbit summaries, human "changes requested" | missing | `pr-feedback` triggers on `pr_review_comment` only. `bot_review`, `pr_review`, and plain PR comments have no workflow. |
| 4d | Ask an agent in my session to handle a comment | missing | No "send to session" for an event or a failed check. |
| 4e | Push | works (the agent or a terminal does it) | Nothing cockpit-specific; `checkin: before_push` gates workflow runs through the inbox. |
| 4f | PR merged → project | partial | Status flips to `merged` on the next sync (`service.rs:116-131`), card moves to "Done". Worktree stays; "Remove worktree" appears (`WorkView.tsx:42`) and then fails if any artifact was published (see P1-6). No archive prompt. |
| 5 | Next day: where I left off | partial | Board + Recent + per-project tabs (`ProjectView.tsx:115`); sessions resume. Nothing says what changed overnight (new review, CI red, merged), and the Dashboard has no "last thing the agent said". |

## Findings

### P0: blocks the flow

**P0-1. Repos can only be linked by hand-editing `~/.cockpit/config.toml`, in two separate sections.**
- Experience: a fresh install shows an empty board and "Sync GitHub" does nothing, with no hint why. After finding the file you must write `[github] repos` *and* `[workspaces.repos]`; a typo'd key (`deny_unknown_fields`) or a bad repo makes `Config::load` fail, and the failure goes to the `errors` table that no screen reads (`background.rs:44`).
- Cause: `config.rs:16-44`; no config command in `app/src-tauri/src/ops.rs`; `github_sync` result dropped at `CommandPalette.tsx:74`.
- Fix (M): a "Repositories" screen (or section in a Settings view). "Add repository" = pick a local folder → backend reads `git remote get-url origin` (`workspaces/service.rs:55` `repo_slug` already exists) → writes both sections. One action links both. List shows repo, clone path, last sync time, last sync error. Backend: `repos_list`, `repo_add(path)`, `repo_remove(repo)` in ops; store last sync result per repo in `github_repos`. Board empty state: "Add a repository".

**P0-2. An existing PR cannot get a worktree.**
- Experience: link a repo, open your open PR, "Create worktree" → banner "the head branch of pull request … is not known yet (no GitHub event names it); pass the branch". There is nowhere to pass it. It stays broken until someone comments or CI reruns.
- Cause: head ref lives only in event payloads (`work_items/store.rs:76-88`), and history is discarded (`github/service.rs:250`). The sync already has the value in hand (`heads`, `service.rs:139-142`) and throws it away for PRs without new events.
- Fix (S): add `head_ref`, `head_sha` (and `base_ref`) columns to `work_items` (ops migration), set them in the `heads` loop for every open PR, read them in `create_worktree` and `pull_requests`. Keep the event fallback.
- Related (S): `cockpit workspace create --item <pr>` skips this logic and cuts `cockpit/<n>-<title>` from main (verified). That wrong worktree is then returned forever as "the item's worktree" (`workspaces/service.rs:159-163`). Route the CLI through `WorkItemService::create_worktree`.
- Related (S): a PR from a fork has no `origin/<head>`; `create` then silently makes a fresh branch from the base (`workspaces/service.rs:186-194`). Fetch `pull/<n>/head` instead when the head repo is not the base repo.

**P0-3. Picking up a ticket does not start anything.**
- Experience: open the ticket → "No sessions yet". Menu → Create worktree. "+" → an empty chat. You then type the issue number yourself and ask for an explanation yourself. Without a mapped clone, "+" opens a folder picker instead.
- Cause: `App.tsx:83` always sends `prompt: ""`; `agents.rs:154-183` passes no item context; nothing calls `/explain`.
- Fix (M): one backend command `work_item_start(id)`: ensure worktree (P0-2) → start a session in it with `work_item_id`, `workspace_id`, env `COCKPIT_WORK_ITEM_URL`, and a first prompt built from the item: `/explain <url>` followed by "then wait for me". UI: a primary "Start" button on the card and on the empty Dashboard. See "Two clicks" below.

**P0-4. Review comments, bot reviews and CI results that arrive are invisible.**
- Experience: Greptile posts 6 comments, CI goes red. The app shows nothing new: no badge, no inbox row, no change on the card. At best the PR line flips to "test failed" if you happen to open that Dashboard. To see a comment you leave for GitHub.
- Cause: no reader of `github_events` in `app/src-tauri` or `app/src`; inbox admits only session-blocking items.
- Fix (M): `work_item_events(id)` command; a "Activity" section on the Dashboard listing comments/reviews/checks (author, file:line, first lines, link) with a "Send to session" action that posts the comment text into the project's latest session (or starts one). Card chip "2 comments" / "CI failed" computed from events newer than a per-item `seen_at`; such cards go to "Needs you".

### P1: serious friction

**P1-1. First sync shows no CI status and no existing reviews.** Checks and reviews older than `first_synced_at` are dropped (`service.rs:250`), so PR #41 shows "Open" while GitHub shows two green checks. Fix (S): the history cut-off is right for *triggering workflows*, wrong for *state*. Store current check state per PR (table `pr_checks(work_item_id, name, status, conclusion, url)`, replaced on each poll, including `in_progress`) and review decision on the work item; keep events for triggers only.

**P1-2. The board drowns in history.** `state=all` (`service.rs:113`) imports every closed issue and merged PR: 22 of 25 cards. Fix (S): import only open items, plus closed ones that already have a session or worktree; "Done" shows items closed in the last 7 days.

**P1-3. No place for "assigned to me, not started".** New tickets sit in "Idle" next to idle sessions (`model.ts:54,83`). Fix (S): a first lane "To pick up" = open GitHub items with no session, each with the Start button.

**P1-4. Review-requested PRs never appear.** `service.rs:143-158`. Fix (S): upsert a work item for them (kind `pr`, a `role: review` flag), lane "To review", Start = worktree on head + `/explain` of the diff.

**P1-5. An issue and its PR are two unrelated cards.** Linking depends on branch-name matching through events (`store.rs:41-53`). Fix (M): `work_item_links(parent_id, child_id)`; auto-link when a PR's head branch equals the item's worktree branch (use the P0-2 columns) or its body says `Fixes #n`; hide linked PRs from the board and show them in the parent; "Link pull request…" action taking a URL.

**P1-6. Artifacts are written into the worktree.** `publish_artifact` writes `<cwd>/.cockpit/artifacts/` (`mcp/server.rs:112`). Effects (verified): untracked `.cockpit/` in the PR branch that `git add -A` will commit; "Remove worktree" refuses forever because the UI passes `force=false` (`WorkView.tsx:42`, `workspaces/service.rs:211-215`); forcing removal deletes the explainer while its row remains. Fix (S): store artifacts under `<cockpit home>/artifacts/<work item or session>/`, keep `path` in the row.

**P1-7. The PR workflows are unreachable from the app.** Not installed, no enable switch, "Run now" always errors, need `cockpit` on PATH (`WIRING.md:104`). Fix (M): ship them disabled in the Workflows tab with an enable toggle and a visible prerequisite check (clone mapped, CLI found); replace "Run now" for event workflows with "Run on…" a recent event; put "Fix this" on a failed check / comment in the project Activity list, which runs the workflow for that event.

**P1-8. One agent run per inline comment, per failed check.** Each event is its own `Due` (`scheduler/service.rs:99-103`); a review with 8 comments queues 8 sequential 45-minute runs, though the prompt already reads every unresolved thread. Fix (S): collapse due events to one run per (workflow, PR) per tick.

**P1-9. Bot summaries and "changes requested" trigger nothing.** `pr-feedback` listens to `pr_review_comment` only. Fix (S): allow `trigger: { github: [pr_review_comment, pr_review, bot_review] }`.

**P1-10. Sync failures are silent.** `gh` not logged in, bad config, a repo you lost access to (one failing repo aborts all, `service.rs:103`): all go to `errors`. Fix (S): keep last sync error per repo, show it on the Repositories screen and as a banner; continue past a failing repo.

**P1-11. The project shows none of the ticket.** Fix (S): store `body` on sync, render it at the top of the Dashboard with state, assignees, labels.

### P2: polish

- Workflow sessions are titled "workflow: pr-feedback" and then renamed to their first prompt, a wall of preamble (`workflows/service.rs:348`, `model.ts:60-63`). Title them "Review feedback on #41".
- Nothing happens on merge. Offer "Archive and remove worktree" on the card when status becomes merged.
- No "since you were away" on the board. With P0-4's `seen_at`, sort changed items first.
- Dashboard session rows show only a title and time; add the last assistant line (the canvas already computes it, `Canvas.tsx:57-70`).
- "Create worktree" is hidden in a "…" menu, and absent once the item is not open.
- Only the first page (50) per role is synced, and items that drop out are never refreshed, so a PR closed long after its last update can stay "open".
- A narrow race: a tick that lands between two queued runs of the same workflow advances the cursor, and the next queued run fails "already running" (`ops.rs:134-142`, `scheduler/service.rs:93-101`); that event is lost.
- No terminal on a project until it has a session.

## Remove or simplify

- **`[github] repos` and `[workspaces.repos]` as two lists.** One list of linked repos, each with its clone path. A repo without a clone is not useful to this app.
- **Head branch via `json_extract` on event payloads** (`work_items/store.rs:46,81`). Replace with columns; delete the "pass the branch" error path and the `branch` field of `ItemWorktreeRequest` that no UI sets.
- **`workspaceCreate` in `api.ts:112`** has no caller; `cockpit workspace create --item` duplicates `create_worktree` wrongly. Keep one path.
- **"Create worktree" as a separate user step.** Fold it into Start; keep "Remove worktree" only.
- **The folder picker for a project session.** A GitHub item should never ask for a folder once its repo is linked.
- **"Sync GitHub" palette command** as the only control. Replace with last-sync state on the Repositories screen; the 30 s poll already runs.
- **"Run now" on event-triggered workflows.** It cannot succeed.
- **The "Idle" lane as a catch-all.** Split out "To pick up"; otherwise untouched tickets and parked sessions look the same.
- **`cancelled` in the UI's failed set** (`ProjectView.tsx:12`) disagrees with the backend's (`github/service.rs:11`); define it once in Rust and send a boolean.

## Proposed minimal design: pick up a ticket in two clicks

One-time, per repo: Repositories → "Add repository" → pick the clone folder. Everything else is derived.

1. **Click 1: the card.** The board's first lane is "To pick up": open issues/PRs assigned to me (and reviews requested), no session yet. Each card has a "Start" button.
2. **Click 2: Start.** `work_item_start(id)` does, in order:
   1. resolve the clone from the linked repo (if the repo is not linked: the folder picker, once, and the answer is saved);
   2. `git fetch`, then the worktree: PR → its stored head branch; issue → `cockpit/<n>-<slug>` from the default branch;
   3. start a Claude session in the worktree, linked to the item, with the first prompt `/explain <item url>` and the env var `COCKPIT_WORK_ITEM_URL`;
   4. navigate to the project with the session tab open; when the explainer is published, open it as the next tab.

The project Dashboard then shows, top to bottom: the ticket body, Activity (comments, reviews, checks, each with "Send to session" / "Fix this"), Sessions, Artifacts, linked Pull requests.

Backend work, in order: P0-2 columns (S) → `work_item_start` (M) → repo link commands + screen (M) → events reader + Activity (M) → artifacts out of the worktree (S).
