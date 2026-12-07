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
- J11 memory and connectors: Connectors page stuck on "Checking connectors…" (empty list). **blocker**.
- Look: stage title left edges 0 / 262 / 414 (above); Work title touches the stage edge; "+ New" stacks its icon over
  its label; Canvas opens at 36% with unreadable nodes and no source nodes. **major**.

Spend round 1: 0 real turns.

Fixes this round (branches merged after review): session screen (one header bar, floating panel, shared column,
identity row, slop removed, "no conversation" root cause, 1,000-message cap, selftest selectors, recording titles,
load-independent follow test) — 71f91d0. Spacing system, connectors, sources and Generate: in progress.
