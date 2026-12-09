# Prompt: build "Agent Cockpit"

You are building a local macOS developer tool for me. I use Claude Code and OpenCode (on the OpenCode Go plan). The full design doc is below — it is the spec. It was researched on 2026-12-06; re-verify any API marked [V] against current docs before coding against it, and flag anything that changed.

What I want, in my words:
1. A self-learning `/learn` skill that runs when I critique something in a session and improves my skills / rules / preferences as I go — both how I like code written and how I like things explained to me.
2. A dashboard app: one tab lists my work (GitHub issues/PRs from linked repos, plus plain sessions not tied to any repo or ticket). Opening an item shows the live chat transcript, its own chat input, terminals bound to its worktree, and auto-generated artifacts/flows explaining the work step by step in my style. Notifications when there are questions or pending decisions for me.
3. Workflows that run autonomously or wait: recurring (every 5 min), at specific times, "check in with me", or reacting to GitHub comments / CI / Greptile via polling. Only needs to run while my Mac is on.
4. `/learn` should do big structural changes too (rewrite/merge/retire skills, new skills, hooks) when evidence says so — not just minor tweaks.
5. Skill telemetry: measure which skills are and aren't used, and their quality.
6. A brag sheet that automatically tracks what I do and ship, without me noting it down.
7. Memory- and GPU-efficient. I don't want claude-mem.

How to work:
- Start with milestone M0 (`/learn`), which is useful without the app. Then M1 onward.
- Before writing code, resolve the "Open decisions" section with me (ask, with a recommendation).
- Keep entrypoints thin; business logic in `*Service` modules; types in `types` modules; enums over magic strings; typed models at every boundary; fail loudly on unexpected state; tests next to code.
- Verify behavior end to end, not just compilation. Tell me what you verified and what you didn't.

---

# Agent Cockpit — design doc (draft 1, 2026-12-06)

A local macOS app + `/learn` skill that (1) runs and watches Claude Code and OpenCode sessions per work item, (2) surfaces every question/decision in one inbox, (3) runs scheduled workflows while the Mac is awake, (4) learns how you like code written and explained — including big structural changes to skills, (5) measures which skills are used and whether they help, and (6) keeps a brag sheet of what you shipped automatically.

Labels: **[V]** verified against current docs/repos by research agents today; **[I]** inference.

---

## 1. Verdict: build fresh, borrow code and patterns

No existing project is permissive + maintained + Claude Code **and** OpenCode + lightweight.

| Candidate | Why not fork |
|---|---|
| Vibe Kanban (Apache-2.0, Rust+React, 28.9k★) | Closest. ~30 crates incl. cloud relay/WebRTC/PostHog, no scheduler. Pruning > building. **Borrow** its executor + worktree code. |
| Paradev/Superset, Nimbalyst/Crystal, Emdash, Parallel Code | All Electron. Paradev's automations are paywalled. |
| ccgui (MIT, Tauri 2, both agents) | Chat-centric, no work-item dashboard or scheduler. Good reference for Tauri PTY dock. |
| Opcode/Claudia | AGPL, Claude-only. |
| Agent Deck (MIT, Go TUI) | Not a GUI. **Borrow** its working/waiting/done state machine + supervisor "conductor" session + watcher "doorbells". |
| Conductor | Closed; joined Meta 2026-11-04, no new users. |

Other borrowings: CCManager `.worktreeinclude` (copy `.env` etc. into worktrees), Parallel Code `node_modules` symlinking, Claude Code desktop's "needs you" sidebar.

## 2. Core model: session-first, tickets optional

Resolves the ticket-vs-session nuance. **Session** is the only runnable thing; everything else is optional context.

```
WorkItem (optional)          Workspace (optional)            Session (required)
 - source: GitHub|Manual  1─*  - kind: Worktree|Folder|None  1─*  - agent: ClaudeCode|OpenCode
 - title, url, status          - path, repo, branch               - origin: App|Terminal|Workflow
                                                                  - state: Working|Waiting|Idle|Done|Failed
```

- **Ticket-first:** pick a GitHub issue → worktree + branch → session → explainer artifact.
- **Session-first:** quick session in any folder (or none). "Promote" later → creates a WorkItem, optionally moves to a worktree.
- **Adopted:** sessions you start in your own terminal are discovered and listed (read-only until they end; then "continue here" resumes/forks).

