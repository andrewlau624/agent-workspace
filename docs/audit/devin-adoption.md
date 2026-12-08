# Adoption spec: the reference desktop UI and its features

Date: 2026-12-06. Scope: a build spec. No product code was changed to write it.

This builds on `docs/audit/devin-comparison.md` (the older web UI), `factory-comparison.md`, `parity.md`, `interaction.md`, `github-flow.md` and `projects-and-qa.md`. It does not repeat them. Where this document reverses one of their decisions, it says so in section 0.

"The reference" below means the seven screenshots in `docs/design-refs/devin/7.png` to `13.png`. The product's name, logo, bot avatars and artwork never appear in our UI. We take layout, proportions and vocabulary only.

How this was checked:

- All seven reference screenshots were read. Colours were sampled from the pixels. Sizes were measured using the traffic lights as a ruler (12 pt diameter, 20 pt pitch), so every size is an estimate to about ±1 pt.
- Devin's docs were fetched from `https://docs.devin.ai/llms.txt` and the `.md` pages it lists. URLs are in section 3.
- The app was read through `docs/DESIGN.md`, `docs/ARCHITECTURE.md`, `app/WIRING.md`, `App.tsx`, `Sidebar.tsx`, `tokens.css`, the view tree and the current screenshots (board, dashboard, canvas, session with PR tab, automations).
- Not verified: dark mode (the reference shows light only, so the dark tokens here are derived), the Agent SDK option names for per-session MCP servers and tools (check against the sidecar's SDK types before WS2 starts), and the items marked "could not verify" in section 3.

---

## 0. Decisions this reverses, and rules that must change first

The owner's request overrides these earlier decisions. Each needs a deliberate edit, not a silent drift.

| Earlier decision | Where | New position |
|---|---|---|
| Warm off-white paper, IBM Plex Sans, "Copilot-style" | `docs/DESIGN.md` | Neutral white and grey, a grotesque UI face. See section 1 and open decision 1 |
| "No cards inside cards" | `docs/DESIGN.md` | One exception: the recording card inside the floating panel |
| "No counters about the view" | `docs/DESIGN.md` | Counts are allowed beside list-pane section and group labels only ("Needs you 2") |
| Project page is a tab strip; board has lanes | `docs/DESIGN.md` | Tab strip and board are removed. The list pane is the switcher and the board |
| Agent profiles rejected | `factory-comparison.md:371` | Build, as presets stored in the app's own database |
| AutoWiki rejected, `/explain` in its place | `factory-comparison.md:377` | Build a small per-repo wiki on top of the `explain` skill |
| Recordings and video demos rejected | `factory-comparison.md:379`, `devin-comparison.md` | Build step recordings from screenshots. Still no video, no VM |
| MCP config editor rejected | `factory-comparison.md:380`, `parity.md` §6 | Build a connectors screen that calls `claude mcp …` |
| "Do not edit anything under `~/.claude`" | `docs/ARCHITECTURE.md` | Unchanged for the app's own code. The connectors screen runs the Claude CLI, which writes its own config (`~/.claude.json` or the project's `.mcp.json`). See open decision 3 |
| Review findings, session insights, Agent/Ask switch skipped | `devin-comparison.md` | Findings: build. Insights: still skip. Ask: already a mode |

`docs/DESIGN.md` must be rewritten as the first commit of WS0, or every later review will fail against the old rules. The rules that survive unchanged: a row is a title plus at most one quiet line; one heading per screen; secondary actions behind "…"; no coloured left-border stripes; no paths, ids or hashes on screen; empty states of one line; no key legends.

---

## 1. Visual language

### 1.1 Layout regions

```
┌────┬──────────────┬───────────────────────────────────────┬ ─ ─ ─ ─ ─ ─ ─ ┐
│rail│ list pane    │ conversation column                    ┌──────────────┐
│ 52 │ 304          │ flexible, text column max 720          │ floating     │
│    │              │                                        │ panel 480    │
│    │              │                                        │              │
│    │              │                                        └──────────────┘
└────┴──────────────┴───────────────────────────────────────┴ ─ ─ ─ ─ ─ ─ ─ ┘
```

| Region | Size | Surface | Notes |
|---|---|---|---|
| Window | min 960 × 600 | `--chrome` | 12 radius comes from macOS. Title bar is 44 tall, overlaid, holds traffic lights at x 20, then sidebar toggle, back, forward (16 icons, 28 hit boxes, 8 gap), starting at x 84 |
| Rail | 52 wide | `--chrome`, no border | Icons 20, stroke 1.5, in 36 × 36 buttons, 8 radius, 8 gap. Active button fills `--fill-2`; icon switches from `--ink-2` to `--ink`. Top group starts 16 below the title bar. Search sits after a 16 gap. Bottom group is pinned 12 from the bottom |
| List pane | 304 wide, resizable 240 to 400 | `--surface`, 12 radius on its top-left corner only, 1 px `--rule` on the right | Collapses with the sidebar toggle (rail stays). Below 900 window width it overlays with a scrim, as today |
| Conversation | the rest | `--surface` | Header 48 tall. Text column max 720, centred in the space left after the panel. Side padding 32 |
| Floating panel | 480 default, resizable 360 to 720, at most 55% of the window | `--surface`, 20 radius, `--shadow-float` | Inset 12 from the top, right and bottom. It reserves its width; the conversation reflows and never sits underneath it. Below 1100 window width it overlays the conversation |

The reference shows the panel overlapping the window edge. That is a marketing composition. In the app the panel stays inside the window.

### 1.2 Colour tokens

Light values are sampled from the reference. Dark values are derived, because no dark reference exists. Token names keep the current file's roles so call sites change little.

| Token | Light | Dark | Use |
|---|---|---|---|
| `--chrome` | `#f9f9f9` | `#161616` | Window, rail, title bar |
| `--surface` (was `paper`) | `#ffffff` | `#1d1d1d` | List pane, conversation, panel |
| `--raised` | `#ffffff` | `#262626` | Cards, composer, menus |
| `--fill` | `#f5f5f5` | `#2a2a2a` | User bubble, recording card, hover |
| `--fill-2` | `#f0f0f0` | `#323232` | Selected row, chip, rail active |
| `--rule` | `#ececec` | `#303030` | 1 px borders |
| `--ink` | `#191919` | `#ededed` | Text, titles |
| `--ink-2` | `#5c5c5c` | `#b4b4b4` | Rail icons, secondary text |
| `--ink-3` | `#7e7e7e` | `#8a8a8a` | Folded step lines, group labels, counts, timestamps, placeholder |
| `--on-ink` | `#ffffff` | `#191919` | Text on the dark button |
| `--button` | `#303030` | `#ededed` | Primary button and send |
| `--run` | `#467af6` | `#6b93f8` | Running dot, scrubber fill, trigger chip text |
| `--run-tint` | `#f0f4fe` | `#1e2a47` | Trigger chip fill |
| `--ok` | `#49a360` | `#5bb873` | PR open or ready, added lines, tests passed, check circle |
| `--needs` | `#e7934d` | `#eba466` | Review needed, waiting on you |
| `--danger` | `#e24c44` | `#ec6a62` | Failed, removed lines, closed PR |
| `--branch` | `#8f6ed7` | `#a78be3` | Branch-only glyph, merged PR |
| `--link` | `#3e89d1` | `#6aa6e0` | Inline links |
| `--scrim` | `rgb(0 0 0 / .22)` | `rgb(0 0 0 / .5)` | Unchanged |

Colour roles, replacing the header comment in `tokens.css`: blue means "an agent is working"; orange means "waiting on you"; green means "ready or passed"; red means "failed or destroys something"; purple means "a branch with no PR, or merged". The current terracotta accent is retired. Selection is shown by fill, not by colour.

Shadows:

- `--shadow-1`: `0 0 0 1px var(--rule)` (cards are bordered, not lifted).
- `--shadow-2`: `0 4px 16px rgb(0 0 0 / .08), 0 0 0 1px var(--rule)` (menus).
- `--shadow-float`: `0 24px 64px rgb(0 0 0 / .14), 0 2px 8px rgb(0 0 0 / .06)` (the panel). Dark: `0 24px 64px rgb(0 0 0 / .6), 0 0 0 1px var(--rule)`.

