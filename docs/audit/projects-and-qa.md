# Audit: projects, Q&A, school work, knowledge, coming back

Scope: everything that is not a GitHub PR. Flows A–E as the owner described them.
Date: 2026-12-06. Audit only; no product code changed.

## How this was checked

| Method | What it covered | Limits |
|---|---|---|
| Code reading | Every click path below, React → `api.ts` → Tauri command → service → SQL | — |
| `cockpit` CLI on a temp `COCKPIT_HOME` | `item create/list/remove`, `artifact publish [--item]`, absence of rename/move/search commands | No agent session was started (would call a model and write under `~/.claude`) |
| Mock preview, driven headless (Playwright + Chrome) | Board, Recent, palette search with 8 queries, manual project page, loose session page, Archived, Canvas | Used the mock server already running on :1420; Vite 8 refuses a second dev server for the same project (`vite:command-lock`), so :1432 could not start. Mock mode is identical on any port (`app/src/mock/flag.ts:7`). |
| Real app (`bun tauri dev`) | Not run (port clash rule) | Native folder picker, real sidecar and real transcripts are judged from code only |

Status words: **works** (reachable in the app UI), **backend only** (service/CLI exists, no UI or no Tauri command), **missing** (no code anywhere).

---

## Flow A — ask a quick question, no folder, no project

| # | Step | What happens | Status | Evidence |
|---|---|---|---|---|
| A1 | Open app, want to type a question | Lands on the board (`#/work`). No message box anywhere. The only entry is "New". | friction | `app/src/lib/model.ts:15`, `app/src/views/WorkView.tsx:66-87` |
| A2 | Click New (sidebar / lane "+ New" / `c` / palette) | Native folder picker opens. Always. | works, wrong default | `app/src/App.tsx:92-97`, `app/src/api.ts:175` |
| A3 | Cancel the picker because there is no folder | Nothing. No session, no message. | **blocked** | `app/src/App.tsx:97` (`if (cwd) …`) |
| A4 | Is there a no-folder path? | Backend: yes. `cwd: null` makes `<cockpit home>/scratch/<id>` and starts there. UI: never sends null. | **backend only** | `app/src-tauri/src/agents.rs:128-142`, `app/src-tauri/src/types.rs:16`, `app/src/types.ts:87`; mock even seeds a `cwd: null` session (`app/src/mock/data.ts:59`) |
| A5 | Pick some folder anyway | Session row is created at once with an empty prompt, state Idle, titled "New session". Composer focused. | works | `app/src/App.tsx:83-85`, `app/src-tauri/src/agents.rs:164-168` |
| A6 | Change your mind before typing | The empty "New session" stays on the board (Idle) and in Recent until archived by hand. | junk | same as A5; no cleanup code exists |
| A7 | Ask, get answer | Works. Text only: no file attach, no paste-image, no model picker, no harness picker in the composer. | works (bare) | `app/src/views/session/Transcript.tsx:183-217` |
| A8 | See what this session is called | A loose session page has no title at all (probe: no heading besides "Recent"). The name is only visible in the sidebar row. | missing | `app/src/views/SessionView.tsx:41-57` |
| A9 | Find it again later | Recent (30 rows) or palette, matched against the **first prompt, first 140 chars** only. Nothing searches what was answered. | weak | `app/src/components/Sidebar.tsx:18,78`, `app/src/components/CommandPalette.tsx:80,86`, `crates/agents/src/claude/transcript.rs:18,128` |
| A10 | Keep a good answer as a note | No UI. No copy button, no "save as note/artifact". Only route: ask the agent to call the MCP tool `publish_artifact`, which needs `scripts/install.sh` to have registered the MCP server (the app does not pass `mcpServers`). | **missing in UI** | no `clipboard`/copy in `app/src/views/session/*`; `app/src-tauri/src/agents.rs:161` (`StartOpts` without `mcp_servers`); `scripts/install.sh:47`; `crates/agents/src/mcp/server.rs:108` |
| A11 | Read the kept artifact | Session → Artifacts side panel (`a`). Read-only. | works | `app/src/views/session/Artifacts.tsx:19-41` |
| A12 | Find the artifact a week later | Only by first finding the session that made it. No artifact list, artifacts not in search. | missing | `app/src-tauri/src/agents.rs:233-240` (list needs a session or item id), `CommandPalette.tsx:79-80` |

