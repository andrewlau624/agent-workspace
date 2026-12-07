# Audit: memory

Date: 2026-12-06. Machine: 16 GB Mac, macOS 26 (Darwin 25.4). Base commit 583f4d4. Release builds only.

Verdict: the app itself is small (about 125 MB idle). The memory is in the agent processes: every live
session is a `claude` process **plus a private copy of every stdio MCP server the user has configured**,
345 MB a session on this machine, and nothing limited how many were alive. Ten sessions were 3.4 GB.
One bug could go past that without any session at all: asking for the model list started a new Claude Code
process per request until the first one answered, and the UI asks again on every database change (49
`claude` processes and 2.9 GB, 90 seconds after Settings was opened). Both are fixed on this branch, along
with the transcript, canvas and terminal paths that held or pushed far more than they showed.

## Method

- `bun tauri build` from this worktree, run with its own `COCKPIT_HOME` (never `~/.cockpit`), launched through
  LaunchServices (`open -n`) so that macOS attributes the WebKit helpers to the app.
- Memory is the kernel's `phys_footprint` (Activity Monitor's "Memory"; counts compressed pages), read with
  `proc_pid_rusage` for the app, each WebKit helper (WebContent, GPU, Networking: the processes whose
  *responsible* pid is the app), the sidecar (`bun`), and every descendant of the sidecar (`claude`, MCP
  servers). `footprint <pid>` agrees to the MB. RSS is given where it tells a different story.
- The UI was driven for real through a small harness: `app/src/dev/memtest.ts` (bundled only with
  `VITE_COCKPIT_MEMTEST=1`) runs scripts dropped into `<cockpit home>/dev-control.js` when the app runs with
  `COCKPIT_DEV_CONTROL=1` (`dev_control` command; it answers nothing otherwise).
- Seeded database: 200 sessions (116 of them pointing at real transcripts under `~/.claude/projects`, read
  only), 31 projects, 500 inbox rows, 2,000 events of 0.2 to 20 KB, 300 errors, one project whose canvas has 50
  boxes (25 sessions, 20 artifacts, 5 notes). The long transcript is a real one: 114 MB, 13,838 lines.
- Real agent turns: 21 in all ("reply with the single word ok", Haiku).
- Three builds were measured. **before**: 583f4d4 plus the harness. **after**: this branch. For the web-view
  comparisons of transcripts, canvas and terminals a second pair was built with Tauri's
  `backgroundThrottling: "disabled"` (measurement only, not committed), because WebKit suspends the page of a
  covered window and the harness must not take keyboard focus from the person at the machine. In that pair the
  "before" build has the old app crate and the old frontend but the new `cockpit-agents` crate (cargo reused
  it), so its Rust transcript numbers are not "before" numbers; the Rust "before" numbers below all come from
  the first, pristine build with its window visible.

## Measurements

MB of `phys_footprint`. "WebKit" is WebContent + GPU + Networking. "Agents" is everything the sidecar started.

| Scenario | App | WebKit | Sidecar | Agents (processes) | Total |
|---|---|---|---|---|---|
| Idle, empty database | 26 | 66 | 33 | 0 | 125 |
| Idle, seeded database (settled) | 28 | 107 to 119 | not started | 0 | 146 |
| Idle, seeded, 30 min soak | 28 → 39 | 119 → 107 | not started | 0 | 146 → 146 |
| First launch, ingest of 677 transcripts (1.8 GB), peak | 59 | | | | |
| **before** 1 session idle after one turn | 27 | 95 | 32 | 344 (6) | 498 |
| **before** 3 sessions | 27 | 79 | 34 | 989 (18) | 1,130 |
| **before** 6 sessions | 28 | 85 | 33 | 1,967 (36) | 2,113 |
| **before** 10 sessions | 28 | 127 | 39 | 3,359 (63) | 3,554 |
| **before** 10 sessions, idle 9 min | 31 | 146 | 39 | 3,113 (63) | 3,327 |
| **before** 10 sessions, idle 12 min | 32 | 148 | 34 | 0 | 213 |
| **after** (cap 4) 3 sessions | 26 | 79 | 34 | 1,042 (15) | 1,181 |
| **after** (cap 4) 6 sessions | 29 | 103 | 34 | 1,476 (20) | 1,642 |
| **after** (cap 4) 10 sessions | 29 | 106 | 44 | 1,395 (20) | 1,574 |
| **after** 10 sessions, idle 16 min (one was sent a message at minute 5) | 30 | 121 | 34 | 0 | 185 |
| **before** open the 114 MB transcript, peak | **471** | 302 to 584 | 33 | | 721 to 860 |
| **before** that tab held open | 166 | 193 | 33 | | 393 |
| **after** open it (last 16 MB), peak | **51** | +91 to +137 over idle | 35 | | |
| **after** that tab held open | 33 to 38 | +9 over idle | 34 | | |
| **after** "Load all" on it, peak | 49 | 1,066 | 34 | | 1,144 |
| **before** canvas with 50 boxes, peak | 46 → 83 (kept) | +239 to +306 | | | |
| **after** canvas with 50 boxes, peak | 36 → 36 | +62 | | | |
| First Mermaid diagram on screen | | +170 peak, +60 to +120 kept | | | |
| 10 terminals open (shells idle) | +12 | | | shells 48 (22) | |
| **before** `yes \| head -c 200000000` in the shown terminal | 46 | +133 to +250, +55 to +250 kept | | | |
| **after** the same flood | 39 | +48 peak, 0 kept | | | |

