# Changelog

## 0.7.0 (2026-12-18)

### Changes

- Make the spawn_session tests use a repository of their own
- Take the prose line out again when an undo fails after it came back
- Wait 30 minutes for a first CI check before deciding a pull request has none
- Take an attached item's own status back with its state when a sync step fails
- Keep the dedupe keys of GitHub events: prune only merged pull requests' events
- Judge a child's worktree removal by sessions at work in its folder, and say why one is kept
- Give an automation's pause a typed kind and find its notice by a typed payload
- Find Claude Code's project folder from one place in cockpit_core, and say when an automation's conversation is gone
- Take a pending retry for Resume now without a year-ahead claim
- Stop a closed session's late state event from marking it live again
- Bound what a subscriber that is not reading can queue, except closes and state changes
- Keep reading merged pull requests for a revert and retry a 404 later
- Remove the clean, fully pushed clones of an archived chat's scratch folder
- Make version.sh refuse to tag when main's CI is not green
- Remove the Tauri commands no screen, CLI or MCP tool reaches
- Log swallowed cleanup and cache failures, and decide opencode 404 by status
- Read a worktree's open sessions through SessionService
- Index the GitHub event log by item and prune what only logs and read news
- Ask gh for the login once, not on every change of the database
- Keep the attention feed when one of its sources cannot be read
- Read a GitHub remote by its host, in one place with the other link parsing
- Lift pauses whose failures no longer count and close pause notices with the pause
- Report a plan usage answer that has no windows, and a failed usage read
- Stop showing subagent-inflated API time as a share of turn time
- Keep the connector service's claude calls out of the session list and brag queue
- Stop asking GitHub again about settled and missing pull requests
- Take the write lock first when ingesting transcripts
- Fix the learn undo, reroute, retire and prove failure paths
- Stop swallowing errors where a failure means data is wrong or left behind
- Check clickable rows, floating questions and field focus in ui-check, and test the sidebar's chat cap
- Declare the stop record on the app's child session type
- Declare the stop record on a child session in the UI types
- Count a restore from the Archive as the user touching the chat
- Do not search for the same missing transcript on every pass
- Drop expired file listings from the @-mention cache
- Pass the sidecar's secrets notice on to the chat
- Keep the rest of the GitHub job and the drain jobs going when one step fails, and report all failures
- Redo the steps of a state change that failed instead of losing them
- Report what a sidecar event says that cannot be read
- Delete api functions and types no screen calls
- End a CI watch that has nothing to wait for
- Report a review state GitHub could not give instead of swallowing it
- Let every row take the keyboard, say which learnings wait, and tidy automations, connectors and the wiki
- Keep Home to your own work, make New work on Home, and call chats chats
- Refuse spawn_session before the decision card when there is no repository
- Keep a child's worktree while anything else still uses it
- Do not revive a child whose start was given up
- Take the retry before resuming on Resume now
- Read every page of open issues and pull requests during sync
- Keep a rewound session live after its close
- Close a sidecar session's process whenever the session leaves the map
- Stop a review that has no base to diff against
- Resume an automation's conversation by checking it exists, not by reading claude's error text
- Make the sidebar say what is new: one unread colour, new and needs-you chats always listed, plain row notes
- Put a pending question in the transcript under the answer, and open an archived chat read-only with a Restore bar
- Deliver every session close to every event stream
- Take the write lock first in every read-then-write transaction
- Read and update a synced item's state in one write transaction
- Stop model and connector lists from writing on every read
- Let a start lock that outlived its start be taken again
- Keep a worktree that any agent or automation run is at work in
- Refuse to undo a learn branch that has commits of the user's
- Make a repeat of an accepted correction reach the rule it became

## 0.6.0 (2026-12-18)

### Changes