Verdict: the no-folder quick question is impossible from the UI. The backend for it is already written.

---

## Flow B — school work: a course as a long-lived project

| # | Step | What happens | Status | Evidence |
|---|---|---|---|---|
| B1 | Create project "CS 61B" | No such action in the app. Must start a session in a folder first, then ⋯ → "Make it a project". | **blocked as asked** | `app/src/components/Sidebar.tsx:31`, `app/src/views/WorkView.tsx:43`, `app/src/views/SessionView.tsx:50`, `app/src/components/dialogs.tsx:16-23` |
| B2 | Create it from the CLI | `cockpit item create "CS 61B"` works; the empty project shows on the board (Idle) with "No sessions yet". | backend only | `crates/ops/src/cli.rs:43,326`, `crates/ops/src/work_items/service.rs:36-43`; exercised on temp home |
| B3 | Promote dialog | Title prefilled with the first prompt. Offers "Give it a git worktree" for any folder, git or not. | works, misleading for a course folder | `app/src/components/dialogs.tsx:12,48-53` |
| B4 | Give the project its course folder | Not possible. A project stores `title` and `repo` (owner/name) only. Promote copies `session.repo`, not `session.cwd`. `WorkspaceKind::Folder` exists as an enum value but nothing creates one. | **missing** | `crates/core/migrations/001_core.sql` (work_items), `crates/ops/src/work_items/service.rs:69-80`, `crates/ops/src/workspaces/service.rs:199` (only `Worktree`) |
| B5 | Second session in the course, a week later | Project "+" → looks for a workspace with a path → none (not a worktree) → folder picker again. Every time. | friction, P1 | `app/src/App.tsx:95-96`, `app/src/views/project/ProjectView.tsx:185` |
| B6 | Attach PDFs / problem sets / a notes folder to the project | Nothing. No documents list, no file/folder resource, no drag-drop. | **missing** | no table, no command, no UI |
| B7 | Attach a file to a message | No. Composer is a textarea. You type the path and hope it is under the session's cwd. | missing | `app/src/views/session/Transcript.tsx:191-205` |
| B8 | Give the agent a second folder (lecture notes outside cwd) | No. Sidecar passes `cwd` only. | missing | `sidecar/claude/index.ts:209-226` (no `additionalDirectories`) |
| B9 | Keep notes in the project | Canvas only: a plain-text box, no title, not rendered as markdown, invisible on the Dashboard, not searchable, not a file (agents cannot read it). | weak | `app/src/views/project/Canvas.tsx:134-152,365-373`, `crates/core/src/canvas.rs:126-135` |
| B10 | Keep artifacts in the project | Agent-published only. Files land in `<session cwd>/.cockpit/artifacts/<slug>.md` — inside the course folder. Listed on Dashboard and Canvas. | works (agent only) | `crates/agents/src/mcp/server.rs:107-134`, `app/src/views/project/ProjectView.tsx:78-95` |
| B11 | Same artifact title from two folders of one project | Two artifacts with the same title in the project (identity is the file path). Exercised: two "Week 1 notes" rows. | bug-ish | `crates/agents/src/mcp/server.rs:123-131` |
| B12 | 40 sessions over a term | Dashboard: flat list, newest first, no grouping, no search, no per-row menu. Canvas: one box per session, each loading its **whole transcript** to show 6 lines. | degrades | `ProjectView.tsx:63-75`, `Canvas.tsx:58-77` |
| B13 | Tidy: archive one dead session inside the course | Not possible. Archive is offered only for sessions without a project. | missing | `app/src/views/SessionView.tsx:51` |
| B14 | Mark the course finished | No. A manual project's status is `open` forever; nothing writes `done`. Only Archive. | missing | no `UPDATE work_items` outside GitHub sync; `WorkItemStatus::Done` never set |
| B15 | Delete the project | CLI only (`cockpit item remove`). Rows go; artifact files stay on disk untracked. | backend only | `crates/ops/src/work_items/store.rs:56-69`; exercised |

