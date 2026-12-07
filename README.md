# Agent Workspace

A macOS app for running and supervising Claude Code sessions: projects that hold sessions, notes and pull
requests, one inbox for every question or permission an agent is waiting on, and automations that run on a
schedule. Everything stays on your Mac, in `~/.cockpit`.

## Download

Get the `.dmg` from the [latest release](https://github.com/andrewlau624/agent-workspace/releases/latest):
`_aarch64` for Apple Silicon, `_x64` for Intel. Open it and drag Agent Workspace to Applications.

**First launch.** The app is not signed with an Apple Developer ID, so macOS blocks the first open of a
download. Either right-click the app in Applications and choose Open (then Open again in the dialog), or run:

```sh
xattr -dr com.apple.quarantine "/Applications/Agent Workspace.app"
```

After that it opens normally, and it updates itself: it checks for a new release on launch and every six
hours, and Settings › About offers "Install and restart" when there is one.

## Requirements

- macOS on Apple Silicon or Intel.
- [Claude Code](https://docs.claude.com/en/docs/claude-code) installed (`claude` on your PATH, e.g.
  `~/.local/bin/claude`) and logged in. The app runs your `claude` for every session, so a recent version
  (2.1.326 or newer) is needed.
- Optional: the GitHub CLI (`gh`, logged in) for pull requests and issues; `git` for worktrees.

The downloaded app does **not** need bun or Node: its Claude sidecar is compiled into a single executable
inside the bundle. Building from source does need them (below).

## Hooks and the `cockpit` CLI

Learnings, activity and sessions started in a terminal reach the app through Claude Code hooks that call the
`cockpit` CLI. To set them up, clone this repo and run:

```sh
scripts/install.sh      # builds cockpit into ~/.local/bin, registers the hooks, skills and MCP server
scripts/uninstall.sh    # undoes it
```

It needs Rust (`cargo`) and bun. Once installed, the app keeps `~/.local/bin/cockpit` at its own version on
every launch; it never creates it if you have not installed it.

## Building from source

```sh
(cd sidecar/claude && bun install)
cd app && bun install
bun tauri dev           # development
bun tauri build         # → target/release/bundle/{macos,dmg}
```

`bun tauri build` also builds the bundled `cockpit` and the compiled sidecar (`app/scripts/build-binaries.sh`).
Signing the updater bundle needs `TAURI_SIGNING_PRIVATE_KEY` (the release key); without it, build with
`--config '{"bundle":{"createUpdaterArtifacts":false}}'`.

Checks: `cargo test --workspace`, `cd app && bun run build` (token check, types, bundle), `bun run ui-check`
(screenshots every screen in the browser preview and reports layout defects).

## Releases and versions

The version lives in `Cargo.toml` (`[workspace.package]`), shared by every crate, the app and `cockpit --version`.

```sh
scripts/version.sh minor        # or patch, major, X.Y.Z
git push origin main vX.Y.Z
```

`version.sh` bumps the version in Cargo and both `package.json` files, adds a CHANGELOG.md section from the
commits since the last tag, commits "Release vX.Y.Z" and creates the tag locally. Pushing the tag runs
`.github/workflows/release.yml`, which builds both architectures, signs the update bundles and publishes the
GitHub Release with `latest.json`; installed apps pick it up within six hours.
