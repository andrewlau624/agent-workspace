# UX audit, round 2: why it feels off, and Connectors

Date: 2026-12-07. Scope: the mock preview (`VITE_COCKPIT_MOCK=all`, its own port 1501) at 1440×900 and 1280×800, light and dark, compared with `docs/design-refs/devin/7.png`–`13.png`. Binding constraints: `docs/audit/ia-decision.md` and `docs/DESIGN.md`. Nothing in `app/` was changed.

Screenshots: `/private/tmp/claude-501/s/518373981225/scratchpad/ux-audit/<name>-<width>-<theme>.png`, for example `04-session-1440-light.png`. Below, refs are written without the suffix (`04-session`). The capture scripts are in `/private/tmp/claude-501/s/518373981225/scratchpad/uxs/` (`walk.ts`, `extra.ts`, `board.ts`; the measurement scripts are `m1–m3.ts` and `measure-set.ts`). Real-window references: `scratchpad/shots10/v-*.png`. `scratchpad/shots11/mock/*.png` turned out to be more mock captures, not real-window shots. No `shots11` real-window images existed during this audit.

**Owner's verdict, verbatim:** "im looking at the ui its so off and the connectors stuff is kinda strange and doesnt look like how an actual app would, like with github logo, and context seven is so random cause its an mcp. my robot should be able to call every mcp it has access to."

## The five reasons it feels off

1. **The stage is a web page glued to the window, not a floating surface.**
   - `.stage` (shell.css:46) is rounded on one corner only (12/0/0) and runs flush to the right and bottom window edges.
   - Its only separation is a 1px `--rule` ring, and white on #F9F9F9 is about 1.02:1 contrast.
   - The reference insets the content surface and lifts it with a soft shadow. This repo already has that recipe on `.panel` (`--r-2xl`, `--shadow-float`, `margin: var(--space-3)`).
2. **Hairlines everywhere.**
   - `--shadow-1` (tokens.css:88) is a 1px ring, and `--shadow-2` and `--shadow-float` have one baked in. There are about 29 hairline sites.
   - Every card, ask, composer and work card is an outlined box, often with grey filled boxes nested inside.
   - The reference separates with space and one elevation, with almost no outlines.
3. **Broken layout that only a web page has.**
   - The PR facet's content is 632px wide inside a 480px `overflow:hidden` panel, so text is cut off on the right.
   - Wiki tree rows are `inline-block`, so pages flow side by side.
   - Work has 0px padding: the title sits on the stage edge and cards touch the window edge.
   - "+ New" wraps the icon over the label.
   - The Agents "Read-only" checkbox floats on its own line.
4. **Slop text in content.**
   - "Generated for 4be09d13 · $0.010". A findings summary that contradicts the list under it.
   - `src/…ts:` prefixes and raw backticks.
   - Wiki source-path captions, "Written from …" lists and literal `[[slug]]` links.
   - "Bash" captions and project › session breadcrumb captions on cards.
   - Raw ids on Connectors (`context7`, `cockpit`) and Skills (`fast-commit`).
   - The palette's "g h" key legends and "It costs a model call".
5. **Too small, too tight, and inconsistent from screen to screen.**
   - Body is 14px and 97 of 149 font-size declarations are 13px. Sidebar rows are 30px and list rows 28px.
   - There are 11 different line-heights and gaps off the 4px grid (2/5/6/10px).
   - Pages use three left edges (Work 0, the More pages 40 in a column, Automations in a detail pane).
   - Inside a project there are two stacked 48px header bars (tab strip plus breadcrumb).
   - The panel is 480px wide where the reference is about 600, and the assistant turn has no identity row.

## (a) Top 15 fixes, ranked by how much they make it feel right

Each fix lists its files. Token names are from `app/src/styles/tokens.css`. Severity: H changes the impression at first glance, M is visible on use, L is polish.

