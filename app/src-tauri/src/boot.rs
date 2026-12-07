//! Process environment the backends rely on, set once before anything else runs.
//! A GUI app starts with launchd's PATH and outside the repo, so `claude`, `gh`, `git` and `bun` and
//! the Claude sidecar script would not be found the way they are from a shell.
use std::path::PathBuf;

const SIDECAR_BIN: &str = "COCKPIT_SIDECAR_BIN";
const CLAUDE_PATH: &str = "COCKPIT_CLAUDE_PATH";

/// Call first thing in `run()`, while the process is still single-threaded.
pub fn prepare_env() {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let mut path: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    for dir in [home.join(".local/bin"), home.join(".bun/bin"), home.join(".cargo/bin"), "/opt/homebrew/bin".into(), "/usr/local/bin".into()] {
        if dir.is_dir() && !path.contains(&dir) {
            path.push(dir);
        }
    }
    if let Ok(joined) = std::env::join_paths(&path) {
        std::env::set_var("PATH", joined);
    }
    if std::env::var_os(SIDECAR_BIN).is_none() {
        if let Some(bin) = bundled("cockpit-sidecar") {
            std::env::set_var(SIDECAR_BIN, bin);
            // The compiled sidecar does not carry the Agent SDK's own Claude Code binary (~400 MB): it
            // runs the user's `claude`, which the app requires anyway.
            if std::env::var_os(CLAUDE_PATH).is_none() {
                if let Some(claude) = path.iter().map(|d| d.join("claude")).find(|p| p.is_file()) {
                    std::env::set_var(CLAUDE_PATH, claude);
                }
            }
        }
    }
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
