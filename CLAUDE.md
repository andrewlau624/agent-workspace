# Agent Workspace (cockpit)

Read `docs/ARCHITECTURE.md` (layout, crate rules) and `app/WIRING.md` (every UI call → Tauri command → service).

## Build and test

cargo comes from rustup (`rust-toolchain.toml` pins stable + rustfmt + clippy). A shell or agent that has no
cargo on PATH (rustup installed by Homebrew, or a PATH not from a login shell) needs it first:

```bash
export PATH="$HOME/.cargo/bin:/opt/homebrew/opt/rustup/bin:$PATH"
cargo test -p cockpit-ops <filter>        # narrow, while working
cargo test --workspace                    # before committing (the app crate embeds app/dist: build it first)
cd app && bun run build                   # token check + tsc + vite
cd app && bun test src                    # unit tests (*.test.ts next to the code)
cd app && bun run ui-check --quick        # WebKit layout checks of every screen (mock backend)
cd sidecar/claude && bun run typecheck && bun test
cargo clippy --workspace --all-targets    # warnings are a baseline CI reports, not yet a gate
```

The repo is not rustfmt-formatted (long lines on purpose): do not run `cargo fmt`.

## Seams to go through

- Start sessions only through `SessionLauncher` (`crates/agents/src/launch`); nothing else spawns a session.
- Stops go through the lifecycle transition (the stop record on `sessions`: `stop_cause`, `stop_detail`, ...),
  never by writing state directly.
- News reaches the user through the attention feed (`cockpit_core::attention`): write an inbox item, an `errors`
  row or a stop record; do not add your own banner or toast for background news.
- Links (GitHub PRs/issues, Linear, web): `cockpit_core::refs::parse` (`crates/core/src/refs.rs`), and
  `app/src/lib/refs.ts` in the UI. Never parse a URL by hand.
- Tool names and capability sets (reads / edits / spawns, aliases like Task→Agent): `cockpit_core::tools`
  (`crates/core/src/tools.rs`), and `app/src/lib/tools.ts` in the UI. Never list tool names inline.
- Model cost, speed and the plan's usage: `cockpit_agents::routing` (`ModelFactsService` measured per turn from
  `UsageEvent::models`, `UsageWindowService` from rate-limit events and plan usage, `RoutingService` for the fallback
  setting). Never decide by a model's name; a child's model choice goes through `ChildService::runtime`.
- Processes the app starts (sidecar, terminals, `claude -p`, opencode) get the login shell's environment captured
  at boot (the `cockpit_core` env module); find binaries with its `find_program`, and the `cockpit` binary with its
  one resolver. A missing binary is an `errors` row, never a silent omission.

## Rules

- No heuristics or case lists: no matching on tool names, command prefixes, URL shapes or error strings to decide
  behaviour. Use a typed field, an enum, a data relationship or the shared vocabularies above.
- No cross-crate SQL: a crate reads and writes only its own tables; anything else goes through the owning service.
- Business logic in `*Service` types; Tauri commands and CLI subcommands parse, call a service, shape the result.
- Closed sets are `cockpit_core::text_enum!` enums; typed structs at every boundary (IPC, sidecar, DB rows).
  Keep `app/src/types.ts`, `app/src/api.ts` and `app/src/mock/index.ts` in sync with Rust by hand.
- Fail loudly: no `let _ =` on fallible work, no silent defaults. A fail-open path logs (`db.log_error`).
- Tests sit next to the code (`#[cfg(test)]`, `*.test.ts`) and test what the user or agent gets.
- Commit titles are prose (no conventional prefix); the body says why.
