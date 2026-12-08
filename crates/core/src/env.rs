//! The environment every program the app starts runs with, and how those programs are found.
//!
//! A GUI app starts with launchd's environment: a short PATH and none of what the user's shell rc
//! files set up (Homebrew, rustup, nvm, pyenv, mise, ...). `prepare` captures the login shell's
//! environment once, at boot, and makes it this process's environment, so the Claude sidecar,
//! terminals, `claude -p` runs and OpenCode all inherit the same PATH the user's terminal has.
//! `find_program` is the one lookup over that PATH.
use anyhow::{bail, Context, Result};
use std::ffi::OsString;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

/// How long the login shell may take to print its environment (rc files can be slow).
pub const CAPTURE_TIMEOUT: Duration = Duration::from_secs(10);
/// Printed before `env -0` so whatever the rc files print to stdout is skipped.
const MARK: &str = "__COCKPIT_LOGIN_ENV__";
/// Shell bookkeeping that describes the capturing shell, not the user's environment.
const SHELL_STATE: &[&str] = &["PWD", "OLDPWD", "SHLVL", "_"];

static CAPTURED: OnceLock<std::result::Result<Vec<(String, String)>, String>> = OnceLock::new();

/// The documented fallback when the login shell cannot be read: the usual install locations,
/// added to PATH when they exist.
pub fn fallback_dirs() -> Vec<PathBuf> {
    let home = dirs::home_dir().unwrap_or_default();
    vec![home.join(".local/bin"), home.join(".bun/bin"), home.join(".cargo/bin"), "/opt/homebrew/opt/rustup/bin".into(), "/opt/homebrew/bin".into(), "/usr/local/bin".into()]
}

/// Captures the login shell's environment once (later calls return the cached result) and applies
/// it to this process: PATH becomes the login PATH followed by any entry only this process had;
/// other variables are set when this process does not have them. When the capture fails, PATH gets
/// `fallback_dirs` instead and the failure is returned for the caller to log once the database is
/// open. Call while the process is still single-threaded (`std::env::set_var`).
pub fn prepare() -> Option<String> {
    let captured = CAPTURED.get_or_init(|| capture_login_env(CAPTURE_TIMEOUT).map_err(|e| format!("{e:#}")));
    let current: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    match captured {
        Ok(vars) => {
            let login_path = vars.iter().find(|(k, _)| k == "PATH").map(|(_, v)| std::env::split_paths(v).collect()).unwrap_or_default();
            set_path(merge_paths(login_path, current));
            for (key, value) in vars.iter().filter(|(k, _)| k != "PATH" && !SHELL_STATE.contains(&k.as_str())) {
                if std::env::var_os(key).is_none() {
                    std::env::set_var(key, value);
                }
            }
            None
        }
        Err(e) => {
            set_path(merge_paths(current, fallback_dirs().into_iter().filter(|d| d.is_dir()).collect()));
            Some(format!("could not read your login shell's environment ({e}); programs are looked up on PATH plus {:?}", fallback_dirs()))
        }
    }
}

fn set_path(path: Vec<PathBuf>) {
    match std::env::join_paths(&path) {
        Ok(joined) => std::env::set_var("PATH", joined),
        Err(e) => eprintln!("cockpit: PATH left unchanged: {e}"),
    }
}

/// `first`, then the entries of `then` it does not already have.
fn merge_paths(first: Vec<PathBuf>, then: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for dir in first.into_iter().chain(then) {
        if !out.contains(&dir) {
            out.push(dir);
        }
    }
    out
}

/// Runs `$SHELL -lic` to print its environment, killed after `timeout`.
pub fn capture_login_env(timeout: Duration) -> Result<Vec<(String, String)>> {
    let shell = std::env::var_os("SHELL").context("$SHELL is not set")?;
    capture_with(&shell, timeout)
}

fn capture_with(shell: &std::ffi::OsStr, timeout: Duration) -> Result<Vec<(String, String)>> {
    let mut child = Command::new(shell)
        .args(["-lic", &format!("printf '%s\\0' {MARK}; env -0")])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("start {}", shell.to_string_lossy()))?;
    let mut out = child.stdout.take().context("piped stdout")?;
    let (tx, rx) = std::sync::mpsc::channel();
    // Read on a thread: something an rc file starts in the background can hold the pipe open.
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let read = out.read_to_end(&mut buf).map(|_| buf);
        // The receiver is gone only after a timeout, when nobody wants the output.
        drop(tx.send(read));
    });
    let read = match rx.recv_timeout(timeout) {
        Ok(read) => read.context("read the shell's output")?,
        Err(_) => {
            child.kill().context("stop the login shell after its timeout")?;
            child.wait().context("reap the login shell")?;
            bail!("{} -lic did not finish within {}s", shell.to_string_lossy(), timeout.as_secs());
        }
    };
    let status = child.wait().context("wait for the login shell")?;
    anyhow::ensure!(status.success(), "{} -lic exited with {status}", shell.to_string_lossy());
    parse_env0(&read)
}

/// The variables in `env -0` output, after the marker the capture prints first.
fn parse_env0(output: &[u8]) -> Result<Vec<(String, String)>> {
    let text = String::from_utf8_lossy(output);
    let marked = format!("{MARK}\0");
    let (_, env) = text.split_once(&marked).context("the shell printed no environment")?;
    let vars: Vec<(String, String)> = env.split('\0').filter_map(|entry| entry.split_once('=')).map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
    anyhow::ensure!(vars.iter().any(|(k, _)| k == "PATH"), "the login shell's environment has no PATH");
    Ok(vars)
}