---

## Flow C — personal projects without PRs: how a project comes to exist

**The three ways a project (work item) is created today**

| Path | Reachable from the app | Evidence |
|---|---|---|
| GitHub sync: every issue/PR in a configured repo where you have a role | yes (automatic + palette "Sync GitHub") | `crates/ops/src/github/service.rs:113-132` |
| Promote a loose session ("Make it a project") | yes — the only manual path | `app/src-tauri/src/ops.rs:332-335`, `crates/ops/src/work_items/service.rs:60-88` |
| `WorkItemService::create` (empty manual item) | **no**: CLI `cockpit item create` only. No Tauri command (`app/src-tauri/src/lib.rs` handler list has `work_items_list`, `session_promote`, `work_item_create_worktree`, `work_item_checks`, `work_item_pull_requests`, `archived_work_items` — no create), nothing in `api.ts` | `crates/ops/src/work_items/service.rs:35-43`, `app/src/api.ts:103-109` |

So the owner's complaint is exact: the function exists and is tested (`service.rs:179-180`), it just has no command and no button.

**What a project can hold**

| Thing | Held? | How it gets in | Evidence |
|---|---|---|---|
| Title | yes, immutable | set at creation | no rename anywhere (`store.rs` has insert/delete/list/get only) |
| GitHub issue/PR identity | yes, exactly one, and it *is* the project | sync | `001_core.sql` work_items(url, repo, number, kind) |
| Folder | **no** | — | B4 |
| Several folders | no | — | — |
| Git worktree | yes, one | "Create worktree" (fails with a git error on a non-repo folder; offered anyway) | `ProjectView.tsx:191`, `service.rs:94-108` |
| Sessions | yes | started from the project, forked from one of its sessions, or the one promoted session | `agents.rs:169-171,207`, `service.rs:82` |
| Artifacts | yes | agent `publish_artifact` from a project session; CLI `artifact publish --item` | `server.rs:119-131,137-143` |
| Notes | canvas only | `n` on the canvas | `Canvas.tsx:391` |
| Links | canvas only, bare URL | canvas toolbar | `Canvas.tsx:146-149,450` |
| Documents / files | **no** | — | — |
| Description / goal | no | — | — |

**Attaching and moving sessions**

| Action | Status | Evidence |
|---|---|---|
| New session inside a project | works | `ProjectView.tsx:185`, `App.tsx:92-97` |
| Loose session → new project | works (promote) | above |
| Loose session → **existing** project | **missing**. `promote` always creates a new item. | `service.rs:60-88` |
| Session from project X → project Y | **missing**. `promote` bails "already belongs to work item" | `service.rs:65-67` |
| Detach a session from its project | missing in UI/CLI (happens only as a side effect of `item remove`) | `store.rs:62` |
| Primitive that would do all three | exists: `SessionService::set_field(id, "work_item_id", …)` | `crates/core/src/sessions.rs:97-106` |

One more consequence: once a session is in a project, every menu that could reorganise it disappears (`SessionView.tsx:50-51`; the Dashboard session rows have no menu at all, `ProjectView.tsx:64-74`).

---

## Flow D — the knowledge side

