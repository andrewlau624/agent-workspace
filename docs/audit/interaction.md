# Interaction audit: Agent Cockpit

Scope: interaction design, information architecture and state, screen by screen. Audit only; no product code was changed.

How it was checked:

- Read all of `app/src`, plus the session paths in `crates/agents`, `crates/core`, `crates/cli`, `sidecar/claude/index.ts` and `app/src-tauri/src/agents.rs`.
- Ran the browser mock (`VITE_COCKPIT_MOCK=all`, port 1433) in headless Chrome and drove it with real mouse, wheel and keyboard input. Items marked **[tested]** were observed there.
- Items marked **[code]** come from reading the code and were not run.
- Not run: the real Tauri app (WKWebView), the real sidecar, real hooks. Where WebKit may differ from Chrome it says so.

Sizes: S = under an hour, M = half a day, L = more than a day.

---

## 1. The three complaints

### 1.1 "Fork and create-a-new-thing-to-continue creates 2 sessions"

The backend does not duplicate rows. A session row is keyed by the harness session id, and the app and the hook path both write that one row (`crates/core/src/sessions.rs:57-66`, `crates/cli/src/main.rs:79-80`). The two entries come from the UI choosing fork as the way to continue.

Every path where continuing makes a second session:

| # | Path | What the user sees | Cause |
|---|---|---|---|
| A | A session started in a terminal, any state except done/failed | The composer is replaced by "Running in your terminal" and one button, "Fork to continue here". Clicking it adds "X (fork)" beside "X" on the board and in Recent. **[tested]**: Idle lane showed "Rebase onto main (fork)" and "Rebase onto main". | `readOnly={session.origin === "terminal" && live}` (`app/src/views/SessionView.tsx:40,56`); the button calls `app.fork` (`app/src/views/session/Transcript.tsx:173-181`); fork inserts a new row titled `"{t} (fork)"` (`app/src-tauri/src/agents.rs:196-212`). |
| B | The same session sitting idle at its prompt, or whose terminal was killed without a `SessionEnd` hook | Still says "Running in your terminal", indefinitely. Fork is the only way forward. | `live` means "state is not done or failed". The hook maps `Stop` to idle (`crates/cli/src/main.rs:47-55`), and nothing checks whether a process still exists. |
| C | A terminal session that ended, opened in the app | The composer works and the first message resumes in place. When that turn finishes the state is idle, so rule A applies again and the composer turns back into "Fork to continue here". **[code]** | Cold `send` resumes any id that has a transcript (`crates/agents/src/claude/adapter.rs:226-231`, `sidecar/claude/index.ts:319-323`). Origin is never rewritten (`crates/core/src/sessions.rs:57-66`), so the session is "terminal" forever. |
| D | "Fork" in the "…" of every session, card and Recent row | A second card or tab with the same title plus "(fork)". In a project's tab strip both tabs truncate to the same text. **[tested]**: two tabs reading "Try offset fallback fo…". | `app/src/App.tsx:104`; menus at `SessionView.tsx:49`, `WorkView.tsx:44`, `Sidebar.tsx:32`. |
| E | Resuming, if the SDK returns a new session id | Would be a real second row: sidecar events keyed to the old id, hooks inserting the new one. | The sidecar never reads the id that comes back (`sidecar/claude/index.ts:276-278`). Whether the SDK keeps the id on `resume` was not checked. Check this first; it is the only backend path that could duplicate. |

What already works and is unused: resume in place. A cold `send` reopens the same transcript under the same id (`index.ts:204,220,310-314`), for app and terminal sessions alike, with no origin guard. `api.sessionResume` exists and nothing calls it (`app/src/api.ts:80,195`). `docs/spec.md:58` says terminal sessions are "read-only until they end; then 'continue here' resumes/forks"; the UI skipped "until they end" and always forks.

A single-session model needs the changes in section 4.

### 1.2 "When I double click on canvas I should be able to move"

Three things are wrong around double-click, all **[tested]**:

1. **Double-click on a box does nothing with a real mouse in Chrome.** `down` captures the pointer on the canvas root (`app/src/views/project/Canvas.tsx:318-322`). Chrome then delivers `click` and `dblclick` to the root, so `open` finds no `[data-node]` and returns (`Canvas.tsx:393-395`). Logged targets: `click:canvas, click:canvas, dblclick:canvas`. With `setPointerCapture` stubbed out, the same double-click edits a note and opens a session. The self-test passes only because synthetic pointers cannot be captured (comment at `Canvas.tsx:321`). WebKit was not tested and may deliver the events to the box.
2. **Where double-click does work, it takes away the ability to move.** On a note it opens a textarea that covers the box (183×77 of 209×96 px) and stops pointer events (`Canvas.tsx:142`). Dragging the note while editing moved it 0 px. On a session or artifact it leaves the canvas for a tab (`Canvas.tsx:396-397`).
3. **Double-click on the background does nothing** (`Canvas.tsx:395`). Miro and FigJam create a note at that point.

Every other gesture is in section 6, with the handler responsible.

### 1.3 "I don't understand the purpose of the Done column"

It has none the user can act on. "Done" means "the CLI process exited", which is unrelated to the work being finished:

- A session becomes `done` on the `SessionEnd` hook (`crates/cli/src/main.rs:53`) or when the sidecar's query ends (`sidecar/claude/index.ts:241`). Typing `/exit` in a terminal moves the card to Done.
- The sidecar closes an idle session after 10 minutes (`index.ts:67,123,127-136`). If the exiting CLI fires `SessionEnd`, an app session lands in Done after ten idle minutes. Not verified.
- A failed session is filed under Done (`app/src/lib/model.ts:54`). **[tested]**: "Bisect flaky upload test" sits in Done with a grey "Failed" chip.
- An open project with one failed session and no running one is filed under Done: `URGENCY` ranks failed above idle and `groupOf("failed")` is `"done"` (`model.ts:53-54,83,94`). **[code]**
- Merged and closed GitHub items also land there (`model.ts:82,93-94`). That is the only case where "Done" is true.
- Nothing ever leaves the column except by manual Archive. It is a pile that grows.
- Sending a message to a Done session resumes it, so Done is not even terminal.

The proposal is in section 5.

---

## 2. Findings by screen

### Shell, sidebar, navigation

