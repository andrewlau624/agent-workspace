# Agent Cockpit — architecture and build contract

The spec is `docs/spec.md`. This file says how the code is laid out and what each part owns.
Primary harness is Claude Code. OpenCode is secondary (cheap/simple tasks, scheduled workflows).

## Layout

```
crates/core      shared: Db + migrations, enums (types.rs), SessionService, InboxService, HookEvent, paths
crates/learn     /learn: capture, distill, route, apply (small at once, big on request), undo, prune
crates/insight   skill telemetry + brag sheet
crates/agents    AgentAdapter trait, Claude Code + OpenCode adapters, transcripts, MCP server
crates/ops       workspaces/worktrees, terminals (PTY), GitHub polling, scheduler, workflows, notifications
crates/cli       `cockpit` binary: `cockpit hook` + each crate's flattened subcommands (do not edit main.rs)
app/             Tauri v2 app: app/src-tauri (Rust, thin commands) + app/src (React + TS UI)
sidecar/claude   Node/Bun sidecar hosting @anthropic-ai/claude-agent-sdk, JSON-RPC over stdio
skills/          SKILL.md files this project ships (learn, explain, ...), installed by symlink
```

Feature crates depend on `cockpit-core` only, never on each other. They share data through the
one SQLite database (`~/.cockpit/cockpit.db`, `$COCKPIT_HOME` overrides the directory). A crate never writes
another crate's tables, and new code does not read them with SQL either: it calls the owning crate's service
(through `cockpit_core` or the app, which depends on every crate). Existing cross-crate reads (e.g. learn
reading telemetry, the app reading core's `artifacts` table) are debt, not a pattern to copy.

## Rules

- Entrypoints (CLI subcommands, Tauri commands, hook handlers) are thin: parse → call a `*Service` → print/shape.
  Known exception on main: `session_start` (`app/src-tauri/src/agents.rs`) resolves the session's folder and
  project brief itself before calling `cockpit_agents::profiles::start`.
- Business logic in `service.rs` (`XService`), persistence in `store.rs`, types in `types.rs`, one folder per module.
- Enums, not magic strings. Use `cockpit_core::text_enum!` for anything stored in SQLite or sent to the UI.
- Typed structs at every boundary (serde). Fail loudly on unexpected state (`anyhow::bail!`/`ensure!`), except
  inside `on_hook`, where errors are returned and the CLI logs them to the `errors` table (a hook must never
  break the user's session, and must return in well under a second: no network or model calls inline — queue work).
- Each crate owns its tables: add `crates/<crate>/migrations/NNN_name.sql`, list it in that crate's `MIGRATIONS`.
  Never edit another crate's files or `crates/core` (ask the lead if core needs a change). Timestamps are
  `cockpit_core::now()` (RFC3339 UTC text). Ids are `cockpit_core::new_id()`.
- Each crate exposes: `MIGRATIONS`, `init(&Db)`, `on_hook(&Db, &HookEvent) -> Result<Option<String>>`, `cli::{Cmd, run}`.
  `cli::Cmd` variants become top-level `cockpit <name>` subcommands; keep the variant names already stubbed and add nested subcommands.
- Anything that needs a model call (classify, distill, summarize) goes through one small wrapper per crate that
  shells out to `claude -p --model <cheap model> --output-format json` (the user's subscription login; no API key),
  behind a trait so tests use a fake. Never call a model from inside a hook; hooks enqueue, a `... process` command drains.
- Tests live next to the code (`#[cfg(test)]`), use `tempfile` + `Db::open(tmp)`, and never touch `~/.cockpit`,
  `~/.claude` or the network. Run `cargo test -p <your crate>`; other crates may be mid-edit by other people, so if
  `cargo build -p cockpit` fails in a crate that is not yours, wait and retry, do not fix it.
- Nothing leaves the Mac except GitHub API calls through the user's `gh` auth and model calls through `claude`/`opencode`.
- Light on RAM: no always-on helper processes beyond the app; no vector DB, no Docker.
- Reuse before building: where a reputable tool exists, shell out to it or port its idea and say so in a comment
  with the repo URL (MIT/Apache code may be ported with attribution; AGPL or unlicensed code: ideas only).

## Existing things on this machine to integrate with, not duplicate

- `~/.claude/agentmaxx/hooks/lessons.py` already captures corrections into one-line lessons
  (`~/.local/share/agentmaxx/lessons/{global,repo-<key>}.md`; CLI `add|list|vote|check|rm`) and injects them at
  SessionStart. /learn treats it as the store for short behavioural rules: route there through its CLI.
- `~/.claude/settings.json` already sends Claude Code OpenTelemetry to a local gateway on :17322. Do not change
  the OTel env. Telemetry here comes from hooks and transcripts instead.
- Claude Code auto memory is already disabled. `scripts/install.sh` links `~/.claude/skills/learn` to this repo's
  `skills/learn` (an existing one is moved to `~/.cockpit/backup`).
- Do not edit `~/.claude/settings.json`, `~/.claude/CLAUDE.md` or anything under `~/.claude` yourself. Provide an
  installer (`cockpit ... install --dry-run` style or a documented snippet); the lead applies it.
