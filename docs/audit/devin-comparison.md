# Devin comparison (2026-12-06)

Design audit only. No product code was changed. This is about layout and interaction patterns; none of
Devin's branding, artwork or copy should be reused.

## 1. Reference inventory

Captured with headless Chrome at 1440 wide (the Chrome extension was not connected). Everything is under
`/private/tmp/claude-501/s/518373981225/scratchpad/devin-ref/` (a scratch folder: copy what you want to keep).

| What | Files | Source |
|---|---|---|
| Landing page, top to bottom, one viewport per file | `devin-home-s00.png` … `devin-home-s09.png`, `devin-home.html` | devin.ai |
| Hero product mock: sidebar + conversation (2x) | `hero-left-2x.png` | devin.ai |
| Hero product mock: conversation + floating PR card with test recording (2x) | `hero-right-2x.png`, `hero-full-t0/5/10/16.png` | devin.ai |
| Sessions list with status lines and nested child sessions | `feat-sessions-2x.png` | devin.ai |
| Test recording with a timed checklist ("Testing 3/12") | `feat-testing-2x.png` | devin.ai |
| Conversation ending in a PR card | `feat-codetest-2x.png`, `feat-alerts-2x.png`, `feat-slack-2x.png` | devin.ai |
| PR review page: analysis, stacked PRs, findings by kind | `feat-review-2x.png` | devin.ai |
| Model picker, wiki, automation trigger builder | `feat-models-2x.png`, `feat-wiki-2x.png`, `feat-automation-2x.png` | devin.ai |
| Real session, full window: sidebar, conversation, workspace tabs (Progress / PR / Computer / Changes) | `docs/first-session-big-t30…t108.png` (8 frames) | docs.devin.ai/get-started/first-run (video frames) |
| Workspace tabs PR / Browser / Shell, with terminal sub-tabs, timeline bar, command history | `docs/tools-big-t3…t20.png` | docs.devin.ai/get-started/devin-intro (video frames) |
| New-session composer, Ask/Agent modes, repo and agent pickers, @-mentions | `docs/get-started_first-run-0…7.png` | docs.devin.ai |
| Session Insights: issue timeline, feedback, knowledge usage | `docs/product-guides_session-insights-0…4.*` | docs.devin.ai |
| Desktop app "command center" and cloud session | `docs/vid-command-center-*.png`, `docs/vid-cloud-session-*.png` | docs.devin.ai/desktop |
| Smaller frames of the same videos | `docs/vid-*.png` | docs.devin.ai |

What I looked at closely: every landing screenshot, the hero crops, sessions, testing, code-and-test, alerts,
review, and the first-session frames at 42s, 52s, 62s, 82s and 108s, the tools frame at 9s, the cloud-session and
command-center frames, and the insights timeline.

Not captured, so nothing below relies on it:
- The live product (it needs a login). The landing hero is a stylised HTML mock; the docs video frames are the real UI.
- The Progress tab with settled content. I only have it empty at the start and mid cross-fade.
- Knowledge and playbooks screens (the docs pages for them were not opened).
- Hover states, transitions and timing. Motion notes are inferred from still frames.
- cognition.ai has no product UI on its home page (company news only); screenshots in `cognition/`, unused.

Measured from the landing mock's CSS: Inter, 13px on an 18px line for rows and body, weight 500 for row titles and
section heads, 12px at 56% black for group labels. White surfaces, a very light grey sidebar, hairline borders.

## 2. Side by side

App state taken from `/private/tmp/claude-501/s/518373981225/scratchpad/shots5/*-light.png`, `docs/DESIGN.md` and `app/src/views`.