Sidebar groups by **state** (Needs you / Running / Idle / Done), not by source.

## 3. Architecture

Tauri v2 (Rust core, React UI). Shell RAM is ~40–80 MB vs 150–400 MB Electron [3P]; the real cost is agent processes (hundreds of MB each [I]), so the design keeps **one** Claude SDK sidecar and **one** shared OpenCode server, not a process per item.

```
src-tauri/src/
  sessions/   service.rs  types.rs  adapter.rs          # AgentAdapter trait + SessionService
  agents/claude/    adapter.rs  sidecar.rs  hooks.rs     # SDK sidecar (drive) + HTTP hook endpoint (observe)
  agents/opencode/  adapter.rs  client.rs                # HTTP + SSE to shared server
  workspaces/ service.rs  worktree.rs                   # git worktree create/cleanup, .worktreeinclude
  inbox/      service.rs  store.rs  types.rs            # questions, permissions, decisions, learnings
  scheduler/  service.rs  types.rs                      # wall-clock tick + wake catch-up
  workflows/  service.rs  types.rs                      # trigger → steps
  terminals/  service.rs                                # portable-pty + ipc::Channel
  github/     service.rs                                # ETag polling
  notify/     service.rs                                # UNUserNotificationCenter
  mcp/        server.rs                                 # tools exposed TO agents (see §5)
  learn/      service.rs  store.rs                      # /learn queue, delta + structural proposals
  telemetry/  service.rs  store.rs  types.rs            # skill invocations + quality signals
  brag/       service.rs  store.rs  types.rs            # brag sheet entries + rollups
sidecar/claude/  index.ts                               # @anthropic-ai/claude-agent-sdk, JSON-RPC over stdio
```

Tauri commands stay thin: parse → call a `*Service` → shape response. Types shared to TS via `specta`/`ts-rs`. SQLite (`sqlx`) for state.

### 3.1 The one seam: `AgentAdapter`

```rust
trait AgentAdapter {
    async fn list_sessions(&self, dir: Option<&Path>) -> Result<Vec<SessionSummary>>;
    async fn messages(&self, id: &SessionId) -> Result<Vec<Message>>;
    fn subscribe(&self) -> BoxStream<'static, AgentEvent>;
    async fn start(&self, dir: &Path, prompt: &str, opts: StartOpts) -> Result<SessionId>;
    async fn send(&self, id: &SessionId, text: &str) -> Result<()>;
    async fn resume(&self, id: &SessionId) -> Result<()>;
    async fn fork(&self, id: &SessionId) -> Result<SessionId>;
    async fn interrupt(&self, id: &SessionId) -> Result<()>;
    async fn reply(&self, req: &RequestId, reply: Reply) -> Result<()>;  // permission or question
}
enum AgentEvent { Message, StateChanged, PermissionRequested, QuestionAsked, Finished }
```

**Why not ACP as the seam** (the two research passes disagreed; this one wins): ACP can't see sessions owned by other processes — Claude terminal sessions, OpenCode TUI sessions on the shared server — and `opencode acp` spins a private server [V]. It also drops native extras (CC hooks, OpenCode inbox/diff). Keep ACP as an optional third adapter for other agents later.

### 3.2 Claude Code adapter

- **Drive:** one Node/Bun sidecar hosting the **Claude Agent SDK** [V]: streaming input, `resume`, `forkSession`, `listSessions`, `getSessionMessages`. Permissions and `AskUserQuestion` both arrive at `canUseTool`, which can stay pending until you answer from the inbox; for long waits a `PreToolUse` hook returning `defer` lets the process exit and resume later [V].
  - Alternative with no Node: Vibe Kanban's `claude --input-format stream-json --output-format stream-json --permission-prompt-tool stdio` [V]. The control protocol is less documented; start with the SDK.
- **Observe terminal sessions:** user-level `type: "http"` hooks POST to `localhost:<port>/hooks` on `Notification` (`permission_prompt`, `idle_prompt`, `agent_needs_input`, …), `Stop`, `SessionStart` [V]. `PermissionRequest` hooks can return allow/deny, so you can approve terminal sessions from the dashboard [V]. Plus best-effort tail of `~/.claude/projects/<slug>/<id>.jsonl` for display — format is officially internal and changes between versions [V].
- **Can't:** type into a live interactive terminal session (no input API) [V]. Fix: the app's "open in terminal" launches `claude` inside its own PTY, so you own stdin.
- **Watch:** `claude --bg` + `claude agents --json` + `claude attach` (agent view, research preview) [V] could later unify "terminal session" and "dashboard session". Not v1.
- **Auth:** personal use on your own `claude auth login` draws from subscription limits (help center, updated 2026-10-30) [V]. Distributing to others with subscription login needs Anthropic approval [V].