- Pin Bun in CI and keep the dev API wrapper out of tests
- Reword the auto-archive help so it does not point at a menu "above"
- List an automation's chat in the sidebar while it needs you
- Say plainly what auto-archive does, and where it is set
- Mark a chat with news by a dot on its glyph, not a dot at the end of the row
- Show the agent's reply to a Stop hook as prose, and fold several blocks in order
- Take a finished turn's summary only from a transcript that has reached that turn
- Sweep finished chats when a pull request changes state, and hourly, not every tick
- Count only the user's own messages as writing to a chat, and leave busy chats alone
- Restore a rule-archived chat the way the sweep judged it
- Keep a child's worktree when a rule archived its chat for being quiet, or while it works
- Archive by rule only what is still at rest and untouched, and never a fork
- Do not mark chats that predate chat tidy as never written to
- Read a finished turn's summary from the transcript
- Check the Archive view in ui-check
- Show which chats in the sidebar are new
- Leave automation chats out of the sidebar's Chats list
- Keep a turn's answer visible when a Stop hook blocks it
- Archive finished chats on their own
- Keep a menu open when an unrelated scroller moves
- Wait for each click-path element in ui-check instead of sleeping

## 0.5.0 (2026-12-17)

### Changes

- Keep a session header's title readable with the panel open
- Remove the project activity and checks reads nothing shows now, and never link a null URL
- Open pull requests and tickets as plain links and drop the in-app GitHub views
- Show only chats under Needs you and in the Dock badge
- Prove registry rules at approval, undo enforcement cleanly, and stop swallowing escalation errors
- Stop a CI watch waiting for ever on a merge state GitHub never reports
- Require positive evidence before the CI watcher says checks passed
- Rewrite the learn skill around the enforcement ladder
- Stop the CI watcher reporting cancelled, skipped or merge-blocked checks as passed
- Route learned corrections to enforcement and escalate repeats instead of dropping them

## Unreleased

### Added

