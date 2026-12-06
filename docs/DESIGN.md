# Design direction (from the user, 2026-12-06)

Super minimal. The first UI had too much text on screen; most of it goes.

References in `docs/design-refs/`:
- `5.png` (Copilot) — the overall look. Slim sidebar: New, Search, a few destinations, then a plain
  "Recent" list. Main area is one centred column with lots of empty space. The chat composer is a
  floating rounded box at the bottom. Warm off-white background, almost no borders, no cards-in-cards.
- `3.png` (Notion board) — the Work tab. Columns by status with a soft tinted header pill and a count,
  cards with a title and a couple of small property chips, "+ New" at the bottom of a column.
- `4.png` (Slashspace) — the view of one piece of work. An infinite canvas: boxes for the sessions,
  artifacts and notes that belong together, joined by thin curved lines, with a small floating
  toolbar at the bottom centre and zoom controls at the edge.

Decisions the user made:
- One board card = one piece of work (a project/ticket holding all its sessions and artifacts).
  A session attached to nothing is its own card. Columns: Needs you / Running / Idle / Done.
- A project (piece of work) opens as a full-window page with a tab strip, like browser tabs:
  - **Dashboard** (always first): the project at a glance — its sessions, its artifacts, its PRs
    and their check status, anything waiting for the user — each a plain list where a click goes
    there. No prose, no descriptions.
  - **Canvas**: the Slashspace-style view of the same things. Starts filled in from real data
    (item → its sessions → the artifacts each produced; a fork hangs off its parent); the user can
    drag boxes, add notes and links, and draw their own lines. Positions are saved. Storage and
    rules: `cockpit_core::canvas::CanvasService` (load / place / add / set_text / remove / connect /
    disconnect).
  - **One tab per open session** (and per open artifact). Clicking a session on the dashboard or
    canvas opens it as a tab; tabs can be closed and reopened; "+" starts a new session in the project.
- A session is the whole screen, never a chat inside a card: exactly the Copilot reference — one
  centred column of messages on the page background, no surrounding box, no header bar of stats,
  the composer floating at the bottom. Terminals and the session's artifacts are reached from small
  icons at the top right (side panel or tab), not stacked boxes.
- A session attached to no project opens the same full-screen way, with no tab strip.
- New session = the native folder picker, straight away. No form. Recent folders one click away.
  OpenCode is a separate palette command, not a field.

Text to remove (the user called it slop):
- Summary sentences under titles ("5 items: 1 from GitHub, 4 plain sessions, 0 manual",
  "5 waiting for you · 4 learnings to review", "7 messages · 3 tool calls, collapsed").
- On-screen keyboard legends ("j k move · ↵ open") and key caps on buttons. Shortcuts still work;
  they are listed in the command palette only.
- Table chrome: column headers like State / Title / Type / Agent / Updated / Actions, per-row
  "Promote" buttons, repeated "Claude Code" on every row. Secondary actions live in a row's
  "…" menu or the palette.
- Paths, ids and hashes anywhere in the UI (`/private/tmp/claude-501/...`, session ids, shas). Show the
  folder or project name only; the full path is a tooltip. A session with no title shows its first
  prompt, never a path or "workflow: x".
- Counters and status notes about the view itself ("4 messages · 1 tool calls, collapsed"),
  explanatory captions, helper descriptions, empty-state paragraphs (one short line at most).
- Labels that restate what an icon or position already says, badges on badges, "mock" tags.
Rule of thumb: a row is a title plus at most one quiet line of metadata; a screen has one heading
and no subtitle; anything the user did not ask to see is behind hover, "…" or the palette.

Standing rules still apply: no coloured left-border stripes for state (tint or icon instead);
cards in a row share a fixed height.