### 3.3 OpenCode adapter (v2.4.x)

- One **shared background server per user** (`127.0.0.1:49374`, basic auth), used by the TUI too, so the app sees and drives the same sessions [V].
- Rust `reqwest` + SSE: `/api/session` CRUD, `POST …/prompt`, `fork`, `interrupt`, `diff`, `GET /api/permission/request`, `POST …/permission/{id}/reply`. SSE has no replay → resync on `server.connected` [V].
- Worktree = `location[directory]`; one server serves all projects [V].
- **OpenCode Go** = $10/mo model subscription (open-weight models, usage caps) [V]. Good default model pool for cheap scheduled workflows.
- v2 broke v1 plugins/API — pin the version.

### 3.4 Terminals

xterm.js (WebGL) + `portable-pty`, one reader thread per PTY, output batched every 4–16 ms over `tauri::ipc::Channel` with backpressure [V/I]. Scrollback ~5k lines; dispose renderers of hidden terminals. libghostty isn't embeddable in a webview yet [V].

### 3.5 Notifications

`tauri-plugin-notification` actions are mobile-only [V]. Use `user-notify` or `mac-usernotifications` (UNUserNotificationCenter) for Approve/Deny/inline reply; requires a bundled `.app`, not `tauri dev`.

### 3.6 GitHub

Poll REST with `If-None-Match`; authorized 304s don't count against rate limit; honor `x-poll-interval` [V]. Token from `gh auth token` on first run, stored in Keychain. No webhooks (no public endpoint needed).

## 4. Workflows

```yaml
# ~/.cockpit/workflows/pr-feedback.yaml
name: pr-feedback
trigger: { every: 5m }            # or { at: "09:00", days: weekdays } or { github: pr_review_comment, repos: [pacific-ai-team/*] }
missed: run_once                  # skip | run_once | run_all  (after sleep)
agent: claude_code                # or opencode (model: opencode-go/...)
workspace: item_worktree          # reuse the PR's worktree
prompt: |
  Address new review comments on {{pr.url}}. Use /learn on comments I agreed with.
checkin: on_decision              # never | on_decision | before_push | always
```

- **Scheduler:** in-app tokio task checks the **wall clock** every ~30 s against persisted `next_run` (macOS `Instant` pauses during sleep) + catch-up on `NSWorkspaceDidWakeNotification` [I]. Not launchd: you want runs only while the app is up.
- **GitHub "triggers"** are just the GitHub poller emitting events into the scheduler.
- **Check in with me:** the agent calls the app's `request_decision` MCP tool (§5) → inbox item + notification → session waits (Claude: pending `canUseTool`/`defer`; OpenCode: native permission/question). Agent Deck's "conductor" idea is a later step: a supervisor session that auto-answers routine questions and escalates the rest.

## 5. App-provided MCP server (the agent → app seam)

Both agents get one MCP server from the app, so behavior is the same across harnesses:

- `request_decision(question, options, context)` → inbox, blocks until answered
- `notify(message, level)` → inbox/notification without blocking
- `publish_artifact(title, markdown|mermaid)` → renders in the item's Artifacts tab
- `learn(note, evidence)` → queues a learning candidate (§7)

## 6. Explainer artifacts

On item start (and on demand), run an `explain` skill. It reads the ticket and the relevant code, then calls `publish_artifact` with a step-by-step flow: problem → mechanism → files touched → control-flow diagram (Mermaid) → open decisions. Style comes from the explanation section of your profile (§7), so it improves as `/learn` captures how you like things explained. Artifacts are stored as files under the workspace (`.cockpit/artifacts/`) so agents can read them later.

## 7. `/learn`

Precedent: **claude-reflect** (queue-then-review) [V] + **ACE** paper (incremental delta edits; full rewrites cause "context collapse") [V]. Why claude-mem disappointed: it captures what the agent *did*, not what you *corrected*; similarity retrieval injects irrelevant history (~5.2k tokens/request in one test); nothing promotes observations into rules; nobody reviews.