| # | Question | Answer | Status | Evidence |
|---|---|---|---|---|
| D1 | Create a note directly in a project? | Only as a canvas box: plain text, 260×160, no title, not markdown, not on the Dashboard, DB-only. | weak | `Canvas.tsx:134-152`, `canvas.rs:126-135` |
| D2 | Create a doc/artifact directly? | No UI. CLI: `cockpit artifact publish --title … --file … [--item id]`. | backend only | `crates/agents/src/cli.rs:31-50,140-148`; exercised |
| D3 | Edit an artifact? | No. Rendered markdown only. The agent can republish under the same title to replace it. | missing | `Artifacts.tsx:12-16`, `server.rs:123-126` |
| D4 | Rename / delete an artifact? | No. | missing | no command |
| D5 | Artifact with no session and no project (CLI publish outside a session) | Row is written, file is written, and it is unreachable from the app forever. Exercised: "Loose" row with both ids NULL. | orphan | `agents.rs:236` |
| D6 | Link two things? | On one project's canvas: drag a handle from box to box. Unlabelled, undirected in meaning, same canvas only. Nothing links across projects; artifacts/notes cannot reference each other. | partial | `Canvas.tsx:348-352`, `canvas.rs:153-168` |
| D7 | Put an existing session/artifact/file from elsewhere on a canvas? | No. Data boxes come only from the project's own rows. | missing | `canvas.rs:125-127` |
| D8 | Canvas for a loose session? | No canvas without a project. | by design | `ProjectView.tsx:199` |
| D9 | Explainers | The `explain` skill publishes an artifact via MCP. Works only when the MCP server is registered user-wide by `scripts/install.sh`. Not exercised here. | depends on install | `skills/explain/SKILL.md`, `scripts/install.sh:47` |
| D10 | What does Search search? | See table below. | — | — |

**What "Search" (sidebar button, ⌘K) actually matches** — `CommandPalette.tsx:60-88`. It filters one in-memory list by substring on `label + hint`, shows the first 12.

| Thing | Searched? | Probe result (mock) |
|---|---|---|
| Commands, "Go to …", recent folders | yes, and they come first; with an empty query the 12 rows are all commands, zero work | `''` → 12 commands |
| Project titles | yes | `handbook` → 1 hit |
| Loose-session titles (first prompt ≤140 chars) | yes | `regex` → 1 hit |
| **Sessions inside a project** | **no** — `buildEntries` folds them into the project (`model.ts:102`) | `offset fallback` (a titled session in a project) → "No results" |
| Folder / repo name | no (`placeFull` is only a tooltip, `CommandPalette.tsx:80`) | `ledger-api` → "No results" |
| Artifact titles or bodies | no | `flow` → only "Go to Workflows" |
| Canvas notes and links | no | — |
| Transcript text (questions after the first, any answer) | no | — |
| Archived anything | no (`sessions_list`/`work_items_list` exclude archived) | — |
| Backend full-text index | none (no FTS table, no search command, no `cockpit search`) | grep: no `fts5`/`MATCH` |

"Search" is a command palette with titles appended. For a knowledge tool it finds nothing you learned.

---

## Flow E — coming back after a week

| # | Step | What happens | Status | Evidence |
|---|---|---|---|---|
| E1 | Recent | 30 most recently updated entries; a project is one row; no dates, no grouping (Today / Last week), no filter. | works, thin | `Sidebar.tsx:18,76-81` |
| E2 | Session names | `sessions.title` if set, else first prompt (140 chars, whitespace-collapsed, prompts starting with `<` skipped), else "New session". The app never sets `title` for a normal session — only workflows (`workflow: x`, which the UI then hides) and forks (`… (fork)`, only if the parent had one). | first-prompt only | `model.ts:60-63`, `agents.rs:113-126,212-215`, `crates/ops/src/workflows/service.rs:348` |
| E3 | Claude Code's own generated titles | Parsed (`ai-title`, `custom-title`, `summary`) and used by `cockpit sessions list`, **ignored by the app**, which asks only for `first_prompt`. | thrown away | `crates/agents/src/claude/transcript.rs:77,109-111` vs `agents.rs:120` |
| E4 | OpenCode session names | Always "New session": `first_prompt` returns `None` for anything but Claude Code. | broken naming | `crates/agents/src/service.rs:98-102` |
| E5 | Rename a session | No. Column is settable (`sessions.rs:98`), no command, no CLI, no UI. | **missing** | grep `rename`: nothing in `app/src` |
| E6 | Rename a project | No. No update statement for manual work items at all. A project promoted from "explain this lookbehind regex and why it b…" keeps whatever was typed in the dialog forever. | **missing** | `store.rs` |
| E7 | Board | Lanes are agent states. After a week everything not running is in Idle or Done, sorted by time, PR tickets, courses and one-off questions interleaved. Cards show no date. Four identical "+ New" buttons, one per lane, each opening the folder picker; a session started from the "Done" lane does not go to Done. | wrong lens for B/C | `WorkView.tsx:55,80-83`, `model.ts:54` |
| E8 | Old sessions | The app loads the newest 500 sessions; older ones silently drop off the board, out of search and out of their project's Dashboard (which filters the same list). Terminal-adopted sessions count toward the 500. | silent cliff | `app/src-tauri/src/commands.rs:19,31-33`, `ProjectView.tsx:117` |
| E9 | Archive | Works for projects and loose sessions; Archived lists both, Restore only. No search, no delete, cannot open an archived item to check what it is before restoring. | works, thin | `ArchivedView.tsx:14-31`, `crates/core/src/archive.rs` |
| E10 | "Remove from recents" vs "Archive" | Two near-identical menu items; the first un-hides itself as soon as the row changes. | redundant | `Sidebar.tsx:33-34`, `model.ts:112` |
| E11 | Sessions you ran in a terminal | Every `claude` run in any terminal is adopted and lands on the board and in Recent next to your projects. | noise for A/B | `crates/cli/src/main.rs:79` |

