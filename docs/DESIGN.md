# Design

The structure is this app's own (`docs/audit/ia-decision.md`): projects are the unit of work. The look and the
components come from the reference screenshots in `docs/design-refs/` (`docs/audit/devin-adoption.md` §1): neutral
surfaces, Inter for text, the existing mono for code, colour only on state and pull-request glyphs. Dark mode is derived
from the same tokens. The window carries no product name.

## Tokens (`app/src/styles/tokens.css`)

Every colour, radius, weight and measure is a token; no other stylesheet holds a hex value or a weight number.
Surfaces `--chrome` (window, sidebar) › `--surface` (the stage) › `--raised` (cards); fills `--fill`, `--fill-2`; text
`--ink`, `--ink-2`, `--ink-3` (4.5:1 on `--fill-2`); state `--needs` (amber), `--danger`, `--ok`, `--run` (blue: unseen),
`--branch` (purple: merged). Radii `--r-xs…--r-2xl`; weights `--w-regular/medium/semibold`; measures `--bar-h` 44,
`--head-h` 48, `--column` 720.

**Scale and density** (fixed; change only when the owner asks): text 12/13/14/15/22/28 on line heights
16/18/20/22/28/34, body 14/20, prose 15/22; spacing `--space-0…`; rows `--row-h` 30 (sidebar), `--row-h-md` 36,
`--row-h-lg` 40 (settings and list rows); message box min 104. Layout primitives live in `components/layout.tsx`
(Page, PageHeader, Section, Row, Card). `scripts/check-tokens.mjs` runs first in `bun run build` and fails on a raw
px/rem, hex or weight outside `tokens.css` and on unbalanced braces; its exception list stays at five or fewer.

**Centring**: every page column (`.page-inner`) and the session column with its message box is centred in the space it
owns, within 2 px, and never sits under the floating panel.

**ui-check** (`bun run ui-check`, Playwright WebKit on the mock preview): 3 window sizes × light/dark × sidebar
open/closed × every screen, hover on rows, and the menus, dialogs and panel behind clicks. It fails on wrapped
single-line controls, off-centre icons and labels, clipped text, row heights off the token, gradient fills, off-centre
columns, and menus outside the window or with cut labels. A defect found by eye is fixed as a class and gets a check
here. It must pass before each commit.

## Frame

- **Title bar** (44, overlay, traffic lights): sidebar toggle, back, forward. It drags the window.
- **Sidebar** (`components/shell/Rail.tsx`), labelled, 232 wide, ⌘B collapses it to icons: New, Search, Home (a dot when
  something waits for you), Work, Automations, More (Agents, Skills, Learnings, Activity, Archive); then **Projects**
  by name with a state glyph, the open one listing its open sessions, "+" makes one; then **Chats** (five most recent,
  "All chats"); Settings and the usage ring at the bottom. It never holds lanes, a Needs-you list, a pull-request group,
  counts or second lines.
- **Stage**: the white surface with one rounded corner. Automations and Settings keep a list of their own beside it.
- **Glyphs** (`components/glyphs.tsx`) are the only colour on a row. One per row: needs you › failed › working › pull
  request › branch › unseen › idle. Unseen also sets the title in medium weight. No coloured side stripes anywhere.

## Screens

- **Home**: the message box (folder, project, agent chips; send starts a session, a tab in the project when one is
  picked), then, each only when it has rows, five rows then "Show all": Needs you (answered in place, same card and store
  as in the session), Finished unseen ("Mark all seen"), Running, Pull requests (state glyph, review state), Tickets with
  no session ("Start"), Todos (unchecked boxes in project notes; ticking writes the note). No greeting, no stats.
- **Work**: one card per project in lanes Needs you / Running / Ready / Done. The first three are derived; Done is the
  shipped log of 14 days. Drag only to Done (mark done) and from Done to Ready (reopen). Board | Table toggle, remembered.
- **Project**: a tab strip over the main column. Fixed: Overview, Canvas, Wiki. Then one closable tab per open session or
  note, then "+". Tabs are remembered per project; ⌘1–9 pick a tab, ⌘W closes one, ⌘⇧T reopens. Overview: sessions,
  resources, notes and artifacts, pull requests, checks, activity, and a message box that starts a session in the
  project. Wiki is per project and only the page tree and the page: refresh is in the header's Generate menu; ask,
  place on canvas, rebuild and remove are behind the page's "…"; a stale page is a dot. Its pages are project artifacts.
- **Agents** (More → Agents) are shown by name only: no avatar, emoji or colour anywhere. **Activity** (More) is the
  log of what you shipped (backend `brag`). There is no Recording feature.
- **Session** (a project tab, or a chat on its own): breadcrumb (project › title, quiet model and mode tags, connector
  and PR chips), one centred column, folded work lines, the PR card, answer cards above the floating message box.
  The floating panel (radius 20, inset 12) holds facets of that session: Changes, Pull request, Terminal;
  a tab shows only when it has content, except Terminal. Notes and Inspector are behind its "…".
- No Inbox, Reviews or global Wiki screen: `#/inbox`, `#/reviews`, `#/wiki` land on Home or Work.

## Three behaviour rules

1. **Projects organise the work.** Everything is reachable from its project; sessions, notes and links move between
   projects (drag a session onto a project, or the row menus); a chat becomes a project from its menu.
2. **Nothing reloads on a revisit.** Up to six sessions stay mounted behind the one on screen
   (`components/shell/Kept.tsx`): messages, follow subscription, scroll, draft, unfolded rows and panel are kept, the
   least recently shown is dropped, and a row or tab under the pointer or the arrow keys is warmed. Lists live in a
   window cache (`lib/cache.ts`): drawn from it on the first frame, read again behind it. Memory stays bounded: each
   kept session holds at most its last 1,000 messages (`HELD` in `views/session/live.ts`) from at most the last 16 MB
   of its transcript (`TAIL_BYTES`); older messages are let go as new ones arrive and read again only when you scroll
   to the top or choose "Load earlier messages". Only the rows near the viewport are in the DOM.
3. **Every gesture shows at once.** Send, start, create, rename, move, mark done, archive, delete, answer, mark seen,
   model/mode and automation toggles change the screen in the same frame (`optimistic` in `lib/cache.ts`, stand-in rows
   with `new:` ids in `lib/starting.ts`) and are taken back with a toast when the backend refuses. In dev,
   `localStorage["cockpit.dev.delay"]` (ms) and `["cockpit.dev.fail"]` (call-name pattern) prove it.

## Native feel

Default cursor and no text selection on chrome, no overscroll bounce, focus rings only from the keyboard, motion off
under reduced motion, live-session cap and hibernation, and the Memory line in Settings.