### 1.3 Typography

The reference uses a neutral grotesque close to Inter. The spec assumes Inter variable, bundled in the app, with IBM Plex Mono kept for code. See open decision 1.

| Token | Size / line | Weight | Use |
|---|---|---|---|
| `--text-xs` | 12 / 16 | 400 | Timestamps, counts in meta lines |
| `--text-sm` | 13 / 18 | 400 | Group labels, second lines, chips, panel meta |
| `--text-md` | 14 / 20 | 400 | Rows, body, folded step lines, composer |
| `--text-lg` | 15 / 20 | 500 | Pane title, section labels ("Needs you", "Sessions"), author name, card title |
| `--text-xl` | 22 / 28 | 600 | Panel title, page title |
| `--text-2xl` | 28 / 34 | 600 | Home greeting only |

Weights are tokens now: `--w-regular` 400, `--w-medium` 500, `--w-semibold` 600. Numbers in diff counts and timers use tabular figures. Letter spacing is −0.01em at 22 and above, 0 elsewhere.

### 1.4 Radii and spacing

Spacing scale stays (4, 8, 12, 16, 24, 32, 48, 72).

| Token | Value | Use |
|---|---|---|
| `--r-xs` | 6 | Chips, tags |
| `--r-sm` | 8 | Rows, rail buttons, small buttons |
| `--r-md` | 12 | Recording card, trigger rows, list pane corner |
| `--r-lg` | 14 | PR card, user bubble |
| `--r-xl` | 18 | Composer |
| `--r-2xl` | 20 | Floating panel |
| `--r-full` | 999 | Send button, avatars of people |

### 1.5 Glyph vocabulary

All glyphs are 16 × 16, stroke 1.5, drawn in one new file so the list pane, breadcrumb, cards and panel share them.

| Glyph | Shape | Colour | Meaning |
|---|---|---|---|
| Idle dot | 4 px filled circle, centred | `--ink-3` at 60% | Session exists, nothing happening, read |
| Unread dot | 6 px filled circle | `--run` | Finished or changed since you last opened it |
| Working ring | 12 px ring, 1.5 stroke, dash 2 / 2.5, rotating 1 turn per 1.6 s | `--ink-3` | Agent is running. Stops rotating under reduced motion |
| Needs dot | 6 px filled circle | `--needs` | Blocked on you |
| Failed dot | 6 px filled circle | `--danger` | Last turn failed |
| PR | Two nodes joined, arrow into the lower one | `--ok` open or ready, `--needs` review requested or changes requested, `--danger` closed or checks failed, `--branch` merged, `--ink-3` draft | A pull request |
| Branch | Fork: one node splitting to two | `--branch` | A branch or worktree with no PR yet |
| Child tree | Small tree, parent with two children | `--ink-3` | Breadcrumb mark for a session that has children or is one |
| Clock | Circle with hands | `--ink-3` | Scheduled, or started by an automation |
| Box | Archive box | `--ink-3` | Auto-archive is on |
| Step done | 14 px filled circle with white check | `--ok` | Test step passed |
| Step failed | 14 px filled circle with white cross | `--danger` | Test step failed |
| Step running | 14 px ring, three-quarter arc | `--ink` | Test step in progress |
| Step pending | 14 px dashed ring | `--ink-3` | Test step not started |
| Recording | Camera outline | `--ink` | A test recording |
| Analysis | Three lines with a spark | `--ink-3` | Generated summary |

One row shows at most one leading glyph. Precedence: needs, failed, working, PR, branch, unread, idle.

### 1.6 Component specs

**List pane header.** 48 tall, 20 left padding. Title at `--text-lg` medium. Right side: up to three 28 × 28 icon buttons (new, "…", one view-specific).

**Section label.** `--text-lg` medium, `--ink`, 28 top margin, 8 bottom. Count follows after 6, same size, regular, `--ink-3`. Click folds the section.

**Group label.** `--text-sm` regular, `--ink-3`, 16 top margin, 4 bottom. Count follows after 6. This is a project name under "Sessions", or "Pull requests" under "Needs you". Click opens the project overview; the chevron on hover folds it.

**Session row.** 32 tall, 8 radius, 8 horizontal margin, 12 left padding. Leading glyph in a 16 box, 10 gap, title at `--text-md`, truncated with an ellipsis. Hover fills `--fill`; selected fills `--fill-2`. No trailing content at rest. On hover a "…" button appears at the right.

**Session row with meta line.** 52 tall. Second line at `--text-sm`, 2 below the title, built from parts separated by a middle dot: a state word in its state colour ("PR is ready" green, "Review PR" orange, "Failed" red, "Working" grey), duration ("56 hours", "1 min"), then counted glyphs (PR glyph and count, branch glyph and count, clock, box). Used on the Sessions screen and for parents with children. The home list pane uses the one-line row.

**Child row.** Same as a session row, indented 28. No connector lines.

**Agent row.** 56 tall, 8 radius. Avatar 36 × 36 with 10 radius, 12 gap. Name at `--text-md` medium. Second line at `--text-sm` `--ink-3`: the last line the agent wrote, one line, truncated. Selected fills `--fill`.

**Agent avatar.** Generated, never an image asset from elsewhere: a rounded square in one of eight tints with one of twelve line icons, both chosen in the profile editor. Stored as two small ids.

**Breadcrumb header.** 48 tall, 24 left padding. Avatar 16, agent name medium, chevron 12 in `--ink-3`, child-tree glyph when relevant, session title regular. Then, after 12, tags at `--text-sm` `--ink-3`: model, context used as a percentage, mode. Then connector icons, 14 each, overlapping by 4, at most four and a "+n". Right side: "…" and the panel toggle. The tags are where "not a black box" lives; each opens its menu.

**User message.** Right-aligned bubble, `--fill`, 14 radius, 10 × 16 padding, max 80% of the column. Several bubbles in a row are 8 apart.

**Agent message.** No bubble. Avatar 28 with 8 radius in a 44 gutter, name at `--text-lg` medium, time at `--text-sm` `--ink-3` after 6. Body at `--text-md`, paragraphs 12 apart. The avatar and name appear on the first message of a turn only.

**Folded step line.** 28 tall, aligned with the message text. Chevron 12 in `--ink-3`, 12 gap, a past-tense phrase at `--text-md` `--ink-3`. Optional trailing parts after 8: `+13` in `--ok` and `−1` in `--danger`, or "5 tests passed" in `--ok` (or "2 tests failed" in `--danger`). Click expands the steps in place. A turn summary line reads "Worked for 1 min · 18 tests passed +13 −1". The phrase comes from grouping consecutive tool calls by kind: read and search calls become "Explored …", edits become "Implemented …" or "Edited n files", test and verify runs become "Tested …". The current `Work.tsx` folding already groups per turn; this adds the per-kind split and the trailing parts.

**PR card.** Inside the column. `--raised`, 1 px `--rule`, 14 radius, 20 padding. Title at `--text-lg` medium. Meta line 4 below at `--text-sm`: PR glyph in state colour, repo and number in `--ink-3`, middle dot, `+9` green, `−14` red. Button 14 below: "View pull request", 30 tall, 8 radius, `--button` fill, `--on-ink` text at `--text-sm` medium, 12 horizontal padding. The button opens the panel's PR tab, not the browser.

**Composer.** `--raised`, 1 px `--rule`, 18 radius, min height 104, pinned 16 above the bottom of the column, same width as the text column plus 80. Text area: 16 × 20 padding, placeholder in `--ink-3`. Bottom row, 40 tall, 12 side padding. Left: attach (+), then session settings (two sliders). Right: effort label as text in `--ink-3` (for example "High"), then the send control. The send control is a 56 × 30 pill in `--button`: an up arrow on the left 32, a 1 px divider at 15% white, a chevron on the right 24 that opens "Send and queue", "Send as a new child session", "Send in plan mode". While running, the arrow becomes a stop square. The settings button opens one popover with model, effort, permission mode, harness (Claude Code or OpenCode) and folder. No microphone and no waveform button; see section 3.