- **"More" is dead on its own pages.** On Skills, Brag, Workflows, Learnings or Archived, clicking More does nothing: `showMore` is forced true by the route (`app/src/components/Sidebar.tsx:46,70`). **[tested]**
- **What is under More should not all be there.** Learnings has changes waiting for approval and the inbox excludes them by design (`app/WIRING.md`, Learnings). There is no count, so pending approvals are invisible. Failed workflow runs are in the same position. Archived is where finished work goes, and it is two clicks away.
- **Recent repeats the board.** Same entries, same order, up to 30, including Done (`Sidebar.tsx:18,78`). The only state it shows is the running dot (`Sidebar.tsx:25`); a session waiting on the user looks like an idle one.
- **"New" always opens the folder picker.** DESIGN.md asks for recent folders "one click away". They exist only in the palette (`CommandPalette.tsx:65`): ⌘K, then pick.
- **"Search" is the command palette**, and it matches titles only. Transcript text is not searched.
- **No back or forward.** Routing is hash-based, with no buttons and no ⌘[ / ⌘].
- **The sidebar never collapses on its own.** It stays 256 px at every width (`app.css:31`, no media rule). At the 720 px minimum window the main area is 464 px. The breakpoints at 900 and 560 px measure the window, not the main area (`app.css:289-297`). **[tested]**: at 560 px the main area is 304 px.
- **One error slot.** The banner holds one string; a second error replaces the first; it never times out (`App.tsx:64,201-218`). A load error has no dismiss button and follows the user across every screen (`App.tsx:216`). `hidden.error` is dropped (`App.tsx:116`).
- **No loading state anywhere.** Lists render empty until data arrives. The board shows four empty lanes with blank counts (`WorkView.tsx:73`).

### Board (Work)

- Done column and failed-as-done: section 1.3.
- **Four identical "+ New" buttons.** Each lane's button calls `app.startSession()` (`WorkView.tsx:80`). The new session starts idle whichever lane was clicked.
- **A project cannot be created.** The only routes are GitHub sync or "Make it a project" on an existing session.
- **Empty sessions pile up.** A session row is created the moment a folder is picked, with an empty prompt (`App.tsx:83`). Pick a folder, type nothing, and "New session" stays in Idle. Every untitled empty session carries that same name (`model.ts:62`).
- **Cards look draggable and are not.** Lanes are derived state.
- `j`/`k` walk lane 1 top to bottom, then lane 2 (`WorkView.tsx:56-60`). There is no sideways move.
- "Create worktree" on the card menu runs with no confirmation and no result message (`WorkView.tsx:41`).
- **Archive does not stop anything.** A running session can be archived and keeps running out of sight (`App.tsx:122-134`).

### Project page (tabs, dashboard)

- **Tabs shrink until unreadable and never scroll.** `.tab` is `flex: 0 1 200px; min-width: 0` (`app.css:173`). **[tested]**: at 900 px with five open tabs each is 68 px, an icon and two letters.
- **No reorder, no "reopen closed tab", no ⌘W, no ⌘1–9, no arrow-key movement** between tabs. Middle-click closes. The close button is hidden until hover (`app.css:179-180`).
- Open tabs are kept in `localStorage` (`ProjectView.tsx:115`). That is acceptable; it is not in the database.
- **"+" asks for a folder every time** unless the project has a worktree, even when its sessions already run in one folder (`App.tsx:95-96`). **[tested]** on "Draft the Q1 on-call handbook", whose session runs in `~/notes`.
- **A session inside a project cannot be archived, removed, renamed or detached.** Its menu is "Fork" only (`SessionView.tsx:50-51`). **[tested]**. Old forks and dead sessions stay on the dashboard and canvas for good.
- Nothing can be renamed anywhere: not sessions, not projects.
- "Waiting for you" rows on the dashboard go to the inbox as a whole, not to the item (`ProjectView.tsx:48`).
- Errors from `artifactsList`, `workspacesList`, `workItemPullRequests` and `workItemChecks` are never shown (`ProjectView.tsx:15,38,118,119`).
- An artifact tab has a blank title while it loads (`ProjectView.tsx:149`).

### Session view

- **Typing without clicking the composer fires shortcuts.** Opening an existing session leaves focus on `<body>`; only a new session focuses the composer (`Transcript.tsx:75-78`). **[tested]**: typing "tac" opened Terminals, opened Artifacts, then opened the native folder picker. Nothing reached the draft. Causes: `t`/`a` at `SessionView.tsx:27`, `c` at `App.tsx:163-166`.
- **Stop disappears when there is a draft.** The round button is Stop only while the draft is empty (`Transcript.tsx:207-215`). **[tested]**. The other Stop is inside "…" (`SessionView.tsx:52`). No key stops a run; Esc only blurs.
- **Stop is offered where it cannot work.** For a session the sidecar does not host, `interrupt` returns Ok and does nothing (`sidecar/claude/index.ts:338-341`, `adapter.rs:246-249`). That covers every terminal session.
- **A failed send loses the message.** The draft is cleared before the call resolves (`Transcript.tsx:131-132`). There is no pending bubble; the user's text appears only when the transcript tail delivers it.
- **A turn that fails says nothing.** `send` returns as soon as the message is queued (`index.ts:324-326`). A turn error sets the row to idle and emits `finished{error}`, which `apply` ignores (`crates/agents/src/service.rs:170`). A crash sets `failed` with no message stored. The user sees the dots stop.
- **A transcript that cannot be followed is a blank page.** The error goes to `console.error` (`app/src/api.ts:183`).
- **Sidecar missing or not installed.** `session_start` rejects and the banner shows the raw chain, including a filesystem path: ``sidecar dependencies are not installed: run `bun install` in {dir}`` (`crates/agents/src/claude/sidecar.rs:60`). DESIGN.md bans paths in the UI. There is no retry and no install progress.
- **"This session no longer exists"** appears after 3 s whenever the row is not in the list yet (`SessionView.tsx:32-36`).
- **"Waiting for you" is a link to the inbox** (`Transcript.tsx:167-172`). The canvas answers the same request in place; the session itself cannot.
- **Running state after quit is stale.** Shutdown clears the live set and emits no state (`adapter.rs:63-65`); nothing reconciles at boot. A session that was working when the app quit can show the running dot until someone sends to it. **[code]**
- Tool calls are one row each with no grouping. Thinking is rendered as a tool row named "Thinking" (`Transcript.tsx:25`). A failed tool row is the same grey as the rest, because every tone class is `--ink-3` (`app.css:28`).
- The composer grows with newlines only, not with wrapped text (`Transcript.tsx:194`).
- No model or permission-mode choice exists: both are always `null` (`App.tsx:83`).
- A loose session shows no title, folder or branch anywhere on screen.
- Long transcripts are virtualised and there is a jump-to-latest button. There is no find in transcript.

### Terminals panel

- **The panel closes whenever the tab changes.** Its state is local (`SessionView.tsx:25`) and the view is remounted per tab (`ProjectView.tsx:202`).
- **Below 900 px it covers the project tab strip.** `.side-panel` becomes `position: absolute; inset: 0` against `.main` (`app.css:291`). **[tested]** at 820 px: Dashboard, Canvas and the session tabs are gone until the panel is closed.
- Opening the panel with no terminal starts a shell (`Terminals.tsx:93-99`). A stray `t` spawns a process that lives until closed, and nothing outside the panel shows that shells are alive.
- Width is fixed (`app.css:224`). No drag to resize.
- Labels are positional ("Shell 2" becomes "Shell 1" when the first closes) (`Terminals.tsx:16`).
- Theme colours are read once at creation (`Terminals.tsx:35`).
- A failed attach is logged to the console only (`api.ts:211`).