---

## Findings, prioritised

Sizes: S ≤ half a day, M 1–2 days, L 3+ days.

### P0 — blocks the flow

**P0-1. No way to ask a question without picking a folder.**
- Experience: New → folder picker; cancel → nothing happens. A learner with no repo cannot start.
- Cause: `App.tsx:96-97` always calls `pickFolder()` and drops a null result; `agents.rs:135-139` already supports `cwd: None` (scratch folder).
- Fix (S): "New" starts a session with `cwd: null` immediately and focuses the composer. Folder becomes an optional chip in the composer ("No folder ▾" → pick folder / recent folders / a project). Keep `c` = new chat, add `⇧C` = new chat in folder. Backend: none. Also show a real empty state on first launch: a composer on the home screen that creates the session on first send (fixes P1-4 too).

**P0-2. A project cannot be created; it can only be promoted from a session.**
- Experience: "I can't create a new project and have to start from a session."
- Cause: `WorkItemService::create` (`service.rs:36`) has no Tauri command and no `api.ts` entry; the only UI path is `PromoteDialog`.
- Fix (S): add `work_item_create { title, folder? }` command + `api.workItemCreate`; "New project" in the sidebar next to New, in the palette, and as the board's single create button. Dialog: name, optional folder (see P0-3). Land on the project Dashboard with a composer.

**P0-3. A project has no folder, no documents, no resources.**
- Experience: a course cannot hold its PDFs/notes folder; every new session in a manual project re-opens the folder picker; nothing tells the agent where the material is.
- Cause: `work_items` has only `title/url/repo/number/status`; `promote` copies `repo` not `cwd` (`service.rs:75`); `startSession` looks only for a worktree path (`App.tsx:95`); no resource table.
- Fix (M): `project_resources` table (see model below) with kinds `folder | file | url`; first folder is the default cwd. `startSession(item)` uses it without asking. Promote stores the session's cwd as the project folder. Dashboard gets a "Files & links" section with Add folder / Add file / Add link (native picker, drag-drop). Sidecar: pass the other folders as `additionalDirectories` (`sidecar/claude/index.ts:209`) and prepend a one-line resource list to the first prompt of a project session.

**P0-4. Sessions cannot be attached to an existing project or moved between projects.**
- Experience: three loose Q&A sessions about the same course cannot be gathered; a session filed wrong stays wrong. "Make it a project" on each creates three projects.
- Cause: `promote` always inserts a new item and bails if the session has one (`service.rs:60-67`); no other caller of `set_field("work_item_id")`.
- Fix (S): `session_set_project(session_id, work_item_id | null)` command (thin wrapper over `set_field`; reject GitHub-worktree mismatches only if a workspace is set). UI: "Move to project…" submenu (project picker + "New project…" + "No project") on every session menu — sidebar row, board card, session ⋯, and Dashboard session rows (which need a menu at all). Replace "Make it a project" with it.