**Floating panel.** As in 1.1. Internal padding 24. Tab row at the top, 40 tall: text tabs at `--text-sm` medium, `--ink-3`, the selected one in `--ink` on a `--fill-2` pill of 8 radius. Tabs: PR, Changes, Tests, Terminal, Notes. Inspector sits behind the panel's "…". A tab with nothing to show is hidden, as today. The Terminal tab removes the panel's inner padding.

**PR header (PR tab).** Line 1 at `--text-sm`: PR glyph and state word ("PR Open") in state colour and medium, middle dot, repo and number in `--ink-3`. Title 8 below at `--text-xl`. Meta row 12 below at `--text-sm` `--ink-3`: author avatar 16 and login, base chip, left arrow, head chip (chips: `--fill-2`, 6 radius, 2 × 8 padding, Plex Mono not used here), "12 files changed", `+8` green, `−14` red.

**Analysis block.** 24 below the header. Label row: analysis glyph and the word "Analysis" at `--text-sm` `--ink-3`. Body 8 below at `--text-md`: one or two sentences, then at most five bullets.

**Recording card.** `--fill`, 12 radius, 8 padding. Header row 36 tall: recording glyph, "Test recording" medium, a context phrase in `--ink-3` ("in Chromium, 1280 × 800"), step counter right-aligned ("2/5"). Frame below: the step's screenshot, 8 radius, fitted to width, letterboxed on `--fill-2`. Caption row under the frame when the panel is wide: step title medium, then the step note in `--ink-3`, with previous and next chevrons at the right.

**Step scrubber.** Under the recording card, 16 below. A row of segments, one per step, equal width, 3 tall, 2 gap, 2 radius. Done segments are `--run`; the current one is filled to the playhead; the rest are `--fill-2`. A failed step's segment is `--danger`. Thumb: 14 circle, white, 1 px `--rule`, soft shadow. Click a segment to jump; left and right arrow keys step; space plays through the frames at one per 1.2 s.

**Test checklist.** Title "Testing 3/12" at `--text-lg` medium. Rows 32 min height, three columns: time offset at `--text-sm` `--ink-3` tabular, 48 wide; step glyph; step title at `--text-md`, wrapping to three lines. Click a row to move the scrubber.

**Trigger chip.** Inline token inside a sentence: `--run-tint` fill, `--run` text, 6 radius, 2 × 8 padding, `--text-md`. Plain words between chips ("at", "in", "and", "is") are `--ink`. Click opens a small menu or a time field.

