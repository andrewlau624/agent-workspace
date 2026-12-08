//! Process environment the backends rely on, set once before anything else runs.
//! A GUI app starts with launchd's environment and outside the repo: the login shell's environment
//! (`cockpit_core::env`) becomes the process's, so `claude`, `gh`, `git`, `bun`, `cargo` and the
//! Claude sidecar script are found the way they are from the user's terminal.
use std::path::PathBuf;

const SIDECAR_BIN: &str = "COCKPIT_SIDECAR_BIN";
const CLAUDE_PATH: &str = "COCKPIT_CLAUDE_PATH";

/// Call first thing in `run()`, while the process is still single-threaded. Returns why the login
/// shell's environment could not be read, for the caller to log once the database is open.
pub fn prepare_env() -> Option<String> {
    let failure = cockpit_core::env::prepare();
    if std::env::var_os(SIDECAR_BIN).is_none() {
        if let Some(bin) = bundled("cockpit-sidecar") {
            std::env::set_var(SIDECAR_BIN, bin);
            // The compiled sidecar does not carry the Agent SDK's own Claude Code binary (~400 MB): it
            // runs the user's `claude`, which the app requires anyway.
            if std::env::var_os(CLAUDE_PATH).is_none() {
                if let Some(claude) = cockpit_core::env::find_program(&["claude"], &[]) {
                    std::env::set_var(CLAUDE_PATH, claude);
                }
            }
        }
    }
    failure
}

/// A binary the app bundle carries next to its own executable (`tauri.conf.json > bundle.externalBin`):
/// `Agent Workspace.app/Contents/MacOS/<name>`. `None` outside a bundle: a dev build runs the repo's
/// `sidecar/claude/index.ts` under bun, which the agents crate finds by itself, and `target/` holds
/// only placeholders under these names (build.rs).
pub fn bundled(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let in_bundle = dir.ends_with("Contents/MacOS");
    let bin = dir.join(name);
    (in_bundle && bin.is_file()).then_some(bin)
}
