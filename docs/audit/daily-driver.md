# Daily-driver rounds

Each round walks the eleven jobs in the real window (`bun tauri dev`, a temp `COCKPIT_HOME` seeded with three projects,
loose chats and an automation run), logs friction, fixes the worst and re-walks. Severity: blocker / major / minor.
Steps count clicks and keys from wherever the owner already is. Spend is real agent turns (haiku unless noted).

Jobs: J1 PR ticket to a running session with sources · J2 catch up after being away · J3 answer a blocked agent ·
J4 quick learning question, keep the answer · J5 school assignment project (notes, artifacts, no repo) · J6 resume a
personal project after weeks · J7 review an agent's PR and send findings back · J8 automation from a sentence ·
J9 find something old · J10 generate name/description, links, wiki · J11 memory use and pausing a connector.

Defaults taken without the owner (change any of them by saying so):
- Linear is read through the Claude CLI's own Linear connector with one cheap, budgeted, read-only call; nothing is written.

## Round 1 (HEAD 448feb9, before fixes)

Baseline measurement, empty home, 1280×820 window, page title left edge relative to the stage (px):
Work 0 (title touching the stage edge) · Automations and Settings 414 (behind their own list) · Skills, Learnings, Brag,
Archive 262 (centred 720 column) · Home and Agents have no page title. Header heights 40 where present. Three left
edges and no shared rhythm: confirms owner item 1.

Walk on the seeded home (dark appearance, 1280×820). Screens: Home, Work table, ledger-api Overview, Canvas, a finished
session, Automations, Settings ▸ Connectors.

- J1 PR ticket → session with sources: no way to attach the PR or issue to a project; Overview has no sources at all;
  the only route is pasting the URL into a prompt. Steps ≥6 (New › folder › project › paste › send, then nothing links
  back). **blocker** (no connected sources).
  Status (checked on main 8d1f9f1): fixed. A project's Sources (`app/src/views/project/Sources.tsx`, "Add a source")
  attaches the PR or issue; Round 5 J5/J7 walk it.
- J2 catch up: Home leads with the composer, then a full rendered plan document inside the "Review the plan" ask fills
  the screen; finished-unseen is below the fold. **major**. Work shows empty "Running" and "Done" lanes. **major**
  (empty destinations). Work's unlabeled number column ("6", "2", "3") and raw transcript excerpts with backticks.
  **major** (content that serves no job).
- J3 answer a blocked agent: answerable in place on Home and Overview (2 steps). Each ask repeats a "title · project"
  caption. minor.
- J4 learning question: composer on Home works; keeping the answer has no visible action. minor (re-walk later).
- J5 school project: CS 170 HW6 renders as a project with notes (sidebar). OK on structure.
- J6 resume a personal project: trail-journal shows a "Where I left off" note only inside Overview; Work "Ready" row
  shows a raw excerpt. minor.
- J7 review a PR: session shows breadcrumb and tab strip as two bars (fixed in merge 71f91d0, re-walk next round).
- J8 automation: the Automations list pane is empty although dependency-bumps is enabled; the title "Automations" shows
  twice with two "+" buttons; the run row ends in a cost "$0.21". **major**.
- J9 find something old: Search exists; re-walk next round.
- J10 generate: no Generate entry anywhere. **blocker** (feature missing).
  Status (checked on main 8d1f9f1): fixed. Generate menu on the project page (`app/src/views/project/Generate.tsx`,
  ui-check state `menu-generate`); Round 5 J10.
- J11 memory and connectors: Connectors page stuck on "Checking connectors…" (empty list). **blocker**.
  Status (checked on main 8d1f9f1): fixed. Connectors lists (ui-check screen `connectors`); Round 5 J11 walks
  Settings → Memory in 3 steps.
- Look: stage title left edges 0 / 262 / 414 (above); Work title touches the stage edge; "+ New" stacks its icon over
  its label; Canvas opens at 36% with unreadable nodes and no source nodes. **major**.

Spend round 1: 0 real turns.

Fixes this round (branches merged after review): session screen (one header bar, floating panel, shared column,
identity row, slop removed, "no conversation" root cause, 1,000-message cap, selftest selectors, recording titles,
load-independent follow test) — 71f91d0. Spacing system, connectors, sources and Generate: in progress.

## Round 2

Owner rules recorded this round (binding from now on):
- **Density is fixed at the pre-loop size** (cb82a34): text 12/13/14/15/22/28 with line heights 16/18/20/22/28/34,
  sidebar and list-pane rows 30, page list rows and settings rows 40, inputs and toasts 36, composer 104. Do not change
  overall size or density unless the owner asks.
- Page columns are **centred** in the space they own (reading column `--column`, wide pages `--page-wide`).
- Every defect is a class: fix it at the shared component and add it to `bun run ui-check`.