- Finished chats archive on their own. A side chat (a child, a fork or an automation's) whose pull requests are done, one merged, and that you never wrote to, is archived once GitHub sync sees it; a chat that finished with no open pull request and no activity for 7 days is archived too. Settings → New sessions → Archive finished chats after sets the days (Never turns both off). The Archive view says why ("Auto-archived: PR #12 merged, you never messaged it"). Writing to such a chat, or its pull request reopening, brings it back; a chat you archived stays archived. Chats in projects, working or waiting, with an open inbox item or a retry pending are never archived.

### Changed

- Needs you: Home's list, the rail dot, ⌘⇧I and the Dock badge show only chats waiting on you (a question, permission, decision, waiting for input, a stop or a held command). Agent notices, failed checks and automation or sync news stay in the feed and at their own places
- Pull requests and tickets are plain links that open in the browser (or the service's app): in a chat's header and its Links tab, a project's Connected sources, Home's Pull requests and Work's cards. A chat's Pull request tab and a project's pull request, ticket, checks and activity views are gone

### Removed

- The in-app pull request view (files, merge box, review box) and the review bot's findings panel. `cockpit review` on the command line is unchanged

### Fixed

- CI checks: a cancelled, skipped, neutral or stale check no longer counts as passed, a failing check is no longer hidden by a passing one of the same name, and every page of a commit's checks is read. An agent watching a pull request's checks is told exactly which checks failed, were cancelled or skipped, and that GitHub says the pull request cannot merge yet (blocked, conflicting or behind); only an all-passed, mergeable result reads "finished and passed (N of N)". A pass also needs GitHub to say the head commit is mergeable (clean), commit statuses from Vercel, Buildkite, CircleCI or Jenkins are read like check runs, and a check status this app does not know is reported on that pull request instead of failing the repository's sync. Project pull request rows say "3 of 9 checks passed" instead of "Checks passed".

## 0.4.7 (2026-12-16)

Everything below was built for 0.4.6, which was tagged but never published: its release stopped at a layout check that hovered a row scrolled out of view (fixed here).

### Added

- Automations: each automation has an Events tab listing every event it saw (fired, skipped, queued, dropped, failed or expired) with the reason, its session and cost, and the list shows 30 days of spend. A paused automation records the events it held instead of ignoring them.
- Automations: an optional preflight check (a command, or "has a clone" / "worktree can be made") skips an event without counting as a failure. Setup problems (no clone, worktree, budget, rate limit) no longer pause an automation; only its own steps failing do.
- Automations: an action can message an existing session instead of starting one, and a `schedule:` key takes a repeat rule (daily, weekly or monthly, by day, hour and minute, until). Existing `every` / `at` files work unchanged.
- Repositories: a setup recipe per repo (Settings → Repositories → "…" → Setup recipe). "Run" steps run in each new worktree the app makes, in the background; "Tell" steps are given to sessions at start. "Suggest from repo" fills it from package.json scripts and Makefile targets. A project's overview shows each worktree's setup with its log and "Run again"; a failed setup is in "Needs you" with "Retry setup".
- Connectors: Sign in from the app (Settings, the session's connector menu, or "Needs you"); after it, the sessions that use the connector reconnect. Reconnect is offered only for a connector that failed. With a claude.ai connector installed, the local server of the same service is no longer suggested, and a failing local copy points to it.
- Sessions: the header says what started a session (you, a project, the CLI, another session, a fork, an automation, the terminal), and the sidebar can filter by it. A session the app closed to save memory shows as "Sleeping — reopens when you send".
- Sessions: a parent hears when a child finishes or fails, with the child's pull requests, and is woken if idle; a child that fails to start is in "Needs you". A session moved into a project is told the project brief on its next turn.
- Settings → Notifications: banners for everything (as before), only what needs you, or none.
- Keyboard: ⌘⇧I goes to what needs you; ⌥⌘↓ / ⌥⌘↑ go to the next / previous place that does.

### Fixed

- Linear: an outage is reported as an outage, with what to do, instead of the tickets being treated as not found; the read is skipped when the Linear connector is not ready.

## 0.4.5 (2026-12-11)

### Fixed

- No more red bar over a chat when a connector is down, and no red toasts when a background read of pull requests fails. A connector that cannot connect is one "Needs you" item for that connector (not one per chat), with a "Turn off" button; its chip in the chat header is no longer red.
- "Needs you" lists only what you can act on. Background faults (database busy, GitHub briefly unreachable, a pull request GitHub does not know) are logged, not shown. A GitHub sync failure shows once it has lasted 10 minutes.

### Changes (development)

- Tests never read or write your real `~/.cockpit`: every test build gets a throwaway home.
- Every migration list is checked to be numbered 1..n in order.
- `scripts/version.sh` refuses a release that is not a fast-forward of `origin/main`, and names prose commits "Changes".

## 0.4.4 (2026-12-11)

### Fixed

- A chat shows its own pull requests and tickets only. It counted the pull request of every other worktree of its repos (other chats', other tickets', other tools'), so in a busy repo every chat showed the same dozen or so. A pull request a subagent pushed from its own worktree still counts, through the chat's transcript.

## 0.4.3 (2026-12-11)

### Fixed

- A chat's terminal menu (the Terminal tab's "+" and "Open terminal in") lists only that chat's places: its folder, its project's worktrees and folders, its repos' main checkouts, and the worktree of each pull request it is working on. It no longer lists every worktree of every linked repo, so a terminal cannot open in another chat's work by mistake.

## 0.4.2 (2026-12-11)

### Fixed

- "Needs you" can be cleared: each row's "…" has Dismiss, and the section has "Clear all" (everything but what an agent waits on, which still needs your answer). A dismissed item comes back only if it happens again.
- A failure that repeats unchanged (a background `gh` call failing on one pull request, a connector that is down) is one item, dated from its first time, so it no longer comes back as new after every retry. A different failure is still news.

### Removed

- The project canvas: its tab, palette entry and shortcuts, "Place on canvas" in the wiki, and its tables.

## 0.4.1 (2026-12-10)

### Fixed

- A message sent while the agent was working no longer disappears from the chat. Claude Code stores such a message only as a queued command, which the chat did not read; it now shows as yours, where it was sent.
- A chat whose agent woke up by itself (a background task or subagent finished) no longer shows as idle while it works. A message sent then waits in the queue instead of vanishing into the running turn.
- A connector that cannot connect (a server that is down) is reported once per chat, on that chat, instead of once per turn on Home, where it kept coming back as new in "Needs you".

## 0.4.0 (2026-12-09)

### Fixed

- The app no longer bogs down until chats stop loading and messages stop sending. Views re-read on every change, each re-read ran git again, and a new read never cancelled the one before it, so reads piled up (hundreds of blocked threads, 1000% CPU). Each view now re-reads only when what it shows changes, git's answers are kept until a checkout changes, and one read per view runs at a time.
- "Unable to open database file": the app ran out of the 256 open files a Mac app gets from the Dock. It now raises its limit at launch.
- A pull request that merges or closes stays listed and shows Merged or Closed, instead of disappearing (it was archived the moment its work finished; archiving is now only yours to do).

### Added

- Terminals in any worktree of a chat's repositories: the Terminal tab lists this chat's place, its pull requests' worktrees (yours too), folders and every worktree of each repo. Open several side by side, or "Run…" one command in each chosen place (one command per repo, remembered; suggestions from package.json scripts and Makefile targets).

### Changed

- Easier to read: pull request and issue descriptions, comments, inbox questions, check names and review findings are set in body text at full ink, with only the author and time lines in grey; diff code reads in ink on its tint, with the +/- sign in colour.

## 0.3.0 (2026-12-09)

### Added

- A GitHub-style pull request page, in the app's style: state (Draft, Open, Merged, Closed), base ← head, files and +/-, review decision and Linear tickets in the header, with "Open on GitHub". Tabs:
  - Conversation: the description, reviews and comments, line comments grouped by file and line, each linking to GitHub; the assistant's review folded away.
  - Files: each changed file's diff, with a "Viewed" checkbox per head commit.
  - Checks: failed, running and passed, each with its run, "Re-run failed" and "Fix checks".
- Review a pull request from the app: comment, approve or request changes.
- Merge box: whether it can merge (draft, conflicts, behind its base, blocked, failing checks), merge with squash, merge or rebase (only the head you were looking at), auto-merge, update branch, ready for review, close and reopen; "Resolve with agent" for conflicts. Every action that writes to GitHub asks first, naming the pull request.
- "Open on GitHub" on Home's pull request rows and in the Work table; issues open in their own view.

### Fixed

- "Fix checks", "Address review" and "Start" failed with a git error when the pull request's branch was already checked out in one of your worktrees. They now work in that worktree, and cleanup and archive never remove it.
- Opening an issue no longer asks GitHub for a pull request.
- A failed gh call says why and what to do next (sign in with `gh auth login`, not found or no access, rate limited) and is written to the errors log.

## 0.2.0 (2026-12-09)

### Added

- Chats know their pull requests: every pull request a chat opens, pushes to or comments on is read from its transcript (hosted and terminal chats alike, a chat's child sessions included), so chats that start in a scratch folder show their PRs.
- Pull requests, tickets and chats group together: each pull request has one home row (its project, else the chat that first acted on it, else the chat on its branch, else the pull request it is stacked on). Home shows a chat's pull requests and Linear tickets as one row; a pull request another chat also touched carries a quiet chip. A project now attaches the pull requests its chats worked on.
- The GitHub sync follows the repositories of your chats' pull requests by itself (finding the local clone when there is one, never one you unlinked), so automations such as ci-fix get their events. A followed repository with no clone is named in Needs you.
- Chats outside projects get the Linear tickets of their pull requests.
- Work Mapper, a new built-in agent: maps a piece of work from a ticket, pull request, chat, branch, project or folder, explains why things are or are not grouped, and fixes a grouping only after you approve it. Agents get `work_graph`, `work_rows`, `work_link` and `work_unlink`; the CLI gets `cockpit item graph`, `rows`, `relate` and `unlink`.
- Home: Linear tickets show their cycle and the current cycle comes first; every row shows how long since its last activity; pull requests and tickets quiet for a month fold under a collapsed "Older" (a CI run, push or review brings one back; one that needs you stays listed).
- /learn improves automations: a correction about how an automation works, said in a session it started, becomes a line in that automation's prompt, checked to still validate, shown on Learnings and undoable. Your taste (code and explanation style) still goes to your profile. A `/learn` note is tied to the session it was written in.
- Installing an update waits for working sessions to finish before restarting; Settings › About shows how many and offers "Restart now".

### Fixed

- A learned rule for a skill linked from another checkout (such as the app's own `learn`) no longer branches that checkout: one-line changes write through, rewrites are shown with the reason they cannot apply.

## 0.1.11 (2026-12-09)

### Added

- Sessions the app runs are told to wait in the background: CI watches, long tests and dev servers run in the background, and the agent waits for their completion notification instead of holding its turn in a sleep or poll loop.
- `watch_checks` (cockpit MCP tool): an agent waiting on a pull request's CI calls it and is woken with the result (passed, failed with the failing checks' names, or the PR closed) when the app's GitHub sync sees the checks finish.
- Home's Running list and the sidebar show the command a session is waiting on and for how long ("Bash · 12m · gh run watch …"). A command held for more than 5 minutes raises a "Held … on" item in Needs you.
- Turn timings: every turn of a hosted session records its model time, each tool call's duration and whether it was interrupted. `cockpit sessions timings` shows the split, totals per tool, and the slowest calls and turns.
- /learn learns from measured behaviour, not only from what you say: a session whose foreground commands held its turn for a minute or more becomes a learning, distilled and routed like a correction.

### Fixed

- When the process list cannot be read, the app no longer treats a session open in a terminal as free and resumes it under that terminal.
- A sidecar payload that does not decode is logged to errors instead of disappearing, and a failure recording a turn's model usage no longer loses its timing.

## 0.1.10 (2026-12-08)

### Added

- Home's Running list shows automations at work, not only sessions.
- Adding a chat to a project (or starting one in it) links its GitHub repository, unless you unlinked it, and fills in the project's pull requests and Linear issues.
- A terminal can open the worktrees of a project's pull requests in other linked repositories.
- New chat offers OpenCode models; the harness is listed above the agents. `list_agents` lists Claude models and says when to delegate to a cheaper one. The Debugger agent runs on Sonnet.

### Fixed

- The app's own model calls (Linear lookups, reviews, wiki pages) no longer appear on Home as empty "New chat" sessions.
- OpenCode models are listed again, so OpenCode fallbacks and model menus work; a listing error is shown instead of dropped.
- A GitHub automation that is on while no repository is linked now says so, instead of never running.
- Pull request links show on sessions again: one chat being started no longer broke the lookup for all of them ("No session new:…").
- A paused connector no longer raises "needs sign-in" news.
- A long "Running in background" note no longer covers a session's title.

## 0.1.9 (2026-12-08)

0.1.8 was never published (its UI check found a cut-off menu label), so this release is the first to carry everything listed under 0.1.8, plus:

### Fixed

- Menus are as wide as what they list, so a model name is no longer cut off next to its speed and cost.

## 0.1.8 (2026-12-08)

### Agents and presets

- Eleven starter agents, each for one kind of job, on the cheapest model that does it: General, Scout, Planner, Builder, Debugger, Verifier, Reviewer, Explainer, Writer, Quick and Second opinion. Existing installs gain the new ones once; ones you deleted stay deleted, ones you never edited get the new text.
- Codex as a third runtime next to Claude Code and OpenCode: start screen, agent editor and child sessions.
- Every session can hand work to your agents as subagents, each with its own model, effort, prompt and tool limits.

### Choosing the agent and model, near the usage limit

- An agent starting a child session chooses both the agent and the model. It sees each agent's measured speed and cost, your current usage per window, and the rule you set.
- Settings → Usage: a meter per usage window, "switch child sessions to cheaper models at 80%" (adjustable), and an ordered list of fallback models (for example DeepSeek through OpenCode). Off until you pick a fallback.
- When usage is at the threshold and the agent names no model, a child session runs on your first installed fallback. The agent is told it is cheaper but slower, from measured numbers, so it keeps latency-critical work on the current provider.
- Speed and cost are measured from your own runs (and OpenCode's list prices for models not used yet); nothing is guessed from model names. The composer's model menu shows them.
- Child rows and the approval card show which agent and model a child runs on and why (chosen by the agent, by you, or routed at N%); you can change the model on the card before approving.

## 0.1.7 (2026-12-08)

0.1.6 was never published (its CI found an error), so this release is the first to carry everything listed under 0.1.6, plus:

### Fixed

- A session whose process ended no longer shows its background tasks as still running.
- Messages queued in a session whose process ended no longer disappear: they stay listed (and removable) while it is down, and its next turn sends them first, in order, as your own messages. Attachments queued that way cannot be kept; the agent is told to ask for them.
- The agent bridge's start is explicit, so the CI lint passes.

## 0.1.6 (2026-12-08)

### Sessions that stop, pause or run in the background

- Every stop is recorded with its cause (turn failed, rate limited, process lost, app quit, you interrupted) and shown in the session and its row.
- Sessions retry on their own: at a rate limit's reset time, or with backoff after a lost process or app restart. "Resume now" does it at once.
- On its next turn the agent is told what happened: the cause, the unfinished tool call, background tasks that died, an answer that arrived late, and messages queued meanwhile.
- A session whose turn ended while background tasks or subagents still run shows as running everywhere, with what is running.
- Parents hear when a child session finishes or stops; stopping a session stops its children.

### What the agent knows

- Every session starts through one launcher, with one saved launch record: reopen and fork keep read-only mode, removed tools, connector rules, permission mode and environment.
- Project sessions get the project brief (tickets, pull requests, links, artifacts, worktree) on every start path, including child sessions.
- A running session hears project news on its next turn: failed checks, changes requested, open threads, links added by other sessions.
- A harness refuses options it cannot honour (read-only on OpenCode) instead of dropping them. New-session defaults live in the app, and a profile's choices are no longer overridden by them.

### Needs you

- One attention feed behind Home, the rail dot, banners and a Dock badge: blocked agents, stopped sessions, failed checks, changes requested, failed automations, sync and connector problems, and the agent's own notices.
- News is marked seen only when its own place is opened. Errors that have a fix carry it (for example "Link repository").

### Tickets, pull requests and worktrees

- Start says what it is for (explain, fix checks, address review, review) and builds its prompt from the item's data; it goes to the session on the pull request's branch when there is one.
- One Address button wherever review feedback or failing checks show, while they are unresolved.
- "To pick up" lists your issues and pull requests, review requests and Linear issues. The ticket text shows on the project Overview.
- A session shows every pull request it worked on (its worktrees, its subagents' and its project's), not just the one on its branch.
- Open a terminal in any worktree a session or its subagents work in, including ones made with `git worktree add`. "No folder" in the composer now means a scratch folder.
- Automations do not start a second agent in a worktree your session holds. Merging or archiving a project cleans up its worktrees and says which were kept.

### Connectors

- Switch connectors per project, per agent, in the composer and live in a session; remote connectors can be paused too. The composer checks a connector is ready before you start.

### Faster and steadier

- A GitHub sync with nothing new writes nothing, and views reload only when what they show changed. Busy repos no longer lose comments past the first page.
- Agents get your login shell's PATH. Markdown table columns no longer break words.
- Guesses from command text and fixed word lists are gone (test detection, default-branch and Linear look-alike lists); the data decides.

## 0.1.5 (2026-12-08)

### Other

- Every session started in a project is told what the project holds: its pull requests, issues and tickets, links, files, artifacts, worktree and branch (or why it runs in a scratch folder)
- The cockpit `link_to_project` tool: an agent adds the pull requests, tickets and documents it creates or finds to its project
- GitHub sync attaches a pull request on the branch of a worktree a project session works in (child sessions too)
- A worktree that cannot be created, or is removed, leaves no empty folder behind

## 0.1.4 (2026-12-08)

### Other

- Hide pasted API keys from the agent while letting it use them

## 0.1.3 (2026-12-08)

### Other

- Repositories: ask gh for the login when no sync has recorded one

## 0.1.2 (2026-12-08)

The first release with downloads and an update feed: 0.1.0 and 0.1.1 were published without files. It
carries everything listed under 0.1.1.

### Other

- Release workflow: take the release id from the create call; never publish without assets

## 0.1.1 (2026-12-08)

### Other

- Learn: write AGENTS.md lines only in repos the user owns
- Cockpit tools for OpenCode, Run as on spawn cards, task output, verified Background
- Open outside links in the default browser instead of the app window
- Subagents on OpenCode, an Agents panel, background tasks and image attach

## 0.1.0 (2026-12-07)

First release of Agent Workspace: a macOS app for running and supervising Claude Code sessions.

### Added

- Sessions: start, resume in place and follow Claude Code sessions with streaming, plan approval, permission
  answers, model and permission-mode switching, diffs, subagents, images, rewind and a live-session memory cap.
- Projects: sessions, notes, links, worktrees, connected GitHub pull requests and issues and Linear issues,
  a canvas, and Generate actions for names, links and artifacts.
- Home, Work board and search; an inbox for everything that waits for you, answerable from anywhere.
- Agents (profiles), connectors with pause and per-session switches, and child sessions in their own worktrees.
- Automations: a switch-on library of scheduled and triggered workflows with safety and cost guards.
- Learnings and Activity: corrections captured as rules, and a record of what got done.
- The `cockpit` CLI and Claude Code hooks (`scripts/install.sh`); the app keeps an installed CLI up to date.
- Updates: the app checks GitHub releases quietly and installs a new version from Settings › About.