Per session, from the ten-session run (averages): `claude` 145 MB; each of the two stdio MCP servers in the
owner's `~/.claude` settings 93 MB (the `npm exec` wrapper 44 + the `node` server 49); `cockpit mcp` 3 MB.
145 + 2 × 93 + 3 = 334, measured 336 to 349. A machine with no MCP servers pays about 150 MB a session.

## Answers to the questions asked

**Baseline.** 125 MB empty, 146 MB with a realistic database, flat over 30 minutes (the app's own footprint
drifts from 28 to 39 MB and is flat for the last 15 minutes). The sidecar (33 MB) is not started until something
asks for it; opening Settings or a session does (the model list), and it then stays for the life of the app.

**Per session.** One `claude` process per live session, plus that session's own MCP server processes (5 to 6
OS processes a session here). They stay alive while the session is idle. RSS falls within minutes (2,673 →
565 MB for ten sessions after five minutes) because macOS compresses idle pages, but the footprint does not
(3,359 → 3,109): the memory is still owed. There is an idle timeout, `COCKPIT_SIDECAR_IDLE_MS`, default 10
minutes: between minute 9 and minute 12 all ten were closed and the total went from 3,327 to 213 MB. A closed
session stays "idle" in the app and `send` reopens it with the SDK's `resume` under the same id. So the design
was right; what was missing was a limit on how many can be alive inside those ten minutes.

**Transcripts.** Before: the whole file was read into memory, twice. `follow` read everything from the offset
into one `Vec`, appended it to a second (`partial`), and took lines off the front with `drain(..=newline)`,
which moves the rest of the buffer once per line (quadratic); the 114 MB buffer's capacity then stayed with the
follower for as long as the tab was open (166 MB held). `transcript_messages` read the file whole as well, and
the view called it as a liveness probe whenever the first batch took more than 1.5 s, which is exactly when the
transcript is big. Messages are not cloned per follower; each follower has its own task and its own parse.
After the view rendered, 20 open/close cycles of that tab returned to the starting point both before
(app 47 → 44, WebKit 192 → 185) and after (35 → 36, 232 → 196): follow tasks are aborted on unfollow, nothing
leaks per open. The transcript list is virtualized; only the active tab is mounted.

**Terminals.** The backend was already bounded: scrollback 5,000 lines or 4 MB per terminal, 1 MB of unsent
output, a 64-batch subscriber queue, and PTY backpressure behind them. Ten terminals cost the app 12 MB and
48 MB of shells. Only the shown terminal has an xterm (scrollback 5,000) and a WebGL context; `dispose()` runs
on unmount. The gap was the last hop: `Channel::send` never waits for the web view, so the backpressure ended
at the IPC boundary and a flood was pushed into the page as fast as the PTY produced it. Closing the terminals
gave the app's memory back (58 → 45 MB); the web process kept what it had grown by.

**Canvas and artifacts.** Each session box read its session's **whole** transcript to show its last six lines,
again whenever the session's row changed (throttled to 4 s per box): 25 boxes pushed 25 transcripts through
IPC. Mermaid is imported once, on the first diagram on screen, and stays loaded; canvas previews strip
diagrams, so 50 boxes create none. The 1.5 MB elk chunk is fetched by Mermaid 12's own loader together with
`flowDiagram` the first time a plain `flowchart` renders, once; a module cannot be unloaded.