### P1 — serious friction

**P1-1. Nothing can be renamed.**
- Experience: sessions are named by their first 140 typed characters forever; a project keeps its promote-time title; OpenCode sessions are all "New session".
- Cause: no rename command for either table; app ignores Claude's `ai-title` (`agents.rs:120` vs `transcript.rs:109-111`); `first_prompt` is Claude-only (`service.rs:98-102`).
- Fix (S+S): (a) `session_rename` / `work_item_rename` commands; inline rename on double-click of the tab title / page title, plus "Rename" in every ⋯ menu. (b) `session_prompts` returns `scan.title.or(first_prompt)` so Claude's generated title is used when the user has not renamed. (c) implement `first_prompt` for OpenCode from its first user message.

**P1-2. A good answer cannot be kept.**
- Experience: no copy, no "save as note". Keeping something means asking the agent to publish and hoping the MCP server is installed.
- Cause: `Transcript.tsx` `TextRow` has no actions; artifacts are written only by `Tools::publish_artifact`; app sessions get no `mcpServers` (`agents.rs:161`).
- Fix (M): hover actions on an assistant message: Copy, "Save as note". `artifact_create { title, markdown, session_id?, work_item_id? }` command reusing `publish_artifact`'s file+row logic (title prefilled from the first heading). Also pass the cockpit MCP server in `StartOpts.mcp_servers` for app-started sessions so `publish_artifact`/explainers work without `install.sh`.

**P1-3. Artifacts are read-only, uncreatable by the user, and unfindable.**
- Experience: cannot write a note/doc in a project, cannot fix a typo in an explainer, cannot find an artifact except through its session; a CLI-published artifact with no session is lost.
- Cause: `ArtifactBody` renders only; no create/update/delete command; `artifacts_list` needs a session or item id (`agents.rs:236`).
- Fix (M): "New note" on the Dashboard and canvas creates a user artifact (markdown file) and opens it in a tab with a plain textarea editor + preview toggle; `artifact_update`, `artifact_rename`, `artifact_delete`. A global "Notes" list (all artifacts, newest first, with project/session shown). Canvas "note" boxes become artifact boxes (one notes system, files the agent can read).

**P1-4. Search does not search knowledge.**
- Experience: you remember the answer mentioned "amortized"; Search returns "No results". A session inside a project cannot be found by its own title. Archived work cannot be found.
- Cause: `CommandPalette.tsx:80-86` substring-filters entry titles; `buildEntries` hides project sessions (`model.ts:102`); no index.
- Fix: step 1 (S): add project sessions, artifact titles, canvas notes, folder/repo names and archived rows to the palette list; rank work above commands once a query is typed; raise the cap. Step 2 (M): `search(query)` command backed by SQLite FTS5 over session title + user prompts + assistant text (filled incrementally by the existing transcript reader on the drain job) and artifact bodies; results grouped Projects / Sessions / Notes with a snippet. No vector DB needed (stays inside the "light on RAM" rule).

**P1-5. Clicking New creates a permanent empty session.**
- Experience: abandoned "New session" rows pile up in Idle and Recent.
- Cause: `startSessionIn` calls `sessionStart` with `prompt: ""` before anything is typed (`App.tsx:83`); `agents.rs:164-168` writes the row.
- Fix (S): draft route (`#/new[?project=…]`) that shows the composer and calls `sessionStart` with the first message on send. Backend already handles a non-empty first prompt. Until then: auto-delete sessions that never received a message when navigated away from.

**P1-6. The board is the wrong home for courses and personal projects.**
- Experience: lanes are agent states; a course sits in "Idle" between a merged-PR ticket and a regex question; no way to see "my projects".
- Cause: `WorkView.tsx:55` groups everything by `Entry.group`.
- Fix (M): keep Needs you / Running as the board's top strip (that is what state is for). Below it, replace Idle/Done with **Projects** (pinned first, then recent; a kind filter: GitHub / Personal) and **Chats** (loose sessions). Sidebar: a "Projects" section above Recent with pinned projects.

