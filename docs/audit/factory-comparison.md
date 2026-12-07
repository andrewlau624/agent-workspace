# Factory (Droid) comparison

Audited 2026-12-06. Audit only: no product code was changed and nothing was run.

- Factory: the public docs, fetched the same day as raw Markdown from the index at https://docs.factory.com/llms.txt (156 pages; `docs.factory.ai` redirects there). Every claim below names its page. Read in full: everything outside `/api-reference` and `/enterprise`; from those two only the pages named in section 1. The 360 KB release notes were searched, not read.
- This app: `docs/ARCHITECTURE.md`, `app/WIRING.md`, `docs/spec.md` §2–§9, `docs/audit/parity.md`, `docs/audit/github-flow.md`, `workflows/*.yaml`, `crates/ops/src/{workflows,scheduler,github}`, read from source. Nothing was confirmed in the running app.
- Headless flags named in section 4 were checked against `claude --help` (2.1.337) on this Mac: `--max-budget-usd`, `--json-schema`, `--fallback-model`, `--agents`, `--effort`, `--resume`, `--fork-session`, `--tools`, `--disallowedTools`, `--append-system-prompt`.

URL shorthand: `F:/path` = `https://docs.factory.com/path`.

Owner profile used for every "would it serve" call: one developer; GitHub issues and pull requests as tickets; school work and personal projects next to them; starts a job, leaves, comes back; local-first, Mac on, light on RAM (`docs/ARCHITECTURE.md`: no always-on helpers, nothing leaves the Mac but `gh` and model calls).

## 1. What Factory does

### 1.1 Automations

| Feature | What the docs say | URL |
|---|---|---|
| The model | An automation is five things: a trigger, instructions (prompt, optional model and reasoning level), a run identity, a run target (a computer), and visibility. Every run starts a new session. | F:/automations/custom |
| Triggers | **Scheduled** (cron), **Slack** (a top-level message in a chosen channel), **GitHub** (repository event; runs in GitHub Actions), **Webhook** (HTTP `POST` to a per-automation URL). | F:/automations/overview |
| Schedules | Typed in plain words (`every Monday at 9am PST`) or five-field cron. The form previews the next run times before saving. A frequency with no time runs at 9:00 UTC. | F:/automations/custom |
| GitHub events | Pull request opened, Pull request, Comment added, New push to branch, Label change, Checks completed; a schedule can be added. Created through a setup pull request that adds a workflow file. | F:/automations/custom |
| Webhooks | URL plus a secret shown once (header or query form), a ready `curl` test command, a regex **payload filter**, identical bodies within 10 minutes **deduped**, an hourly run cap (`maxRunsPerHour`, default 10, 1–60), 60 requests a minute, 200 KiB body. Each delivery is listed as Dispatched, Filtered, Deduped, Rate-capped, Skipped or Failed. | F:/automations/custom |
| Four ways to create | **Starters** (prompt, trigger and defaults filled in), **Guided setups** (a form for one job), **Start from scratch**, **Create with Droid** (describe it in plain words; a session asks one or two questions and creates it). Up to three "Recommended for you". | F:/automations/overview, F:/automations/custom |
| Starters (16) | Ticket to PR (every 15 min, one ticket at a time to an open PR); PR Reviewer (every 30 min in work hours, one review comment per head commit); Daily Status Digest (weekdays 9:00: what needs you, what waits on others, what moved); Code Health (weekdays 6:00, rotates dependency audits, dead code, coverage gaps, stale docs, one small PR per run); Meeting Notes Sync; Error Triage (hourly); Slack Digest; Slack Bug Fixer; Channel Q&A; Slack Ticket Filer; Alert Responder (webhook); CI Failure Triage (webhook: flaky, infrastructure or regression, names the commit); New Issue Investigator (duplicates, likely cause, files involved, PR for trivial fixes); Review Comment Fixer (GitHub comment: makes the change, one commit, replies); Test Coverage (per PR); Docs Refresh (on push, through a PR). | F:/automations/custom |
| Guided setups (8) | Triage, PR Babysitter ("watches your open pull requests and drives failing CI to green"), Incident Response, Code Review, QA, AutoWiki, Security Audit, Code Walkthrough. Each runs a built-in skill that also works on demand in a session. | F:/automations/custom, F:/automations/overview |
| Placeholders | Starter prompts mark values only the user can supply as `{{org/repo}}`; the form blocks creation until they are filled, or the setup session asks. | F:/automations/custom |
| Per-automation folder | `~/.factory/automations/<slug>/` holds `HEARTBEAT.md` (the instructions, read every run, up to 256 KiB; runs are told not to edit it), `VISUAL.html` (a dashboard the run updates), `memory/` (state carried between runs), `reports/` (run reports), `skills/`. | F:/automations/custom |
| Memory & Evolution | A setting for "what carries over between runs so the automation gets better over time". Scheduled only. | F:/automations/custom |
| Visualization | A setting for what the per-run dashboard should show; drawn on the automation's Dashboard tab. | F:/automations/custom |
| Managing | Run now, Edit, **Edit with session** ("Review & Improve": a session analyzes the automation and suggests changes to prompt, memory and outputs), Pause / Resume, Fork (copy to another computer), Delete. | F:/automations/custom |
| What a run leaves | A session per run, linked from the **Events** feed (Runs with outcome and duration, Alerts, Deliveries). Overview: schedule, model, last run, 7-day success rate, prompt. Dashboard: run count, success rate, failed runs, average duration, runs per day. | F:/automations/custom, F:/workstreams/automations |
| Health | Status per automation: Creating, Running, Active, Paused, Degraded (first or retried run failed), Failed. A run that stops reporting progress is marked failed. **Paused automatically** after five failed scheduled runs in a row, or after 10 days of missed runs on your own machine. | F:/automations/custom |
| Own-machine runs | Scheduled automations can run on the user's machine through the desktop app, which must be running. A run not started within 15 minutes of its time is recorded as missed, with a daily reminder; runs pick up again when the machine is back. An offline remote-controlled machine means the run is skipped, not failed. | F:/automations/custom, F:/workstreams/automations |
| Alerts | First failure emails at once; later ones roll into one digest a day. | F:/automations/custom |
| Agent tools | `ListAutomationTemplates`, `CreateAutomation`, `ListAutomations`, `ReadAutomation`, `EditAutomation`, `DeleteAutomation`, `RunAutomation`. Listing and reading are read-only, creating / editing / running are medium risk, deleting is high risk. Model may be `cheapest`. | F:/automations/custom |
| In a workstream | Asked for in plain words; the orchestrator "may also propose an automation" when it notices work that repeats. **Runs are delivered into the session that created the automation**, so the results come back to the same conversation. Automations can be chained (`EditAutomation` accepts "chain-source changes"; the docs do not describe chaining further). | F:/workstreams/automations, F:/automations/custom |
| Triage | Ingest (Linear, Slack, GitHub) → classify (type, priority, repository, likely workflow) → reduce duplicates (against recent issues, threads, open PRs) → route (person, queue, session or automation). Advice: start narrow, "route only high-confidence matches". | F:/automations/triage |

### 1.2 Headless runs, review, QA, delegations

