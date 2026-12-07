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

## Frame

- **Title bar** (44, overlay, traffic lights): sidebar toggle, back, forward. It drags the window.
- **Sidebar** (`components/shell/Rail.tsx`), labelled, 232 wide, ⌘B collapses it to icons: New, Search, Home (a dot when
  something waits for you), Work, Automations, More (Agents, Skills, Learnings, Brag sheet, Archive); then **Projects**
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
  project. Wiki is per project (pages left, page right, Generate/Refresh with synced or stale, ask box); its pages are
  project artifacts and can sit on the canvas.
- **Session** (a project tab, or a chat on its own): breadcrumb (project › title, quiet model and mode tags, connector
  and PR chips), one centred column, folded work lines, the PR card, answer cards above the floating message box.
  The floating panel (radius 20, inset 12) holds facets of that session: Changes, Pull request, Terminal, Recording;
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