**P1-7. Sessions inside a project cannot be managed.**
- Experience: cannot archive, rename or move a single session in a 40-session course.
- Cause: `SessionView.tsx:50-51` gates Archive/Promote on `!work_item_id`; Dashboard rows have no menu.
- Fix (S): drop the gate for Archive; add the row menu (Rename, Move to project…, Archive, Fork). `canvas.rs:63` should skip archived sessions.

### P2 — polish

| # | What the user sees | Cause | Fix |
|---|---|---|---|
| P2-1 | Loose session page shows no title | `SessionView.tsx:44-55` has only icon buttons | Title in `session-top`, double-click to rename (S) |
| P2-2 | "Give it a git worktree" and "Create worktree" offered for non-git folders and non-repo projects, then fail | `dialogs.tsx:48`, `ProjectView.tsx:191`, `WorkView.tsx:41` | Offer only when the folder is a git repo (cheap `git rev-parse` in `workspaces_list` shape) (S) |
| P2-3 | Older than the newest 500 sessions vanish without a word | `commands.rs:19` | Page the list; project Dashboard should query by `work_item_id`, not filter the global 500 (S) |
| P2-4 | Canvas opens slowly on a long project | `Canvas.tsx:62` reads each session's whole transcript for a 6-line preview | `transcript_tail(session_id, n)` command, or store `sessions.summary` (already a column, never written) (S) |
| P2-5 | Same-title artifact published from two folders shows twice in one project | identity is path (`server.rs:123`) | Upsert on `(work_item_id, title)` when a project is known (S) |
| P2-6 | `item remove` leaves artifact files on disk; `publish` outside a session makes an unreachable row | `store.rs:61`, `server.rs:128-131` | Remove files with rows; global Notes list (P1-3) makes orphans reachable (S) |
| P2-7 | No dates on Recent rows or board cards | `Sidebar.tsx:24-26`, `WorkView.tsx:24-36` | `relTime` on hover/right edge; group Recent by Today / This week / Older (S) |
| P2-8 | Archived: cannot preview before restore, cannot search, cannot delete | `ArchivedView.tsx` | Open read-only; include in search; "Delete forever" with confirm (S) |
| P2-9 | A manual project can never be "done" | nothing writes `status` for manual items | "Mark done / Reopen" in the project menu (S) |
| P2-10 | Terminal `claude` runs flood Recent | `main.rs:79` adopts everything | Keep adopting, but hide `origin = terminal` from Recent/Chats behind a "From terminal" filter unless it is in a project folder (S) |
| P2-11 | Composer has no attach / model / harness control | `Transcript.tsx:183-217`; `StartSessionRequest.model` always `null` (`App.tsx:83`) | Attach (inserts `@path`, copies outside files into the scratch/project folder), model and harness chips (M) |
| P2-12 | Canvas lines mean nothing in particular and cannot be labelled | `canvas_edges` has no label | Optional label column, or leave as is (S) |

---

## Proposed minimal data model for "Project"

**What a project is:** a named, long-lived container for sessions and the things they read and produce. A GitHub ticket, a course and a personal project are the same object with different resources attached. A session without a project is a *chat*; it is first-class, not a degenerate project.

Keep the `work_items` table (rename nothing in SQL; the UI already says "project"). Add:

```
work_items                       -- = Project
  id, title                      -- title now editable
  status                         -- open | done   (manual: set by the user; GitHub: derived from the linked ticket)
  description TEXT               -- one short "what this is / what I'm doing" note, shown on the Dashboard and given to new sessions
  pinned_at TEXT, archived_at TEXT
  source, kind, url, repo, number  -- kept as is: the *primary* GitHub link, filled by sync (no migration of existing rows)

project_resources                -- NEW: what the project points at
  id, work_item_id
  kind       -- folder | file | url | github
  value      -- absolute path, URL, or owner/repo#n
  label TEXT
  is_primary -- folder only: the default cwd for new sessions
  created_at

artifacts                        -- = Notes & artifacts (existing table)
  + origin   -- agent | user
  + updated_at
  (work_item_id, session_id both nullable; a note may belong to a project with no session, or to a chat)

sessions.work_item_id            -- unchanged, nullable, now freely settable (move / attach / detach)
sessions.title                   -- user rename wins; else harness title; else first prompt
```