/// The first of `names` found on PATH or, after it, in `extra_dirs`.
pub fn find_program(names: &[&str], extra_dirs: &[PathBuf]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    find_in(names, std::env::split_paths(&path).chain(extra_dirs.iter().cloned()).collect())
}

fn find_in(names: &[&str], dirs: Vec<PathBuf>) -> Option<PathBuf> {
    names.iter().flat_map(|n| dirs.iter().map(move |d| d.join(n))).find(|p| p.is_file())
}

pub const COCKPIT_BIN_ENV: &str = "COCKPIT_BIN";

/// The `cockpit` CLI that agents run as their MCP server and that makes worktrees. One rule:
/// `$COCKPIT_BIN`, else this process when it is the CLI, else a `cockpit` next to this executable
/// (the app bundle's copy), else `cockpit` on PATH. An error names what was tried.
pub fn cockpit_bin() -> Result<PathBuf> {
    resolve_cockpit(std::env::var_os(COCKPIT_BIN_ENV), std::env::current_exe().ok())
}

fn resolve_cockpit(explicit: Option<OsString>, exe: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(explicit) = explicit {
        return Ok(PathBuf::from(explicit));
    }
    if let Some(exe) = exe.as_ref().filter(|p| p.file_stem().is_some_and(|s| s == "cockpit")) {
        return Ok(exe.clone());
    }
    let beside = exe.as_ref().and_then(|p| Some(p.parent()?.join("cockpit"))).filter(|p| p.is_file());
    beside.or_else(|| find_program(&["cockpit"], &[])).with_context(|| {
        format!("no `cockpit` binary found (not ${COCKPIT_BIN_ENV}, not next to {}, not on PATH); agents get no cockpit tools until it is installed or ${COCKPIT_BIN_ENV} is set", exe.map(|p| p.display().to_string()).unwrap_or_else(|| "this executable".into()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env0_output_is_read_after_the_marker() {
        let out = format!("motd from .zshrc\n{MARK}\0PATH=/a:/b\0MULTI=line1\nline2\0EQ=a=b\0");
        let vars = parse_env0(out.as_bytes()).unwrap();
        assert_eq!(vars, [("PATH".into(), "/a:/b".into()), ("MULTI".into(), "line1\nline2".into()), ("EQ".into(), "a=b".into())]);
        assert!(parse_env0(b"no marker").is_err());
        assert!(parse_env0(format!("{MARK}\0HOME=/x\0").as_bytes()).is_err(), "an environment without PATH is a failed capture");
    }

    #[test]
    fn a_real_shell_is_captured_and_a_hung_one_times_out() {
        let vars = capture_with(std::ffi::OsStr::new("/bin/sh"), Duration::from_secs(10)).unwrap();
        assert!(vars.iter().any(|(k, _)| k == "PATH"));
        let dir = tempfile::tempdir().unwrap();
        let hang = dir.path().join("hang");
        std::fs::write(&hang, "#!/bin/sh\nsleep 30\n").unwrap();
        std::fs::set_permissions(&hang, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let started = std::time::Instant::now();
        let err = capture_with(hang.as_os_str(), Duration::from_millis(300)).unwrap_err();
        assert!(err.to_string().contains("did not finish"), "{err:#}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn login_path_comes_first_and_keeps_entries_only_the_app_had() {
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(merge_paths(vec![p("/opt/homebrew/opt/rustup/bin"), p("/usr/bin")], vec![p("/usr/bin"), p("/app/only")]), [p("/opt/homebrew/opt/rustup/bin"), p("/usr/bin"), p("/app/only")]);
    }

    #[test]
    fn programs_are_found_in_order_of_names_then_dirs() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(b.path().join("opencode2"), "").unwrap();
        std::fs::write(a.path().join("opencode2"), "").unwrap();
        std::fs::create_dir(b.path().join("opencode")).unwrap();
        assert_eq!(find_in(&["opencode", "opencode2"], vec![a.path().into(), b.path().into()]), Some(a.path().join("opencode2")), "a directory is not a program");
        assert_eq!(find_in(&["missing"], vec![a.path().into()]), None);
    }

    #[test]
    fn cockpit_resolves_by_one_rule_and_names_what_it_tried() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(resolve_cockpit(Some("/x/cockpit".into()), None).unwrap(), PathBuf::from("/x/cockpit"));
        assert_eq!(resolve_cockpit(None, Some(dir.path().join("cockpit"))).unwrap(), dir.path().join("cockpit"), "this process is the CLI");
        let app = dir.path().join("Agent Workspace");
        std::fs::write(dir.path().join("cockpit"), "").unwrap();
        assert_eq!(resolve_cockpit(None, Some(app.clone())).unwrap(), dir.path().join("cockpit"), "the copy next to the app");
        std::fs::remove_file(dir.path().join("cockpit")).unwrap();
        if find_program(&["cockpit"], &[]).is_none() {
            let err = resolve_cockpit(None, Some(app)).unwrap_err().to_string();
            assert!(err.contains("COCKPIT_BIN") && err.contains("Agent Workspace"), "{err}");
        }
    }
}