**Background loops and database.** No growth over the 30 minute idle soak or in the app over the 22 minutes of the
ten-session run (table). The web view did creep in that run, 114 → 122 MB over 14 minutes with a session tab
open and nothing happening; whether that continues was not followed up. SQLite is opened per call (`Db::conn`), default page cache (8 MB at most, freed on
close), WAL with the default checkpoint; it is not a memory factor. The tables that only grew are a disk
problem, not a RAM one: `events` (a `PostToolUse` payload is KB to MB), `errors`, `github_cache` (one row per
pushed commit for check runs). `watch.rs` logged an `errors` row four times a second for as long as its read
failed. Streaming deltas do not accumulate: the sidecar flushes per block and resets at the end of the turn,
and the transcript view takes whole messages.

## Findings, by MB

1. **Nothing capped live agent processes: 345 MB each, 3.4 GB for ten.** `sidecar/claude/index.ts` kept every
   opened session until it had been idle for 10 minutes. Fix: a cap (default 4). Over it, the session idle
   longest is hibernated; busy ones never are.
2. **A probe per request: 2.9 GB in 90 seconds, unbounded.** `listModels` (`sidecar/claude/index.ts`, the
   `models` method) starts a Claude Code process when no session is live and nothing is cached, and so did
   every caller that arrived before the first answer; `withProbe` (commands, account) the same. A cold probe
   takes over 20 s on this machine, and `useQuery` in `SettingsView.tsx` / `ModelMenu.tsx` asks again on each
   database change. Measured directly: 10 `models` requests to a fresh sidecar ran 10 `claude` processes at
   once. Fix: one probe in flight per question.
3. **Opening a long transcript: 430 MB in the app, 150 to 430 MB in the web view, 120 MB held per open tab.**
   `crates/agents/src/claude/transcript.rs` `follow` / `read_from` / `read_messages`; `Transcript.tsx` loaded
   everything. Fix: read in 2 MB pieces, and open a file over 16 MB at its end.
4. **Canvas: +240 to +300 MB in the web view, +37 MB kept by the app, per visit.** `SessionPreview` in
   `app/src/views/project/Canvas.tsx` called `transcriptMessages`. Fix: read the last 512 KB.
5. **Terminal flood: +130 to +250 MB in the web view, kept.** `app/src-tauri/src/ops.rs` `attach` forwarded
   without waiting. Fix: acknowledged window of 1 MB.
6. **Mermaid: +60 to +120 MB kept after the first diagram.** Its own modules. Not changed.
7. **Database tables without retention** (disk). Fix: daily prune.
8. **`Follows` / `InspectFollows` kept the handle of a follow that ended by itself** (bytes each). Fixed.
9. Found on the way, not memory: the app bundle shipped `index.ts` without `stream.ts`, which it imports, so a
   bundled app's sidecar could not start (dev builds use the repo's folder). Fixed in `tauri.conf.json` and `boot.rs`.

## What was fixed (this branch)

| Fix | Before | After | Check |
|---|---|---|---|
| Cap on live agent sessions, default 4 (`COCKPIT_SIDECAR_MAX_LIVE`, `limits` request, Settings) | 10 sessions: 3,359 MB in 63 processes | 1,395 MB in 20 processes | real run; `limits.test.ts`; `the_cap_reaches_a_running_sidecar_and_never_starts_one` |
| A hibernated session resumes in place | | answered in 6.8 s under the same id, transcript continued, still 4 live | real run through `session_send` |
| One probe in flight | 10 requests → 10 `claude` processes | 10 requests → 1 | `probe_burst` run against both sidecars; `limits.test.ts` |
| Transcript read in pieces; file over 16 MB opens at its end with "Load all" | app peak 471 MB, 166 MB held, 38 s to load | app peak 51 MB, 33 to 38 MB held, 0.5 to 7 s | real run; `a_transcript_larger_than_one_read_is_followed_whole_and_in_order`, `a_tail_starts_at_the_first_whole_line_in_it_and_then_follows` |
| Canvas preview reads the end of the transcript (`transcript_tail`) | web view +239 to +306 MB, app +37 MB | +62 MB, +0 | real run |
| Terminal flow control (`terminal_ack`, 1 MB window, skip and redraw after 2 s of silence) | web view +133 to +250 MB | +48 MB peak, 0 kept | real run; `a_view_that_stops_acknowledging_is_not_flooded_and_is_redrawn_when_it_answers` |
| Retention: `events` 90 days, `errors` 30 days / 5,000 rows, `github_cache` 30 days; watcher logs a failing read once | unbounded | bounded | `old_rows_go_and_recent_ones_stay` |
| Finished follows leave the maps | one handle each | none | by reading |
| Settings → Memory: live line (app, web view, sidecar, agents with live count and process count, terminals, total) and the cap | none | `memory_usage`: one syscall per process | real run: "App 41 MB · Web view 91 MB · Sidecar 38 MB · Agents 713 MB (0 live, 15 processes) · Terminals 0 MB", 883 MB, during the probe storm; `processes_are_attributed_to_their_owner` |