**Trigger row.** `--raised`, 12 radius, 1 px `--rule`, 16 padding, 56 min height. Leading 20 icon (clock for a schedule, the source's mark for an event), then the sentence of chips. A condition wraps to a second line joined by a quarter-round elbow in `--rule`, beginning with "and".

**Wiki source card.** `--raised`, 12 radius, 1 px `--rule`, 12 × 16 padding, 240 wide. Host mark 20, then three lines: owner at `--text-xs` `--ink-3`, repo at `--text-md` medium, "Synced just now" at `--text-xs` `--ink-3`.

**Wiki tree.** 280 wide. Section names at `--text-sm` `--ink-3`. Pages at `--text-sm` `--ink-2`, 30 tall, indented 16 per level with a 1 px `--rule` guide on the left of nested levels. Selected page: `--fill-2`, 8 radius, `--ink`.

**Motion.** 120 ms for hover and selection, 200 ms for the panel and pane sliding. The panel enters by fading and moving 8 px from the right. Nothing else animates except the working ring.

---

## 2. Information architecture

### 2.1 The rail

| Position | Item | List pane shows | Main column shows |
|---|---|---|---|
| 1 | Home | Needs you (count), Pull requests (count), Sessions grouped by project (count each), Chats | The selected session, or the home composer with "since you were away" |
| 2 | Agents | Agent profiles, then the selected agent's sessions | The agent's latest session, or its profile editor |
| 3 | Reviews | To review, Mine, Reviewed | The selected review |
| 4 | Inbox (bell) | Everything that notified you: All, Unread, Errors | The session the item belongs to, scrolled to the item |
| 5 | Automations | The automation library with state and next run | The builder for the selected automation, and its recent runs |
| 6 | Wiki | Repositories with sync state, then the selected repo's page tree | The page |
| 7 | More (…) | Skills, Learnings, Brag sheet, Connectors, Done | The chosen library screen |
| after a gap | Search | Opens the command palette (⌘K). Not a screen | |
| bottom | Settings, Help | Settings sections | The section |

No account avatar: this is a one-person local app. The bottom slot shows the week's spend as a small ring instead, which opens Settings → Usage.

An unread mark is a 6 px dot at the top-right of a rail icon: orange on Home when something needs you, blue on Inbox for unread, blue on More when Learnings has something waiting.

### 2.2 How the concepts map

| Concept | Where it lives now | Where it goes |
|---|---|---|
| Project (a work item with repos, PRs, sessions) | Sidebar "Projects", project page with tabs | A group under "Sessions" in the Home list pane. Clicking the group label opens the Project overview in the main column |
| Session | Sidebar child row, project tab, full-screen view | A row under its project group. Always opens in the conversation column |
| Child session (fork, parallel run, subagent) | Nested under the Agent row in the transcript | A child row under its parent in the list pane, and a pill bar above the conversation |
| Quick chat (no folder) | "Chats" in the sidebar | "Chats" group, last in the Sessions section |
| Needs you (permission, question, decision) | Sidebar section and Inbox screen | "Needs you" section at the top of the Home list pane. The same items also appear in Inbox |
| PR | Dashboard section, workspace tab, PR card | "Pull requests" under Needs you when it needs action; a PR glyph on the session row; the panel's PR tab; Reviews for PRs you review |
| Agent | Does not exist | A named preset. A session records which preset started it |
| Board lanes | Work screen | Gone. State is the row glyph and the Needs you section |
| Automations | "Workflows" under More | Rail item 5 |
| Artifacts and notes | Notes tab; project dashboard | Panel's Notes tab; Project overview |
| Terminals | Terminal tab | Panel's Terminal tab |
| Wiki | Does not exist | Rail item 6; a "Wiki" link on the Project overview |
| Connectors | Read-only list in Inspector | More → Connectors; connector icons in the breadcrumb |
| Skills, Learnings, Brag, Archived | Sidebar entries under More | More. "Archived" is renamed "Done" |

### 2.3 Wireframes

**Home**

```
┌──┬─────────────────────────┬──────────────────────────────────────────────────────┐
│⌂ │ Home            +  ⋯    │                                                      │
│☻ │                         │                                                      │
│◈ │ Needs you 3             │              Good evening                            │
│♪ │ Pull requests 2         │                                                      │
│↻ │  ⑂ Keyset pagination    │   ┌──────────────────────────────────────────────┐   │
│▤ │  ⑂ Dark mode tokens     │   │ Plan a feature, fix a bug, ask a question    │   │
│⋯ │ Questions 1             │   │                                              │   │
│  │  ● Fix retry reconnect  │   │ +  ⚙  ~/code/console ▾  Builder ▾   High  ➤▾ │   │
│⌕ │                         │   └──────────────────────────────────────────────┘   │
│  │ Sessions                │                                                      │
│  │ console 4               │   Since you were away                                │
│  │  ◌ Keyset pagination    │   ⑂ Keyset pagination   PR is ready · 2 checks ok    │
│  │     · Offset fallback   │   ● Fix retry reconnect asked a question             │
│  │     · Cursor edge cases │   ↻ Morning brief ran, nothing to report             │
│  │  ⑂ Dark mode tokens     │                                                      │
│  │ CS 162 2                │                                                      │
│  │  · Lab 3 scheduler      │                                                      │
│  │ Chats 1                 │                                                      │
│⚙ │  · Benchmark parsers    │                                                      │
│? │                         │                                                      │
│◔ │                         │                                                      │
└──┴─────────────────────────┴──────────────────────────────────────────────────────┘
```

The composer's folder chip and agent chip replace the old New menu, the folder picker and the Draft view. No folder means a quick chat.

**Agents (profiles)**

```
┌──┬─────────────────────────┬──────────────────────────────────────────────────────┐
│  │ Agents          +  ⋯    │ ▣ Reviewer                                    ⋯      │
│  │ ▣ Builder               │                                                      │
│  │   Opened the PR. Tests… │ Name          Reviewer            Avatar  ▣ ▾        │
│  │ ▣ Reviewer        ◀     │ Instructions  ┌──────────────────────────────────┐   │
│  │   Two findings on #431… │ (appended to  │ Review like a senior engineer.   │   │
│  │ ▣ Tester                │  the system   │ Never edit files. Report…        │   │
│  │   5 of 5 steps passed   │  prompt)      └──────────────────────────────────┘   │
│  │ ▣ Study partner         │ Model         Sonnet ▾      Effort   High ▾          │
│  │   Summarised lecture 9  │ Mode          Read only ▾   Harness  Claude Code ▾   │
│  │                         │ Tools         Read, Grep, Bash(gh *)   Edit…         │
│  │ Reviewer's sessions     │ Connectors    ☑ github  ☐ linear  ☐ playwright       │
│  │  ⑂ Review auth changes  │ Skills        ☑ code-review  ☐ explain  ☐ verify-pr  │
│  │  · Review API changes   │ Children      May start child sessions as  Builder ▾ │
│  │                         │                                                      │
│  │                         │ Used 14 times · last used today      New session ➤   │
└──┴─────────────────────────┴──────────────────────────────────────────────────────┘
```

**Session with the right panel (PR tab)**

```
┌──┬──────────────────┬─────────────────────────────────────┬─────────────────────────┐
│  │ Home       +  ⋯  │ ▣ Builder › ⑃ Keyset pagination     │ ╭─────────────────────╮ │
│  │ Needs you 1      │   Sonnet · 41% · Auto  ◍◍◍    ⋯ ▯   │ │ PR Changes Tests    │ │
│  │  ⑂ Keyset pagi…  │                                     │ │ Terminal Notes   ⋯  │ │
│  │                  │            ╭──────────────────────╮ │ │                     │ │
│  │ Sessions         │            │ Paginate /v2/invoices│ │ │ ⑂ PR Open · acme/   │ │
│  │ console 4        │            ╰──────────────────────╯ │ │   console #431      │ │
│  │  ◌ Keyset pagi… ◀│  [ ◌ Offset fallback ] [ ✓ Edge ]   │ │ Paginate invoices   │ │
│  │     · Offset fa… │  › Explored pagination in 2 repos   │ │ ◔ me  main ← feat/  │ │
│  │     · Cursor ed… │  › Implemented keyset cursor +13 −1 │ │ keyset 12 files     │ │
│  │  ⑂ Dark mode     │  ▣ Builder 8:05 PM                  │ │ +8 −14              │ │
│  │                  │    Here's the PR. Cursors are now…  │ │                     │ │
│  │                  │  › Tested paging in the browser     │ │ ≡ Analysis          │ │
│  │                  │    5 tests passed                   │ │ Replaces offset     │ │
│  │                  │  ╭───────────────────────────────╮  │ │ paging with a…      │ │
│  │                  │  │ feat: keyset pagination       │  │ │                     │ │
│  │                  │  │ ⑂ acme/console #431 · +9 −14  │  │ │ ✓ lint   ✗ test     │ │
│  │                  │  │ [View pull request]           │  │ │                     │ │
│  │                  │  ╰───────────────────────────────╯  │ │ ▭ Test recording 2/5│ │
│  │                  │  ╭───────────────────────────────╮  │ │ ┌─────────────────┐ │ │
│  │                  │  │ Message Builder               │  │ │ │   screenshot    │ │ │
│  │                  │  │ +  ⚙                High  ➤▾  │  │ │ └─────────────────┘ │ │
│  │                  │  ╰───────────────────────────────╯  │ │ ━━━ ━━━ ━○─ ─── ─── │ │
│  │                  │                                     │ ╰─────────────────────╯ │
└──┴──────────────────┴─────────────────────────────────────┴─────────────────────────┘
```

The other tabs keep today's content with the new surface:

```
Changes   scope: Last turn ▾ (Uncommitted / Last turn / Branch)   file list → per-file diff,
          comment on a line → the comment becomes a composer attachment
Tests     "Testing 3/5" checklist with times on the left, recording card and scrubber on the right
          when the panel is ≥ 600 wide, stacked otherwise; "Run again" behind ⋯
Terminal  today's xterm tabs, edge to edge
Notes     today's artifacts and notes list → editor
```

**Sessions list with children** (the Home list pane when "Show details" is on, and the Project overview)

```
 Sessions                          +  ⚙  ⋯
 ● Weekly dependency upgrades
   1 min ⑂1 ⑂1 ◷
      ◌ Upgrade React to 19.2
        PR is ready ⑂1 ⑃1
      ◌ Bump Next.js to 16.3
        PR is ready ⑂1 ⑃1
 ◌ Architecture rewrite
   Working · 56 hours · ◷ ▣
 ● Notification panel UX
   Review PR ⑂1
 · Update CSS for mobile
   5 min ⑃1
```

A folded parent rolls its children's PR glyphs up into its own meta line. Only the parent raises a notification.

**Reviews**

```
┌──┬─────────────────────────┬──────────────────────────────────────────────────────┐
│  │ Reviews            ⋯    │ ⑂ PR Open · acme/console #88                         │
│  │ To review 2             │ Retry queue reconnect                                │
│  │  ⑂ Retry queue reconn…  │ ◔ ann  main ← fix/retry  7 files  +120 −31           │
│  │  ⑂ Invoice CSV export   │                                                      │
│  │ Mine 3                  │ ≡ Analysis                                           │
│  │  ⑂ Keyset pagination    │ Reconnects with backoff instead of dropping jobs.    │
│  │    Changes requested    │  • Adds jitter in queue/retry.ts                     │
│  │  ⑂ Dark mode tokens     │  • Changes the default timeout from 5 s to 30 s      │
│  │    Checks failed        │                                                      │
│  │ Reviewed 5              │ Findings 3                 Severity ▾   Since last ▾ │
│  │                         │ ● High · Bug     Jobs are re-queued twice when…   ⋯  │
│  │                         │   queue/retry.ts   [Fix]  [Dismiss]                  │
│  │                         │ ● Medium · Tests No test covers the timeout path  ⋯  │
│  │                         │ · Low · Style    …                                   │
│  │                         │                                                      │
│  │                         │ Files, in reading order                              │
│  │                         │ › queue/retry.ts +80 −20   › queue/backoff.ts +30 −4 │
└──┴─────────────────────────┴──────────────────────────────────────────────────────┘
```

"Fix" starts (or prefills, for your own PR) a session with the file, lines, finding and suggested change. Nothing is posted to GitHub without a click on "Post review".

**Automations builder**

```
┌──┬─────────────────────────┬──────────────────────────────────────────────────────┐
│  │ Automations     +  ⋯    │ ╭──────────────────────────────────────────────────╮ │
│  │ ◷ Morning brief    on   │ │ "Every weekday at 8, list my open pull requests" │ │
│  │   Next in 17 h          │ ╰──────────────────────────────────────────────────╯ │
│  │ ⑂ PR feedback      on   │                        │                             │
│  │   acme/console          │ Trigger                                              │
│  │ ⑂ CI fix        paused  │ ╭──────────────────────────────────────────────────╮ │
│  │   3 failures in a row   │ │ ◷  [Every weekday] at [8:00am]                   │ │
│  │ ◷ Wiki refresh     on   │ ╰──────────────────────────────────────────────────╯ │
│  │ ◷ Learn prune      on   │ ╭──────────────────────────────────────────────────╮ │
│  │ ⑂ Issue pickup    off   │ │ ⑂  [Issue] in [acme/console]                     │ │
│  │                         │ │ ╰ and [label] [is] [agent]                       │ │
│  │                         │ ╰──────────────────────────────────────────────────╯ │
│  │                         │ + Add trigger                                        │
│  │                         │ Action                                               │
│  │                         │ ╭──────────────────────────────────────────────────╮ │
│  │                         │ │ List my open pull requests with their check…     │ │
│  │                         │ ╰──────────────────────────────────────────────────╯ │
│  │                         │ Run as [Builder ▾]  in [a new worktree ▾]            │
│  │                         │ [Reads only ▾]  up to [$0.30] a run                  │
│  │                         │                                                      │
│  │                         │ Recent runs    ● today 8:00 found 2    · yesterday   │
│  │                         │                                   Run now    Save    │
└──┴─────────────────────────┴──────────────────────────────────────────────────────┘
```

**Wiki**

```
┌──┬─────────────────────────┬──────────────────────────────────────────────────────┐
│  │ Wiki               ⋯    │ Overview                               Ask…   ↻      │
│  │ ╭─────────────────────╮ │                                                      │
│  │ │ ◐ acme              │ │ The console serves invoices through three layers.    │
│  │ │   console           │ │                                                      │
│  │ │   Synced just now   │ │ ┌──────────────────────────────────────────────────┐ │
│  │ ╰─────────────────────╯ │ │   [ request ] ─▶ [ router ] ─▶ [ service ]       │ │
│  │ ╭─────────────────────╮ │ │                      │                           │ │
│  │ │ ◐ me / cs162-labs   │ │ │                 [ store ]                        │ │
│  │ │   14 commits behind │ │ └──────────────────────────────────────────────────┘ │
│  │ ╰─────────────────────╯ │                                                      │
│  │ Getting started         │ Key features                                         │
│  │ ▌Overview               │ Keyset paging: cursors are built in                  │
│  │ │ Purpose and scope     │ billing/cursor.ts and checked in…                    │
│  │ │ Technology stack      │                                                      │
│  │ │ Architecture          │ Sources  billing/cursor.ts · api/v2/invoices.ts      │
│  │ System architecture     │                                                      │
│  │ Core modules            │                                                      │
└──┴─────────────────────────┴──────────────────────────────────────────────────────┘
```

"Sources" are file names that open the file in the editor; full paths only in the tooltip. "Ask…" starts a read-only session with the wiki and repo attached.

**Connectors**

```
┌──┬─────────────────────────┬──────────────────────────────────────────────────────┐
│  │ More                    │ Connectors                                    +      │
│  │ Skills                  │                                                      │
│  │ Learnings  ●            │ Connected                                            │
│  │ Brag sheet              │ ◐ GitHub      gh · signed in                      ⋯  │
│  │ Connectors  ◀           │ ◐ linear      Everywhere · 23 tools · connected   ⋯  │
│  │ Done                    │ ◐ playwright  Test runs only · starts on demand   ⋯  │
│  │                         │ ◐ sentry      console only · needs sign-in  Sign in  │
│  │                         │                                                      │
│  │                         │ Add                                                  │
│  │                         │ ◐ Slack   ◐ Notion   ◐ Figma   ◐ Context7   Custom…  │
│  │                         │                                                      │
│  │                         │ ── linear ─────────────────────────────────────────  │
│  │                         │ Where     Everywhere ▾ (Everywhere / This project)   │
│  │                         │ Address   https://mcp.linear.app/mcp                 │
│  │                         │ Agents    ☑ Builder ☐ Reviewer ☐ Tester              │
│  │                         │ Tools     list_issues, get_issue, …  (23)            │
│  │                         │                         Sign out      Remove         │
└──┴─────────────────────────┴──────────────────────────────────────────────────────┘
```

**Settings**

```
┌──┬─────────────────────────┬──────────────────────────────────────────────────────┐
│  │ Settings                │ New sessions                                         │
│  │ New sessions  ◀         │ Default agent     Builder ▾                          │
│  │ Appearance              │ Model             Sonnet ▾        Effort   High ▾    │
│  │ Repositories            │ Mode              Ask before edits ▾                 │
│  │ Notifications           │ Start in          a new worktree ▾                   │
│  │ Tests                   │ Children at once  3 ▾                                │
│  │ Usage                   │                                                      │
│  │ Advanced                │                                                      │
└──┴─────────────────────────┴──────────────────────────────────────────────────────┘
```

---

## 3. Feature table

Docs base `D` = `https://docs.devin.ai`. Every `D/…` URL was fetched as the `.md` page. Sizes: S is under two days, M under a week, L more than a week, for one developer or one agent workstream.

| Feature | Devin, URL | Better elsewhere | App today | Decision | How | Size |
|---|---|---|---|---|---|---|
| Agent profiles | "Bots": always-on named agents with instructions, memory, connections, secrets, a mode and a "child capability". `D/work-with-devin/bots.md`, `D/work-with-devin/bots/all-bots.md` | Zed profiles are a tool allowlist with a default model, forkable (`https://zed.dev/docs/ai/agent-profiles`) | None | **Build** as presets | A `profiles` table owned by the `agents` crate: name, avatar ids, appended instructions, model, effort, permission mode, harness, allowed tools, connector names, skill names, child profile. Starting a session copies the preset into the SDK options the sidecar already passes. Sessions store `profile_id`. Four starters: Builder, Reviewer (read only), Tester (Playwright connector), Study partner. Nothing is written under `~/.claude`. Not always-on: a profile only runs when you or an automation start it | M |
| Sessions, statuses | Composer with Ask/Agent, agent picker, repo selector, `@` mentions; sidebar groups Working / Ready / Blocked / Inactive. `D/get-started/first-run.md` | Linear derives state from the last activity instead of storing it (`https://linear.app/developers/agent-interaction`) | Real, with lanes | **Adapt** | Keep the engine. Restyle rows (1.5, 1.6). Keep state derived in `lib/model.ts` | part of WS0 |
| Child and parallel sessions | "Managed Devins": a parent starts children in separate VMs, messages them, is woken when one finishes; sidebar nests them. `D/work-with-devin/advanced-capabilities.md` | Warp: only the parent notifies, children are a pill bar (`https://docs.warp.dev/agents/capabilities/agent-notifications/`). Codex: detached worktrees, keep the newest 15, hand off between local and worktree (`https://learn.chatgpt.com/codex/environments/git-worktrees`). Claude Code desktop: background tasks pane (`https://code.claude.com/docs/en/desktop`) | Subagent messages nest in the transcript; forks have `parent_session_id` | **Build** | Three kinds shown the same way: SDK subagents (already streamed), forks, and sessions started by a new cockpit MCP tool `spawn_session(prompt, profile, worktree)`. All nest in the list pane and show as pills. Cap on running children (default 3) because each is a real process on this Mac. Worktrees per child via `ops/workspaces` | M |
| Needs you | Per-bot list: Decision, Review or Merge PR, Permission request, Report. Reply, snooze, dismiss. `D/work-with-devin/bots.md` | Warp: three notification types, at most two toasts, filters hide when empty (same URL) | `core/inbox.rs`, sidebar section, Inbox screen | **Adapt** | One store, two views. Home shows blockers only. Inbox shows everything with All / Unread / Errors. Add snooze | S |
| Inbox bell | Bell with All / Unread, muting, per-type switches. Release notes only: `D/release-notes/overview.md` | as above | Inbox screen | **Adapt** | as above | S |
| PR review | "Devin Review": guide view and file tree view, Bug Catcher (bugs, flags, security), chat that commits, auto-review, auto-fix, custom reviewers. `D/work-with-devin/devin-review.md` | Codex: review is non-mutating, findings carry a priority and Dismiss, scopes include "Last turn" (`https://learn.chatgpt.com/codex/code-review`). CodeRabbit: category and five-level severity (`https://docs.coderabbit.ai/guides/code-review-overview`). Bugbot: rules in a repo file, incremental re-review, autofix capped at three attempts (`https://docs.grok.com/build/agents-window/bugbot`). Greptile: "Fix with your agent" (`https://www.greptile.com/docs/integrations/fix-with-your-agent.md`). Graphite: problem, why, fix (`https://graphite.com/docs/ai-review-comments`) | `pre-pr-review` workflow, `review.rs`, `role:"review"` on the dashboard | **Build** | Reviews screen. Engine is a Reviewer-profile session running the `code-review` skill, read only, in a detached worktree. Output is structured findings (severity, category, file, lines, problem, why, fix) stored in a `review_findings` table. Re-review only the commits since the last reviewed SHA. Rules come from a `REVIEW.md` in the repo if present. "Fix" starts a session; three attempts at most. Posting to GitHub is a button using `gh pr review` | L |
| PR analysis summary | Overview of the behaviour change, opened from the PR card. Same URL. The "two sentences plus five bullets" format is from a release note | Claude Code desktop puts PR and CI state in the Changes card with auto-fix and merge-when-ready toggles (`https://code.claude.com/docs/en/desktop`) | PR tab without a summary | **Build** | Generated once per head SHA by `claude -p` from the diff, cached in the PR row. Shown in the PR tab and Reviews | S |
| Testing on its own computer, recordings | "Test the app": runs the app, sends a test plan, records the full screen with annotations and auto-zoom, on a cloud VM. `D/work-with-devin/testing-and-recordings.md` | Cursor cloud agents let you take control of the agent's desktop (`https://docs.grok.com/build/agents-window/cloud-agent`); locally the app is already on your machine | Only a `verify:` shell key | **Build**, as step recordings | A test run is a Tester-profile child session with the Playwright MCP server (`npx @playwright/mcp --headless --isolated --output-dir <run dir>`) attached for that session only. The agent writes a plan, then for each step acts, calls `browser_take_screenshot`, and reports through a new cockpit MCP tool `record_step(title, status, note, screenshot)`. Steps and a `recordings` row live in SQLite; images live under `<home>/projects/<id>/recordings/<run>/` as JPEG at CSS scale. The Tests tab shows the checklist and scrubber. Mobile widths use `--device`. **Cannot be done locally:** a separate Windows, Linux or macOS machine, and true video with auto-zoom. **Honest substitute:** a stepper of screenshots from a headless browser on this Mac. For native iOS work, `xcrun simctl io booted screenshot` can feed the same recorder later. Sites that need your logins can use the Claude in Chrome connector instead, which drives your real browser and takes it over while it runs | L |
| Computer use, browser | Full desktop with mouse and keyboard, 1024 × 768. `D/work-with-devin/computer-use.md` | none better for local use | None | **Skip** | An agent moving your only mouse while you work is a hazard, not a feature. The browser case is covered by the row above | — |
| Session tools | IDE, Shell, Browser, side chats, preview. `D/work-with-devin/devin-session-tools.md` | Codex review pane stages or reverts per hunk (`https://learn.chatgpt.com/codex/code-review`). Zed review multibuffer (`https://zed.dev/docs/ai/agent-panel`). Conductor: diff comments become composer attachments (`https://www.conductor.build/docs/concepts/workflow`) | Changes, PR, Terminal, Notes, Inspector | **Adapt** | Keep the tabs in the floating panel. Add the scope picker (Uncommitted / Last turn / Branch) and line comments as attachments to Changes | M |
| Wiki | "DeepWiki": generated repo wiki with diagrams, steered by `.devin/wiki.json`, 30 pages at most. `D/work-with-devin/deepwiki.md` | Conductor keeps a gitignored `.context` folder for notes and handoffs (`https://www.conductor.build/docs/concepts/workspaces-and-branches`) | None; `/explain` artifacts | **Build**, small | A `wiki` skill and a `wiki-refresh` automation. Output is markdown plus Mermaid under `<home>/projects/<id>/wiki/<repo>/` with an `index.json` tree. Each page lists its source globs and the commit it was built from, so a refresh rebuilds only pages whose sources changed. At most 30 pages. Refresh on demand, or when HEAD has moved 20 commits, or weekly. Mermaid is loaded lazily on the wiki screen only | L |
| Ask and search | "Ask Devin": codebase Q&A that hands off to a session. `D/work-with-devin/ask-devin.md` | none | Ask mode; palette search | **Adapt** | "Ask…" on the wiki starts an Ask-mode session with the repo and its wiki attached | S |
| Knowledge | Deprecated, migrating to skills. `D/onboard-devin/knowledge-onboarding.md` | Linear guidance: most specific wins (`https://linear.app/docs/agents-in-linear`) | CLAUDE.md, `/learn` | **Skip** | `/learn` already does this and is the owner's own system | — |
| Memory and dreaming | Git-backed notes consolidated daily. `D/product-guides/memory.md` | none | `/learn` with a git profile repo and a "Learn prune" automation | **Keep ours** | Already equivalent | — |
| Playbooks | Being replaced by skills. `D/product-guides/creating-playbooks.md` | none | Skills | **Skip** | | — |
| Skills | `SKILL.md`, invoked by name or automatically. `D/product-guides/skills.md` | Codex puts `$skill-name` in an automation prompt (`https://learn.chatgpt.com/docs/automations?surface=app`) | Skills with telemetry | **Keep, extend** | Skills screen stays. Profiles choose skills. Automations can name a skill | S |
| Automations | Trigger, conditions, preflight check, actions; create by form, template or generation; 21 templates; triggers from Slack, GitHub, Linear, Jira, PagerDuty, schedule, webhook and more. `D/product-guides/automations.md`, legacy `D/product-guides/scheduled-sessions.md` | Claude Code desktop scheduled tasks: one catch-up run after sleep, history shows skipped runs with the reason, per-task allow list (`https://code.claude.com/docs/en/desktop-scheduled-tasks`). Codex: only runs with findings show as unread (`https://learn.chatgpt.com/docs/automations?surface=app`) | Library with on/off, propose-from-sentence, schedule and GitHub triggers, run caps, catch-up | **Adapt** | Backend stays. New builder UI with trigger chips over the existing `Every`, `At`, `Github`, `Manual` types. Add "Run as" profile and a preflight prompt. Quiet runs do not notify. **Cannot be done locally:** Slack, PagerDuty and webhook triggers need a public server. **Honest substitute:** a schedule plus a preflight that asks a connector ("any Linear issues in Todo?") and stops when there is nothing | M |
| Connectors | Native GitHub, GitLab, Bitbucket, Slack, Teams, Jira, Linear, PagerDuty and others; Datadog and Sentry through MCP. `D/integrations/overview.md` | none | `gh`; read-only MCP status in Inspector | **Build** | Connectors screen over the Claude CLI: `claude mcp list`, `get`, `add`, `add-json`, `remove`, `login`, `logout`, with `--scope user` or `project`. GitHub stays on `gh` and shows its sign-in state. A short built-in catalogue of known servers; "Custom…" takes a command or URL. Per-profile choice of connectors | M |
| MCP marketplace | Customize → MCPs and a plugins tab. `D/work-with-devin/mcp.md` | none | None | **Adapt** | The catalogue above. No marketplace | in Connectors |
| Chat from Slack threads | The agent joins a thread when mentioned. Landing page `https://devin.ai` | none | None | **Skip** | Needs a hosted bot. A solo developer is already at the app | — |
| Secrets | Key-value, cookie, TOTP; scopes; "require approval before each use". `D/product-guides/secrets.md` | Codex `.worktreeinclude` copies `.env` into worktrees (worktrees URL above) | None | **Adapt later** | Copy listed files such as `.env` into new worktrees. Connector tokens are handled by `claude mcp login`. No vault | S |
| Environment, snapshots | YAML blueprint builds a VM snapshot. `D/onboard-devin/environment.md` | Conductor setup, run and archive scripts with a per-workspace port variable (`https://docs.conductor.build/core/conductor-json`) | Worktree setup from the Factory audit | **Adapt** | Per-repo setup and run commands with a `COCKPIT_PORT` unique per worktree, so the Tester knows where the app is. No VMs or snapshots | S |
| Modes and effort | Lite, Normal, Ultra, Fusion and model-specific efforts. `D/get-started/first-run.md` | Zed: shift-tab cycles profiles for the thread (`https://zed.dev/docs/ai/agent-profiles`) | Model and effort menu, mode menu | **Adapt** | Effort label and settings popover move into the composer. Labels are Claude Code's own effort names, not "Ultra" | S |
| Session size tag | XS to XL is a usage band shown after the fact; L and XL are flagged. `D/product-guides/session-insights.md` | none | Context and cost in Inspector | **Adapt** | The breadcrumb shows model, context used and mode. Context turns orange past 80%. This is more honest than a size letter | S |
| Voice | Voice mode is a spoken call with the agent. `D/work-with-devin/voice-mode.md` | none | None, by decision (`parity.md:255`) | **Skip** | macOS dictation already works in the composer with no model in memory. The mic and waveform buttons are left out of the composer | — |
| Security review | Threat model, parallel investigation, validation, report; "Fix with Devin". `D/work-with-devin/security-2-0.md`. "Security Swarm" appears on `https://devin.ai` only | none | None | **Adapt** | A "Security pass" automation template that runs Claude Code's `security-review` skill on a branch and files findings into Reviews under a Security category. No swarm | S |
| Dynamic workflows | Agent-written Python orchestrating many agents. `D/work-with-devin/dynamic-workflows.md` | none | YAML workflows | **Skip** | Child sessions and automations cover a solo developer's cases | — |
| Session insights | Generated timeline, feedback and knowledge usage. `D/product-guides/session-insights.md` | Greptile and Graphite use thumbs up and down to quiet noisy rules (`https://www.greptile.com/docs/introduction`, `https://graphite.com/docs/ai-review-comments`) | Skill telemetry, Learnings | **Skip** | Learnings is the feedback loop. Add dismiss counts per review category so noisy categories can be turned off | S |
| Checkpoints | not found in docs | Conductor stores per-turn checkpoints as private git refs (`https://www.conductor.build/docs/reference/checkpoints`). Zed removed its restore feature because snapshots hung on large repos (`https://zed.dev/releases/stable/1.27.0`, from a search snippet) | Rewind | **Keep** | Unchanged. If rewind is reworked, use git refs | — |
| Pre-merge checklist | PR card with Analyze | Conductor's Checks tab joins git status, CI, review threads and todos (`https://www.conductor.build/docs/reference/checks`) | Checks on the dashboard | **Adapt** | The PR tab lists checks, unresolved review threads and open todos under the analysis | S |
| API | v3 REST and a WebSocket protocol. `D/api-reference/overview.md` | none | `cockpit` CLI, MCP server | **Skip** | | — |
| Desktop command centre | Sidebar of local and cloud sessions, OS notification when one finishes. `D/desktop/agent-command-center.md` | Zed prevents idle sleep while generating (`https://zed.dev/docs/ai/agent-panel`) | Notifications via `ops/notify` | **Adapt** | Keep the Mac awake while a session or automation runs, as an opt-in setting | S |
| Pricing units | ACUs. `D/admin/billing/self-serve.md` | none | Cost per run | **Skip** | Show dollars and tokens | — |

Could not verify, carried from the research: the layout of Cursor's agents window, Warp's agent management panel (404), Graphite's one-click fix, CodeRabbit's sequence diagrams, whether Devin attaches recordings to PRs (docs say session and Slack attachments), and whether its tab is called Progress or Activity (the docs conflict). Cursor's docs now redirect to `docs.grok.com` and Codex's to `learn.chatgpt.com`; the URLs above are the ones that answered.

---

## 4. Remove, merge, keep

| Item | Action | Reason | What survives |
|---|---|---|---|
| Work board (`views/WorkView.tsx`) | Remove | The list pane's Needs you section and row glyphs carry the same states. Two views of one list was the source of the "Done column" and "+ New" confusion in `interaction.md` | The grouping and ordering logic in `lib/model.ts` |
| Inbox as a second place to answer | Merge | "Needs you" and Inbox showed the same items | One store. Home shows blockers; the bell shows everything, with filters. One answer component (`AnswerCard`), deleting the duplicate in `Canvas.tsx` |
| Project tab strip | Remove | The list pane is the switcher. Tabs duplicated it and hid sessions of other projects | Back and forward in the title bar |
| Project Dashboard | Merge into Project overview | Same content, opened from the group label | Sessions, repositories and PRs, checks, resources, notes, a wiki link |
| Canvas | Remove from navigation; open decision 2 | Not among the owner's stated purposes. It has its own notes store, and `interaction.md` lists gesture problems. Nested rows now show how sessions relate | Canvas notes move to artifacts and links to project resources, as `projects-and-qa.md` already proposed |
| Sidebar "New" menu, Draft view, folder picker on New | Merge into the Home composer | One way to start. Folder, agent and harness are chips | Quick chat is a composer with no folder |
| "New OpenCode session…" command | Remove | The harness is a field in the composer's settings popover and in a profile | OpenCode support, now reachable |
| Model and Mode menus in the session header | Move | They go to the composer settings popover; the breadcrumb tags show their values | Bypass confirmation |
| Inspector tab | Demote | Behind the panel's "…" | Everything it shows |
| Skills, Learnings, Brag sheet | Keep, under More | These are the owner's own purposes and none has a counterpart in the reference | Unchanged screens in the new surface. The Learnings dot rolls up onto More |
| Archived | Rename to "Done", under More | Matches the board decision already made in `interaction.md` §5 | Restore |
| "Workflows" label | Rename to "Automations" everywhere | The screen title already says Automations | |
| Standalone full-screen SessionView | Merge | A session without a project is a row under Chats in the same shell | |
| "Chats" sidebar section | Merge | A group under Sessions | |
| Terracotta accent, warm paper, Plex Sans | Replace | Section 1 | Plex Mono for code |
| Fork entries in menus, "Fork to continue here" | Remove | Already listed in `interaction.md` §7. A fork is now "Send as a new child session" in the send menu | `parent_session_id` |
| Per-lane "+ New", Idle and Done lanes, "Remove from recents" | Remove | They disappear with the board | |

Kept without change: `/learn` and its queue, skill telemetry, the brag sheet and digest, the automation engine and library, multi-repo projects, artifacts, notes, terminals, rewind, the permission and question cards, the command palette, the `cockpit` CLI and MCP server.

---

## 5. Build plan

### 5.1 What must land first

**WS0 lands alone, before anything else starts.** It changes the files every other workstream reads: tokens, shell, routing and the shared glyphs. While it is open, other workstreams may only work in new files of their own.

WS0 also creates the seams that keep later work disjoint:

- A pane registry: each rail item maps to `{ Pane, Main }` components imported from that area's folder. WS0 ships placeholders at the final paths; each workstream then owns its files.
- A panel tab registry in the session view with the same idea. WS1 ships it; WS3 fills the Tests tab.
- Split API and types: `app/src/api/<area>.ts` and `app/src/types/<area>.ts`, re-exported from `api.ts` and `types.ts`. A workstream adds only its own area file and its own `mock/<area>.ts`.
- One Tauri command module per area (`app/src-tauri/src/<area>.rs`).

Three files cannot be made disjoint: the command list in `app/src-tauri/src/lib.rs`, the re-export lines in `api.ts` and `types.ts`, and `crates/agents/src/mcp/server.rs` (two new tools). Rule: appended lines only, and the WS0 owner merges them.

Order: WS0 → WS1 and WS2 and WS5 and WS6 and WS7 in parallel → WS3 (needs WS1's tab registry and WS2's profiles) and WS4 (needs WS6's "Run as" for its refresh automation, but can start on generation earlier) → child-session spawning (needs WS2 and WS3 merged, because it touches `mcp/server.rs` after them).

### 5.2 Workstreams

**WS0. Shell and IA refactor.** Size L.

- Owns: `docs/DESIGN.md`, `app/src/styles/tokens.css`, `styles/app.css`, `App.tsx`, `components/Sidebar.tsx` (deleted), new `components/shell/{Rail,ListPane,TitleBar,HomePane,MorePane}.tsx`, new `components/glyphs.tsx`, `components/ui.tsx`, `components/CommandPalette.tsx`, `components/Toasts.tsx`, `lib/{model,nav,native,theme,hooks}.ts`, `views/WorkView.tsx` (deleted), `views/InboxView.tsx`, `views/project/*` (tab strip and Canvas removed, Dashboard becomes the overview), `views/session/Draft.tsx` (becomes the home composer host), `views/SettingsView.tsx`, `styles/{project,canvas,inbox,settings,library,learnings}.css`, `views/{Skills,Brag,Learnings,Archived}View.tsx` (restyle only), the font files.
- Acceptance:
  - At 1440 × 900 the rail is 52 wide and the list pane 304; the pane resizes between 240 and 400 and the width persists.
  - Every old route still resolves: a board link lands on Home, a project tab link lands on that session.
  - A row's glyph follows the precedence in 1.5 for all seven states, shown in a mock fixture, light and dark.
  - Needs you counts equal the number of blocking inbox items; answering one removes it from both Home and the bell without a reload.
  - No hex colour and no font-weight number outside `tokens.css` (grep check).
  - The reference product's name appears nowhere under `app/` (grep check).
  - Idle memory with the window open is not higher than before the change, measured the same way as the last baseline.
  - Text contrast is at least 4.5:1 for `--ink` and `--ink-3` on `--surface` and `--fill-2` in both themes.

**WS1. Session view and floating panel.** Size L.

- Owns: `views/SessionView.tsx`, `views/session/{Transcript,Work,rows,live,Composer,ModelMenu,Workspace,Terminals,Artifacts,Inspector}.ts(x)`, new `views/session/panel/{registry,PullRequest,Changes}.tsx`, `components/AnswerCard.tsx`, `components/NoteEditor.tsx`, `styles/session.css`, `styles/answer.css`.
- Acceptance:
  - Breadcrumb shows agent, title, model, context percentage and mode; each tag opens its menu.
  - A turn with reads, edits and a test run folds into three lines with the right trailing parts; expanding shows the same steps as today.
  - The PR card's button opens the PR tab. The PR tab shows header, analysis, checks, review threads.
  - The panel reserves its width from 1100 up and overlays below; its width persists; Escape closes it.
  - The send menu offers queue, child session and plan mode; stop replaces send while running.
  - Changes has the three scopes, and a line comment becomes a composer attachment.
  - Streaming a 2,000-step session keeps scrolling smooth and does not grow the DOM past the current virtualisation limits.

**WS2. Agent profiles.** Size M.

- Owns: new `views/agents/*`, new `styles/agents.css`, new `api/profiles.ts`, `types/profiles.ts`, `mock/profiles.ts`, new `crates/agents/src/profiles/*` with its migration, new `src-tauri/src/profiles.rs`, `sidecar/claude/index.ts`.
- Acceptance:
  - Create, edit, duplicate and delete a profile; four starters exist on first run and can be deleted.
  - A session started from Reviewer cannot edit files, and the Inspector shows the profile's instructions, tools and connectors as loaded.
  - Changing a profile does not change sessions already running.
  - The agent row's second line is the last agent message of its latest session.
  - Nothing under `~/.claude` is created or modified by a profile (checked by comparing the directory before and after).

**WS3. Tests and recordings.** Size L. Starts after WS1 and WS2.

- Owns: new `views/session/panel/Tests.tsx`, new `components/recording/*`, new `styles/recording.css`, new `api/recordings.ts`, `types/recordings.ts`, `mock/recordings.ts`, new `crates/core/src/recordings.rs` with its migration, new `src-tauri/src/recordings.rs`, new `skills/test-run/SKILL.md`, the `record_step` tool in `mcp/server.rs`.
- Acceptance:
  - "Test this" on a session with a running local web app produces a plan, then a recording with one screenshot per step, with no browser window appearing.
  - The checklist updates live; a failed step is red in both the list and the scrubber and carries the agent's note.
  - Clicking a step, dragging the scrubber and the arrow keys all move the frame.
  - The folded line reads "Tested … n tests passed" and opens the Tests tab.
  - After the run no browser or MCP process is left (process list check). A 10-step recording is under 3 MB.
  - Recordings are deleted with their session's archive cleanup.

**WS4. Wiki.** Size L.

- Owns: new `views/wiki/*`, new `styles/wiki.css`, new `api/wiki.ts`, `types/wiki.ts`, `mock/wiki.ts`, new `crates/ops/src/wiki/*`, new `src-tauri/src/wiki.rs`, new `skills/wiki/SKILL.md`, new `workflows/wiki-refresh.yaml`.
- Acceptance:
  - "Generate" on a linked repo produces an index and at most 30 pages, each with sources and at least one diagram on the overview.
  - After a commit touching one module, refresh rebuilds only the pages whose sources match, and the repo card shows the new sync time.
  - A repo card shows "n commits behind" when stale.
  - Mermaid is not loaded until the wiki screen opens (bundle check).
  - "Ask…" starts a read-only session that can cite a wiki page.
  - A generation run shows its cost and respects the automation spend cap.

**WS5. Connectors.** Size M.

- Owns: new `views/connectors/*`, new `styles/connectors.css`, new `api/connectors.ts`, `types/connectors.ts`, `mock/connectors.ts`, new `crates/agents/src/connectors/*`, new `src-tauri/src/connectors.rs`.
- Acceptance:
  - The list matches `claude mcp list` exactly, including servers pending approval.
  - Add, remove, sign in and sign out each run the matching CLI command and the list refreshes; a CLI failure shows the CLI's own message.
  - Scope can be "Everywhere" or "This project", and a project-scoped server lands in that project's `.mcp.json`.
  - GitHub shows `gh auth status`.
  - The app never writes the config files itself (code review check: no file writes in the crate).
  - Token values are never shown or logged.

**WS6. Automations builder.** Size M.

- Owns: `views/WorkflowsView.tsx` (renamed into new `views/automations/*`), `styles/automations.css`, new `api/automations.ts`, `types/automations.ts`, `crates/ops/src/scheduler/*`, `crates/ops/src/workflows/{runner,library,types}.rs`, `workflows/*.yaml` except `wiki-refresh.yaml`.
- Acceptance:
  - Typing a sentence and pressing Propose fills the trigger chips and the action; every chip is editable by click.
  - Every existing library automation opens in the builder and saves back without changing its YAML meaning (round-trip test over the whole library).
  - A schedule and a GitHub trigger can be combined; a condition renders on the elbow line.
  - "Run as" selects a profile; preflight that finds nothing ends the run with no notification and a "nothing to do" history line.
  - A run missed during sleep runs once on wake and is marked as a catch-up; a skipped run shows its reason.
  - "Run now" is absent on event-only automations.

**WS7. Reviews.** Size L.

- Owns: new `views/reviews/*`, new `styles/reviews.css`, new `api/reviews.ts`, `types/reviews.ts`, `mock/reviews.ts`, `crates/ops/src/github/*`, `crates/ops/src/workflows/{review,publish}.rs`, new `src-tauri/src/reviews.rs`.
- Acceptance:
  - "To review" equals `gh search prs --review-requested=@me --state=open` for linked repos; "Mine" equals your open PRs.
  - Opening a PR shows the analysis within one model call, cached per head SHA.
  - A review produces findings with severity, category, file and lines; nothing is posted to GitHub until "Post review" is pressed.
  - Pushing a commit and re-reviewing examines only the new commits and marks fixed findings as addressed.
  - "Fix" on your own PR prefills the session with the finding; the fix loop stops after three attempts.
  - A repo `REVIEW.md` changes what is flagged, and the review lists which rules it used.

**Follow-up after WS2 and WS3: child-session spawning.** Size M. Owns the `spawn_session` tool in `mcp/server.rs`, a small addition to `crates/agents` session start, and the pill bar in `views/session/Transcript.tsx` (taken over from WS1 once merged). Acceptance: a parent can start three children in separate worktrees; the fourth queues; children nest under the parent in the list pane; only the parent notifies; stopping the parent stops its children.

---

## 6. Open decisions for the owner

1. **Typeface and palette.** The reference look needs a neutral grotesque and white surfaces. Recommended default: bundle Inter for the UI, keep IBM Plex Mono for code, and retire the warm paper and the terracotta accent. The alternative is to keep Plex Sans and the warm tint on the new layout, which costs nothing extra but will not look like the reference.

2. **Canvas.** Recommended default: remove it from navigation now, migrate its notes and links into artifacts and project resources, keep the table for one release, then delete. The alternative is to keep it as a view of the Project overview, which keeps a second store and the gesture work listed in `interaction.md` §6.
   Status (checked on main 8d1f9f1): still open. Canvas is an always-present project tab (`app/src/views/project/ProjectView.tsx`).

3. **Where connectors are written.** The connectors screen changes the Claude CLI's own configuration, which the same servers then use in your terminal sessions too. Recommended default: allow it, through `claude mcp` only, with new connectors scoped to the project unless you choose "Everywhere". The alternative is app-only connectors passed to sessions at start, which leaves your CLI config untouched but means a connector added here does not exist in the terminal.

4. **Posting reviews and running tests without asking.** Recommended default: reviews stay local until you press "Post review"; a test run starts automatically after a session opens a PR on a project that has a run command, and never otherwise. The alternative on tests is manual only ("Test this"), which saves model spend and a few hundred megabytes of browser memory per run.
