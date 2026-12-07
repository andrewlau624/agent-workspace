# IA decision: the reference's look, this app's structure

Date: 2026-12-07. Supersedes `devin-adoption.md` section 2; its section 1 (tokens, components) stands.
**Projects are the unit of work; the reference only donates components** (rows, glyphs, chips,
breadcrumb, PR card, floating panel, composer).

## 1. Primary navigation: a labelled sidebar

Chosen: **labelled sidebar**, collapsible to icons. Rejected: icon rail, and rail + list pane. Why:
- "got rid of … 'i can manage my work in projects'": the list pane groups by state first
  (Needs you / Pull requests / Sessions), which makes sessions the unit. A sidebar that lists
  projects by name puts the project back as the thing you click.
- Five destinations leave room for words; rail + pane + tabs + panel would be four levels of chrome.
- "i dont want the sidebar ready": state groups do not belong in the sidebar. State lives in Work.

Entries, top to bottom:

| # | Entry | Key | Notes |
|---|---|---|---|
| 1 | New | ⌘N | Focuses the Home composer. Not a screen |
| 2 | Search | ⌘K | Palette: projects, sessions, wiki pages, artifacts, archive, commands |
| 3 | Home | ⌘1 | Dashboard. Carries the needs-you count as its badge |
| 4 | Work | ⌘2 | Lanes / table of all projects |
| 5 | Automations | ⌘3 | Library and builder |
| 6 | More | | Agents, Skills, Learnings, Brag sheet, Archive |
| | **Projects** (label) | | Active projects, most recent first. One row each: state glyph + name. Expands to its open sessions (children indented one level). "+" on the label makes a project |
| | **Chats** (label) | | The 5 most recent project-less sessions, then "All chats" |
| bottom | Settings | ⌘, | General, Connectors, Models and permissions, GitHub, Appearance |

Inbox is gone as a destination: Home's Needs you is the only place to answer from a list (one
store, one answer component). The Learnings dot rolls up onto More.

The sidebar must NOT contain: a Needs you list, a Ready/Done/Running grouping, a Pull requests
group, agents/bots as rows, a Wiki entry (wiki is per project), archived projects, counts other
than the Home badge, second-line status text on rows.

The Home badge, the amber glyph on a project row, and ⌘J (jump to next blocked session) replace the
sidebar Needs you list.

## 2. Home: the dashboard

One centred column (max ~760px). Sections in this order; **a section with no rows is not rendered**
(no header, no empty text).

| # | Section | A row shows | Click | Inline action |
|---|---|---|---|---|
| 0 | Composer | Project chip (default "No project"), agent chip, connector chips | Send starts a session; with a project it opens as a tab there, without one it is a chat | |
| 1 | Needs you | Glyph, the question or permission in one line, project name, age | Opens the session tab scrolled to the request | Allow / Deny, or the option buttons, on the row |
| 2 | Finished, unseen | Session title, project, one-line result (`+12 −3`, "PR opened", "5 tests passed") | Opens the session tab; marks seen | "Mark all seen" on the header |
| 3 | Running | Title, project, current step, elapsed | Opens the session tab | Stop in "…" |
| 4 | Pull requests | PR glyph by state, title, repo #n, checks (pass / fail / running), review state (findings count, approved, changes requested) | Opens the owning session with the panel on Pull request; a PR with no session opens as a PR tab | "Fix checks" when failing |
| 5 | Tickets | Issues and review requests assigned to you with no session yet: title, repo #n, label | Opens a prefilled composer sheet | "Start" creates project + session in one click |
| 6 | Todos | Unchecked items from project notes: text, project | Opens that project's Overview at the note | Checkbox ticks it; "Start session" in "…" |

Order: what blocks agents, then what changed while away, then in flight, then the external queue,
then self-set tasks. Each section shows 5 rows, then "Show all n" in place.

