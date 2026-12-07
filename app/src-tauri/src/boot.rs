//! Process environment the backends rely on, set once before anything else runs.
//! A GUI app starts with launchd's PATH and outside the repo, so `claude`, `gh`, `git` and `bun` and
//! the Claude sidecar script would not be found the way they are from a shell.
use std::path::{Path, PathBuf};
use std::process::Command;

const SIDECAR_ENV: &str = "COCKPIT_SIDECAR_DIR";
/// Every file `index.ts` imports must be listed here and in `tauri.conf.json` (`bundle.resources`):
/// a bundle without one starts a sidecar that fails on its first import.
const SIDECAR_FILES: &[&str] = &["index.ts", "stream.ts", "limits.ts", "package.json", "bun.lock"];
const SDK: &str = "node_modules/@anthropic-ai/claude-agent-sdk";

/// Call first thing in `run()`, while the process is still single-threaded.
pub fn prepare_env() {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let mut path: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    for dir in [home.join(".local/bin"), home.join(".bun/bin"), home.join(".cargo/bin"), "/opt/homebrew/bin".into(), "/usr/local/bin".into()] {
        if dir.is_dir() && !path.contains(&dir) {
            path.push(dir);
        }
    }
    if let Ok(joined) = std::env::join_paths(path) {
        std::env::set_var("PATH", joined);
    }
    if std::env::var_os(SIDECAR_ENV).is_none() {
        if let Some(bundled) = bundled_sidecar() {
            match install_sidecar(&bundled, &cockpit_core::paths::home().join("sidecar").join("claude")) {
                Ok(dir) => std::env::set_var(SIDECAR_ENV, dir),
                Err(e) => eprintln!("agent-cockpit: could not install the Claude sidecar: {e:#}"),
            }
        }
    }
}

/// `Agent Cockpit.app/Contents/Resources/claude-sidecar`, when running from a bundle. A dev build is
/// not in a bundle and uses the repo's `sidecar/claude`, which the agents crate finds by itself.
/// (The resource folder is deliberately not named `sidecar/claude`: the agents crate looks for that
/// name next to the executable, and would pick the dependency-less copy `tauri dev` puts in `target/`.)
fn bundled_sidecar() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.parent()?.join("Resources").join("claude-sidecar");
    dir.join("index.ts").is_file().then_some(dir)
}

/// The bundle carries the sidecar's source only (its dependencies are ~450 MB, mostly the Claude Code
/// binary of the Agent SDK). They are installed once into `<cockpit home>/sidecar/claude`, in the
/// background; starting a session before that finishes fails with the agents crate's "run bun install" error.
fn install_sidecar(bundled: &Path, target: &Path) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(target)?;
    let mut changed = false;
    for name in SIDECAR_FILES {
        let fresh = std::fs::read(bundled.join(name))?;
        if std::fs::read(target.join(name)).ok().as_deref() != Some(&fresh[..]) {
            std::fs::write(target.join(name), fresh)?;
            changed = true;
        }
    }
    if changed || !target.join(SDK).is_dir() {
        let dir = target.to_path_buf();
        std::thread::Builder::new().name("sidecar-install".into()).spawn(move || {
            let outcome = Command::new("bun").args(["install", "--production", "--frozen-lockfile"]).current_dir(&dir).output();
            match outcome {
                Ok(out) if out.status.success() => {}
                Ok(out) => eprintln!("agent-cockpit: bun install in {} failed: {}", dir.display(), String::from_utf8_lossy(&out.stderr).trim()),
                Err(e) => eprintln!("agent-cockpit: could not run bun install in {}: {e}", dir.display()),
            }
        })?;
    }
    Ok(target.to_path_buf())
}