### Artifacts panel and tab

- The session's panel lists the whole project's artifacts as well (`Artifacts.tsx:20`).
- No way to open an artifact as a tab from the panel, copy it, or see that it changed.
- Panel tabs do not shrink and the scrollbar is hidden (`app.css:174,225`).
- A mermaid artifact previews as source text on the canvas (`Canvas.tsx:82`).

### Inbox

- **Single keys act with no confirmation and no undo**: `a` allows a tool call, `d` denies, `e` dismisses, and dismiss cancels the agent's request (`InboxView.tsx:191-199`). **[tested]**: `a` then `e` removed two items.
- **After an answer the next item is selected and armed at once** (`InboxView.tsx:83`). A double tap of `a` allows two different permissions.
- "Dismiss" understates what it does (it cancels the request for the agent).
- An error loading the Closed lane reads as "Nothing closed" (`InboxView.tsx:32,51`).

### Learnings, Skills, Brag, Workflows

- Learnings: `a` applies, `x` dismisses, `u` undoes (a git revert) on one key each (`LearningsView.tsx:105-109`). `busy` is shared, so one action disables every row. Waiting rows carry inline Apply and Dismiss buttons (`LearningsView.tsx:58-63`); DESIGN.md puts secondary actions in "…".
- Skills: "Unused for 30 days" rows and "Earlier session" run rows highlight on hover with a pointer cursor and do nothing (`SkillsView.tsx:49,109`, `.row` at `app.css:116`). The rating icons are a check and an x; the x reads as delete.
- Brag: `h` hides on one key (`BragView.tsx:226`). The Add dialog closes on any click on the scrim and loses seven fields of input (`ui.tsx:240`).
- Workflows: `r` runs the selected workflow on one key (`WorkflowsView.tsx:105`). A paused workflow cannot be resumed from the UI.
- One-item "…" menus hide the only action: Brag "Export" (`BragView.tsx:238`), Workflows "Validate files" and "Run now" (`WorkflowsView.tsx:108,138`), Learnings "Undo" (`LearningsView.tsx:68`), Archived "Restore" (`ArchivedView.tsx:29`).

### Archived

- **Rows look clickable and are not.** **[tested]**. An archived session cannot be read without restoring it.
- Projects are listed first, then sessions, not by time (`ArchivedView.tsx:14-17`).
- Load errors are dropped; the page is blank (`ArchivedView.tsx:10-11`).

### Command palette and keyboard

- **The palette does not trap focus.** **[tested]**: two Tabs moved focus to a button behind the scrim. `Dialog` has the same gap (`ui.tsx:222-248`).
- **"Keyboard shortcuts" is not in the default list.** The list is capped at 12 (`CommandPalette.tsx:51`) and that row comes later (`CommandPalette.tsx:77`). **[tested]**. Shortcuts are documented only there, so they are undiscoverable unless the user types "key".
- **Session actions are missing from the palette.** **[tested]**: "stop", "terminal", "close tab" and "project" return nothing. DESIGN.md says secondary actions live in "…" or the palette.
- In shortcut mode the rows cannot be run; Enter does nothing (`CommandPalette.tsx:61`).
- Conflicts between single keys:

| Key | Meanings |
|---|---|
| `a` | Session: artifacts panel. Inbox: allow. Learnings: apply. After `g`: Archived. |
| `e` | Inbox: dismiss. Brag: edit. |
| `r` | Inbox: write an answer. Workflows: run now. |
| `l` | Inbox: next lane. After `g`: Learnings. |
| `c` | Everywhere: native folder picker. |

- `g` then a letter has a 900 ms window (`App.tsx:158`). Press `g`, pause, press `a` on the inbox, and a permission is allowed.
- Missing standard keys: ⌘N, ⌘W, ⌘T, ⌘1–9, ⌘[ / ⌘], ⌘F, ⌘. or Esc to stop.

### Dark mode and contrast

Measured from the computed tokens:

| Pair | Light | Dark |
|---|---|---|
| `--ink-3` on `--paper` | 4.59 | 5.45 |
| `--ink-3` on `--fill` (meta text on a hovered or selected row) | **4.16** | 4.78 |
| `--ink-3` on `--raised` (composer placeholder, card text) | 4.99 | **4.43** |
| `--raised` on `--paper` (card against page) | 1.09 | 1.23 |
| `--rule` on `--paper` | 1.21 | 1.25 |

Two pairs fall under 4.5:1. Canvas dots are close to invisible in dark. Nothing else stood out in the dark screenshots of the board, canvas and session.

### Naming

- The same thing is called Work (nav, board title), project (menus, dialog, empty state), item (`#/item/…`, `WorkItem`), and "piece of work" (docs). Pick "project" for the UI.
- Blocked on the user: "Needs you" (lane, inbox tab, tooltip), "Waiting for you" (dashboard heading, composer pill), "Inbox".
- Four verbs for putting something away: Archive, Remove from recents, Dismiss, Hide.
- "Running" on screen, `working` in state; "Brag sheet" in the nav, "Brag" in docs; "Nothing is archived." is the only empty state with a full stop.

---

## 3. Prioritized list

### P0: broken or misleading

| # | What the user experiences | Cause | Fix | Size |
|---|---|---|---|---|
| 1 | Continuing a terminal session forces a fork: two entries for one conversation. | `SessionView.tsx:40,56`; `Transcript.tsx:173-181` | Remove the `readOnly` rule. Composer always on; send resumes in place (section 4). | M |
| 2 | An ended terminal session accepts one message, then locks back to "Fork to continue here". | Same rule; origin never changes (`sessions.rs:57-66`) | Gone with #1. | n/a |
| 3 | Typing in a session without clicking first opens panels and the folder picker. | `SessionView.tsx:27`; `App.tsx:163-166`; `Transcript.tsx:75-78` | Focus the composer on open. Send printable keys to the composer when nothing is focused. Move `t`/`a`/`c` to ⌘-chords. | S |
| 4 | Double-click on a canvas box does nothing (Chrome; WebKit untested). | `Canvas.tsx:318-322,393-395` | Capture only once a drag passes the 3 px threshold, or detect the double-click in `down` with the node id already known. | S |
| 5 | A failed turn shows nothing; a failed send loses the typed message. | `service.rs:170`; `index.ts:266-273`; `Transcript.tsx:131-132` | Store the last error on the session row and render it as a row in the transcript with Retry. Keep the draft until the send resolves. | M |
| 6 | Failed work is filed under Done; an open project with one crashed session is "Done". | `model.ts:53-54,83,94` | Failed goes to Needs you. Done stops being a state lane (section 5). | S |
| 7 | "Done" means "process exited". | `main.rs:53`; `index.ts:241`; `model.ts:54` | Section 5. | M |
| 8 | Sessions show as running after the app quit or crashed. | `adapter.rs:63-65`; no boot reconciliation | On boot, set every working/waiting row that has no live host to idle. | S |
| 9 | Single keys allow tool calls, cancel agent requests, revert learnings and run workflows. | `InboxView.tsx:191-199`; `LearningsView.tsx:105-109`; `WorkflowsView.tsx:105` | Keep single keys for moving. Acting needs ⌘↵ or a second press, and shows an undo for 5 s. Do not auto-arm the next item. | M |
| 10 | A transcript that fails to load is a blank page. | `api.ts:183` | Give `transcriptFollow` an error callback and show an inline error with Retry. | S |