Nothing else. No folders-of-projects, no tags, no separate "course" type, no per-kind schema.

**How the three cases fit**

| | GitHub ticket | School course | Personal project |
|---|---|---|---|
| Created by | sync (auto), or "New project" + paste issue/PR URL | "New project" → name + course folder | "New project" → name (+ folder), or "Move to project → New" from a chat |
| Resources | `github` link (primary, synced); worktree stays in `workspaces` | `folder` (primary) + extra `folder`/`file` (PDFs, problem sets) + `url` (course site) | `folder` (the repo or none) + `url`s |
| Session cwd | worktree if one exists, else primary folder | primary folder; other folders as `additionalDirectories` | primary folder, else scratch |
| Notes | explainers (agent) | user notes + agent explainers, as markdown files | same |
| Done | ticket closed/merged | user marks done at term end | user marks done, or never |

**How things get in (every arrow is one UI action)**

- Session → project: start from the project; or "Move to project…" on any session; fork inherits.
- Folder/file/link → project: Dashboard "Add", drag-drop onto the Dashboard, or implicitly (a promoted chat's cwd becomes the primary folder).
- Note → project: "New note"; "Save as note" on an assistant message; agent `publish_artifact`.
- GitHub → project: sync creates it; a URL pasted into "Add link" that parses as an issue/PR becomes a `github` resource (this also fixes the WIRING.md limitation that PRs opened from a manual project are not linked).

**Storage of notes:** when the project has a primary folder, keep today's `<folder>/.cockpit/artifacts/*.md` (agents can read them). When it has none, and for chats, `<cockpit home>/notes/<project-or-session id>/*.md` instead of a throwaway scratch dir.

**Build order:** P0-1 (S) → P0-2 (S) → P0-4 (S) → P1-1 (S) → P0-3 (M) → P1-2/P1-3 (M+M) → P1-4 step 1 (S) → P1-6 (M) → FTS (M).

---

## Remove or simplify

| Remove / change | Why | Where |
|---|---|---|
| The forced folder picker on New | It is the P0. Folder is optional context, as `docs/spec.md` §2 already says ("quick session in any folder (or none)") | `App.tsx:92-97` |
| Four per-lane "+ New" buttons | All do the same thing; none starts work "in" that lane | `WorkView.tsx:80-83` |
| "Make it a project" + `PromoteDialog` | Subsumed by "Move to project… → New project" | `dialogs.tsx`, three menus |
| "Give it a git worktree" checkbox in the promote dialog | Wrong moment, wrong for non-git folders; "Create worktree" already exists on the project | `dialogs.tsx:48-53` |
| "Remove from recents" | Second, weaker Archive that undoes itself; one concept is enough once Recent is grouped by time | `Sidebar.tsx:33`, `CommandPalette.tsx:71`, `archive.rs:50-63`, `kv recents.hidden` |
| "New OpenCode session…" as its own command/menu item (palette, project menu) | Harness is a property of a chat; make it a chip in the composer | `CommandPalette.tsx:66`, `ProjectView.tsx:190` |
| "New session in <folder>" ×5 at the top of the palette | Pushes all work out of the default 12 rows; becomes the composer's folder chip | `CommandPalette.tsx:65` |
| Canvas `note` and `link` node kinds as a separate store | A second notes system that nothing else can see; notes → artifacts, links → `project_resources` shown as boxes | `canvas.rs:9,126-151` |
| Idle and Done lanes | State lanes only earn their place for Needs you / Running | `model.ts:21-26` |
| `sessions.summary` (never written) and `WorkspaceKind::Folder`/`None` (never created) | Dead schema that suggests features which do not exist; either use (`summary` for P2-4, `Folder` superseded by `project_resources`) or drop | `001_core.sql`, `sessions.rs:21` |