```
┌ sidebar ──────┐┌───────────────────────────────────────────────────────────┐
│ ⊕ New         ││                                                           │
│ ⌕ Search      ││   ┌─────────────────────────────────────────────────────┐ │
│ ⌂ Home      2 ││   │ Ask, plan, or start work                            │ │
│ ▦ Work        ││   │ + [No project ▾] [Default agent ▾] ◈ ◈         ( ↑ )│ │
│ ◷ Automations ││   └─────────────────────────────────────────────────────┘ │
│ ⋯ More        ││                                                           │
│               ││   Needs you 2                                             │
│ Projects    + ││   ● Run a database migration?   Invoices · 4m [Allow][Deny]│
│ ● Invoices    ││   ● Which reconnect behaviour?  Retry queue · 1h  [Answer]│
│ ◌ Dark mode   ││                                                           │
│ ○ CS 61B hw4  ││   Finished, unseen 3                       Mark all seen  │
│               ││   ✓ Cover cursor edge cases     Invoices · 5 tests passed │
│ Chats         ││   ✓ Dark mode tokens            Dark mode · PR opened     │
│ Why is fsync… ││                                                           │
│               ││   Running 1                                               │
│               ││   ◌ Offset fallback             Invoices · editing · 6m   │
│               ││   Pull requests 2                                         │
│               ││   ⑂ Keyset pagination   api #431 · ✓ checks · 2 findings  │
│               ││   ⑂ Dark mode tokens    web #88  · ✗ checks   [Fix checks]│
│               ││   Tickets 2                                               │
│               ││   ○ CSV export times out past 50k   api #440      [Start] │
│               ││   Todos 3                                                 │
│ ⚙ Settings    ││   ☐ Write the hw4 README              CS 61B hw4          │
└───────────────┘└───────────────────────────────────────────────────────────┘
```

Empty state: the composer, vertically centred, nothing else. Left out on purpose: usage/cost stats,
charts, activity feed, greeting, suggested prompts, recent projects (sidebar has them), brag or
learnings teasers, automations (only when a run needs you or finishes), ready-and-seen work (Work).

## 3. Work: lanes, with a table toggle

One card per project (a chat is not a card). A project's lane is derived from its sessions and PRs;
it is never set by hand except for Done.

| Lane | Meaning | Leaves when |
|---|---|---|
| Needs you | Any session is blocked on a question or permission, or its PR has failing checks / requested changes | You answer |
| Running | At least one session working, none blocked | The last one stops |
| Ready | Nothing running, nothing blocked, not shipped: your move (read the result, review, merge, or continue) | You start work, or mark it done |
| Done | Shipped: PR merged, or you marked it done. Shows the last 14 days, newest first, then "Archive →" | Auto-archives after 14 days; reopening a session moves it back |

Done's purpose: it is the shipped log. It answers "what did I finish" and feeds the Brag sheet. It
is an always-visible fourth lane (not a collapsed line), with merged PR number and date on the card.

Card (fixed height, no stripe): state glyph + project name; one quiet fact (the blocking question /
current step / last result / "Merged #431"); footer chips: PR state, session count if over 1, age.
Click opens the project at its most relevant tab. Hover "…": Mark done, Archive, Rename.

Table toggle: **yes** (Board | Table, top right, remembered), since the owner asked for a "done/ready
table view". Same data as collapsible groups in lane order, one row per project, aligned unlabelled
columns (name, fact, PR, sessions, updated); rows expand to sessions; Done starts collapsed.

Drag: to Done = mark done; from Done to Ready = reopen. Needs you and Running are derived and
reject drops. No reordering within a lane.

```
Work                                                       [Board|Table]  + New
┌ Needs you 1 ────┐┌ Running 1 ──────┐┌ Ready 2 ────────┐┌ Done 3 ─────────┐
│ ● Invoices      ││ ◌ Dark mode     ││ ○ CS 61B hw4    ││ ✓ Retry queue   │
│ Run a database  ││ editing tokens… ││ 5 tests passed  ││ Merged #412     │
│ migration?      ││                 ││                 ││                 │
│ ⑂ #431 · 3 · 4m ││ ⑂ #88 ✗ · 6m    ││ 2 · 2h          ││ Dec 5           │
└─────────────────┘└─────────────────┘│ ○ Blog redesign ││ ✓ CSV export    │
                                      │ Draft ready     ││ Merged #440     │
                                      │ 1 · 3d          ││ Dec 3           │
                                      └─────────────────┘│ Archive →       │
                                                         └─────────────────┘
```