| Pattern | Devin | App today | Verdict |
|---|---|---|---|
| Session layout | Three panes: sidebar, a narrow conversation column (about 440px) with its own composer, and a workspace pane that takes the rest. The workspace can be collapsed (conversation alone) or expanded to full. | One centred column. A fixed-width side panel shows one of Inspector, Notes or Terminals, picked from icons at the top right (`SessionView.tsx`). | **Adapt.** DESIGN.md already allows "side panel or tab". Keep the centred column as the resting state; let the panel grow into a real workspace when there is something to show. |
| Workspace tabs | `Progress`, `PR #23`, `Computer`, `Changes`, `+` in one strip; `PR`, `Browser`, `Shell` in the other capture. Tabs appear as the work produces them (the PR tab arrives when the PR opens). | Three separate panels with no tab strip; opening one replaces the other. No Changes or PR view inside a session. | **Adopt** the tab strip and tabs that appear on their own. Skip `Computer`/`Browser`: a local app has no agent desktop to show. |
| How work is shown in the conversation | Agent prose is plain text. All tool activity between two replies folds into one line, "Worked for 1m 48s +29". Opened, it is a flat list of plain phrases: "Read boardReducer.ts", "Searched … for …", "Thoughts ›". The hero mock goes further: "Explored authentication across 3 repositories", "Implemented SSO and organization settings +13 −1". | Each tool call is its own collapsed row ("› Bash `git status --short`"). Ten calls make ten rows. | **Adopt.** Largest gain for the least work, and it removes text. Note the owner banned "7 messages · 3 tool calls, collapsed"; "Worked 1m 48s · +29 −4" is a fact about the work, not about the view, but the owner should confirm it reads as useful. |
| Live progress | One status line at the foot of the conversation with a small animated glyph: "Inspecting kanban-board source and repository status", then "Devin is typing…". The composer's send button becomes stop. | Running state is a dot in the sidebar. Nothing in the column says what the agent is doing now. | **Adopt.** One quiet line, gone when idle. |
| Plan / steps | A `Progress` tab in the workspace, and for testing a checklist with a time per step and three states (done, running, pending) beside the recording. | Nothing. A plan is whatever the agent wrote in prose. | **Adapt.** Show the agent's todo list as a checklist in the workspace when it has one. Do not invent steps when it has none. |
| Shell | A `Shell` tab with sub-tabs per terminal, and a searchable command history table (command, status dot, duration, start time). | Real terminals (xterm) in a side panel. No history of what the agent ran except the transcript rows. | **Skip** the history table (it is table chrome the owner removed elsewhere). Keep terminals as a workspace tab. |
| Editor / diff | `Changes` tab and the PR's Changes sub-tab: one collapsible block per file, +/− counts, "Viewed" checkbox, expand-context controls. | No diff for a session. A unified-diff renderer exists for Learnings (`LearningsView.tsx`). | **Adopt** per-file collapsible diffs with counts. Skip "Viewed" and the context controls at first. |
| Browser / recordings | A recorded desktop with a caption per step and a segmented scrubber; "Go to live". | None. | **Skip.** Not applicable locally. |
| Timeline scrubber | A segmented bar under the workspace with back, forward and "Go to live", replaying the workspace state at any step. | None. | **Skip for now.** Large build; only pays off with a workspace that has state worth replaying. |
| Needs you | Sidebar section "Needs you 2" above everything, grouped by kind ("Pull requests 2"). In the list, state is a coloured phrase under the title: "Review PR" in orange, "PR is ready" in green. A blue dot marks unread. | Orange dot in Recent, an Inbox destination with a count, a card with Allow/Deny at the top of the project dashboard, "Since you were away" on Work. | **Adapt.** The app's answer-in-place cards are better than Devin's. Borrow only the placement: waiting items first in the sidebar, under a "Needs you" label, instead of mixed into Recent. |
| Sessions list | Grouped under named headings with a count ("New Enterprise features 4"). Row is a title plus one status line ("Working · 56 hours", "1 min ⑂1"). Glyph at the left encodes state: dashed spinner while working, PR icon once there is a PR. Child sessions nest under the parent. | Flat "Recent" list, one line, a dot for state. Projects are not visible in it. | **Adopt** grouping by project and the state glyph. **Adapt** the second line: show it only when the session is working or waiting, to stay within "title plus at most one quiet line". |
| PR in the conversation | A card closes the work: title, `repo #number · +9 −14`, one dark button. The session header gains a `#23` chip and the sidebar row a PR icon. | PRs appear on the project dashboard only ("ledger-api #431 · 1 check failed"). The session that opened the PR does not show it. | **Adopt.** Card in the transcript, chip in the session header. Drop the repo path if it repeats the project name. |
| PR view | State pill, title, `main ← branch` chips, file count, +/−, a "Ready to merge" row with Merge, then sub-tabs Changes / Description / Discussion / Commits / Checks / Bugs. | Dashboard rows: PR with one phrase for its state; Activity rows with "Have the agent address this". | **Adapt.** A PR tab in the workspace with header, checks and comments, each failing check or comment keeping the existing "Have the agent address this". No Merge button, no six sub-tabs. |
| Tickets | Sessions start from Slack, Linear, Jira; the source shows as a small icon by the title. | Resources on the dashboard (GitHub issue/PR links). | **Skip.** Already covered; source icons add little for one user. |
| Watching several sessions | The sidebar is the monitor: status lines update in place, groups collapse, parent sessions summarise their children ("⑂1 ✗1"). | Work view (board, catch-up list), project dashboard, canvas. | **Adapt.** Keep board and dashboard; give their session rows the same glyph and status phrase as the sidebar so one vocabulary runs through all three. |
| New session | Centred composer with an Agent/Ask switch, `@` to pick a repo, mode menu. | Centred composer with model and mode menus; folder picker. | **Skip.** Already equivalent and simpler. |
| Composer while running | Placeholder changes to "Guide Devin while it works, or press ⌘↵ to queue". | Static placeholder. | **Adapt.** Change the placeholder while running; no key legend (owner's rule). |
| Review findings | Findings grouped by kind with an icon, a one-line title and `file:line`. | None. | **Skip.** Out of scope. |
| Session insights | After the fact: a vertical timeline with coloured dots and a paragraph per event. | Inspector (context, usage, tools). | **Skip.** Prose-heavy; against "no slop text". |
| Typography | Inter 13/18, weight 500 for titles, 12px grey group labels. Small and even. | IBM Plex Sans, larger rows (about 35px in the sidebar against Devin's 26px). | **Adapt.** Keep Plex. Tighten list rows only (sidebar, dashboard lists); leave the reading column alone. |
| Density | High in lists and the workspace, low in the conversation. | Low everywhere. | **Adopt** that split: dense where you scan, loose where you read. |
| Colour | Neutral white and grey. Colour only carries meaning: green for PR and additions, red for deletions and failures, orange for "review", blue for unread, purple for branches. | Warm off-white; orange, blue and red dots. | **Adapt.** Keep the warm base. Add green/red for diff counts only. |
| Motion | Steps arrive one at a time; tab contents cross-fade; a dashed ring spins while working. | Little. | **Adopt** the working glyph. Skip the rest. |
| Borders and surfaces | Panes divided by hairlines; cards only for the PR and the composer. | Almost no borders; cards for the composer and needs-you. | Same already. A split view needs one hairline between column and workspace. |

## 3. Directions

Cost: S is up to a day, M is two to four days, L is a week or more.

### A. Same column, better rows

The layout stays exactly as it is. Only what sits in the column and the sidebar changes: tool calls fold into one
"Worked" line per turn, a status line shows the current step, a PR card closes the work, and the sidebar puts
waiting items first and groups the rest by project.

Session:
```
┌──────────────┬────────────────────────────────────────────────────────┐
│ New          │ Sonnet ▾  Accept edits ▾  Keyset pagination  #431  ⌘ ▢ ◔ │
│ Search       │                                                          │
│ Work  Inbox  │              ╭ Pick this up where it left off ╮          │
│              │                                                          │
│ Needs you    │        Reading the workspace to see what changed.        │
│ ● Run a migr…│        › Worked 1m 48s  +114 −4                          │
│ ● Border tok…│        Two files changed. I opened a pull request.       │
│              │        ┌──────────────────────────────────────┐          │
│ ledger-api   │        │ Paginate /v2/invoices                │          │
│ ◌ Keyset pag…│        │ #431 · +114 −4            [ Open ]   │          │
│   Offset fal…│        └──────────────────────────────────────┘          │
│ settings     │        ◌ Running the invoice tests                       │
│ ⑂ Dark tokens│        ╭──────────────────────────────────────╮          │
│              │        │ Steer it while it works              │          │
│ Settings     │        ╰──────────────────────────────────────╯          │
└──────────────┴────────────────────────────────────────────────────────┘
```
Project (unchanged layout; rows gain the glyph and phrase):
```
┌──────────────┬─ Dashboard │ Canvas │ + ───────────────────────────────┐
│ (sidebar)    │   Paginate /v2/invoices with keyset cursors             │
│              │   ┌ Run a database migration      [Allow] [Deny] ┐      │
│              │   Sessions                                              │
│              │   ◌ Keyset pagination      Running tests          11m   │
│              │   ⑂ Offset fallback        Checks passed           1h   │
│              │   Pull requests                                         │
│              │   ✗ #431                   1 check failed               │
└──────────────┴─────────────────────────────────────────────────────────┘
```
Cost: S to M. Replaces the per-tool rows in `Transcript.tsx` and the flat Recent list in `Sidebar.tsx`. Nothing is removed.
Limit: there is still nowhere to read a diff or a PR without leaving the session.

### B. Column by default, workspace when there is something to show

Everything in A, plus the side panel becomes a tabbed workspace. A session opens as the centred column. When the
agent changes files or opens a PR, a tab appears at the top right; clicking it (or the PR card, or a "+114 −4"
count) slides the workspace in and the conversation narrows to a left column. Closing it returns to the centred
column. Tabs: Changes, PR, Terminal, Notes. Inspector moves into the "…" menu.

Session, workspace open:
```
┌──────────────┬───────────────────────────┬─────────────────────────────┐
│ Needs you    │ Keyset pagination   #431  │ Changes │ PR #431 │ Term │ +  ⤢ ✕│
│ ● Run a migr…│                           │ ● Open   main ← keyset-cursor  │
│              │ ╭ Pick this up… ╮         │ Paginate /v2/invoices          │
│ ledger-api   │ Reading the workspace.    │ 8 files  +114 −4               │
│ ◌ Keyset pag…│ › Worked 1m 48s +114 −4   │ ✗ test    Have the agent fix   │
│   Offset fal…│ I opened a pull request.  │ ✓ lint                         │
│ settings     │ ┌ Paginate /v2/invoices ┐ │ ann  This cursor is not stable │
│ ⑂ Dark tokens│ │ #431 · +114 −4 [Open] │ │      Have the agent address    │
│              │ └───────────────────────┘ │ ▾ invoices.ts          +96 −2  │
│              │ ◌ Running invoice tests   │   36 + const cursor = …        │
│              │ ╭ Steer it while it works╮│ ▸ invoices.test.ts     +18 −2  │
└──────────────┴───────────────────────────┴─────────────────────────────┘
```
Session, workspace closed: identical to A.

Project: as in A, and a PR row or a session's "+114 −4" opens that session with the matching tab already showing.
```
┌──────────────┬─ Dashboard │ Canvas │ Keyset pagination ✕ │ + ──────────┐
│ (sidebar)    │   Sessions                                              │
│              │   ◌ Keyset pagination   Running tests   +114 −4   11m   │
│              │   Pull requests                                         │
│              │   ✗ #431  1 check failed        → opens session, PR tab │
└──────────────┴─────────────────────────────────────────────────────────┘
```
Cost: M to L. Replaces the three single-purpose side panels (`Inspector`, `Artifacts`, `Terminals` as siblings in
`SessionView.tsx`) with one tabbed pane, and makes the dashboard's Pull requests and Activity lists entry points
rather than the only place PR state lives. Needs a per-session diff from the backend; I saw diff types in
`types.ts` but did not check whether a session-level diff call exists.

### C. Workspace first, with a timeline

The Devin layout taken whole. A session is always split: conversation on the left, workspace on the right opening
on a Progress tab that lists each step as it happens, with a scrubber underneath that replays the diff and
terminal state at any step. The project page becomes a monitor: every session as a live row with its current
step, replacing Dashboard as the first tab.

Session:
```
┌──────────────┬──────────────────────┬──────────────────────────────────┐
│ Needs you    │ Keyset pagination    │ Progress │ Changes │ PR │ Term │ + │
│ ● Run a migr…│ ╭ Pick this up… ╮    │ ✓ Read the workspace       0:12  │
│ ledger-api   │ Reading the workspace│ ✓ Wrote the keyset query   1:05  │
│ ◌ Keyset pag…│ I opened a PR.       │ ◌ Running invoice tests    1:48  │
│   Offset fal…│ ┌ #431 +114 −4 ┐     │ ○ Open the pull request          │
│              │ ◌ Running tests      │                                  │
│              │ ╭ Steer it…     ╮    │ ━━━━━━━━━━━━━●────────  ‹ › ● Live│
└──────────────┴──────────────────────┴──────────────────────────────────┘
```
Project:
```
┌──────────────┬─ Sessions │ Canvas │ + ────────────────────────────────┐
│ (sidebar)    │ ● Run a database migration        [Allow] [Deny]        │
│              │ ◌ Keyset pagination   Running invoice tests   +114 −4   │
│              │ ⑂ Offset fallback     #432 · checks passed     +40 −9   │
│              │ · Cursor edge cases   Idle                              │
└──────────────┴─────────────────────────────────────────────────────────┘
```
Cost: L. Replaces the centred-column session and the Dashboard tab, and needs an event log per session that can
be replayed. It contradicts two decisions in DESIGN.md (one centred column; dashboard always first) and the
Progress list is more text on screen, not less.

## 4. Recommendation: B

B takes the parts of Devin that carry the workflow (folded work, PR card, tabs that appear when the work produces
them, waiting items first) and keeps the owner's resting state of one quiet column. A alone leaves the main gap
open: you cannot review what the agent did without leaving the session. C buys a timeline that a local,
single-user app has little to replay, at the cost of the minimal direction.

Build order. Steps 1 to 4 are direction A and are worth shipping even if the rest is dropped.

1. **Fold tool calls per turn** (S). Consecutive tool rows between two replies become one "Worked 1m 48s · +114 −4"
   line; opened, a flat list of short phrases with file names, never paths. `views/session/Transcript.tsx`.
2. **Status line while running** (S). One line above the composer with the working glyph and the current step;
   placeholder changes while running. `Transcript.tsx`, `Composer.tsx`.
3. **PR card and header chip** (S to M). Card in the transcript where the PR was opened; `#431` chip beside the
   session title.
4. **Sidebar** (M). "Needs you" section first; the rest grouped by project with a count; state glyph (working
   ring, PR, failed) instead of a bare dot; second line only while working or waiting; tighter rows.
   `components/Sidebar.tsx`.
5. **Tabbed workspace pane** (M). One pane with a tab strip, resizable, with expand and close; move Terminal and
   Notes into it; Inspector to the "…" menu. `views/SessionView.tsx`.
6. **Changes tab** (M). One collapsible block per file with +/− counts, reusing the diff renderer in
   `views/LearningsView.tsx`. Confirm the backend can return a session's diff first.
7. **PR tab** (M). State, branches, checks, review comments, each with the existing "Have the agent address
   this". Opens from the card, the chip and the dashboard's PR rows.
8. **One vocabulary for session rows** (S). Dashboard, board cards and canvas boxes use the same glyph and phrase
   as the sidebar. `views/project/Dashboard.tsx`, `views/WorkView.tsx`, `views/project/Canvas.tsx`.
9. **Later, only if wanted**: a checklist tab fed by the agent's own todo list.

Left out on purpose: desktop and browser recordings, the timeline scrubber, command history table, Merge button,
review findings, session insights, source icons.