**Pipeline**
1. **Capture (cheap, non-blocking):** Claude `UserPromptSubmit` hook / OpenCode plugin `session.hook("prompt")` [V] → Haiku classifier on short prompts after an agent turn → queue. Also: explicit `/learn <note>`, the `learn` MCP tool, and a batch pull of PR review threads you resolved or agreed with (highest signal). Also measured behaviour no one corrected: a hosted session's foreground commands that held its turn for a minute or more (`measured` candidates, from the agents crate's turn timings).
2. **Distill:** generalize to an imperative rule + one-line *why* + one example. Classify: `code_style | explanation_style | project_convention | workflow | never_do`. Reject one-offs and anything already covered.
3. **Route:**
   | Type | Target |
   |---|---|
   | code/explanation preference | `~/.agent-profile/profile.md` (imported by `~/.claude/CLAUDE.md` via `@`, and by OpenCode via config `instructions` — **verify**) |
   | project convention | repo `AGENTS.md` / `.claude/rules/*.md`, only in a repo the user owns (no remote, or owner in `[learn] owners`); otherwise the repo lessons store |
   | correction during a skill | that skill's `SKILL.md` |
   | repeated procedure | new skill via `skill-creator` |
   | never do X | a `PreToolUse` hook (prose isn't enforced) |
4. **Approve:** "Learnings" lane in the inbox shows each delta (add/edit/merge/delete) as a diff with the quote that triggered it. Nothing is written without approval. `~/.agent-profile` is a git repo; every approval is a revertable commit.
5. **Consolidate:** weekly `/learn --prune` workflow flags duplicates, conflicts, rules contradicted by later corrections, rules unused in N sessions. Hard budget ~150 lines for the profile.

**Two tiers of change.** `/learn` is not limited to small rule tweaks.

| Tier | Examples | Gate |
|---|---|---|
| **Delta** | add/edit/merge/delete one rule; fix a skill step | diff + evidence quote → one-click approve |
| **Structural** | rewrite a skill end to end; merge or split skills; retire a skill; turn a repeated procedure into a new skill; turn a recurring "never do X" into a hook; restructure the profile | **proposal** with rationale + evidence across sessions + telemetry (§8) + **eval run before/after** (skill-creator evals on replayed past prompts) → you approve |

- Structural proposals come from a weekly `/learn --review` workflow that reads telemetry + the correction queue, not from a single critique. Trigger examples: a skill has a high correction rate, two skills fire on the same prompts, the same correction recurs ≥3 times despite a rule, a skill is never used.
- A structural change lands on a branch of `~/.agent-profile`, so you can run with it for a few days and keep or revert based on telemetry. Rule of thumb from ACE still applies inside a rewrite: preserve concrete detail; don't compress to generic text.

## 8. Skill telemetry

Measures which skills (and rules/hooks) are used and whether they help. Feeds `/learn --review` and a Skills tab in the app.

**Capture** (all local, SQLite):
- **Invocations:** Claude Code `PreToolUse`/`PostToolUse` hooks on the `Skill` tool and slash commands; OpenCode plugin `tool.hook("execute.before"|"execute.after")` [V hook names]; app-driven sessions also log from the SDK/SSE event stream. Record skill, version (git sha of `~/.agent-profile` / skill dir), session, repo, harness, model, duration, tokens.
- **Discovery misses:** sessions where a skill *should* have fired but didn't (classifier over session summary vs skill descriptions) → signals a bad description.
- **Quality signals, per invocation:**
  - correction within N turns after the skill ran (from the `/learn` capture classifier)
  - interrupt / rejected tool call / permission denied
  - session outcome: PR merged, CI green, review comments count, reverted later
  - optional 👍/👎 in the transcript view
  - eval scores from skill-creator runs

**Views:** per skill — uses/week, harnesses, correction rate, outcome rate, trend since last change, "unused 30 days". Per change — before/after comparison so structural `/learn` changes are judged on data, not vibes.

**Not:** no remote telemetry; nothing leaves the Mac.

## 9. Brag sheet

Automatically records what you did so you never write it down yourself. Lives in the app as a tab and exports to markdown.

**Sources** (no manual entry needed; manual add still allowed):
- GitHub poller: PRs authored/merged, reviews given (count + substantive ones), issues closed, releases, incidents/reverts you fixed.
- Session summaries: on `Stop`/session end, a cheap model summarizes *what was accomplished and why it mattered* (not the transcript) → candidate entry linked to the session, PR, and work item.
- Workflows: autonomous runs credited as "delegated" separately, so the sheet distinguishes your work from your agents'.
- Learning: `/learn` structural changes and new skills you shipped (engineering-practice wins).

**Shape of an entry:** date, title, impact statement (problem → what you did → result, with numbers when available: latency, cost, PR count, users), links, tags (feature / reliability / perf / mentoring / review / infra), repo/project, confidence.

**Rollups:** weekly digest (scheduled workflow, Friday) → inbox to edit/approve; monthly and per-quarter rollups formatted for 1:1s and performance reviews; "biggest wins" view.

**Writing style:** uses the explanation profile from `/learn` and plain human voice; impact first, no inflation — every claim links to evidence.

**Cross-harness:** one `SKILL.md` in `~/.claude/skills/learn/` (OpenCode reads `~/.claude/skills` natively [V]); capture core is a small CLI (`cockpit learn …`) with thin adapters (CC hook script, OpenCode plugin). Decide about Claude Code **auto memory**: disable it, or let `/learn` ingest it as another queue, so they don't write conflicting rules.

`/learn` works **without the app** (CLI + SQLite queue + approve in terminal). The app only adds the inbox UI.

## 10. Skills worth installing (researched, not yet audited by you)

- **anthropics/skills** — `skill-creator` with evals; `/learn` uses it to make new skills.
- **anthropics/claude-plugins-official** — `claude-md-management`, `hookify`, `pr-review-toolkit`, `code-simplifier`.
- **obra/superpowers** — TDD, systematic debugging, plan→execute, verification-before-completion; works in OpenCode.
- **EveryInc/compound-engineering-plugin** — plan/work/review/compound loop, 14 hosts incl. OpenCode.
- **BayramAnnakov/claude-reflect** — try it now as an interim `/learn`.
- **mattpocock/skills** — practical engineering skills (unaudited).
- **trailofbits/skills** — security review.
- **wshobson/agents** — model for writing skills once, emitting for both harnesses.
- **hesreallyhim/awesome-claude-code** — curated index.

Skipped as hype: oh-my-openagent, SuperClaude.

## 11. Milestones

| # | Ships | Value on its own |
|---|---|---|
| M0 | `/learn` skill + capture hook/plugin + CLI approve; telemetry + brag capture hooks write to SQLite from day one | Learning loop starts now, no app needed; data accrues before the UI exists |
| M1 | Tauri shell; session list (observe) via CC hooks + OpenCode server; transcript view | See every session across both agents |
| M2 | Drive sessions (SDK sidecar, OpenCode prompt); inbox + macOS notifications; MCP server | Answer all agent questions from one place |
| M3 | Workspaces (worktrees, `.worktreeinclude`), terminals, GitHub items | Ticket-first flow |
| M4 | Scheduler + workflows + check-ins | Autonomous PR/CI loops |
| M5 | Explainer artifacts; Learnings lane in inbox; prune workflow | Explains things your way, keeps getting better |
| M6 | Skill telemetry (capture can start in M0 hooks) + Skills tab; `/learn --review` structural proposals with before/after evals | Skills improve on evidence, dead skills get retired |
| M7 | Brag sheet: GitHub + session-summary capture, weekly digest, review-cycle export | Never write a self-review from memory again |

## 12. Open decisions

- **UI shell:** Tauri + React (recommended: fastest to build, reuses xterm.js) vs native SwiftUI (lowest RAM, slower to build).
- **Claude drive path:** SDK sidecar (recommended, documented) vs raw stream-json CLI (no Node, less documented).
- **Claude auto memory:** disable vs ingest into `/learn`.
- **Name / repo location.**

## Risks

- Claude transcript JSONL format is internal and changes → display-only, never source of truth.
- OpenCode v2 API is recent; v1→v2 already broke plugins → pin version, adapter tests against a recorded server.
- Agent view (`claude --bg`) is a research preview → not in v1.
- Normalizing questions: Claude's 1–4 multiple-choice `AskUserQuestion` vs OpenCode's JSON-schema forms → `QuestionAsked` carries a schema superset.