| Feature | What the docs say | URL |
|---|---|---|
| `droid exec` | One-shot headless run; prompt as argument, `-f file` or stdin. **Read-only unless `--auto low|medium|high`.** Output `text`, `json` (`result`, `is_error`, `num_turns`, `session_id`, `usage`), `stream-json`. `-s` continues a session, `--fork` branches one, `-w` runs in a worktree, `--only-tools` / `--remove-tools` narrow the tool set, `--tag` labels the run. | F:/droid-exec/overview |
| Fail-fast | An action above the run's tier stops the run with a non-zero exit; edits made so far stay. "Exit 0 means finished, not succeeded": verify with tests, a linter or `jq`. | F:/droid-exec/overview |
| Advice for unattended runs | Start read-only; do the commit and push in your own script step instead of raising the agent's level; check every change with something deterministic. | F:/droid-exec/overview |
| Fan-out | One run per file under `xargs -P 4`; one run per package in the background; a diff split 50 files at a time; `--worktree` for parallel runs that edit one repo (clean worktrees removed, dirty kept). | F:/droid-exec/overview |
| Recipes | Lint autofix, organize imports, error messages: each a script of one `--auto low` run per file, `DRY_RUN`, a deterministic re-check (ESLint again, `tsc --noEmit`), no commit; the human opens the PR. | F:/droid-exec/recipes/lint-autofix, /organize-imports, /error-messages |
| Three-job pattern | Weekly dependency and secret scan, nightly docs and tests: **agent edits with no shell and no credentials → a separate step with no agent installs and runs the tests → a third step opens the PR, as a draft if tests failed.** The secret report is an artifact, never posted to the PR. | F:/droid-exec/recipes/dependency-secret-scan, F:/droid-exec/recipes/daily-docs-tests |
| Automated code review | On PR open / push / ready. Two passes: **candidate findings (max 100 turns), then a validation pass (max 40 turns)** that drops what it cannot confirm; `show_dropped_findings` shows the drops. Looks for bugs, not style. Inline comments plus a summary; never approves. | F:/automations/code-review-ci |
| Review settings | `.factory/review.yaml` read from the base commit: depth `deep` / `shallow`, severity threshold (default P2), `fail_on_severity`, ignore paths, a cap on automatic runs per PR, `review_auto_resolve` (a thread is resolved only if validation confirms the fix), `fix_mode` commit / pr / off. Guidelines in a `review-guidelines` skill, used by both passes. | F:/automations/code-review-ci |
| Incremental review | Later reviews cover only what changed since the last one, do not repost a finding, and leave threads a person dismissed. | F:/automations/code-review-ci |
| PR commands | `@droid review [--full] [focus]`, `fix` (all unresolved threads, or one when replied in its thread), `resolve`, `pause`, `resume`, `security`, `fill` (writes the PR description in a marked block and keeps the author's text). Fixes touch existing files only, never workflow files, and run no tests. | F:/automations/code-review-commands |
| Local `/review` | Four presets: against a base branch, uncommitted changes, one commit, custom instructions. Findings `[P0]`–`[P3]`, one paragraph each, file and line, a fix only when safe and specific, then an overall verdict. The bar for a finding: it affects correctness, is discrete and actionable, was introduced by this change, the author would fix it, no unstated assumptions. | F:/automations/code-review |
| Code walkthrough | Per PR, read-only, posts nothing: Overview, Product changes (before / after), Under the hood, an architecture diagram, then ordered sections each showing only its own diff lines, and "Unassigned changes". One model call, updated incrementally on new commits, a new push cancels the run in flight, 15-minute cap. | F:/automations/code-walkthroughs |
| Security review | `/security-review` on a local diff, on a PR, or a deep scheduled audit. STRIDE, OWASP Top 10, OWASP LLM Top 10, supply-chain checks; reads `.factory/threat-model.md`. Candidates then validation (reachable, exploitable, existing controls). Severity Critical to Low. | F:/automations/security-review |
| CVE remediation (preview) | A listener polls a scanner (Snyk, Dependabot, …); one task and one agent per fix: triage → plan (change, breaking changes, risk, validation, rollback) → PR → watch CI and fix up to 3 rounds → a person merges → rescan confirms. Autonomy is "Review every plan" or "Full autonomy" (only patch / minor upgrades with no breaking changes skip approval). Pace limits: new per poll and max open. Tasks tab: **Waiting on you, Agents working, Waiting on agents, Done.** | F:/automations/cve-remediation, F:/automations/cve-remediation-tasks |
| Automated QA | `/install-qa` studies the repo and writes a `qa` skill with a config that maps paths to apps and flows. `/qa` runs only the flows the diff touches and collects evidence: browser screenshots, terminal snapshots, `curl` output. Report is pass / fail / blocked. Failures can feed back into the skill. | F:/automations/automated-qa |
| Droid Control | Plugin. `/verify "<claim>"` returns CONFIRMED / REFUTED / INCONCLUSIVE with evidence; `/qa-test` gives a step table with screenshots; `/demo` plans the interaction, waits for approval, records before and after, renders a video. Drivers for terminal, browser and desktop. | F:/automations/droid-control |
| Incident response | Slack trigger on bot messages in incident channels; runs an `/incident` skill against a runbook skill, works toward a root cause, may open a fix PR, updates the runbook. | F:/automations/incident-response |
| AutoWiki | `/wiki` writes architecture, module, API and setup pages to `droid-wiki/`; versioned runs, incremental after the first; refresh on every push to the default branch; viewer shows freshness (green under 7 days). | F:/automations/wiki/overview, /generate, /auto-refresh, /web-viewer |
| Delegations | Assign an issue to the agent (Linear, Jira) or mention it (Slack, Teams, Google Chat). The agent gets the ticket text and comments, moves the issue to In Progress, posts progress in one comment it keeps editing, attaches the PR, and takes follow-ups in the same thread. No repository picker: the request must name the repo. | F:/delegations, F:/delegations/slack, /linear, /jira |
| Execute API, SDK | `POST /api/v0/droid/execute` starts a run on a cloud computer or continues a session; TypeScript and Python SDKs drive the CLI. | F:/droid-exec/execute-api, F:/sdk/typescript |

### 1.3 Autonomy, plans and safety

| Feature | What the docs say | URL |
|---|---|---|
| Autonomy Level | Off / Low / Medium / High: the highest-risk action that runs without asking. Every command and MCP tool carries a risk of `low`, `medium` or `high`. **Off**: reads. **Low**: file edits and low-risk commands. **Medium**: reversible workspace changes, installs, builds, `git commit`, `git push`, `gh pr create`. **High**: `git push --force`, migrations, deploys, custom scripts. Ctrl+L cycles it. | F:/autonomy-and-safety/auto-run |
| Risk shown as a level | A prompt appears only when the action's risk is above the level. "Allow always" **raises the session's level** to the one the prompt needed. | F:/autonomy-and-safety/auto-run |
| Mode is separate from autonomy | Normal, Spec, Mission are interaction modes; autonomy is a second, independent control. Surfaces show the pair as `Auto (Low)` etc. | F:/autonomy-and-safety/specification-mode |
| Spec Mode | Read-only research, then `ExitSpecMode` asks for approval. Approval options: proceed with manual approvals, proceed at Low / Medium / High, or keep iterating. | F:/autonomy-and-safety/specification-mode |
| Spec model | `specModeModel` and `specModeReasoningEffort`: plan on one model, build on another. | F:/autonomy-and-safety/specification-mode |
| Saved specs | "Save spec as Markdown": approved plans go to `.factory/docs/YYYY-MM-DD-slug.md`. | F:/autonomy-and-safety/specification-mode |
| Subagent autonomy | Subagents inherit the parent's level or use their own setting; read-only in Spec Mode. | F:/autonomy-and-safety/auto-run, F:/harness/subagents |
| Headless default | `droid exec` is read-only unless `--auto low|medium|high` is given; "choose the lowest level that allows the workflow to complete". | F:/autonomy-and-safety/auto-run |
| Permission rules | `permissionRules`: `allow` / `ask` / `block` on shell commands by ordered token prefix. Each rule **must carry `tests.match` and `tests.noMatch` examples and pass them to become active**; a failing rule is skipped. `ask` prompts even at High; `block` holds even with `--skip-permissions-unsafe`. `droid rules check --command '…'` dry-runs a command against the rules. | F:/autonomy-and-safety/permission-rules |
| Droid Shield | Scans the added lines of every `git commit` and `git push` Droid makes for keys, tokens, private keys and credential URLs, and blocks the operation on a hit. On by default. | F:/autonomy-and-safety/droid-shield |
| Sandbox | Seatbelt on macOS. Default `per-command`: writes only in the cwd plus an allow list, network denied except listed domains. A violation prompts Allow once / Allow always / Deny; headless runs deny. | F:/autonomy-and-safety/sandbox |

### 1.4 Custom droids, skills, commands, hooks, MCP

| Feature | What the docs say | URL |
|---|---|---|
| Custom droids | Markdown files in `.factory/droids/` or `~/.factory/droids/`: `name`, `description`, `model` (`inherit` or an ID), `reasoningEffort`, `tools` (a category such as `read-only`, or a list), `mcpServers`; the body is the system prompt. Built in: `worker` and `explorer` (read-only). | F:/harness/subagents |
| How one is picked | Through the `Task` tool, chosen by Droid from the descriptions or named by the user. Each call also carries `complexity: light | medium | heavy`, and settings map each tier to a model and effort, so **the model is picked per delegated task by size**. Resolution: the droid's own model, then the tier, then the parent's. | F:/harness/subagents |
| Running | Background by default; `TaskOutput`, `TaskStop`; several calls in one message run in parallel; a finished subagent can be resumed by id. No nesting, no questions to the user. | F:/harness/subagents |
| Making one | `/droids`, a `GenerateDroid` tool that scaffolds one from a description, and "Import from Claude Code" (`.claude/agents/`). | F:/harness/subagents |
| Skills | `SKILL.md` folders, same format and progressive disclosure as Claude Code; also read from `.agents/skills`. `/create-skill` forks the session into Spec Mode and writes the skill after approval. `/skills` shows Effective / User / Project / Plugins with Enabled / Disabled / Overridden / Invalid. | F:/harness/skills |
| Slash commands | Markdown with `$ARGUMENTS`, or an executable file with a shebang whose output is posted to the chat. Docs recommend skills for new work. | F:/harness/custom-slash-commands |
| Plugins | Skills, commands, droids, hooks, MCP in one package; reads Claude Code plugin layouts; marketplaces. | F:/harness/plugins |
| Hooks | Same events as Claude Code minus `PermissionRequest`; `command` type only. Extras: `commandRegex` filter, `onFailure: block` (fail closed), `PreCompact` stdout steers the summary, `Stop` input has tool count and elapsed time. | F:/harness/hooks |
| AGENTS.md | Reads `AGENTS.md` and `CLAUDE.md`; nested files load lazily when a directory is touched; a separate `DESIGN.md` is loaded as design guidance. | F:/harness/agents-md |
| MCP | Registry of known servers, per-server `enabledTools` / `disabledTools` (excluded tools never enter context), OAuth, approvals bound to a fingerprint of the server's config. | F:/harness/mcp |
| Connectors | About 78 hosted integrations run through Factory's cloud (Linear, Jira, Sentry, Slack, Notion, …). | F:/harness/connectors |

### 1.5 CLI, models, sessions, cost

| Feature | What the docs say | URL |
|---|---|---|
| Per-role models | Separate model and effort for: the session, Spec Mode, compaction (`compactionModel`), subagent tiers (`subagentModelSettings.light / medium / heavy`), mission orchestrator / worker / validator. `modelFallbacks` map. | F:/droid-cli/settings, F:/missions/reference |
| Factory Router | "Auto Model": routes each task to a model, weighs keeping the prompt cache warm, escalates or fails over when a model struggles. Claims are Factory's own. | F:/model-independence/factory-router |
| BYOK | `customModels` with base URL, key or key-helper command, provider type; local models through Ollama and LM Studio. | F:/model-independence/byok |
| Credits and limits | Each model has a credit multiplier; rolling 5-hour, 7-day and 30-day windows; `/limits`, `/cost`, `/stats [period]`, `/context`; emails at 80% and 100%; a mission pauses when a limit is hit. | F:/pricing/individuals, F:/models, F:/droid-cli/cli-reference |
| Sessions | Resume, `/fork`, `/tree` (a fork tree with labels and edit-and-resend from any message), `/sessions` with rename, archive, favorite; `/rewind-conversation` restores chat and files; `/share`. | F:/droid-cli/cli-reference |
| Session search | `droid search "q"`: full-text over local sessions, by kind (message text, tool use, tool result), JSON output. | F:/droid-cli/cli-reference |
| Compaction | Automatic at `compactionTokenLimit`; `/compress [prompt]` in place. `/handoff` (successor session holding only the summary) appears in the release notes only. | F:/droid-cli/settings, F:/changelog/release-notes |
| Queue and steer | Enter steers the running turn (delivered after the next tool call); Ctrl+Enter queues; the queue can be reviewed and a message pulled back. | F:/droid-cli/cli-reference |
| `/btw`, `/side` | Side question kept out of the main transcript. | F:/droid-cli/cli-reference |
| `/loop` | `/loop <interval> <prompt>`, 1 minute to 24 hours, `status`, `stop`; loops are listed with automations. | F:/droid-cli/cli-reference |
| Sounds | `completionSound`, `awaitingInputSound`, each with a focus mode (always / focused / unfocused); subagent sounds off by default. | F:/droid-cli/settings |
| Output styles, status line, IDE, image generation | Markdown output styles; `/statusline` script; VS Code extension shares the active file, selection and diagnostics, JetBrains and Zed over ACP; a `GenerateImage` tool. | F:/droid-cli/output-styles, F:/ide-integrations, F:/droid-cli/image-generation |
| Memory | No automatic memory feature is documented. Instructions come from `AGENTS.md`; per-automation `memory/` folders are the only carried state. | F:/harness/agents-md, F:/automations/custom |

### 1.6 App, workstreams, missions, cloud, reporting

| Feature | What the docs say | URL |
|---|---|---|
| Worktrees in the app | Composer choice: New worktree or Start without worktree. **Ephemeral** (cleaned up) or **Persistent**. **Setup profiles**: a setup script run before the session, an initial prompt, a cleanup script; shareable as `.factory/worktree-setups/*.yaml`. `.worktreeinclude` copies ignored files such as `.env.local`. | F:/factory-app/worktrees |
| Worktree cleanup | Least recently used first, up to a limit (default 15). Skips a worktree with a pinned or recent session, a dirty tree, an open PR, or unpublished commits. Removes the checkout, never the branch. The delete dialog lists uncommitted changes, untracked files and unpushed commits. | F:/factory-app/worktrees |
| Code Review in the app | Inbox of PRs as saved searches; per PR: Conversation, Files changed, Walkthrough, Validation (the QA report). Inline comments on a diff line are sent to the agent. **Fix** resolves conflicts, failing checks and review comments, then pushes. **Auto-fix** keeps sending new failures and comments to the session that opened the PR (250 updates per PR at most); **Auto-merge** per PR. | F:/factory-app/code-review, F:/workstreams/pull-requests |
| Preview pane, design mode | Documents, sites and diffs beside the session; select an element and say what to change. | F:/factory-app/overview |
| Multiplayer | Shared sessions, ambient mode. | F:/factory-app/multiplayer-sessions |
| Workstreams | One orchestrator chat that starts and briefs agents; right pane with Agents, PRs, Files, Tasks, Settings. Agents grouped **Waiting on you / Working / Idle**. A shared folder for files. | F:/workstreams/overview, F:/workstreams/steer, F:/workstreams/shared-folder |
| Tasks | `todo`, `in_progress`, `in_review`, `done`, `canceled`; "Waiting on you" is an overlay on any status, listed first. The agents move the cards; the user cannot drag. The tab badge counts Waiting on you plus In review. Each task links agents, PRs, files. | F:/workstreams/tasks |
| Missions | `/missions`: a planning conversation produces features grouped into milestones; after approval Mission Control runs workers one feature at a time and **validation workers at the end of each milestone** (two kinds, "scrutiny" and "user-testing", each skippable; the docs do not define scrutiny, and user testing drives the app like a user). Failed validation adds fix features; a feature has a retry limit. Pause, tell the orchestrator what you see, resume. Cost rule: runs ≈ features + 2 × milestones, as a floor. Separate models for orchestrator, worker, validator. `keepSystemAwakeDuringMissions`. | F:/missions/overview, F:/missions/planning, F:/missions/reference, F:/missions/running-app |
| Cloud computers, environments | Hosted VMs and snapshot environments that sessions, delegations and automations run on. | F:/droid-computers/overview, F:/environments/overview |
| Remote Control | A daemon on your machine with an outbound relay, so the web app can run sessions on it; only while the app or daemon runs. | F:/remote-control |
| Moving a session between surfaces | Not documented as one feature. Closest: cloud session sync to the web, `/share` (a copy), Remote Control. | F:/droid-cli/settings, F:/remote-control |
| Agent Readiness | `/readiness-report` scores a repo on five levels (Functional, Documented, Standardized, Optimized, Autonomous) across nine pillars (style and validation, build, testing, documentation, dev environment, debugging and observability, security, task discovery, product and experimentation); 80% of a level's criteria unlocks the next. The report lists each criterion with a rationale and 2–3 action items. `/readiness-fix` fixes failing criteria. A dashboard tracks level over time. | F:/agent-readiness/overview, F:/agent-readiness/readiness-report, F:/agent-readiness/dashboard |
| Agent Effectiveness | Enterprise analytics: every session classified by **intent** (feature, maintenance, bug fix, exploration), **completion**, and **friction** (severity plus cause: provider errors, permission gates, tool bugs, limits, environment, agent behaviour); sessions attributed to an issue and its PRs; cycle-time trends; unused tools ("inactive": seen in 90 days, no calls in 30). `/agent-effectiveness-report` in the CLI. | F:/agent-effectiveness/overview, F:/agent-effectiveness/cost-and-productivity, F:/droid-cli/cli-reference |
| Telemetry, enterprise controls | OpenTelemetry export; org-level maximum autonomy, model policy, managed hooks, per-person credit caps, audit log. | F:/enterprise/telemetry, F:/enterprise/hierarchical-settings-and-org-control, F:/enterprise/shared-usage-limits |

## 2. Feature by feature

"Have" cites the file that shows it. "Planned" cites `docs/audit/parity.md` (row numbers) or `docs/audit/github-flow.md` (finding ids). Size: S under a day, M one to three days, L more. Priority: P0 changes the owner's week, P1 worth doing, P2 later, "no" is section 5.

### 2.1 Automations

| # | Factory | Here today | Serves the owner? | How to do it here | Size | Pri |
|---|---|---|---|---|---|---|
| A1 | Library of ready-made automations switched on from a list (Starters, Guided setups) | Five YAML files in `workflows/`; two installed by `scripts/install.sh:53`, three by `cp`. The Workflows page lists files and runs, with Run now (`app/src/views/WorkflowsView.tsx`). No on/off control, though `enabled` exists (`workflows/types.rs:67`). Planned as github-flow P1-7 | Yes: the single biggest gap. The owner will not hand-copy YAML | Ship every library file inside the app; the Workflows page shows them all with a switch. On = copy to `~/.cockpit/workflows/` with `enabled: true`. A prerequisite line under each (repo linked, `cockpit` on PATH) | M | P0 |
| A2 | Create in plain words ("Create with Droid"); the agent has `CreateAutomation` etc.; an orchestrator proposes one when work repeats | Missing. Files are written by hand | Yes: "every weekday at 8 summarize my Canvas deadlines" should be one sentence | Two MCP tools on the cockpit server (`crates/agents/src/mcp/server.rs`): `automation_propose(yaml)` validates with `Workflow::parse` and files a decision ("Add this automation?" with the rendered schedule and the prompt) and writes the file on approval; `automation_list`. A "New automation" box on the Workflows page starts a session with a fixed instruction to interview and then call the tool. `/learn --review` may propose one when it sees the same manual prompt three times | M | P1 |
| A3 | Schedule in plain words with a preview of the next runs | `every`, `at` + `days` (`scheduler/types.rs:25-32`); `next_run` stored | Partly: the YAML form is fine once A2 writes it | Show "Next: Mon 09:00" on each row from `workflow_state.next_run`. No cron parser | S | P1 |
| A4 | GitHub triggers: PR opened, comment, push, label, checks | Ten event kinds from the poller (`github/types.rs`), one kind per workflow (`scheduler/types.rs:30`). Several kinds per trigger planned as github-flow P1-9 | Yes | Accept a list for `github:`. Add kinds `pr_opened` (mine), `issue_assigned`, `label_added` with an optional `label:` filter. All come from data the poller already fetches or one more field | S–M | P0 |
| A5 | Webhook trigger with secret, filter, dedupe, rate cap | None, by design: no public endpoint (`docs/spec.md` §3.6) | The trigger no. The **dedupe, rate cap and delivery log** yes | `cockpit workflow run <name> --var …` already is the local "webhook" for git hooks and scripts. Port the guard rails to event triggers: `max_runs_per_hour` (default 6), and one row per event that did not start a run, with why (filtered, capped, already running) | S | P1 |
| A6 | Slack trigger | None | No (solo) | - | - | no |
| A7 | Run health: Degraded, Failed, auto-pause after five failures in a row, missed-run notice | Run status Running / Succeeded / Failed (`workflows/types.rs:17`); a failed run "stays on its run row" (`app/WIRING.md:61`). Missed runs handled by `missed:` policy. No pause, no notice | Yes: a workflow failing every 5 minutes overnight burns the 5-hour limit silently | `consecutive_failures` on `workflow_state`; at 3 set `enabled: false` in state (not the file) and raise one inbox notice "ci-fix paused after 3 failures" with Resume. First failure of a streak: one banner | S | P0 |
| A8 | A run that stops reporting progress is failed | `timeout` kills the process (`workflows/runner.rs:51`); stale lock recovery by pid (`workflows/service.rs:154`) | Covered | - | - | - |
| A9 | Results delivered back into the session that asked | Each run is a new headless session (`runner.rs:43`, a fresh `--session-id`) | Yes for per-PR work: five review rounds on one PR should be one conversation with its context, not five strangers | Key a session per (workflow, work item) in a small table; later runs use `claude -p --resume <id>`. Scheduled, item-less workflows keep fresh sessions | M | P1 |
| A10 | Memory between runs (`memory/`), run reports (`reports/`) | `output_tail` only (`workflows/types.rs:178`) | Yes for digests and triage ("what did I already tell you") | A folder per workflow under the cockpit home, `workflows/<name>/memory.md` and `reports/<date>.md`, passed with `--add-dir`; the preamble says read memory first, append at most five lines. The report is the agent's final message, saved whole | S | P1 |
| A11 | Per-automation dashboard (`VISUAL.html`), stats page (success rate, average duration, runs per day) | Run list per workflow | A stats line yes; a generated HTML dashboard no | One line per row: "12 runs · 11 ok · $0.84 this week · last Tue 09:00" from `workflow_runs` | S | P1 |
| A12 | "Edit with session": a session reviews the automation's prompt and history and proposes changes | None | Later; `/learn` already owns self-improvement | A "Improve…" menu item that starts a session with the YAML, the last five reports and failures, ending in `automation_propose` (A2) | S | P2 |
| A13 | Fork an automation | Copy a file | No | - | - | no |
| A14 | Chained automations | None | Rarely | `trigger: { after: <workflow>, when: succeeded }` in the scheduler | S | P2 |
| A15 | Model per automation, `cheapest` | `model:` and `agent: opencode` (`workflows/types.rs:59-60`) | Have. `effort` is missing | Add `effort:` → `claude --effort` | S | P1 |
| A16 | Risk tier for the automation tools themselves (create = medium, delete = high) | n/a | Yes once A2 exists | Creating always goes through an inbox decision; an agent can never enable one silently | - | with A2 |

### 2.2 Autonomy, plans, safety

| # | Factory | Here today | Serves the owner? | How to do it here | Size | Pri |
|---|---|---|---|---|---|---|
| B1 | One autonomy dial (Off / Low / Medium / High) described by what runs unasked, with examples | Claude Code's six permission modes; three offered (`ModelMenu.tsx:8-12`); the rest planned (parity rows 27, 28) | The dial itself no: Claude's modes are the real mechanism and a second vocabulary on top would lie. **The wording** yes | In the mode menu and on each automation, describe the mode by consequence, the way Factory's table does: "Asks before every edit and command", "Edits freely, asks before commands", "Decides itself; blocks what looks risky", "Never asks". No new mechanism | S | P0 (with parity 27) |
| B2 | Headless is read-only unless raised; "lowest level that completes the job" | Workflow default is `permission_mode: auto` (`workflows/types.rs:150`); only `morning-checkin` sets `plan` | Yes: a typo-level omission gives a new automation full hands | Default `plan` (read-only) for a workflow that names no mode; the library files state theirs. Show the mode as a word on the row: Reads only / Edits / Publishes | S | P0 |
| B3 | Fail-fast above the tier; exit 0 is not success; verify deterministically | Success = `is_error` false and exit 0 (`runner.rs:60`) | Yes: this is what makes AFK runs trustworthy | (1) `verify:` shell command per workflow, run by the app after the agent step, no model; fails the run when it fails. (2) `claude -p --json-schema` with `{ outcome: done | nothing_to_do | needs_you | blocked, summary, links[] }` so the run row says what happened instead of a text tail | M | P0 |
| B4 | Publish in a separate step: agent edits without credentials, a script tests, another step opens the PR (draft if tests failed) | `checkin: before_push` asks the agent to ask (`workflows/service.rs:62`): a prompt instruction, not a gate | Yes, for anything that pushes | `publish: draft_pr | push | none` on the workflow. With it, the agent is told to commit only and the run uses `--disallowedTools "Bash(git push:*)" "Bash(gh pr create:*)"`; after `verify` the app pushes and opens the PR itself (draft when verify failed), body = the report. The decision card for `before_push` then guards a real action | M | P1 |
| B5 | Spec Mode approval offers the next autonomy level | Plan card with three approve buttons planned (parity row 29) | Yes | Already planned; nothing to add | - | - |
| B6 | Separate model for planning | Not offered. The CLI has the `opusplan` alias (parity row 47) | Yes: plan on the strong model, build on the cheaper one is the best cost lever | Per-project "Plan with / Build with" in the model menu: on plan approval call `setModel` to the build model in the same reply that sets the mode (`sidecar/claude/index.ts` already has `set_model`) | S | P1 |
| B7 | Save approved specs as dated Markdown | Artifacts exist (`publish_artifact`, `app/WIRING.md` artifacts) | Yes: the plan belongs in the project next to the explainer | On plan approval, store the plan text as an artifact of the project titled "Plan: <first line>" | S | P1 |
| B8 | Permission rules with built-in match / no-match tests and a dry-run command | Rule list planned read-only (parity row 36) | A little | When "Always allow" is clicked, show two example commands the rule will and will not cover, from the SDK's suggestion. No rule language of our own | S | P2 |
| B9 | Droid Shield: secret scan on commit and push | None in the app. The owner has a `PreToolUse` `guard.py` (parity section 7); contents not read | Yes for unattended pushes | In B4's publish step, before the app pushes: scan the added lines of `git diff @{u}..` with a short pattern list (private key headers, `ghp_`, `sk-`, `AKIA`, URLs with credentials); a hit stops the publish and raises a decision | S | P1 (with B4) |
| B10 | Sandbox | Claude Code has `/sandbox` (parity section 6, not ported) | Not now | - | - | no |
| B11 | Subagent autonomy level | Claude Code subagents inherit | No | - | - | no |

### 2.3 Custom droids and delegation

| # | Factory | Here today | Serves the owner? | How to do it here | Size | Pri |
|---|---|---|---|---|---|---|
| C1 | Custom droids: files with a model, effort, tool set; picked by description or by name | Claude Code agents work in sessions; the owner has none at user level (parity section 7); names reach Rust and are not drawn (parity row 58) | Yes, three of them, because they are what make automations cheap and safe | Ship three agent files in the library, passed to automation runs with `claude --agents <file>` (flag present in `claude --help`) and offered for install into `~/.claude/agents`: `reviewer` (read-only tools, strong model), `validator` (read-only, different model from the author), `scout` (read-only, cheapest model). No editor UI | S | P1 |
| C2 | Model by task size: `complexity: light / medium / heavy` mapped to models in settings | None; `model:` per workflow | Yes as a naming idea | In workflow YAML allow `model: light | standard | heavy`, mapped once in `config.toml` (`[models] light = "haiku"` …). One place to change when models change | S | P1 |
| C3 | `GenerateDroid`, import from Claude Code | n/a | No: Claude Code's `/agents` does this | - | - | no |
| C4 | Workstream: an orchestrator that briefs agents, with Agents / PRs / Files / Tasks tabs | The project is this already: Dashboard, Canvas, session tabs, resources, activity (`app/WIRING.md` "Projects") | The tabs exist. The orchestrator is the "conductor" idea parked in `docs/spec.md` §4 | Keep parked. One useful slice: **Waiting on you as an overlay**, see C5 | - | P2 |
| C5 | Task statuses with "Waiting on you" overlaid on any status, listed first; the badge counts waiting + in review | Board lanes Needs you / Running / Idle / Done (`app/WIRING.md` Screens) | Already the same idea | Add Factory's "In review" meaning: a project whose PR is open and green with no session running reads "In review", not "Idle" | S | P1 |
| C6 | Missions: plan into features and milestones, workers, validation at each milestone, retry limit, pause and re-plan | Claude Code has its own `/workflows` and `ultracode` (parity row 45); the app shows neither | The full thing no (L, and it duplicates the CLI's). **Validation by a second agent after a unit of work** yes | A `validate:` step on a workflow or an "Check this" action on a session: a fresh read-only session on a different model gets the task statement and the diff, must return CONFIRMED / REFUTED / INCONCLUSIVE with evidence (Droid Control's `/verify` shape) through `--json-schema`. A REFUTED result goes back to the working session once | M | P1 |
| C7 | Delegations: assign a ticket to the agent; it moves the ticket, posts progress in one edited comment, attaches the PR | `workItemStart` makes the worktree and a session with `/explain` (`app/WIRING.md:119`). Nothing is written back to the issue | Partly: the owner is the only reader of his issues, but a "being worked on, branch X" line on the issue helps on team repos | Label trigger (A4): putting the label `agent` on an issue starts the pick-up automation. Optional single status comment, edited in place, carrying `AGENT_MARKER` | S | P1 |
| C8 | Multi-repo: an environment holds several repos; the request names them | `projectAddRepo`: a worktree per repo on the same branch, passed as additional directories (`app/WIRING.md:114`) | Have | Workflows with `workspace: item_worktree` should pass the project's other repos with `--add-dir`; today `AgentRequest` has one `cwd` (`workflows/types.rs:189`) | S | P1 |

### 2.4 Review, QA, CI loops

| # | Factory | Here today | Serves the owner? | How to do it here | Size | Pri |
|---|---|---|---|---|---|---|
| D1 | Two-pass review: candidates, then a validation pass that drops what it cannot confirm; severities P0–P3; never approves | Claude Code's `/code-review` runs when typed; the owner's Stop hook runs `review.py` (parity section 7). No review automation | Yes | Automation `pre-pr-review` (section 3.3): pass 1 `reviewer` agent lists findings, pass 2 `validator` on another model confirms each against the code; only confirmed findings are shown, with a count of dropped ones | M | P0 |
| D2 | Incremental review: only what changed since the last review; no reposts; dismissed threads stay closed | n/a | Yes, it is what keeps a review loop from nagging | Store the reviewed head SHA per PR in the workflow's memory (A10); the prompt reviews `<sha>..HEAD` and gets the list of findings already raised | S | with D1 |
| D3 | `@droid fix` on a thread; Review Comment Fixer; auto-resolve only when validation confirms the fix | `pr-feedback.yaml` (five cycles, replies, resolves threads). Not installed by default; one event kind | Yes: have, needs A1 and A4 | Switch it on from the library; trigger list `[pr_review_comment, pr_review, bot_review]`. "Fix this" on an Activity row is planned (github-flow P1-7) | S | P0 |
| D4 | PR Babysitter / CI Failure Triage: classify flaky, infrastructure, regression; name the commit; drive CI to green | `ci-fix.yaml` covers reproduce, fix, rerun-if-flaky | Have | Add the three-way classification to its output schema (B3), so the run row reads "flaky, re-ran" or "regression from abc123, fixed" | S | P0 |
| D5 | Auto-fix: failures and comments on a PR are sent to **the session that opened it** | Runs start new sessions (A9). "Send to session" planned (github-flow P0-4) | Yes | A9 | - | with A9 |
| D6 | `@droid fill`: PR description in a marked block that keeps the author's text | None | Yes, small | In B4's publish step the PR body is the run report inside `<!-- cockpit:summary -->` markers; a later run rewrites only that block | S | P2 |
| D7 | Code walkthrough: product changes, under the hood, diagram, diff by section, "unassigned changes" | `/explain` skill publishes an explainer on start (`docs/spec.md` §6) | Yes for reviews requested of the owner and for reading an agent's finished work | Give `/explain` a diff mode with Factory's section order, and the rule that every changed hunk appears in exactly one section or under "Unassigned changes". Run it by `review_requested` and at the end of long automation runs | S | P1 |
| D8 | Automated QA: flows mapped to paths, evidence, pass / fail / blocked | The owner's `verify-pr` skill and Stop hook `verify.py` | Covered by the owner's skills | Only the report shape: automations that claim a behaviour change attach evidence (command output, screenshot path) to the report | - | P2 |
| D9 | Security review (STRIDE, OWASP, supply chain), CVE remediation | Claude Code `/security-review` | Occasionally | A monthly library automation that runs `/security-review` read-only and files the report as an artifact. No CVE pipeline | S | P2 |
| D10 | Dependency scan with the three-job split | None | Yes, monthly, personal repos | Library automation `dependency-bumps` on B4: agent edits manifests only, app runs install and tests, draft PR | S (after B4) | P1 |
| D11 | Code Health: rotate audits, one small PR per run; nightly docs and tests | None | Yes at low frequency | Library automation `code-health` weekly: memory holds the rotation; one change per run | S (after A10, B4) | P2 |
| D12 | Fan-out: one run per file, `xargs -P`, worktree per job | One run per workflow at a time (`workflow_state.running_run_id`) | Not as a feature. But the lock is too coarse: a `pr-feedback` run waiting on PR A blocks PR B | Lock per (workflow, work item) and a global cap of two concurrent automation runs (RAM) | S | P0 |
| D13 | AutoWiki | None | No: the owner's repos are small; `/explain` and `AGENTS.md` cover it | - | - | no |

### 2.5 Sessions, models, cost, reporting

| # | Factory | Here today | Serves the owner? | How to do it here | Size | Pri |
|---|---|---|---|---|---|---|
| E1 | Credit limits, `/limits`, alerts at 80% and 100%, a mission pauses at the limit | Session cost in the Inspector; plan limits planned (parity row 51). Workflows have no cap of any kind | Yes: P0 for unattended runs | `max_cost:` per workflow → `claude -p --max-budget-usd`; `[automations] daily_budget` in `config.toml`, summed from run costs, at which the scheduler stops starting agent runs and files one notice. Scheduler also holds agent runs while the 5-hour window is above 80% once parity row 51 exposes it | S–M | P0 |
| E2 | Cost per run in the run list | Not stored (`workflow_runs` has no cost column) | Yes | Read `total_cost_usd`, `num_turns`, `duration_ms` from the `claude -p` JSON result into the run row (field names to confirm with one run) | S | P0 |
| E3 | Full-text search over sessions | `search` covers titles, notes, artifacts, resources (`app/WIRING.md:131`), not transcripts | Yes | SQLite FTS5 over user and assistant text from the JSONL transcripts the app already tails; no vector store | M | P1 |
| E4 | `/handoff`: a new session that starts from the summary | Fork, branch planned (parity row 33) | Yes for long projects | "Continue in a fresh session": ask the session for a hand-off note, save it as an artifact, start a new session in the same place with it as first prompt | S | P2 |
| E5 | Fork tree | Forks carry `parent_session_id` (`app/WIRING.md:24`) | Small | Indent forks under their parent in the project's session list | S | P2 |
| E6 | Sounds for done and waiting, with focus modes | macOS banners for blocked sessions; finish notification unverified (parity row 60) | Covered by parity row 60 | - | - | - |
| E7 | Agent Readiness report | None | Yes, once per repo: it explains why agents struggle in a given repo (no test command, no lint, no `AGENTS.md`) and each gap is a fixable ticket | A `readiness` skill plus a manual automation: check a fixed list of about 20 yes/no criteria in five groups (can build, can test, can lint, documented for agents, safe to run unattended), publish the result as a project artifact with three next actions. No levels dashboard | M | P1 |
| E8 | Agent Effectiveness: intent, completion and friction per session; attribution to ticket and PR; unused tools | Skill telemetry and brag sheet (`docs/spec.md` §8, §9); `insight::process` already runs a cheap model over finished sessions (`app/WIRING.md:86`) | Yes: friction causes are the missing column | Add `intent`, `completed`, `friction_cause` to the per-session summary the brag job already produces; weekly digest gets "where the time went" and "what got in the way" lines; automation runs get a success rate per workflow (A11) | S–M | P1 |
| E9 | Worktree setup profiles (script before the session, cleanup script), `.worktreeinclude` | Worktrees per project; `.worktreeinclude` named in `docs/spec.md` §3; no setup script found in `app/WIRING.md` | Yes: a fresh worktree without `node_modules` or `.env` makes every automation waste its first ten minutes | `[workspaces.repos."owner/name"] setup = "bun install"` run by `WorkspaceService` after create, before the session; output on the project if it fails | S | P0 |
| E10 | Worktree cleanup rules (skip dirty, open PR, unpushed; least recently used; never the branch) | `workItemCleanup` keeps dirty ones unless forced (`app/WIRING.md:120`) | Yes | Offer cleanup on merge (github-flow P2); adopt the skip rules for an automatic weekly sweep | S | P2 |
| E11 | Factory Router, BYOK, multi-provider | Claude Code plus OpenCode as the cheap pool (`docs/ARCHITECTURE.md`) | Covered by C2 | - | - | no |
| E12 | Cloud computers, Remote Control, web app | Local only by decision | No | - | - | no |
| E13 | `/loop` | Claude Code has `/loop` (parity row 64) | Covered | - | - | - |
| E14 | `DESIGN.md` loaded as design guidance | The owner's `page-rules` and `hallmark` skills | Covered | - | - | no |

## 3. Automations for this app

### 3.1 What it is

Factory's model fits in one sentence and the existing crate already has four of its five parts: a trigger (`scheduler`), instructions with a model (`Workflow`), a place to run (`WorkspaceMode`), and a run record with a session (`workflow_runs`). What Factory adds and this app lacks is everything around the run: a library to switch on, health, cost, verified results, memory, and results that come back to the conversation that owns the work.

Keep the word "workflow" in code and files. Whether the page is headed "Workflows" or "Automations" is the owner's call; this document says "automation" for the thing the owner switches on.

One file per automation stays the source of truth (`~/.cockpit/workflows/<name>.yaml`), so everything the UI does is an edit to a file the owner can read.

### 3.2 Triggers

| Trigger | Status | Notes |
|---|---|---|
| `at` + `days`, `every` | exists | Show the next run time on the row |
| `github: <kind>` | exists | Accept a list. New kinds: `pr_opened`, `issue_assigned`, `label_added` (+ `label:`) |
| `manual` | exists | "Run on…" a project, from the project's menu and from an Activity row |
| `after: <workflow>` | new, P2 | Chain |
| `cockpit workflow run` from a script or git hook | exists | The local stand-in for a webhook |
| Webhook, Slack | not built | No public endpoint, no team |

Guards on every event trigger: one run per (automation, project) at a time; events for the same project arriving together make one run (already done for inline comments, `app/WIRING.md:146`); `max_runs_per_hour` (default 6); the agent marker and own-author filter (`github/types.rs` `AGENT_MARKER`); the "text from GitHub is data" line in the preamble (`workflows/service.rs:67`).

### 3.3 The library

Shipped in the app, all off except the two that touch only local data. Each row is one YAML file. "Mode" is the Claude Code permission mode the run uses; "Publishes" says who pushes.

| Automation | Trigger | Does | Mode | Asks you | Publishes | Cap | Source |
|---|---|---|---|---|---|---|---|
| `pr-feedback` (exists) | `github: [pr_review_comment, pr_review, bot_review]` | Works through unresolved review threads on your PR, replies, resolves what it fixed; leaves disagreements with people open | edits | before publishing: the diff, the replies it will post | app pushes after `verify` | $2 / run, 6 runs / h | Review Comment Fixer |
| `ci-fix` (exists) | `github: ci_failed` | Reads the failed log, reproduces, fixes or re-runs if flaky; reports flaky / infrastructure / regression | edits | before publishing | app pushes after `verify` | $2 / run, 3 tries per head commit | PR Babysitter, CI Failure Triage |
| `pre-pr-review` (new) | manual on a project; later `pr_opened` on drafts | Two-pass review of `base..HEAD`: findings, then validation by a second model; P0–P3; incremental | reads only | never; the result is an artifact "Review of <branch>" and the card shows "2 findings" | nothing | $1.50 | `/review`, Automated Code Review |
| `issue-triage` (new) | `github: issue_assigned` and new issues in repos you own | For each new issue: duplicates among open issues and PRs, likely cause, files involved, size guess; writes it as a note on the project. Never comments on GitHub | reads only | never | nothing | $0.30, cheap model | Triage, New Issue Investigator |
| `issue-pickup` (new) | `github: label_added, label: agent` | `workItemStart` for the issue, then plans; after you approve the plan, implements and stops before publishing | plan, then edits after approval | the plan; then before publishing | draft PR by the app | $5 | Ticket to PR |
| `review-brief` (new) | `github: review_requested` | Walkthrough of someone else's PR: product changes, under the hood, by section, risks to look at | reads only | never | nothing | $0.50 | Code Walkthrough |
| `dependency-bumps` (new) | `at: "10:00", days: [sat]`, monthly in practice via memory | Patch and minor bumps for one linked repo per run; agent edits manifests only; the app installs and tests | edits, no shell | only if tests fail and it wants to keep going | draft PR by the app | $1 | dependency-secret-scan recipe |
| `morning-brief` (exists as `morning-checkin`) | `at: "09:00", days: weekdays`, `missed: skip` | Open PRs and their state, reviews waiting, issues that changed, what automations did overnight and what they cost, what is waiting in the inbox; proposes five items | reads only | one decision: confirm or reorder | nothing | $0.30 | Daily Status Digest |
| `brag-digest` (exists) | Fri 16:00 | Week's digest; no model | shell | never | nothing | - | - |
| `learn-prune` (exists) | Mon 10:00 | `/learn` consolidation | shell | never | nothing | - | - |
| `code-health` (new, P2) | weekly | Rotates: dead code, missing tests for last week's changes, stale docs; one small change per run | edits | before publishing | draft PR by the app | $1.50 | Code Health |
| `readiness` (new) | manual on a project | The readiness checklist as an artifact with three next actions | reads only | never | nothing | $0.50 | Agent Readiness |

For school work and personal projects the same library applies wherever the project has a folder: `pre-pr-review` works on any git folder, `morning-brief` reads whatever resources the project lists. A deadline digest is a two-line automation the owner would create through A2 rather than something to ship.

### 3.4 A run, start to finish

1. **Start.** The scheduler finds it due. Checks, in order: enabled and not paused; daily budget left; under the concurrent cap; no run for this (automation, project). A check that stops it writes one row saying why.
2. **Place.** The project's worktree (created and set up if needed, E9), the project's other repos as added directories, the automation's memory folder.
3. **Session.** Resume the session this automation already has for this project, or start one. Flags: permission mode from the file, `--max-budget-usd`, `--json-schema` for the outcome, `--agents` for the library agents, the cockpit MCP server.
4. **Verify.** If the file has `verify:`, the app runs it. A failure goes back to the same session once ("this failed, fix it"); a second failure ends the run as failed with the output attached.
5. **Publish.** If the file has `publish:`, the app scans the outgoing diff for secrets, asks if `checkin: before_push`, then pushes and opens or updates the PR. A run whose verify failed publishes only as a draft.
6. **Record.** Outcome, summary, links, cost, turns, duration on the run row; the report saved under the automation's folder; a brag entry credited as delegated (already done, `crates/insight/src/brag/service.rs:292`).

### 3.5 Where runs show

- **On the board.** A run that belongs to a project is a session of that project. The card does not move for a run that succeeds; it shows a quiet line "pr-feedback · 2 threads resolved · 14:02". The card moves to "Needs you" only when a run asks something, ends `needs_you` or `blocked`, or fails. That is Factory's "Waiting on you is an overlay, not a status" (F:/workstreams/tasks).
- **In the project.** Dashboard → Activity already lists comments, reviews and checks (`projectActivity`). Automation runs join the same list as rows: what triggered it, the outcome line, cost, "Open session". A failed check or a comment row gets "Fix this", which runs the matching automation on that event.
- **Session title.** "Review feedback on #41", not "workflow: pr-feedback" (github-flow P2).
- **Workflows page.** One row per automation: switch, name, what starts it, mode word (Reads only / Edits / Publishes), next run, the week's line "12 runs · 11 ok · $0.84". Opened: the prompt, recent runs, events that did not start a run and why. A paused automation says why and has Resume.
- **Coming back.** The morning brief and the catch-up report (`crates/ops/src/catchup`, CLI only today) are the "since you were away" surface: what ran, what it changed, what it cost, what waits.

### 3.6 Asking for a decision

Today a run that calls `request_decision` blocks inside `claude -p` (`crates/agents/src/mcp/server.rs:92-109`) while the run's `timeout` keeps counting over the whole process (`workflows/runner.rs:51`, `workflows/service.rs:331`), and the automation's single lock stays held. Away for an hour with a 45-minute timeout means the run is killed with the work unpublished, and every other PR waits behind it. For "start it and leave" this is the first thing to fix.

Proposed: **park instead of block.** When a headless run asks a decision, the MCP tool records it and returns "parked; end your turn now". The run ends with status `waiting` and no process. Answering the inbox item starts `claude -p --resume <session>` with the answer as the prompt, as a continuation of the same run row. No timer runs while parked, no RAM is held, and the lock is released for other projects. Parked runs older than `park_for` (default 3 days) close as "not answered".

The decision card shows what Factory's approval prompts show: what will happen, on what, as whom. For `before_push`: the diff stat, the commit messages, the comments it will post, and buttons Publish / Publish as draft / Don't publish, with a note field (`inboxAnswer` already carries `note`).

### 3.7 Safety defaults

| Kind of automation | Mode | Tools removed | Publishing | Default check-in |
|---|---|---|---|---|
| Looks and reports (review, triage, briefs, readiness) | `plan` | - | none | never |
| Changes code on a branch you own (`pr-feedback`, `ci-fix`) | `acceptEdits` plus an allow list for the repo's test commands | `git push`, `gh pr create`, `gh pr merge` | by the app, after verify | before publishing |
| Starts new work (`issue-pickup`, bumps, code health) | `plan` until the plan is approved, then as above | same | draft PR by the app | plan, then before publishing |
| Any | never `bypassPermissions` from the library; never merges; never force-pushes; never touches `.github/workflows` (Factory's fix rule, F:/automations/code-review-commands) | | | |

A file that names no mode runs read-only (B2). `auto` stays available for the owner to choose by hand.

### 3.8 Cost

- Per run: `max_cost` in the file → `--max-budget-usd`. Library defaults in 3.3.
- Per day: `[automations] daily_budget` (suggested $5). At the cap, agent runs stop starting and one notice says so; shell automations continue.
- Per trigger: `max_runs_per_hour`.
- Plan limits: when the 5-hour window is above 80% (once parity row 51 exposes it), hold agent runs so they never eat what the owner needs for his own sessions. This is Factory's "a mission pauses when a limit is hit" applied in the other direction.
- Health: three failures in a row pause the automation (A7).
- Model: `light | standard | heavy` (C2); read-only automations default to `light`.
- Seen: cost on every run row, the week's total per automation, the day's total in the morning brief.

Dollar amounts are placeholders to tune after a week of real runs; on a subscription login the figure `claude` reports is an estimate of API-equivalent cost, not a charge.

## 4. Build order

"Reuse" names what already exists and is extended. "New" is new code.

### P0: makes unattended runs safe to switch on

| # | What | Reuse | New | Size |
|---|---|---|---|---|
| 1 | Park instead of block (3.6) | `request_decision` (`crates/agents/src/mcp/server.rs`), inbox, `CliAgentRunner` | `RunStatus::Waiting`; resume path in `WorkflowService`; `COCKPIT_ORIGIN=workflow` already tells the MCP server it is headless (`runner.rs:29`) | M |
| 2 | Lock per (automation, project); cap of two concurrent agent runs (D12) | `workflow_state.running_run_id`, scheduler `due` | a `workflow_locks` table or a key change; migration in `crates/ops/migrations` | S |
| 3 | Cost: store it, cap it (E1, E2) | `runner.rs` JSON parsing; `workflow_runs` | columns `cost_usd`, `turns`, `duration_ms`; `max_cost` key; `daily_budget` in `config.rs`; `--max-budget-usd` | S–M |
| 4 | Health: consecutive failures pause, one notice (A7) | `workflow_state`, inbox notice kind | `consecutive_failures`, `paused_reason`; Resume command | S |
| 5 | Read-only by default (B2); mode words in the UI (B1) | `PermissionMode` (`workflows/types.rs:20`) | default change + library files state their mode; three strings | S |
| 6 | Library with switches (A1) | `workflows/*.yaml`, `enabled`, `WorkflowsView.tsx`, `workflowsValidate` | bundle the files; `workflow_enable(name, on)`; prerequisite check | M |
| 7 | Trigger lists and new kinds (A4) | `Trigger::Github`, poller | `Vec<GithubEventKind>`; `pr_opened`, `issue_assigned`, `label_added` in `github/service.rs` | S–M |
| 8 | Outcome schema and `verify:` (B3) | `Step`, `execute` (`workflows/service.rs:318`) | `--json-schema`; `verify` key; one retry through `--resume`; outcome on the run row | M |
| 9 | Worktree setup command (E9) | `WorkspaceService` create | `setup` per linked repo; failure shown on the project | S |
| 10 | `pre-pr-review` (D1, D2) and switch on `pr-feedback`, `ci-fix` (D3, D4) | the two YAML files; `/code-review` skill; artifacts | one YAML; `reviewer` and `validator` agent files (C1) | M |

Order matters: 1–5 before 6. Switching the library on before parking, locks, cost and health exist would let it fail in the ways described in 3.6.

### P1: makes it good

| # | What | Reuse | New | Size |
|---|---|---|---|---|
| 11 | One session per (automation, project), resumed (A9, D5) | `--resume`, `record_session` (`workflows/service.rs:384`) | mapping table | M |
| 12 | Publish step by the app, with secret scan (B4, B9) | `gh` through `exec.rs`; `checkin` | `publish` key; `--disallowedTools`; pattern scan; draft on failed verify | M |
| 13 | Memory and reports folder (A10); stats line (A11); `effort` (A15); model tiers (C2) | cockpit home paths; `workflow_runs` | folder convention, `--add-dir`, preamble lines; `[models]` in config | S each |
| 14 | Runs in project Activity; card line; "Fix this"; next-run time (3.5, A3) | `projectActivity`, `workflowRun(name, workItemId)` | join runs into activity; UI rows | M |
| 15 | Create in plain words (A2, A16) | `Workflow::parse`, decisions | two MCP tools; "New automation" box | M |
| 16 | `issue-triage`, `issue-pickup`, `review-brief`, `dependency-bumps`, richer `morning-brief` | everything above; `workItemStart`; `/explain` | YAML files; diff mode for `/explain` (D7) | S each |
| 17 | Second-agent validation as a step and as "Check this" on a session (C6) | `--json-schema`, agents files | `validate` key; a session menu item | M |
| 18 | Plan with / build with (B6); plan saved as artifact (B7) | plan card (parity row 29), `set_model` | two menu settings; one artifact write | S |
| 19 | Session friction and intent in the weekly digest (E8) | `insight::process`, brag digest | three fields in the summary prompt and table | S–M |
| 20 | Readiness checklist (E7) | skills, artifacts | one skill, one manual automation | M |
| 21 | Transcript search (E3) | transcript tail, `search` | FTS5 table and indexer | M |
| 22 | Multi-repo for automation runs (C8); "In review" card state (C5); event-not-run log and hourly cap (A5) | `projectPlace`, board model, scheduler | small additions | S each |

### P2: later

Chained triggers (A14); "Improve…" session for an automation (A12); `code-health` and monthly `/security-review` automations (D11, D9); PR description block (D6); hand-off to a fresh session (E4); fork tree indent (E5); worktree sweep rules (E10); rule preview on "Always allow" (B8); the conductor / orchestrator session (C4).

### Against the existing plans

- Nothing here replaces a row of `docs/audit/parity.md`. Items B1, B5, B6, E1 (5-hour window) and E6 depend on its rows 27–29, 51 and 60.
- github-flow P1-7 (enable switch), P1-8 (one run per PR, done per `app/WIRING.md:146`), P1-9 (several event kinds) are items 6, 2 and 7 above.
- `docs/spec.md` §4's `checkin` stays; parking (item 1) is how it should be carried out for headless runs, and is the `defer` idea of §3.2.

## 5. Not worth porting

| Factory feature | Why not here |
|---|---|
| Webhook and Slack triggers, Slack / Teams / Google Chat / Jira / Linear delegations, incident response | Need a public endpoint and a team. The poller plus `cockpit workflow run` cover a solo developer on GitHub |
| Cloud computers, environments, OpenCompute, Remote Control, cloud session sync, the web app | The app is local by decision; "Mac on" is the accepted limit. Claude Code's own hand-off commands are already listed as not ported (parity section 6) |
| Run identity, service accounts, visibility, multiplayer sessions, ambient mode, agent profiles, org policy, managed settings, audit log, OTEL export | One user |
| A second autonomy dial over Claude Code's modes | Two vocabularies for one mechanism. Take the wording (B1) and the read-only default (B2) only |
| Factory Router, BYOK catalogue, credit multipliers | Claude Code and OpenCode already give a strong and a cheap pool; three named tiers (C2) are enough |
| Full Missions (orchestrator, workers, Mission Control) | Large, and Claude Code ships its own workflows and ultracode. Take milestone-style validation by a second agent (C6) |
| Full workstreams with an orchestrator chat | The project view already has the tabs; the orchestrator is the parked "conductor". Revisit after automations have run for a month |
| Per-automation HTML dashboard (`VISUAL.html`), "Visualization" setting | A generated page per automation is a second UI to keep tidy. One stats line and the report file do the job |
| AutoWiki and its viewer | Small repos; `/explain` artifacts and `AGENTS.md` are the documentation |
| CVE remediation pipeline, scanner listeners | No scanner, no fleet. A monthly `/security-review` and `dependency-bumps` cover it |
| Droid Control video demos, desktop drivers | Heavy toolchain (Remotion, recorders) against a light-on-RAM rule; `verify-pr` already gathers evidence |
| Custom droid editor, `GenerateDroid`, plugin marketplace UI, MCP registry UI, hooks editor | Claude Code has `/agents`, `/plugin`, `/mcp`, `/hooks`; the app shows what is loaded (parity rows 53–58) |
| Sandbox modes, permission rule language with tests | Claude Code's sandbox and permission rules are the mechanism; nothing to add above them now |
| Fork an automation, share an automation | Copy a file |
| Image generation, output styles, status line, IDE extension, `DESIGN.md` | Either already declined in parity section 6 or covered by the owner's skills |
| Readiness levels dashboard, organisation score, level-over-time chart | A checklist artifact per repo carries the value; five levels and a radar chart are for comparing many repos |

## 6. Not verified

- **Nothing was seen running.** Every Factory claim is from documentation text; no Factory account, app screen or automation run was observed. Screenshots in the docs were not viewed.
- **Not read in full:** the release notes (keyword search only; `/handoff`, `/side`, "bounded loop continuations" come from there), `/api-reference/*` (endpoint headings only), most of `/enterprise/*`, the telemetry data reference, the stream-JSON-RPC schema, both SDK pages beyond their openings.
- **Not in the docs, so unknown:** how a command's risk level (`low` / `medium` / `high`) is decided beyond the examples; how the Router picks a model; what "Memory & Evolution" writes and when; how chained automations are defined; whether a failed scheduled run is retried and how often ("retried run" is mentioned without a policy); what an automation's `VISUAL.html` looks like; pause and resume mechanics of a mission; any way to move a live session between local and cloud.
- **Factory's numbers** (Router savings, review benchmark) are its own claims; the two benchmark pages were near-empty stubs.
- **Model names and multipliers** on F:/models were not checked against anything and are not used here.
- **This app:** read from source and docs, not run. To confirm with one live run each: that `claude -p --output-format json` returns `total_cost_usd`, `num_turns`, `duration_ms` under those names; that `--json-schema` and `--max-budget-usd` behave as their help text says together with `--resume`; that a headless session can be ended by the model after the MCP tool answers "parked" and resumed later with full context; that `--disallowedTools "Bash(git push:*)"` blocks a push reliably (a script that pushes would get past it, which is why the app, not the agent, should hold the publish step). `crates/ops/src/workflows/service.rs` and `github/service.rs` were read by function list and selected ranges, not line by line; whether work-item-bound runs already appear in the project's session list was not checked. The owner's `guard.py` and `review.py` hooks were not read, so overlap with B9 and D1 is possible.