`cargo test --workspace` and `bun run build` pass; `bun test` and `tsc` pass in `sidecar/claude`.

The cap is soft by design: a session that is working, waiting for an answer, has a queued message or a running
background task is never closed, so five busy sessions are five processes. The existing 10 minute idle
timeout is unchanged and now also reports `hibernated`.

## A heavy day

Ten sessions, five terminals, eight tabs, eight hours, projected from the rows above.

| | Before | After |
|---|---|---|
| Agents, all ten touched within ten minutes | 3,360 | 1,400 (4 live; more only while more than 4 are busy) |
| WebKit after hours of transcripts, canvas, diagrams, one flood | 400 to 650 | 300 to 420 |
| App | 45 to 170 (a long transcript tab holds 120) | 30 to 50 |
| Sidecar | 35 to 45 | 35 to 45 |
| Terminals (5 shells, scrollback) | 45 | 45 |
| **Steady total** | **about 3.9 to 4.3 GB** | **about 1.8 to 2.0 GB** |
| Transient on top | +430 app and +430 web view per long transcript opened; a probe storm has no bound | +140 web view; +900 web view only for "Load all" on a 100 MB transcript |
| Ten minutes after the last message | 215 to 600 | 185 to 450 |

The first GB went to the first three sessions (989 MB). It still does; it now stops at the fourth.

## What remains

- **The per-session price is the MCP servers.** 190 of 345 MB here. Every session starts its own copy of each
  stdio server, half of it an `npm exec` wrapper that only waits. Options, none taken: start cockpit sessions
  with a reduced MCP set (a per-project allowlist), or tell the owner in Settings what each configured server
  costs per session. Outside the app, running the servers with `node` directly instead of `npx` saves 44 MB
  per server per session.
- **"Load all" on a huge transcript** still peaks around 1 GB in the web view for a moment: batches of 512
  messages arrive faster than React takes them, and each batch copies the array (`[...prev, ...fresh]`) and
  rebuilds every row (`toRows`). Paging backwards, and building rows incrementally, would bound it.
- **The web view keeps what it grew** (WebKit returns memory lazily): 65 MB at launch, 300 to 400 MB after an
  hour of heavy use, no growth after that in these runs. Mermaid is 60 to 120 MB of it once a diagram has been
  shown; whether `layout: "dagre"` avoids the elk chunk was not tested.
- **The sidecar stays up** (35 MB) once started, and is started by the model list at launch. It could exit
  when no session has been live for a while; the Rust side already restarts it on demand.
- **Exited terminals** keep their entry and up to 4 MB of scrollback until their tab is closed.
- Small module-level maps in the frontend that never shrink (`numbers`/`counters` in `Terminals.tsx`,
  `closed` in `ProjectView.tsx`, per-project `localStorage` keys): bytes per entry.
- Retention deletes rows in tables that belong to core and ops from the app shell (`maintenance.rs`), because
  those crates were being edited by others; it belongs in `Db` and `GithubService`.
- Not measured: the inspector panel's follow on its own, OpenCode sessions, a session with a running background task under the cap, more than one
  window. Twice during the audit an app instance was gone without a crash report (once on the pristine build,
  once during the probe storm); it was not reproduced and the cause is not known.

## Budget

- Idle, no live session: **under 300 MB** (measured 125 to 150 at launch, 185 to 450 after heavy use).
- Per live session: **about 350 MB** with two stdio MCP servers, 150 MB with none.
- Cap: **4** live sessions on a 16 GB machine (about 1.4 GB); 2 on 8 GB. Settings → Memory changes it.
- A heavy day: **under 2.2 GB**. If the Memory line in Settings shows more "Agents" processes than
  live sessions × (1 + MCP servers), something is starting processes it should not.