## 4. Project: the tab strip returns

Full-window page with browser-style tabs. Fixed, unclosable, in this order: **Overview, Canvas,
Wiki**. Then one closable tab per open session or artifact, then "+" (new session in this project).
Open tabs and the active tab are remembered per project; switching tabs must be instant (see 8).

**What is a tab and what is a panel: one rule.** A tab is a thing you return to (session, artifact,
wiki). The panel shows facets of the session in the active tab (its changes, its PR, its terminal,
its recording). Nothing appears in both at once.
- A PR, review or recording that belongs to a session never gets its own tab. Clicking it anywhere
  (Home, Overview, Canvas, Work chip) opens that session's tab with the panel on that facet.
- A PR with no session (a ticket's PR, someone else's PR to review) opens as a PR tab: the same
  panel component at full width, with "Start session". Once a session exists the tab is replaced by
  the session tab + panel.
- "Expand" on the panel widens it over the column in place; it does not create a tab.

Overview (the old Dashboard; plain lists, no prose), in this order, empty sections hidden:
1. Needs you: this project's blocked requests, answerable inline.
2. Sessions: tree. Child sessions indent under their parent; automation runs carry a clock glyph.
   Row: glyph, title, one fact, age. Closed sessions under "Earlier".
3. Pull requests: state, checks, findings count. Click → owning session, panel on Pull request.
4. Recordings: test and step recordings, newest first: title, pass count, duration. Click →
   owning session, panel on Recording.
5. Artifacts: click → artifact tab.
6. Notes and todos (editable in place; todos feed Home), then repositories and folders by name.

Where things live inside a project:
- Reviews (PR findings): panel → Pull request, under the checks. Recordings: panel → Recording.
- Notes: Overview section, also boxes on Canvas (same store). Not a panel tab.
- Child sessions: own tab; nested in Overview, sidebar and Canvas. Automation runs: ordinary
  sessions in the tree with a clock glyph; the automation itself is edited in Automations.
- Wiki: fixed tab, page tree left, page right; agent-written, owner-editable; artifacts can be
  "Saved to wiki". Canvas: fixed tab, the same sessions, artifacts, notes and wiki pages as boxes.

```
┌ sidebar ─┐ [Overview] [Canvas] [Wiki] [● Keyset pagination ×] [Explainer ×] [+]   ⋯
│          │ ───────────────────────────────────────────────────────────────────────
│ Projects │ Invoices › Keyset pagination   Sonnet · Ask   ◈◈      ┌ panel ───────┐
│ ● Invoic…│                                                       │Changes  PR   │
│   Keyset │              hello stream                             │Terminal Rec. │
│    └ Edge│   › Worked 4s  +1 −1                                  │              │
│ ◌ Dark m…│   Reply text in one centred column.                   │ PR Open #431 │
│          │   ┌ Run a database migration ───────┐                 │ ✓ 6 checks   │
│          │   │ bun run migrate …               │                 │ 2 findings   │
│          │   │ [Allow] [Deny]  Add a note      │                 │ ▸ N+1 in …   │
│          │   └─────────────────────────────────┘                 │ ▸ Missing …  │
│          │   ┌ Message Claude ──────────── ( ↑ )┐                │ Test rec 2/5 │
│          │   └─────────────────────────────────┘                 └──────────────┘
```

## 5. Session tab

- Column: one centred column on the page background, collapsed work rows ("Worked 4s +1 −1"),
  the reference's PR card inline when a PR opens, answer card above the composer, floating composer.
- Breadcrumb (top left of the tab body): `Project › Parent session › Session`, then quiet tags:
  model, mode. Each crumb is a link (project → Overview). A chat shows only its title. No size tag.
- Connector chips: icons to the right of the breadcrumb for connectors this session can use;
  click opens a popover to toggle them for the session. The same chips sit in the composer before
  the first send. Model and mode change from the composer's settings popover, not a header bar.