### P1: serious friction

| # | What the user experiences | Cause | Fix | Size |
|---|---|---|---|---|
| 11 | Stop vanishes while a draft exists; no stop key. | `Transcript.tsx:207-215` | Show Stop and Send together while working. Esc Esc or ⌘. stops. | S |
| 12 | Stop does nothing on sessions the app does not host. | `index.ts:338-341`; `adapter.rs:246-249` | Return the `interrupted` flag. Hide Stop when the app is not the host. | S |
| 13 | Permission prompts cannot be answered inside the session. | `Transcript.tsx:167-172` | Render the request above the composer. Reuse one component for inbox, canvas and session. | M |
| 14 | A session in a project cannot be archived, renamed or removed. | `SessionView.tsx:50-51`; `ProjectView.tsx:64-74` | Add "…" to dashboard rows and tabs: Rename, Archive, Remove from project. | M |
| 15 | "+" in a project asks for a folder every time. | `App.tsx:95-96` | Default to the worktree, else the folder of the project's latest session. Picker only when there is neither. | S |
| 16 | Empty "New session" rows pile up. | `App.tsx:83` | Create the row on the first message. | M |
| 17 | Tabs shrink to 68 px; no reorder, ⌘W or reopen. | `app.css:173`; `ProjectView.tsx:155-185` | `min-width: 120px` with horizontal scroll; drag to reorder; ⌘W, ⌘⇧T, ⌘1–9. | M |
| 18 | Terminal panel closes on every tab switch and hides the tab strip under 900 px. | `SessionView.tsx:25`; `app.css:291` | Persist the panel per session. Anchor the overlay to `.session`, not `.main`. | S |
| 19 | Canvas resize downward has no visible effect. | `Canvas.tsx:107` (`maxHeight`) | Stored height is the height, with a fade or scroll for overflow. | S |
| 20 | Canvas: one ⌘-wheel notch jumps 80% to 30%; no space or middle-button pan; no undo; Esc does not deselect. **[tested]** | `Canvas.tsx:280,291,341-353` | Section 6. | M |
| 21 | Canvas boxes for old sessions and artifacts cannot be hidden. | `Canvas.tsx:383-391` | "Hide from canvas" on auto boxes; restore from the "…" menu. | M |
| 22 | Each canvas session box refetches the whole transcript on every session update. | `Canvas.tsx:58-77` | Serve a last-message summary from the backend, or throttle and fetch a tail. | M |
| 23 | Canvas question boxes: multi-question items show no controls; multi-select is sent as one free-text string. | `Canvas.tsx:182-222` | Shared answer component (see #13). | M |
| 24 | Learnings waiting for approval and failed workflows are hidden under More with no count. | `Sidebar.tsx:11-17` | Count badge on the rows; promote Learnings out of More while something waits. | S |
| 25 | "More" cannot be collapsed on its own pages. | `Sidebar.tsx:46,70` | Toggle `more` directly; keep the active row visible. | S |
| 26 | Recent duplicates the board and hides who needs the user. | `Sidebar.tsx:20-39` | Section 5: Recent excludes finished work and marks needs-you. | S |
| 27 | Rows that look clickable do nothing (Archived, unused skills, earlier runs). | `app.css:116`; `ArchivedView.tsx:23`; `SkillsView.tsx:49,109` | Click opens the thing read-only; otherwise drop the pointer and hover. | S |
| 28 | Palette and dialogs let Tab escape; the Add dialog loses input on a stray click. | `CommandPalette.tsx:102`; `ui.tsx:222-248` | Focus trap; scrim click closes only when the form is untouched. | S |
| 29 | Errors are swallowed across the app: failed loads read as empty lists or blank pages. | `api.ts:183,211,214`; `Canvas.tsx:70,80-81`; `ProjectView.tsx:15,38,118,119`; `WorkView.tsx:54`; `ArchivedView.tsx:10-11`; `InboxView.tsx:32` | One `QueryError` line wherever `useQuery` is used; a toast stack in place of the single banner. | M |
| 30 | Sidecar-not-ready shows a raw error with a path. | `sidecar.rs:60`; `App.tsx:86-88` | Map known errors to a short line plus an action ("Still installing… Retry"). | S |
| 31 | Archive hides a running session without stopping it. | `App.tsx:122-134` | Stop first, or refuse while running. | S |
| 32 | The sidebar eats a third of a narrow window. | `app.css:31,289-297` | Auto-collapse under about 900 px; use container queries for the board and split. | S |
| 33 | No project can be created directly; nothing can be renamed. | none exists | "New project" in the palette and on the board header; inline rename. | M |

### P2: polish

| # | Finding | Cause | Fix | Size |
|---|---|---|---|---|
| 34 | Four identical "+ New" buttons. | `WorkView.tsx:80` | One, in the page head. | S |
| 35 | Fork tabs are indistinguishable. | `agents.rs:212`; `app.css:178` | Prefix "↳ " and nest under the parent. | S |
| 36 | "Keyboard shortcuts" is hidden; palette lacks session commands. | `CommandPalette.tsx:51,60-82` | Add "?" to open the list; add context commands (Stop, Fork, Close tab, Terminals, Artifacts, New session here). | S |
| 37 | Tool calls are not grouped; failed tool rows are not distinct. | `Transcript.tsx:18-38`; `app.css:28` | Collapse runs of three or more; give `tone-danger` its colour. | S |
| 38 | Composer does not grow with wrapped text. | `Transcript.tsx:194` | Size from `scrollHeight`. | S |
| 39 | Wheel deltas are lost when several events land before a render. **[tested]**: 10 events of 10 px panned 10 px. | `Canvas.tsx:277-282` | Keep the view in a ref; apply in `requestAnimationFrame`. | S |
| 40 | Every pan and wheel event writes `localStorage`. | `hooks.ts:145` via `Canvas.tsx:232` | Write on gesture end. | S |
| 41 | New notes stack at the viewport centre. | `Canvas.tsx:365-368` | Place at the pointer, or offset from the last. | S |
| 42 | Esc in a note saves; an emptied note is deleted silently. | `Canvas.tsx:143-144,377-378` | Esc cancels; ⌘↵ or click-away saves. | S |
| 43 | Lines always run right edge to left edge and cross boxes; A→B and B→A can both exist. **[tested]** | `Canvas.tsx:46-53,351` | Pick the nearest sides; treat a pair as one line. | M |
| 44 | Fit frames by stored heights and lands at about 60%, where text is 7 px. | `Canvas.tsx:251-259` | Fit to drawn heights; lay out by drawn heights. | S |
| 45 | One-item "…" menus. | see section 2 | A direct icon button. | S |
| 46 | Contrast under 4.5:1 for meta text on hover (light) and on raised surfaces (dark). | `tokens.css:56,92` | Darken light `--ink-3` and lighten dark `--ink-3` by about 3 L. | S |
| 47 | Terminal theme does not follow a theme switch; labels renumber. | `Terminals.tsx:16,35` | Re-apply the theme on change; stable numbers. | S |
| 48 | "This session no longer exists" after 3 s for a session that is still arriving. | `SessionView.tsx:32-36` | Decide from `sessionsGet`, not a timer. | S |
| 49 | Naming drift (section 2, Naming). | several | One glossary: project, session, Needs you, Archive. | S |

---

## 4. Proposed session lifecycle

One conversation is one row, forever. The row is the harness session id, which is already how the database works.

**States the user sees**

| State | Meaning | Set by |
|---|---|---|
| Running | A turn is in progress. | Hook or sidecar activity. |
| Needs you | Blocked on a permission, question or decision; or the last turn failed. | Inbox item open, or last error stored. |
| Ready | The turn finished. Your move. | `Stop` hook, sidecar `result`. |
| Archived | Put away by the user or by the board rules in section 5. | User, or auto-archive. |

`done` is no longer a user-facing state. "The process exited" is kept as an internal fact (`ended_at`) and shown nowhere. `failed` becomes Ready or Needs you with the error text stored on the row.

**Host, a derived fact (not a state)**

- `app`: the sidecar holds the session.
- `terminal`: a hook fired from a terminal process that is still alive (store the pid from `SessionStart`; check it).
- `none`: nobody holds it.

`origin` stays as history ("started in a terminal") and stops gating anything.

**The single continue behaviour**

The composer is always present. Enter sends.

| Host when you press Enter | What happens |
|---|---|
| app | Message is pushed to the live session. |
| none | The session is resumed in place under the same id, then the message is sent. This is what a cold `send` already does. |
| terminal (process alive) | The one exception. The composer shows one line: "Open in a terminal. Exit it there to continue here." No fork button. When the process ends, the composer works. |

**When a fork is justified**

- The user asks for an alternative from a chosen point: "Branch from here" on a message. The sidecar already accepts `upToMessageId` (`index.ts:328-336`); Rust passes only the id (`adapter.rs:242`).
- The user wants a copy while a terminal still owns the original, and says so explicitly.

Never as the way to continue. A fork is shown under its parent (nested on the dashboard, a child line on the canvas, grouped into the parent's card when both are loose). It is not a new top-level card.

**What it needs**

1. Delete the `readOnly` rule and the "Fork to continue here" composer (S).
2. Check whether the SDK keeps the session id on `resume`. If it does not, read the id from `init` and re-key the row instead of letting the hook insert a second one (`index.ts:276-278`) (S to check, M to fix).
3. Record the terminal pid on `SessionStart`; derive `host` (M).
4. Reconcile at boot: rows the app no longer hosts become Ready (S).
5. Store the last error on the row; show it in the transcript (M).
6. Remove "Fork" from card and Recent menus; keep "Branch from here" in the session (S).
7. Drop `api.sessionResume` from the frontend contract, or use it for an explicit "Take over" (S).

---

## 5. Proposed board model

Columns answer "what do I do next", per project.

| Column | Holds | Order |
|---|---|---|
| Needs you | Anything blocked on the user, and anything whose last turn failed. | Longest waiting first. |
| Running | An agent is working. | Most recent first. |
| Ready | The agent finished its turn; review or reply. Replaces Idle. | Most recent first. |

**Done is not a column.** Finished is a fact about the work:

- A GitHub project is finished when its PR is merged or closed, or its issue is closed. It leaves the board on the next sync.
- A manual project or a loose session is finished when the user says so: "Done" on the card (`e`), which archives it.
- A loose session untouched for 7 days is archived automatically.
- A process exiting changes nothing on the board.

**What replaces the column:** one quiet line under the board, "Done this week · 6". Clicking it expands the last seven days of finished work in place (merged PRs with their check result, sessions marked done). After seven days an entry is only in Archived. Archived is renamed "Done" in the sidebar and moves out of More.

Other changes that go with it:

- One "New" in the page head, plus "New project".
- Recent lists only what is on the board, with a mark for Needs you.
- Cards can be dragged to "Done" (the line is a drop target). No other drag.
- A project card shows which of its sessions needs the user, not just a kind chip.

---

## 6. Canvas gesture spec

Tested behaviour today, and what a Figma, Miro or Slashspace user expects.

| Gesture | Today | Should | Handler |
|---|---|---|---|
| Drag a box | Moves; saved. **[tested]** | Same. Add auto-pan near the edge. | `Canvas.tsx:306-308,329-333` |
| Drag the background | Pans. **[tested]** | Same. Shift-drag draws a selection marquee. | `Canvas.tsx:313-317` |
| Space + drag (anywhere) | Over a box it moves the box. **[tested]** | Always pans; cursor becomes a hand. | `Canvas.tsx:290-323` (no space state) |
| Middle-button drag | Nothing. **[tested]** | Pans. | `Canvas.tsx:291` |
| Two-finger scroll / wheel | Pans. **[tested]** | Same. | `Canvas.tsx:281` |
| ⌘ or Ctrl + wheel | Zooms at the pointer; one mouse notch is ×0.37. **[tested]** | Zooms at the pointer; clamp each event to about ±10%. | `Canvas.tsx:280` |
| Pinch | Works in Chrome (ctrl-wheel). WKWebView sends gesture events instead, so probably nothing in the app. Not verified. | Zooms at the pinch centre. Handle `gesturestart`/`gesturechange` as well. | `Canvas.tsx:277-288` |
| ⌘0, ⌘1, ⇧1, ⌘+ / ⌘− | Nothing. | 100%, fit, fit, zoom steps. Clicking the percentage resets to 100%. | none |
| Click a box | Selects it. | Same. Shift-click adds to the selection. | `Canvas.tsx:309` |
| Click the background | Deselects. | Same. | `Canvas.tsx:315` |
| Esc | Nothing. **[tested]** | Deselects; cancels a line or an edit. | none |
| Double-click a session or artifact | Nothing in Chrome; opens a tab without capture. **[tested]** | Opens it as a tab. Enter does the same on a selected box. | `Canvas.tsx:318-322,393-400` |
| Double-click a note | Nothing in Chrome; edits without capture. **[tested]** | Edits the text. The box stays draggable by its edge and by a drag that starts outside the text. | `Canvas.tsx:142,398` |
| Double-click the background | Nothing. **[tested]** | Creates a note at that point, in edit mode. | `Canvas.tsx:395` |
| Drag the corner | Width changes. Height changes only when content overflows, because it is a max-height. **[tested]** | Width and height both change. All four corners. | `Canvas.tsx:107,302-305,334-335` |
| Drag from the side handle to a box | Draws a line. **[tested]** | Same, from any side. | `Canvas.tsx:299-301,336-339,348-352` |
| Drop a line on empty space | Nothing. **[tested]** | Creates a note there, connected. | `Canvas.tsx:349-351` |
| Draw B→A when A→B exists | A second line. **[tested]** | Refused, or flips the direction. | `Canvas.tsx:351` |
| Click a line | Selects only lines the user drew. | Same. Auto lines show why they cannot go. | `Canvas.tsx:384,427-429` |
| ⌫ / Delete | Deletes a selected note, link or user line at once. Does nothing for other boxes. **[tested]** | Same for notes and lines. On a session or artifact box: "Hide from canvas". | `Canvas.tsx:383-391` |
| ⌘Z / ⇧⌘Z | Nothing. **[tested]** | Undo and redo for move, resize, add, delete, connect. | none |
| Arrow keys | Nothing. **[tested]** | Nudge the selection 1 px; 10 px with Shift. | none |
| `n` | Adds a note at the viewport centre; repeated notes stack. | Adds at the pointer. | `Canvas.tsx:365-373,391` |
| Enter / Esc while editing a note | Enter is a new line; ⌘↵ and Esc both save. | ⌘↵ or click-away saves; Esc cancels. | `Canvas.tsx:143-144` |
| Select text in a box | Not possible (`user-select: none`). | Possible while a box is in edit or peek mode. | `app.css:252` |

Fix order: the capture bug (P0 #4), then space and middle-button pan, zoom clamp, Esc, undo, resize.

---

## 7. Things to remove

**From the UI**

- "Fork to continue here" and the "Running in your terminal" composer (`Transcript.tsx:173-181`).
- "Fork" from card and Recent menus (`WorkView.tsx:44`, `Sidebar.tsx:32`).
- The Done lane (`model.ts:21-26`).
- Three of the four "+ New" buttons (`WorkView.tsx:80`).
- Single-key `c`, `t`, `a` as they stand, and single-key actions that change something (`App.tsx:163-166`, `SessionView.tsx:27`, `InboxView.tsx:194-196`, `LearningsView.tsx:105-109`, `WorkflowsView.tsx:105`, `BragView.tsx:226`).
- The second Stop in the session "…" once Stop is always on the composer (`SessionView.tsx:52`).
- One-item "…" menus (section 2).
- Inline Apply and Dismiss buttons on every waiting learning, if DESIGN.md's rule on per-row buttons is applied strictly (`LearningsView.tsx:58-63`).
- The raw sidecar path in error text (`sidecar.rs:60` as surfaced by `App.tsx:86-88`).
- Mermaid source as a canvas preview (`Canvas.tsx:82`).
- Pointer cursor and hover on rows that do nothing (`app.css:116`).

**Dead or duplicate code in `app/src`**

- `sessionResume`: declared, never called (`api.ts:80,195`).
- `workspaceCreate`: declared, never called (`api.ts:112,226`).
- `sessionsGet`, `appInfo`: used only by the dev self-test.
- `clock` (`lib/model.ts:123`): unused.
- CSS never referenced: `.session-pad` (`app.css:196`), `.spacer`, `.num` (`app.css:22-23`), `.menu-start` and the `align` prop of `Menu` (`app.css:93`, `ui.tsx:132`).
- The tone classes: five names, one colour (`app.css:28`). Either give them colours or delete `STATE_TONE`, `RUN_TONE` and the classes.
- `KIND_LABEL` and `KIND_ICON` entries for `learning` and `digest`, which the inbox never shows (`model.ts:32`, `InboxView.tsx:25`).
- Two inbox-answer implementations with different abilities: `ItemDetail` (`InboxView.tsx:176-276`) and `Ask` (`Canvas.tsx:178-226`).
- Two worktree menus with the same logic (`WorkView.tsx:41-42`, `ProjectView.tsx:191-192`).
- Four copies of the expandable list (select, toggle, scroll into view): Skills, Brag, Workflows, Learnings.
- Error-to-string written six ways (`App.tsx:60`, `hooks.ts:10`, `Canvas.tsx:242`, `Terminals.tsx:48`, `WorkflowsView.tsx:102,104`, and bare `String(e)` at `SessionView.tsx:52`, `Canvas.tsx:378`, `CommandPalette.tsx:74`).

---

## 8. Inbox interaction

### 8.1 From "a session needs me" to "answered and running again"

Counted from the moment the user is looking at that place. One interaction is one click or one key. **[code]** unless marked.

| Starting place | Steps today | Count | Where the user ends up |
|---|---|---|---|
| macOS notification | The banner comes from `osascript` and belongs to Script Editor; clicking it cannot open the item (`crates/ops/src/notify/service.rs:21-25`, `app/WIRING.md`). Switch to the app by hand, click Inbox, select the item if it is not the oldest, answer. | 3–4 | Inbox. |
| Sidebar | Click Inbox. The oldest item is already selected (`InboxView.tsx:83`). Answer. One more to select a different item. | 2–3 | Inbox. **[tested]** |
| Board card (loose session) | Click card → session. Click the "Waiting for you" pill → inbox as a whole (`Transcript.tsx:167-172`). Select the item. Answer. | 3–4 | Inbox, not the session. |
| Board card (project) | Click card → dashboard. Click the "Waiting for you" row → inbox as a whole (`ProjectView.tsx:48`). Select the item. Answer. | 3–4 | Inbox, not the project. |
| Project dashboard | Click the row → inbox. Select. Answer. | 2–3 | Inbox. |
| Canvas action box | Click Allow, Deny or an option on the box (`Canvas.tsx:178-226`). | 1 | Stays on the canvas. **[tested]** |
| Session view | Click the pill → inbox. Select. Answer. Then navigate back to the session. | 2–3, plus 1–2 to return | Inbox. |

The only one-step path is the canvas, and it is the one with the least information. The session view, where the user has the most context, cannot answer at all. Every link into the inbox lands on the oldest item, not the one that was clicked.

### 8.2 What the user sees when answering

- **Inbox detail** (`InboxView.tsx:201-275`): title, a link to the session, age, the body, and for a permission the tool name with its input. A Bash input shows as the command. Any other tool shows as raw JSON (`InboxView.tsx:57-62`), so an Edit or Write permission is `old_string` / `new_string` as JSON, not a diff.
- None of the conversation is shown. The user cannot see what the agent said just before it asked. For "Run a database migration" the command is enough; for "Which approach?" it usually is not.
- **Canvas action box**: the kind and the title only (`Canvas.tsx:186-187`). No command, no input. Allow is one click on a title. This is approving blind.
- **Board card**: one chip with the kind of the first waiting item (`WorkView.tsx:20,35`). No title of what is asked.

### 8.3 After answering

- The item leaves the list on the next database change. There is no confirmation, no toast, and no sign the session started again.
- The selection index stays, so the next item slides under the cursor and its keys are live at once (`InboxView.tsx:83`). **[tested]**: `a` then `e` cleared two items.
- Focus does not move. The user stays in the inbox; nothing offers the way back to where they came from.
- A failed answer shows in the top banner.

### 8.4 Questions, free text, permissions

- One single-choice question: click an option or press 1–9 and it is sent at once (`InboxView.tsx:132-139`). A "Send" button is still drawn under it.
- Several questions or multi-select: pick, then Send. Free text is an input per question ("Something else"); `r` focuses the first.
- On the canvas: a multi-question item shows no controls; a multi-select question shows one text field and sends a single string (`Canvas.tsx:182-222`).
- Permissions: Allow, Always allow (only when the harness offers suggestions), Deny (`InboxView.tsx:247-260`). "Always allow" applies the harness's suggested rule (`sidecar/claude/index.ts:185`); the button does not say what rule or for how long. There is no "allow for this session" as a separate choice, no key for Always, and no way to deny with a message telling the agent what to do instead.
- A terminal session's item with `answerable: false` shows "Answer it in its terminal." and a Dismiss button (`InboxView.tsx:245`).

### 8.5 Mistakes, and several items from one session

- No undo. The Closed tab shows what was answered (`InboxView.tsx:117-121,268-272`) and nothing there can be changed.
- Dismiss cancels the request for the agent, on one key (`e`), under a word that sounds harmless.
- Items are one flat list, oldest first, across all sessions. Three permissions from one session are three unrelated rows with the session name in grey. They cannot be answered together.

### 8.6 Proposed inbox interaction

**Answer where you are.** One answer component, used in four places: the session view (above the composer), the canvas box, the dashboard row (expands in place), and the inbox. Same content, same keys everywhere.

**What the card shows:**

1. What is asked, in one line.
2. The evidence: a command as a command; a file change as a diff; a question with its options.
3. The agent's last message before asking, two lines, expandable.
4. The session and project name.

**Actions:**

| Kind | Buttons | Keys |
|---|---|---|
| Permission | Allow once · Allow for this session · Always (shows the exact rule) · Deny · "Deny and say why" | `↵` allow once, `⇧↵` session, `⌫` deny |
| Question | Options as buttons; "Something else" field; Send when more than one part | `1–9`, type to answer, `⌘↵` send |
| Decision | Same as question | Same |

Keys work only while the card has focus. Focus is given by clicking or by `j`/`k`, never by an item sliding into place.

**After answering:**

- The card collapses to one line: "Allowed · Undo" for 5 seconds. Undo withdraws the answer if the agent has not consumed it; otherwise it says so.
- In the inbox, the next item becomes visible and is not armed until the user moves to it or presses `j`.
- In the session, canvas or dashboard, the user stays put and sees the session go to Running.

**Several items from one session** are one group under the session's name, with "Allow all 3" when they are all permissions.

**Links into the inbox** carry the item id (`#/inbox/<id>`) and select it.

**Notifications** open the item. That needs the signed-bundle notifier already noted in `app/WIRING.md`.

Target: one interaction from the session, canvas, dashboard and a notification; two from the sidebar and from a board card (open, answer).

Fix sizes: shared component M; inline in session S once the component exists; `#/inbox/<id>` S; undo M; grouping S; evidence as a diff M; notification click-through L.

---

## 9. "I start a job, go AFK, come back"

### 9.1 What the user sees on return today

- **Nothing marks what changed.** There is no "unseen" state anywhere. A session that finished ten minutes ago and one that finished yesterday are two identical cards in Idle.
- **Cards carry no time** (`WorkView.tsx:22-36`). Order within a lane is by last update, and the board gives no other clue.
- **Finished and never-started look the same.** Both are Idle. A job that completed its task and an empty session waiting for a first message share a lane and a look.
- **Failed is in Done**, in grey (section 1.3).
- **The sidebar shows a count only for blocked sessions** (`Sidebar.tsx:51`). Recent shows a dot for running and nothing for finished, failed or blocked.
- **Tabs show a dot for running** and the same chat icon for everything else (`ProjectView.tsx:146,178`).
- **The canvas is the only catch-up surface.** Each session box previews the last lines said (`Canvas.tsx:58-77`). After Fit it is around 60% zoom and unreadable. **[tested]**
- **To learn what a finished job did, the user opens it and reads the end of the transcript.** No summary, no list of files changed, no diff view anywhere in the app. PR check status is on the project dashboard only (`ProjectView.tsx:14-33`).
- **Notifications fire only for blocked sessions** (`crates/ops/src/notify/service.rs:52-61`), each with a sound. A job that finished or failed while the user was away sends nothing. There is no Dock badge.
- **State may be stale** after the app was closed (P0 #8).

Catching up after an hour with five jobs means opening five sessions and scrolling. Acting on them means going to the inbox for each blocked one.

### 9.2 Proposed "since you were away"

Shown at the top of the board when the app regains focus after more than 10 minutes, and whenever something is unseen. It is a list, not a dialog. It goes away entry by entry.

**Order and grouping** (most urgent first; each group is omitted when empty):

| Group | What an entry shows | Acted on in place |
|---|---|---|
| Needs you | The answer card from section 8.6. | Answer. |
| Failed | Title, the error in one line, the last tool call. | Retry · Open · Done. |
| Finished | Title, a two-line summary of the last assistant message, files changed (count), artifacts produced, PR and checks if there is one. | Open · Review changes (diff) · Open artifact · Reply (inline composer) · Done. |
| Still running | Title, what it is doing now (last tool call), how long. | Open · Stop. |

- "Review changes" opens the worktree diff in a tab of the project. This view does not exist yet (L).
- An agent asking to push or open a PR is a permission and appears under Needs you with the diff as evidence.
- "Done" archives the entry (section 5).
- An entry is seen once it has been on screen for a moment or acted on. "Mark all seen" clears the rest.

It needs one new fact per session: `seen_at`. Unseen means `updated_at > seen_at` and the state changed to Ready, Failed or Needs you since.

**Telling states apart at a glance**

One mark, one meaning, the same on the board, the sidebar, tabs and the canvas:

| State | Mark | Colour |
|---|---|---|
| Needs you | Filled dot | Accent |
| Running | Pulsing dot | Run |
| Finished, unseen | Filled dot | Ink |
| Failed | Cross in a circle | Danger |
| Ready, seen | Nothing | n/a |

- Board: lane position plus the mark before the title. Cards gain a quiet time ("12m").
- Sidebar Recent: the mark before the title. Today it has only the running dot.
- Tabs: the mark replaces the chat icon.
- Canvas: the mark in the box's title pill; an unseen box gets the ink outline.

This needs the tone classes to carry colour again (`app.css:28`).

**Notify or stay quiet**

| Event | Banner | Sound | Dock badge |
|---|---|---|---|
| Blocked on the user | Yes | Yes | Count |
| Failed | Yes | No | Count |
| Finished, app not focused, ran longer than 2 minutes | Yes, one line | No | Count |
| Finished, app focused | No | No | No |
| Running, progress, PR check passed | No | No | No |
| PR check failed on the user's PR | Yes | No | Count |
| Several within 30 seconds | One banner: "3 sessions need you" | Once | Count |

Sizes: `seen_at` and the marks M; the away list M; summaries (one model call per finished session, queued, never in a hook) M; diff view L; notification rules S.

---

## 10. Multi-repo and multi-PR projects

### 10.1 Today

- **A project has one repo and at most one worktree.** `WorkItem.repo` is a single value. `create_worktree` returns the existing one if there is one (`crates/ops/src/work_items/service.rs:90-94`). "Create worktree" disappears once one exists (`ProjectView.tsx:191`).
- **"+" picks the first workspace that has a path**, silently (`App.tsx:95`). With two, the user is not asked and not told.
- **Sessions are listed with no repo or branch** on the dashboard (`ProjectView.tsx:64-74`), on tabs, or on canvas boxes. With two repos there is no way to tell which session works where.
- **The board card shows one place**: the item's repo, else the first session's folder (`model.ts:91`).
- **Pull requests**: the dashboard lists the item itself when it is a PR, plus PRs whose head branch matches a session or worktree branch (`app/WIRING.md`). PRs opened from an issue or a manual project are not linked. Each row shows repo, number and a checks line (`ProjectView.tsx:14-33`). There is no roll-up on the card, the tab or the sidebar.
- **Terminals belong to a session's folder** (`Terminals.tsx:74`). The project has no terminal of its own, and the panel does not say which folder it is in.

### 10.2 Proposal

The rule: show the repo only when a project has more than one. A single-repo project looks exactly as it does now.

**Model**

- A project has a list of workspaces (repo, worktree path, branch). The table already allows it; lift the one-worktree rule.
- A project has a list of pull requests, linked by head branch (exists) or attached by hand ("Link pull request…" in the project "…").

**Dashboard**

- Sessions stay one list. With more than one repo, each row gets one quiet chip with the repo name; the branch is the tooltip. No grouping headers until there are more than about eight sessions.
- Pull requests stay one list: repo #number, then one status. Order: failing, pending, passing, merged.
- One roll-up line at the top when there is more than one PR: "3 pull requests · 1 failing". It is the only summary on the page, and it is a link to the failing one.

**Roll-up rule** (card, tab strip, sidebar): the worst wins. Failing check > changes requested > pending > approved and green > merged. The card shows one chip: "2 PRs · 1 failing" or "PR · passing". When every PR is merged or closed the project is finished (section 5).

**"+" new session**

- One workspace: start there. No question.
- More than one: "+" opens a menu of the workspaces (repo name, branch as tooltip), the one used last on top, then "Other folder…". One extra click only in the multi-repo case. ⌘N starts in the last-used one.
- None: the folder of the latest session, else the picker (P1 #15).

**Terminals**

- The panel's tab label is the folder name when the project has more than one ("ledger-api 1", "console 1").
- "+" in the terminal panel follows the same rule as the session "+": the session's own folder first, a menu when the project has several.
- Terminals of all the project's folders are in one panel, not one panel per session, so switching session tabs does not swap the terminals.

**Canvas**

- With more than one repo, a session's title pill carries the repo chip. No swimlanes, no containers.
- A PR is a box of its own only when the user adds it; by default it is a chip on the session that owns the branch.

Sizes: several workspaces per project M; "+" menu S; repo chips S; PR roll-up S; linking PRs by hand M; project-level terminal panel M.

---

## 11. Overall feel: friction by frequency

Rule used: a daily action that takes more than two interactions is a finding. Ordered by how often it happens.

| # | Action | About how often | Today | Smallest change | Size |
|---|---|---|---|---|---|
| 1 | Type a follow-up in a session just opened | 30+/day | Click the composer first, or the keys fire shortcuts (P0 #3). | Focus the composer on open. | S |
| 2 | Answer a permission | 20+/day | 2–4 interactions and a trip to the inbox (section 8.1). | Answer card inside the session. | M |
| 3 | See whether a job finished and what it did | 20+/day | Open the session, scroll to the end. | Unseen mark plus a two-line summary on the card. | M |
| 4 | Switch between two running sessions | 20+/day | Sidebar or tab click; no key. | ⌘1–9 for tabs, ⌃Tab for last used. | S |
| 5 | Continue a session started in a terminal | 10/day | Fork, then two entries to keep track of. | Resume in place (section 4). | M |
| 6 | Start a session in the repo used all day | 10/day | "New" → native picker → navigate → choose: 4 or more. Or ⌘K → arrow → ↵: 3. | "New" shows the last five folders first, picker last. ⌘N repeats the last folder. | S |
| 7 | Start another session in the same project | 10/day | "+" then a folder picker when there is no worktree. | Default to the project's folder (P1 #15). | S |
| 8 | Stop a run | 5–10/day | One click when the draft is empty; "…" → Stop (2) when it is not. No key. | Stop always visible; ⌘. | S |
| 9 | Go back to where you were | 10/day | No back. Find it again in the sidebar. | ⌘[ / ⌘]. | S |
| 10 | Open a terminal beside the session | 5–10/day | One click, but it closes on every tab switch. | Remember the panel per session. | S |
| 11 | Put finished work away | 5–10/day | Hover the card → "…" → Archive: 3. | `e` on a selected card; a Done button on hover. | S |
| 12 | Find a session by something said in it | 3–5/day | Not possible. | Search transcript text in the palette. | M |
| 13 | Tell two tabs apart | constant | Titles truncate to the same text at five tabs. | Minimum tab width, scroll, fork prefix. | S |
| 14 | Read a failure | when it happens | Nothing is shown. | Error row in the transcript (P0 #5). | M |
| 15 | Rename a session or project | 2–3/day | Not possible. | Double-click the tab or the page title. | S |
| 16 | Clean the canvas of old boxes | 1–2/day | Not possible for sessions and artifacts. | "Hide from canvas". | M |

What makes it feel heavy, in one line each:

- **The app sends you elsewhere to act.** Blocked in a session → inbox. Waiting on the dashboard → inbox. Continue a terminal session → a new session.
- **State is ambiguous.** Idle covers finished, never started and abandoned. Done covers exited, failed and merged. Running can be stale.
- **The keyboard is a hazard, not a help.** Letters do things when the user meant to type, and the standard chords (⌘N, ⌘W, ⌘1–9, ⌘[) do nothing.
- **Nothing confirms.** Send, answer, archive, apply and run-now all happen without a visible acknowledgement, and failures surface in one banner or not at all.

The six S-sized changes in rows 1, 4, 6, 7, 8 and 10 remove most of the daily friction and need no model changes.

---

## 12. Not verified

- Anything in the real Tauri window: WKWebView double-click and pinch behaviour, the native folder picker, real terminals.
- Whether the Claude SDK keeps the session id on `resume` (section 1.1, row E).
- Whether closing an idle sidecar session fires `SessionEnd` and so marks the row done (section 1.3).
- Sidecar-missing and send-failure flows were traced in code, not triggered.
- OpenCode sessions.
- A link box's anchor is probably dead in Chrome for the same reason as double-click; inferred, not tested.