Measured in the real window (1280×820, dev-control DOM reads) after the revert: body 14/20, sidebar rows 30, project
rows 30, Work rows 30 (14/20), Overview title at stage+32, session prose 15/22, composer 104, settings rows 40, project
tab strip 48. The window cannot be made 1440 wide on this display (System Events caps it at 1396×900), so 1440×900 and
1728×1117 are covered by `ui-check` in WebKit (the window's engine) against the mock preview.

Friction found and fixed (all classes, fixed at the shared rule):
- **Hover hides the row** (major, owner report): the open sidebar's rule `.rail[data-open] .menu {display:block;
  width:100%}` was meant for the nav's More pop-up but matched every row's "…", so on hover the "…" (with its own fill)
  covered the whole project row. Scoped the rule to the nav group; the "…" has no fill of its own, the title gives way
  (padding-right on hover) and the row keeps its hover fill while the pointer is on the "…". Screenshots:
  `scratchpad/dd/round-2/hover-sidebar-{light,dark}.png`, `hover-overview-row-*`, `hover-tab-*`.
- **Icons ride high in sidebar rows; selected pill content in its upper half** (major, owner report): `place-items:
  unset` came after `align-items: center` in `.rail[data-open] .rail-btn`, resetting it. Reordered. Icon and label
  centres now equal (were −6px).
- **Pop-up buttons wrap their chevron** (major, owner report): Settings' `.popup` had no style, so the block icon went
  under the value. One shared `.popup` rule: one line, quiet fill, truncates, right-aligned in the row.
- **Off-centre pages** (major, owner report): `.page-inner` had no `margin-inline: auto`; restored.
- Overview: two "…" menus (page and tab strip) → the tab strip's hides on Overview; plan headings inside ask cards are
  now body size; Connected sources rows are single-line ("#60 · Changes requested" on the right); a Linear link stored
  as a web link gets the Linear mark; wiki pages no longer repeat under Notes and artifacts.

ui-check (new, `bun run ui-check`): WebKit, mock preview, 3 sizes × light/dark × sidebar open/closed × 14 screens, plus
hover on the first 12 rows of each screen and 7 click states (panel open, More menu, Generate menu, project menu,
session row menu, Add a source dialog, palette). Classes: single-line controls that wrap, icon/label on different lines
or off-centre (±1.5px), label off its row's centre, trailing badge off-centre, clipped text without an ellipsis, row
heights off their token, gradient fills, page column off-centre (±2px), a hover that covers a row's title or mark.
Negative test: with the three owner-reported bugs put back it reports 232 hover, 66+ centre and 52 wrap defects.
Result on this commit: **0 defects** (full run).

Spend round 2: 0 real turns.

## Round 3

Owner reports this round, each fixed as a class at the shared component, with a ui-check assertion where one fits:
- **Agents page "not efficient"** (major): rebuilt as a compact editor. Avatar (emoji and colour from its menu) and an
  inline name; a one-line description; one row of the composer's chips (model · effort · mode · harness); the
  instructions as the main field; Read-only, Thinking, Starts, Skills and tool lists behind one "Advanced". No Save:
  edits save 0.6 s after the last keystroke, the first save of a burst offers Undo. "Use" opens Home with the agent
  picked. Removed: "Not used yet · starter" meta, last-session card, colour palette row, Revert/Save.
- **Switch** (minor): one `.switch` in app.css, macOS proportions: light knob (`--knob`) inset evenly, token track,
  accent when on.
- **Menus clipped by a pane edge** ("Restore the starters", major): every menu now places itself against the window
  (fixed, kept inside it, flipped above when there is no room; corrected under a transformed ancestor such as the
  floating message box) and closes on scroll. ui-check: a menu must sit inside the window and its labels never cut.
- **Focus rings on click** (major): text fields and the composer never show a ring (fill change instead); keyboard
  focus on other controls is a radius-following halo.
- **Session header** (major): the actual model name ("Opus 5.5", "Sonnet") everywhere instead of "Default
  (recommended)" (one `modelName` helper); the strip has the stage's inset on the right; the diff count sits with the
  panel toggle.
- **Breadcrumb icon stacked over the project name** (found by screenshot, then added to ui-check): `.crumb-project`
  is one line now; ui-check's single-line class now includes links, labels and summaries, and counts lines per text
  run so a two-line row is not a wrap.
- **A stylesheet with an unclosed block** silently dropped every later rule (found on the agents page): the token
  check now fails the build on unbalanced braces.

ui-check on this commit (full: 1280×800, 1440×900, 1728×1117 × light/dark × sidebar open/closed × 14 screens, hovers on
12 rows per screen, 9 click states): 0 defects (one "missing" was the sidebar row menu with the sidebar closed, which
is not a state; the check now skips it). Spend round 3: 0 real turns.

## Round 4

Owner decisions folded in (binding):
- **"delete recording, I think it's useless."** Recording is gone end to end: the panel facet, the Overview list, the
  Settings section and its auto-run setting, the mock data and sample screenshots, `crates/ops/src/recordings`
  (service, store, Playwright launcher, process groups), the `cockpit verify` CLI, twelve Tauri commands, the
  background auto-run thread, the archive/delete cleanup hooks, the selftest step, WIRING/DESIGN mentions. Migration
  `ops_rrw` 3 drops `recordings`, `recording_steps`, `verify_settings` and `rrw_settings` (none had another reader).
  Reviews and PR analysis are untouched. Screenshot folders already on disk under a project's
  `artifacts/recordings/` are left alone (nothing reads them).
- **"wiki tab UI is kinda verbose."** The Wiki tab is the page tree and the page. Removed: the status line, the
  Refresh button, the pages/cost/written line, "Written from", the page's source line, the "Out of date" tag, the
  standing ask box and its "From" caption. Refresh is "Refresh wiki" in the header's Generate menu; Ask, Place on
  canvas, Rebuild and Remove are behind the page's quiet "…". A stale page is a dot after its title (tree and page).
- **"agents: I don't need icons."** No avatar, emoji or colour anywhere: the list rows, the editor header (the avatar
  menu is gone) and the tint tokens. The composer chip and session header already showed the name only.
- **"instead of calling it a brag sheet, just say activity."** Sidebar More, page title, palette ("Go to Activity",
  `g a`), shortcuts heading, export file name (`activity-week.md`), the digest automation's mock copy, DESIGN/WIRING.
  The route is `#/activity` (`#/brag` still lands there); backend names (`brag_*`, `BragService`) stay.

