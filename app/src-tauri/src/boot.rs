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

/// A Mac app started from the Dock gets a soft limit of 256 open files. Every database connection holds three (the
/// database, its WAL and its shared memory) and every child process its pipes, so a busy moment ran out and SQLite
/// failed with "unable to open database file". Raises the soft limit to the hard one (capped at what macOS allows a
/// process, `OPEN_MAX`-style 10240). Returns the limit now in force, or why it could not be raised.
pub fn raise_open_files() -> Result<u64, String> {
    const WANTED: libc::rlim_t = 10_240;
    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: getrlimit/setrlimit only read and write the struct passed in.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
        return Err(format!("getrlimit: {}", std::io::Error::last_os_error()));
    }
    let target = WANTED.min(limit.rlim_max);
    if limit.rlim_cur >= target {
        return Ok(limit.rlim_cur);
    }
    let raised = libc::rlimit { rlim_cur: target, rlim_max: limit.rlim_max };
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raised) } != 0 {
        return Err(format!("setrlimit to {target}: {}", std::io::Error::last_os_error()));
    }
    Ok(target)
}

#[cfg(test)]
mod open_files_tests {
    #[test]
    fn the_open_file_limit_is_raised_past_the_docks_256() {
        let limit = super::raise_open_files().unwrap();
        assert!(limit > 256, "{limit}");
    }
}