1. **Float the stage.**
   - *Before:* white page flush to the right and bottom edges, top-left corner rounded only, 1px ring (01-home, 02-work-board, every screen).
   - *After:* inset 12px on the right and bottom, `--r-2xl` on all four corners, `--shadow-float` with no ring. Deepen `--chrome` slightly (about #F3F3F3 in light) so the surface reads as a separate layer. In dark, `--raised` on the stage, with `--chrome` the darkest layer.
   - *Files:* `styles/shell.css` `.stage` (:46), `.pane` border-right (:51); `styles/tokens.css` `--chrome`, `--shadow-float` (:130). H.
2. **Remove the rings from the elevation tokens.**
   - *Before:* `--shadow-1` is `0 0 0 1px var(--rule)`, and `--shadow-2` and `--shadow-float` carry the same ring, so cards, asks, the composer and work cards are outlined boxes.
   - *After:* `--shadow-1: 0 1px 2px rgb(0 0 0/.06)`, `--shadow-2: 0 8px 24px rgb(0 0 0/.10), 0 1px 3px rgb(0 0 0/.06)`, `--shadow-float` with no ring. In dark, elevation comes from a lighter surface (`--raised`), not a ring. Keep hairlines only for table rows and inset list separators.
   - *Files:* `tokens.css` (:88, :130); then delete the hand-written `1px solid var(--rule)` and `0 0 0 1px` rings (`grep -rn "1px solid var(--rule)\|0 0 0 1px" app/src/styles`). H.
3. **Fix the PR facet overflow.**
   - *Before:* 05-panel-pr. The analysis, checks, finding paths and the "Send to agent / Post / Rev…" actions are cut off at the right edge, at both widths.
   - *After:* everything wraps or truncates inside 480–600px.
   - *Files:* `styles/session.css` `.prx { grid-template-columns: minmax(0,1fr) }` (:119), `min-width:0` on `.prx-section` and `.prx-analysis` (:159, :162), `.prx-risk .tag { white-space:nowrap }`. Move the findings header actions into the panel's ⋯ menu (`views/session/panel/PullRequest.tsx`). H.
4. **Give every page one inset.**
   - *Before:* the Work h1 sits on the stage edge (x = stage + 0) and the board's cards run under the window edge (02-work-board). The More pages put their title at +40 inside a 720 column, with filter tabs and section heads at a third edge (08-more-brag, 08-more-skills).
   - *After:* one page header recipe. Title at stage + `--space-6` (32), and content aligned to the title's left edge. Wide pages (Work) keep the same left inset and add a matching right inset.
   - *Files:* `views/WorkView.tsx:92` (wrap in `.page-inner.page-wide`), `styles/app.css` `.page-wide .page-head` (:50), `styles/library.css` and `styles/learnings.css` heading and filter offsets. H.
5. **Strip slop text from the content.**
   - Drop all of these:
     - "Generated for <sha> · $<cost>" and the "N findings (…), confirmed by the second pass" line (PullRequest.tsx)
     - the `src/…:` prefixes in check items (render them through `Markdown.tsx` so backticks become code)
     - the wiki source-path caption and the "Written from …" list (`views/project/Wiki.tsx`)
     - the "Bash" caption above permission code (`components/AnswerCard.tsx`, Home `ask-evidence-head`)
     - the project › session caption on asks and the overview answer card (`ask-source`)
     - the palette's "g h / g w" sequence legends (`components/CommandPalette.tsx`); ⌘ combos can stay
     - the Recording empty-state caption "It costs a model call" (`panel/Recording.tsx`)
     - raw ids as names on Skills (`SkillsView.tsx`), Brag (repo slugs) and Connectors
   - Resolve `[[slug]]` wikilinks in `components/Markdown.tsx`. H.
6. **One header bar inside a project.**
   - *Before:* the session tab shows `.tabstrip` (48) and then `.crumb` (48), so the title appears twice and 96px is chrome (shots10/v-04-session-tab).
   - *After:* one 48px bar. The tab strip holds the tabs, and the right side holds the active session's quiet tags, the PR chip, ⋯ and the panel toggle. `.crumb` is shown only for chats outside a project (04-chat), with a small icon before each crumb as in ref 7.
   - *Files:* `views/project/ProjectView.tsx`, `views/SessionView.tsx`, `styles/project.css`, `styles/shell.css` (`.crumb`). Drop the "empty ring" context glyph between "Sonnet" and "Ask" from the crumb, or show it only above 50%; next to "Ask" it reads as a radio button (04-session). H.
7. **Fix the type and row scale.**
   - *Before:* body 14/20 (app.css:7), sidebar rows 30px (shell.css:306), list rows 28px (shell.css:314), 13px everywhere, 11 line-heights.
   - *After:* `--text-md` 15/22 as the body and row default, transcript prose `--text-lg` 16/24, and sidebar and list rows 34–36px, both the same height. Add `--lh-tight` 1.25 and `--lh-body` 1.45 and remove every other line-height. Make "More" (`.menu-trigger`, 13/500) match its siblings (15/400).
   - *Files:* `tokens.css` (`--text-*`, a new `--row-h: 36px`), `app.css:7`, `shell.css:306,314`, `session.css` `.markdown p`. Caveat from measurement: the reference's text-to-row ratio is close to ours, so the gain is mostly row height and air. Do not go above 15px for UI text. H.
8. **Unify icons at 16/18, stroke 1.5.**
   - *Before:* two families (Feather-style 24-grid in `ui.tsx` and a 16-grid in `glyphs.tsx`) at seven sizes (11/12/13/14/16/18/34). Sidebar Settings is 18 and the rest 16. Status glyphs render at an effective 1.0px stroke. Collapsed rail icons jump to 20px. Menu icons are 14.
   - *After:* tokens `--icon-sm` 12 (chevrons), `--icon-md` 16 (inline, menus, buttons), `--icon-lg` 18 (sidebar nav, header). Effective stroke is 1.5 everywhere (scale `stroke-width` by 24/size for the 24-grid set). The icon's optical centre sits on the label's x-height; today the sidebar icons ride high (04-session: icon top 4px above the cap height).
   - *Files:* `components/ui.tsx` (Icon; fix the stale "1.75 stroke" header comment), `components/glyphs.tsx:81`, `shell.css` `.rail-btn .icon`, `app.css:87` `.menu-item .icon`. M.
9. **Home: asks as calm list items, not outlined forms.**
   - *Before:* 01-home is a stack of ring-bordered cards, each with grey option boxes and grey code boxes nested inside. In dark, Allow is pure white and the loudest thing on the page.
   - *After:* each ask is one `--raised` surface (no ring, `--shadow-1`), separated by `--space-5`. Options become hover-fill rows. Primary buttons in dark are about #E6E6E6, not #FFF. Home gets a quiet greeting-free title area so the composer isn't the first thing touching the top edge.
   - *Files:* `styles/answer.css` (:3, :26), `styles/inbox.css`, `views/home/*`. H.
10. **The floating panel: wider, floating, raised in dark.**
    - *Before:* 480px flex sibling that squeezes the conversation (shell.css:172). In dark it uses the same `--surface` as the stage plus a ring, so it looks like a bordered pane (05-panel-*-dark). Terminal adds a second tab row (05-panel-terminal).
    - *After:* 560–600px default (`START` in `views/session/Workspace.tsx`), positioned over the stage at right 12, top 12, bottom 12 (absolute). The conversation column re-centres in what's left and is not squeezed below 560. Dark: `background: var(--raised)`. Shell tabs appear only when there are two or more shells. The terminal is inset 12px with `--r-lg`.
    - *Files:* `Workspace.tsx`, `styles/shell.css` `.panel`, `styles/session.css`. M.
11. **Composer and transcript share one column.**
    - *Before:* the composer is 800 wide (436→1236) and the column is 720. The user bubble ends about 40px inside the composer's right edge. The permission card is wider than both (04-session).
    - *After:* the composer, asks, user bubble and prose all sit on `--column` (720) with identical left and right edges. Composer min-height about 112. Send is a 32px dark circle with the "more ways" chevron as a separate 24px ghost button. The ref 7 anatomy stays: + and sliders on the left, effort label and send on the right.
    - *Files:* `styles/session.css` `.composer`, `views/session/Composer.tsx`, `styles/answer.css`. M.
12. **The assistant turn gets an identity row.**
    - *Before:* assistant prose starts cold under a step line. There is no name or time (04-session, 04-chat).
    - *After:* a 13px `--ink-3` line before the first block of each assistant turn: a 20px app mark, the agent profile name (default "Claude"), and the time. Never the reference product's name.
    - *Files:* `views/session/Transcript.tsx`, `styles/session.css`. M.
13. **Settings as grouped inset lists.**
    - *Before:* 09-settings-*. Rows float on white, label and control about 700px apart. A 70px gap under the title comes from an empty `<header class="set-head">` (SettingsView.tsx:190). Pop-ups are grey chips with no chevron. The segmented control has no track. Memory shows a bare mono "853 MB" with a label that wraps.
    - *After:* `.set-group` (bg `--fill`, `--r-md`, no ring) holding `.set-row` 44px rows with inset separators, capped at 600px. Pop-ups show value plus a 12px up/down chevron and no fill. `.seg` sits on a `--fill` track with a raised thumb. The settings list pane narrows to about 220px with an 18px icon per item and loses its duplicate "Settings" heading.
    - *Files:* `views/SettingsView.tsx`, `styles/settings.css`, `styles/app.css` `.seg`, `.menu-trigger`. H.
14. **Connectors page rebuilt** (spec in section (c)): brand marks, groups, one state per row, no ids. *Files:* `views/settings/Connectors.tsx`, a new `components/BrandMark.tsx` and `components/brandMarks.ts`, `styles/settings.css`; connector marks on step lines in `views/session/Work.tsx`. H.
15. **Small broken controls.**
    - "+ New" stacks its icon over its label (`.icon{display:block}` app.css:26 inside the inline `.btn-label`, ui.tsx:121). Fix with `.btn-label{display:inline-flex;align-items:center;gap:var(--space-2)}`.
    - The Agents "Read-only" checkbox sits on its own line. Fix with `.field.agent-check{display:flex}` (library.css:34).
    - Wiki rows sit side by side. Fix with `.wiki-page-row{display:flex;width:100%}` (shell.css:238).
    - The focus ring rewrites the radius. app.css:22 sets `border-radius: var(--r-xs)` on `:focus-visible`. Replace it with `box-shadow: var(--focus-ring)` (a new token: a 3px soft halo) that follows the control's own radius.
    - H for the first three (they read as bugs), M for focus.

## (b) Full issue list by screen

Format: ref | what's wrong (measured) | what the reference does | fix (file/selector/token) | severity.

### Shell and sidebar (all screens)
- all | `.stage` radius 12/0/0, flush to the right and bottom, 1px ring | inset, all corners round, soft shadow | fix 1 | H
- all | sidebar rows 30px at 14px, list rows 28px, pitch 32 | about 36px rows, more air | fix 7 | M
- 04-session | sidebar icons ride high against their labels; nav label x=58 and project label x=64, so two text edges | icons centred on x-height, one text edge | `shell.css` `.rail-btn` and `.pane-row`: same icon slot width (20) and gap (10→12) | M
- 04-session vs 01-home | the "Usage" footer row with a spinner-shaped ring appears on session and More pages but not on Home or Work | stable footer | always render it with a meter glyph, or fold it into Settings › Usage (`components/shell/Rail.tsx`) | M
- 09-settings-connectors | sidebar "Settings" and the settings list item are both highlighted | one selection per level is fine, but the duplicate "Settings" title isn't | drop the list pane title | L
- 08-more-menu | menu icons 14 vs nav 16; the popover covers the Projects header | same size | fix 8 | L
- 10-collapsed | rail icons grow to about 20px on ⌘B | same size in both states | `shell.css` collapsed `.rail-btn .icon` at `--icon-lg` | L
- shots10/v-02-work-board | toast pinned top-centre over the toolbar, with "Open" underlined like a web link | quiet toast, button-style action | `app.css:35` `.toast` action as a ghost button, no underline | M

### Home (01-home)
- ring-bordered ask cards with grey option and code boxes nested inside | one surface, no outlines | fix 9 | H
- "Bash" caption and a project › session breadcrumb caption on every ask | no captions | fix 5 | M
- composer shadow `0 2px 6px rgb(0 0 0/.03)` is invisible, so only the ring shows | lifted composer | `--shadow-2` without the ring | M
- dark: Allow is pure #FFF, the loudest element | quiet primary | dark `--btn-primary` about #E6E6E6 | L
- the composer touches the top of the stage with no header rhythm | content starts with breathing room | `views/home/*` top padding `--space-8` | L

### Work (02-work-board, 02-work-table)
- 0px page inset; cards run under the window edge; Done lane clipped in the real window (shots10/v-02-work-board) | consistent inset | fix 4 | H
- "+ New" wraps | single line | fix 15 | H
- **default view is Table** even with cleared storage, though ia-decision describes a board with a table toggle | board first | default `board` in `views/WorkView.tsx` (verify against ia-decision before changing) | M
- empty "Running" lane is a blank column; the table shows an empty "Running" group header | quiet empty lane | in the board, a faint "Nothing running" at `--ink-3`; in the table, hide empty groups | L
- cards: 1px ring, radius 12; lane headers 15/500 with uneven gaps (70 vs 50) | no rings, one rhythm | fix 2; `--space-4` between lane header and first card | M
- Board/Table segment 13/500 jammed at the right edge | toolbar inset | fix 4 | M

### Project Overview (03-project-overview)
- title in the tab strip and again as the H1 | one title | hide the tab label while Overview is active, or drop the H1 | M
- answer card carries a project › session caption | none | fix 5 | M
- child sessions indented with no glyph (x 725 vs 711); the time column ends about 55px before the "New session" action's right edge | one glyph per row, aligned columns | `views/project/Dashboard.tsx`, `styles/project.css` | M

### Canvas (03-canvas)
- session cards about 240px tall holding 2 lines; titles float above the cards as chips; Mermaid shown as raw `sequenceDiagram` source; "Bash" underlined | content-sized cards with the title inside; rendered diagram | `views/project/Canvas.tsx`, `styles/canvas.css` | M
- zoom controls float with no container; unlabelled toolbar icons | one `--raised` pill with tooltips | `canvas.css` | L

### Wiki (03-wiki)
- tree rows inline-block, so they flow side by side | vertical tree (ref 11) | fix 15 | H
- "Overview" twice (page title and doc H1); source-path caption; "Written from"; literal `[[slug]]` | clean doc (ref 11) | fix 5 | H
- diagram nodes square with hard grey shadows | `--r-md`, `--shadow-1` | `styles/canvas.css` or `project.css` | L
- ask bar is a 1220px flat strip, a different anatomy from the composer | the composer card at `--column` | reuse `Composer` | M

### Session tab (04-session, 04-session-running, 04-chat)
- two header bars (`.tabstrip` 48 + `.crumb` 48), title twice | one bar | fix 6 | H
- crumb is text only; the "Sonnet ○ Ask" tags have a ring glyph that reads as a radio button | small icon per crumb, quiet tags | fix 6 | M
- no assistant identity row | name and time row (ref 7) | fix 12 | M
- prose 14/22.4 | about 15–16/24 | fix 7 | M
- composer 800 wide vs column 720; bubble right edge 40px inside | shared edges | fix 11 | M
- permission card: "Bash" caption offset 5px from the card's text edge | no caption | fix 5 | L
- 04-session-running: "Working" is a static dot; a bare amber "12%" next to the spinner | quiet live step line | shimmer the label; give the % a tooltip or hide it below 50% | M
- 04-session-1280 with the panel: crumb truncates at both ends | truncate the project crumb first | `.crumb-project { flex-shrink: 3 }` | M
- step lines (`.work-head`, 28px, 12px chevron, 14px `--ink-3`, green/red counts) | already matches ref 7 | keep; add connector marks (section (c)) | —

### Floating panel (05-panel-pr, -terminal, -recording)
- PR content clipped at the right | fits | fix 3 | H
- 480px flex sibling, squeezes the stage | about 600, floats | fix 10 | M
- dark panel = stage colour plus a ring | raised | fix 10 | M
- PR header lacks the author, files-changed and +/- chips (ref 7: "bwhuffman · main ← branch · 12 files changed +8 -14") | chip row | add them with `.counts` in `PullRequest.tsx` | L
- "Medium risk" wraps to two lines | one-line chip | fix 3 | M
- meta and summary slop; mono paths crowd the finding titles | plain analysis | fix 5; truncate paths in the middle, at `--ink-3` | H
- terminal: second tab row; flush, darker fill | single level, inset | fix 10 | M
- recording empty state: title left-aligned, button centred, caption indented 11px differently | one centred block, or the ref 7/9 recording card with the segmented progress bar once a recording exists | `panel/Recording.tsx` | M
- **Changes facet missing** in every mock session. It is not a code bug: `panel/registry.tsx:46` shows it only when `sessionChanges` has files, and the mock (`mock/live.ts:331`) builds those only from `file_change` blocks, which the fixtures lack. The PR still says files changed while Changes is hidden. | — | add a `file_change` block to the ses-keyset mock transcript; consider falling back to the PR diff | L

### Composer menus (06-composer-*)
- slash and @ menus align with the composer's left edge | OK | — | —
- session settings menu: 15 rows, about 630px tall, covers the card; hover sits on "Default (recommended)" while Sonnet is checked, so it reads as two selections | compact; focus on the checked row | submenus for Model and Mode; Effort as a segmented control; initial focus = checked (`views/session/ModelMenu.tsx`) | M
- split send (34+24×30) | 32px circle plus a detached chevron | fix 11 | L

### Automations (07-automations)
- "Automations" + "+" in the list pane and again as a 22px h1 + "+" in the detail pane | one title | drop the detail h1 when nothing is selected (`WorkflowsView.tsx`) | M
- PR glyph on every event automation (Issue triage, Issue pickup…) | glyph per trigger | map trigger → glyph in `glyphs.tsx` | M
- state as the words "on / off / paused" right-aligned | a small switch | `styles/automations.css` | M

### More screens (08-more-*)
- Agents: "Read-only" checkbox on its own centred line | inline | fix 15 | H
- Agents: "Not used yet · starter" meta; placeholder "Edit, Write, mcp__linear" (a raw id) | plain words | `views/agents/*` | L
- Agents: name field is a grey filled box; emoji picker in a grey box | quiet inline title, filled on focus | `library.css` | L
- Skills: slug names (`fast-commit`); "Unused for 30 days" at x=661 vs rows 672 vs titles 708 | display names, one edge | `SkillsView.tsx`, fix 4 | M
- Learnings: two groups split by an unlabelled 50px gap; raw backticks in titles | labelled sections; inline code | `LearningsView.tsx` via `Markdown` inline | M
- Brag: repo slugs as meta; filter tabs, title and rows at three x positions | names; one edge | fix 4 | M
- Archive: page "Archive", palette "Go to Done" with the archive icon | one noun | `CommandPalette.tsx` | L

### Palette (11-palette)
- sequence key legends ("g h", "g w") | none (owner rule) | fix 5 | M
- "New project" uses the Work grid icon | its own icon | `CommandPalette.tsx` | L
- the scrim lightens the app instead of dimming it | dim | `--scrim: rgb(0 0 0/.18)` | L

### Settings (09-settings-*)
- grouped inset lists missing; 70px title gap; 304px sub-nav for 7 items | fix 13 | H
- pop-ups look like buttons (grey chips, no chevron) | NSPopUpButton look | fix 13 | H
- Recordings: segmented control with no track | track plus thumb | fix 13 | H
- Appearance: lone segmented control with no label row | labelled row | `SettingsView.tsx` | M
- Memory: bare mono "853 MB"; label wraps at 1440 | "Memory in use · 853 MB" in the UI font, breakdown as sub-rows | remove `.mono` (SettingsView.tsx:41,45) | H
- Usage: two grey percentages | labelled rows with a 6px bar (`--run` on `--fill`) | M
- Repositories: no icons, button top-left, `org/repo` ids | grouped list, repo name, "Synced 2m ago", + below the list | M
- Connectors: raw lowercase ids (`context7`, `sentry`, `cockpit`), the app's own server listed, "Needs authentication" caption with no action, no marks, no grouping | section (c) | H

### System level (tokens and stylesheets)
- 2 hard-coded weights and 9 hex lines outside tokens.css (library.css:36–44 agent tints; app.css:214), against DESIGN.md's "every value is a token" | 0 | move to tokens | M
- gaps 2px ×31, 6px ×6, 5px ×3; radii 1/2/4/9/999px literals; about 280 px literals outside tokens | 4px grid; add `--space-0: 2px`; ban 5/6/10 | M
- font: Inter Variable `cv11, ss03`, antialiased, correct for macOS. Keep Inter (the owner chose the reference look); add `letter-spacing: -0.005em` at 15px. Switching to SF via `-apple-system` would feel more native but goes against that choice; it's the owner's call. | L
- already right, keep: `cursor: default` and `user-select: none` on chrome, native overlay scrollbars, 120/200ms motion, reduced-motion respected.

### Proposed token corrections

| Token | Now | Proposed |
|---|---|---|
| `--text-xs` | 12 | 12/16 |
| `--text-sm` | 13 | 13/18, meta only |
| `--text-md` | 14 | **15/22**, body, rows, settings |
| `--text-lg` | 15 | **16/24**, transcript and panel body |
| `--text-xl` | 22 | 22/28 page title |
| `--text-2xl` | 28 | 26/32 panel hero |
| `--lh-tight` / `--lh-body` | none | 1.25 / 1.45 (replace 11 ad-hoc values) |
| `--space-0` | none | 2px |
| `--row-h` | none | 36 (sidebar and list), 44 (settings) |
| `--r-md` | 12 | 10 (groups, cards); keep `--r-lg` 14, `--r-xl` 18, `--r-2xl` 20 |
| `--shadow-1` | 1px ring | `0 1px 2px rgb(0 0 0/.06)` |
| `--shadow-2` | blur 16 + ring | `0 8px 24px rgb(0 0 0/.10), 0 1px 3px rgb(0 0 0/.06)` |
| `--shadow-float` | blur + ring | the same without the ring; apply to `.stage` and `.panel` |
| `--focus-ring` | none | `0 0 0 3px color-mix(in srgb, var(--focus) 35%, transparent)` |
| `--icon-sm/md/lg` | none | 12 / 16 / 18, effective stroke 1.5 |

## (c) Connectors page spec

### What the owner asked for, and the one decision it overturns

The owner wants it to "look like an actual app" and says "my robot should be able to call every mcp it has access to." Two earlier rules in `docs/audit/devin-connectors.md` fall because of this, and both need to be recorded as overturned, not quietly dropped:

1. **"Marks, not logos"** (ground rules 3–5): no third-party logo is bundled, and every connector gets a text-initial mark. Replace it with: **real brand marks for known services, and a neutral server mark for everything else.** Keep the old rule's safeguards: monochrome marks only, drawn at the brand's own proportions, never recoloured to mean a state, and never used as a button.
2. **Per-level switching** (§d.4: session → agent profile → project → CLI, switching a connector off writes `deniedMcpServers`). Replace it with: **every session gets every connected server.** The only way to take a server away is a global "Pause", and it lives in the connector's ⋯ menu. `crates/agents/src/connectors/policy.rs` keeps one level (global) and stops at that. The cockpit's own server never appears on the page.

Unchanged from the earlier doc: the Claude CLI owns connector state (`claude mcp add/remove/list`, `gh auth status` for GitHub); approvals stay on Claude Code's permission card; health words appear only when something is wrong.

### How the reference apps do it (research, Dec 2026)

| App | Where | Row anatomy | Add custom | Permissions |
|---|---|---|---|---|
| Claude (desktop/web), [help](https://support.claude.com/en/articles/11176164-use-connectors-to-extend-claude-s-capabilities) | Customize › Connectors; "+" opens a directory by category | logo · name · Connect / ⋯ (Disconnect) | Add › Custom › Web: name + URL, sign-in "now / when needed / none" | per connector, a Tools tab grouped read-only vs write: Always allow / Needs approval / Blocked |
| Cursor ([docs](https://cursor.com/docs/mcp), now redirects) | Settings › MCP | name · tool count · one toggle per server; separate groups for team / personal / workspace | edit `mcp.json`; marketplace "Add to…" with OAuth | the confirm prompt in chat can be expanded to show the arguments |
| Raycast, [manual](https://manual.raycast.com/ai/model-context-protocol) | Manage MCP Servers | name · status · tools · details | "Install New Server" form | "Logout Server" (clears tokens, keeps the server); read-only tools pass without asking |
| ChatGPT, [help](https://help.openai.com/en/articles/11487775-connectors-in-chatgpt) | Settings › Apps / Plugins | logo · name · Connect | — (admin / dev mode) | per app: Always ask / Allow read / Allow low-risk / Allow all; "permissions don't grant new access" |

What they share: each row has a logo, a name, one line of purpose and one state or action; destructive actions sit in ⋯; custom servers are a secondary action. **None of them puts a tool grid on the main screen.**

### Icon source decision

**Use `simple-icons`** (npm, v16.x, CC0-1.0, about 3,500 marks, `sideEffects: false`).
- Each named import (`import { siGithub, siLinear, siNotion, siFigma, siSentry, siVercel, siStripe, siSupabase, siPostgresql, siJira, siGoogledrive, siGmail, siUpstash } from "simple-icons"`) tree-shakes in Vite with no plugin. Only the marks you import end up in the bundle, a few hundred bytes each, so it works offline.
- Each export has `title`, `slug`, `path` (24×24), `hex` and `guidelines`.
- Render it in one component, `app/src/components/BrandMark.tsx`: `<svg viewBox="0 0 24 24" width={16} height={16} aria-hidden><path d={icon.path} fill="currentColor"/></svg>`.
- **Draw it in `--ink` (monochrome)** so it sits with the 1.5-stroke glyphs. The brand hex is used only in the 32px tile on the Connectors page, if at all. That matches the reference crops, where the GitHub/GitLab marks are monochrome or a single colour.
- **Licence caveat** (the simple-icons [DISCLAIMER](https://github.com/simple-icons/simple-icons/blob/develop/DISCLAIMER.md)): CC0 covers the SVG drawing, not the trademark. Follow each brand's guidelines: show the mark unmodified, next to the service's name, to say "connects to X" and not to imply endorsement. Put one line in the About/licences screen.
- **Gaps:** Slack was removed in v16 after a trademark objection, and Playwright, Context7 and Microsoft are missing too.
  - Copy Playwright's SVG once from `@iconify-json/logos` (gilbarbara, CC0-1.0) into `app/src/components/brandMarks.ts`. Do not depend on the 8.4 MB JSON at runtime.
  - **Do not ship Slack's mark.** Its owner objected, so Slack gets the neutral mark until there is written permission or Slack's own press kit is used under its terms.
  - Context7 gets the neutral server mark.
- **Rejected:** svgl.app (no licence or trademark statement, no offline package); `@icons-pack/react-simple-icons` (the same set behind a wrapper, so it adds nothing).

**Neutral server mark:** a 1.5-stroke glyph in `components/glyphs.tsx`: two stacked rounded rectangles (a server), 16px, `--ink-2`. It is used for any connector without a brand entry and for custom servers. Do not use a letter tile: next to real logos it reads as a placeholder.

### The page

```
Settings ▸ Connectors                                        (stage, 720 column)
─────────────────────────────────────────────────────────────────────────────
Connectors                                                   [ Add custom… ]   ← secondary, plain button
Claude can use every connected service in every session.

Services
┌───────────────────────────────────────────────────────────────────────────┐
│ [GH]  GitHub              Open pull requests, read issues and checks   Connected  ⋯ │
│ [LN]  Linear              Read and create issues                        Connected  ⋯ │
│ [SN]  Sentry              Look up errors and stack traces          [ Sign in ]     │
│ [NO]  Notion              Read and write pages                     [ Connect ]     │
│ [FG]  Figma               Read designs and export assets           [ Connect ]     │
└───────────────────────────────────────────────────────────────────────────┘

Developer tools
┌───────────────────────────────────────────────────────────────────────────┐
│ [▤]   Context7            Current docs for any library                  Connected  ⋯ │
│ [PW]  Playwright          Drive a browser to test pages                 Paused     ⋯ │
│ [▤]   my-db-server        Custom                                        Not working ⋯ │
│        Can't start: command not found. ▸ Show details                                │
└───────────────────────────────────────────────────────────────────────────┘
```

**Row anatomy.** The list is grouped and inset like a macOS System Settings list. The group is a `--raised` surface, `--r-lg`, with no outer border, hairline separators between rows that start at the text, not the edge, and a row height of 52.
- 28px mark tile (`--fill`, `--r-md`) with the 16px mark centred.
- Name: 15px medium, `--ink`.
- Purpose: one line, 13px, `--ink-2`, written by us, not the server's description.
- State on the right:
  - **Connected**: 13px `--ink-3` text. No dot, because colour is not needed when all is well.
  - **Connect / Sign in**: a small secondary button, the row's only button.
  - **Paused**: `--ink-3`.
  - **Not working**: `--danger` text, plus a second line with the CLI's reason in plain words.
- ⋯ at the far right on hover or focus (always for rows that need attention).

**Order.** Connected services first, then the ones that need you, then the rest of the catalogue. The catalogue's unconnected entries are listed under "Services" in place of a separate directory modal: with eight entries a directory is ceremony.

**Groups.** *Services* holds accounts the user signs into: GitHub through `gh`, and the remote HTTP servers Linear, Sentry, Notion and Figma. *Developer tools* holds local stdio servers (Context7, Playwright) and any custom server. The split is honest about cost: only Developer tools start a local process.

**⋯ menu.** Items, in this order:
- **Pause** (or **Resume**): see the memory section.
- **Sign out**: keeps the server and clears its tokens, as Raycast does.
- **Show details**: a sheet with the scope, the command or URL, and the tools list in read-only form. This is the only place tools are listed.
- **Remove…**: destructive, with a confirm.

**Add custom…** opens a sheet with the fields Name, Type (Local command / Remote URL), the command or URL, and Sign-in (Now / When needed / None, as Claude does). It writes through `claude mcp add --scope user`. The words "MCP server" appear only in this sheet's subtitle.

**What is not on the page:** a per-session picker, tool grids, "Always allow" toggles, a status dot on every row, server ids (`context7`, `cockpit`), lowercase raw names, scope labels, or command strings outside "Show details".

**States in plain words.**
- **Connected**: shown quietly.
- **Needs sign-in**: shown as the Sign in button.
- **Not working**: the second line gives the reason ("Can't start: command not found", "Sign-in expired").
- **Checking…**: shown only after 1 s, as a spinner in place of the state.
- **Paused.**
- No "Needs authentication", no "Not checked", no "Failed to connect (exit 1)".

**Optimistic behaviour.** Connect, Pause and Resume change the row in the same frame through `optimistic` in `lib/cache.ts`. A refusal takes the change back with a toast.

### Memory: the honest trade-off and the light handling

- A local (stdio) server is a child process of **each** live Claude Code session: about 90 MB each here.
- Remote HTTP servers and GitHub through `gh` cost about nothing per session.
- The live-session cap is `agents.max_live`, default 4. The sidecar hibernates the session idle longest.
- Worst case with two local servers: 4 × 2 × 90 MB ≈ 720 MB on top of the sessions themselves. That is the price of "every session can call every server".

Handling, lightest first:
1. **Default: do nothing visible.** Every connected server is on in every session.
2. **Pause** is in the connector's ⋯ menu, off the main path. It stops the server for new and resumed sessions by writing it to the global `deniedMcpServers`, and the row reads "Paused". Running sessions keep it until they hibernate or restart; say so in the menu item's subtitle: "Stops it in new sessions".
3. **Settings › Memory** shows one plain line when local servers are the main cost: "Developer tools use about 720 MB across 4 sessions." It links to Connectors. Rows on the Connectors page carry no MB figures.
4. **Not proposed:** lazy per-tool start or per-session subsets. Claude Code starts the configured servers when a session starts, and building our own on-demand proxy is out of scope and against "light on RAM" (it would be another long-lived process).

### Connector tool calls in the transcript (where the logo pays off)

Claude Code names MCP tools `mcp__<server>__<tool>`. The transcript already folds tool calls into grey step lines ("› Ran 1 command").
- For a connector call, put the **16px brand mark** (or the neutral server mark) in `--ink-2` right after the chevron.
- Write the step in words: "› [Linear mark] Created an issue in Linear", "› [Context7 mark] Looked up React docs". Never `mcp__linear__create_issue`.
- When several calls fold together, show up to three marks overlapped by 4px (as the reference header does with its four app icons) before the summary: "› [GH][LN] Read 3 issues and opened a pull request".
- The permission card for a connector tool uses the same mark next to its title ("Linear wants to create an issue") and keeps Allow / Deny / Add a note.

The mapping from server name to mark and verb is one table in `components/brandMarks.ts` (`{ slug, mark, name, verbs: { create_issue: "Created an issue" } }`), with a fallback of "Used <Name>". Step lines render in `app/src/views/session/Work.tsx`: group lines at about :370-380 (chevron Icon :371, `.work-label` :372, counts :373), the no-group fallback at :348-351, and per-tool rows at :199-208 (`.tool-head`). The mark goes in a 16px slot between the chevron and `.work-label` (`.work-head`, shell.css:157). Group lines are 28px tall, label 14px `--ink-3`, which already matches the reference.

## (d) Do not do

- Do not copy the reference's structure (its bot list, its icon rail) or its name, logo or "Devin's analysis" wording. Take only its look and components.
- Do not fix "too small" by scaling everything. Go to 15px UI text and 36px rows, and stop there.
- Do not replace rings with darker borders, or add coloured side stripes. Separate things with space and one elevation.
- Do not add explainer captions, paths, ids, shas, costs or key legends to fill space. Empty states are a title and at most one button.
- Connectors:
  - No per-session picker, tool grid, "Always allow" toggles, MB figures on rows, or status dots on healthy rows.
  - Don't show the app's own server.
  - Don't bundle Slack's mark (its owner objected to simple-icons).
  - Don't recolour brand marks to mean a state.
  - Don't load the 8.4 MB Iconify JSON at runtime.
- Do not build an MCP proxy, lazy-start layer or per-session server subsets to save memory. Use Pause in the ⋯ menu and the existing live-session cap.
- Do not make the floating panel a full-height docked pane, and do not let it squeeze the conversation below 560px.
- Do not run `bun tauri dev` to check this work while someone else owns that checkout. Use the mock preview on your own port with your own `cacheDir` (see "How to reproduce").

## (e) Acceptance checks

### How to reproduce
1. Start a mock preview on a private port with its own Vite cache. Use a config like `scratchpad/uxs/vite.ux.config.mjs`, which imports `app/vite.config.ts` and sets `cacheDir` and `server.port: 1501`. Run it with `VITE_COCKPIT_MOCK=all bunx vite --config <that file>`.
2. Run `bun scratchpad/uxs/walk.ts 1440 900 light 9461` (and `dark`, and `1280 800`), plus `extra.ts` and `board.ts`.
3. Compare the new captures with the same names in `scratchpad/ux-audit/` and with ref 7.

### Measurements (CDP `Runtime.evaluate` in the preview; run at 1440×900 and 1280×800, light and dark)
1. **Stage floats.**
   - `.stage`: computed `border-radius` is at least 16px on all four corners.
   - `margin-right` and `margin-bottom` are at least 12px.
   - `box-shadow` has a blur of at least 24px and no `0px 0px 0px 1px` term.
   - `getBoundingClientRect().right` is at most `innerWidth - 12`.
2. **No rings.** `.ask`, `.card`, `.composer` and `.panel` have no `0px 0px 0px 1px` in `box-shadow`. `grep -rcE '1px solid var\(--rule\)|0 0 0 1px' app/src/styles` sums to 6 or fewer (about 29 today).
3. **PR facet fits.** On `#/session/ses-keyset` with the Pull request facet open, `.panel-body.scrollWidth <= .panel-body.clientWidth` (632 vs 480 today).
4. **Wiki tree is vertical.** `#/item/wi-431/wiki`: no `.wiki-page-row` has computed `display: inline-block`, and every row has a distinct `offsetTop`.
5. **One page inset.** `.page-title.x - .stage.x` is the same (32 ± 1) on `#/work`, `#/skills`, `#/learnings`, `#/brag` and `#/automations` (today 0 / 40 / 40 / 40 / detail pane). The Work "New" `.btn` is 30px tall with a single-line label.
6. **Type and rows.**
   - `getComputedStyle(document.body).fontSize` is `15px`.
   - `.rail[data-open] .rail-btn` and `.side-lists .pane-row` are the same height, at least 34px (30 and 28 today).
   - `.markdown p` in the transcript is at least 15px.
7. **One header in a project.** On a session tab inside a project, the chrome above the transcript (`.tabstrip`, plus `.crumb` if present) totals 48px or less (96 today).
8. **Shared column.** `.composer`, `.msg-user`'s right edge and `.markdown`'s left edge sit on `--column` within 1px.
9. **Panel.** The default `.panel` width is between 560 and 600. In dark, the panel's `backgroundColor` differs from the `.stage` background.
10. **Icons.**
    - `grep -rnE 'size=\{?(11|13|14)\b' app/src | wc -l` returns 0 (42 today).
    - Every visible stroke icon has an effective stroke (`stroke-width × rendered width / viewBox width`) of 1.5 ± 0.1, including `.pane-glyph` (1.0 today).
11. **Tokens only.** `grep -rnE 'font-weight:\s*[0-9]|#[0-9a-fA-F]{3,6}\b' app/src/styles | grep -v tokens.css | wc -l` returns 0 (11 today). `grep -rhoE 'gap:\s*(5|6|10)px' app/src/styles | wc -l` returns 0.
12. **Focus.** `grep -n 'focus-visible' -A2 app/src/styles/app.css` shows no `border-radius`. A focused `.btn` keeps its 8px radius.
13. **Settings.** `.set-row` is 44px tall, inside a `.set-group`. The bottom of `.page-title` is no more than 24px above the first group (70 today). The Memory label is one line (height 22px or less).
14. **Slop scan.** `document.body.innerText` on PR facet, Wiki, Home, Palette and Connectors has no match for `/Generated for [0-9a-f]{7}|\$\d+\.\d{2,3}|\[\[|^g [a-z]$|mcp__|context7|It costs/m`.
15. **Connectors.**
    - On `#/settings/connectors`, rows are 52px tall, and each has an `svg` mark with `aria-hidden`, a title-case name, one purpose line, and either a state word or exactly one button.
    - There are two groups, "Services" and "Developer tools".
    - No row names `cockpit`.
    - "Not working" rows have a second line with a plain reason.
    - Pause or Resume changes the row in the same frame (with `localStorage["cockpit.dev.delay"]="1500"`).
16. **Connector step lines.** In a session whose mock transcript has an `mcp__linear__create_issue` tool call, the folded `.work-head` shows a 16px mark before `.work-label`, and the label reads in words ("Created an issue in Linear"), not the tool id.

### Not checked
- No real Tauri window: the developer owns `bun tauri dev`, and no real-window `shots11` appeared during the audit. Vibrancy, traffic-light placement and native menus are unverified.
- The Changes facet isn't covered: no mock session has `file_change` blocks.
- Hover and pressed states were only sampled with CDP, not as a full grid.
- Motion was read from CSS durations; it wasn't recorded.
- `views/settings/Connectors.tsx` was being rewritten during the audit, so the connectors screenshot shows the interim 28-line version.
- The simple-icons facts come from the npm tarball (v16.40.0, CC0-1.0). The Slack removal is from secondary sources plus issue #14140; the removal PR wasn't read.