J1 friction fixed: a GitHub pull request picked from the list kept the bare `owner/repo#62` label; the picked title is
now stored on the resource and the tracked item (test: `a_pasted_link_becomes_the_right_kind_of_source`).
Automations with nothing selected now shows the sentence box directly (J8: one step fewer).

ui-check gained the Wiki screen and its "…" menu state (15 screens, 10 click states).

## Round 5

Walked in the real window (own instance, seeded temp home), steps counted from wherever the owner is:

| Job | Path | Steps | Result |
| --- | --- | --- | --- |
| J2 catch up | Home | 1 | Needs you, Finished unseen (Mark all seen), Pull requests, Todos; nothing empty shown |
| J3 answer a blocked agent | Home → Allow | 2 | Card answered in place, toast "Allowed · Open"; session leaves Needs you |
| J4 learning question, keep it | New → send → bookmark "Keep this answer" | 3 | Kept as a note, found again from the palette (structure checked; no real turn spent) |
| J5 school project | sidebar project | 1 | Sessions, Connected sources (course site), files, notes |
| J6 resume personal project | sidebar project → session row | 2 | "Where I left off" note and the last sessions on Overview |
| J7 review a PR, send findings | project → PR source → findings "…" → Have the agent address these | 3 after a review exists | Run review is one more step the first time |
| J9 find something old | ⌘K → type → pick | 3 | Sessions, notes and wiki pages matched "keyset" |
| J10 generate | Generate → Name and description / Links / Wiki | 2 each | 1 haiku turn: 12 s; Links found nothing to add (no model call) |
| J11 memory, pause a connector | Settings → Memory → switch | 3 | Per-connector memory with its pause switch beside it |

Fixed this round (each as a class):
- **Blocker (J3): a session stayed "Needs you" forever after its question was answered** once the process that
  asked had ended (app restart): the sidebar mark stayed while Home had nothing to answer. Answering now settles such a
  session to idle, and the app settles any session waiting on nothing at start (`settle_waits`; test
  `a_session_whose_asker_is_gone_stops_waiting_once_nothing_is_open`).
- **Answer card said the command twice** (body and code block). The body is hidden when it only repeats the evidence;
  ui-check gained a "repeat" class (two text blocks in one card with the same words).
- **J11 took 4 steps and memory was hidden in a menu section label**: Settings → Memory now lists each local
  connector's memory, heaviest first, with its Pause switch (same policy and optimistic store as Connectors).
- **Generate said "Renamed to X" when the name had not changed**: it says "Description updated", or "Name and
  description already fit".
- **Connector captions**: no "Custom" / "Added in your Claude account" filler; Claude Docs, Claude Data and Meetings
  got real one-liners. "Copied. Run  in a terminal." (an empty command slot) reads "Copied. Paste it in a terminal."
- DESIGN.md: scale and density, centring, ui-check, the stripped Wiki, agents by name only, Activity, no Recording.

Spend round 5: 1 real haiku turn (J10 identity). ui-check gained Settings → Memory (16 screens).