- Panel tabs, final list, in order: **Changes, Pull request, Terminal, Recording**. A tab is hidden
  until it has content (no PR, no Pull request tab), except Terminal. Inspector (context, cost, raw
  events) is behind the panel's "…". Notes left the panel (project-level, see 4). The panel is
  floating in the reference's style, toggled by the top-right icon, and opens by itself only when a
  PR or recording first appears.

## 6. Homes for the new features

| Feature | Home | Reason |
|---|---|---|
| Agent profiles | More → Agents (library + editor); picked by the agent chip in the composer | Edited rarely, chosen often: the choice belongs where work starts, not in the nav |
| Connectors | Settings → Connectors; toggled per session by the chips | Set up once; daily use is only on/off |
| Reviews | Per project: panel → Pull request. Cross-project list is Home → Pull requests. No global Reviews screen | A solo dev has a handful of PRs; a third list of them would be the duplicate the owner objected to |
| Recordings | Panel → Recording; listed on project Overview | A recording is evidence for one session's work |
| Automations | Top-level; runs appear as sessions in their project and on Home only when they need you or finish | Global by nature, and the builder needs a full screen |
| Skills | More | Library, visited occasionally |
| Learnings | More, with the review dot rolled up onto More | Queue is small and not urgent |
| Brag sheet | More; fed by Work's Done lane | Read weekly at most |
| Done | Work's fourth lane (14 days) | Makes Done a visible shipped log |
| Archive | More → Archive; always included in Search | Old things are found by search, not browsing |

## 7. Click paths for the top 8 jobs

| Job | Path | Steps |
|---|---|---|
| Pick up a PR ticket | Home (⌘1) → Tickets row "Start" | 2 |
| Come back from AFK | Open app: Home shows Needs you, Finished unseen, Running → click a row | 1 |
| Answer a blocked agent | Home → Allow/Deny on the row. From anywhere: ⌘J → Enter | 2 |
| Start a quick question | ⌘N → type → Enter | 2 |
| Continue a personal project | Sidebar project → last tab restored → type. Or ⌘K, name, Enter | 2 |
| Review an agent's PR and its recording | Home → Pull requests row (session + panel on Pull request, findings visible) → Recording tab | 3 |
| Set up an automation | Automations (⌘3) → New → describe it → Save | 4, flagged |
| Find something old | ⌘K → type → Enter (archive included) | 2 |

Fix for the flagged row: Automations gets a composer at the top ("Every weekday at 9, triage new
issues in api"); Enter yields a filled-in builder. ⌘3 → type → Enter → Save: three actions plus a
confirm, kept because an automation acts unattended. An agent can also propose one (one approve on Home).

## 8. Do not port from the reference

- The icon rail and the contextual list pane; sidebar grouping by Needs you / Pull requests / Sessions.
- "Bots/Agents" as a primary destination with a session list per agent.
- A global Reviews screen, a global Wiki screen, and the bell/Inbox as a second place to answer.
- Session size tags (XS to XL), avatars and timestamps on every agent message, help and account
  icons, voice and mic buttons, the "Ultra" effort label, second-line descriptions under names,
  captions under recordings (a recording is a player plus a step list only).

Two behaviour requirements the structure depends on (owner: "convos dont cache and interactions
dont feel optimistic"): tabs stay mounted and transcripts are cached per session so switching tabs or
projects paints immediately; send, Allow/Deny, mark seen, mark done and drag apply to the UI at once
and roll back on failure.

## 9. Open questions for the owner

1. **Work's default: Board or Table?** "done/ready table view" could mean either. Default: Board on
   first run, Table one click away, last choice remembered.
2. **Where do Todos come from?** Default: unchecked checkboxes in project notes only; GitHub issues
   assigned to you are Tickets, never Todos. No separate todo store.
3. **Should the sidebar expand projects to show their sessions?** Default: yes, open sessions only,
   collapsed for any project not touched in 7 days. The alternative is project names only, with
   sessions reachable through tabs and Overview.
