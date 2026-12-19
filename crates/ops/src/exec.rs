//! Running child processes: captured output, optional stdin-free timeout, clear errors.
use anyhow::{bail, Context, Result};
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct Output {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

impl Output {
    pub fn success(&self) -> bool {
        self.code == Some(0) && !self.timed_out
    }
}

#[cfg(test)]
thread_local! {
    /// How many processes this thread started: what a test counts to show a read costs no `git` run.
    static SPAWNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many processes this thread has started (tests only).
#[cfg(test)]
pub(crate) fn spawned() -> usize {
    SPAWNED.with(|n| n.get())
}

/// Runs to completion, capturing both streams. Kills the child once `timeout` passes.
pub fn run(cmd: &mut Command, timeout: Option<Duration>) -> Result<Output> {
    run_with_input(cmd, None, timeout)
}

/// Like `run`, with `input` written to the child's stdin and then closed.
pub fn run_with_input(cmd: &mut Command, input: Option<&str>, timeout: Option<Duration>) -> Result<Output> {
    let program = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("cannot start `{program}`"))?;
    #[cfg(test)]
    SPAWNED.with(|n| n.set(n.get() + 1));
    if let (Some(mut stdin), Some(text)) = (child.stdin.take(), input.map(str::to_owned)) {
        // On its own thread: a child that fills its output pipe before reading stdin must not deadlock us.
        std::thread::spawn(move || {
            use std::io::Write;
            let _ = stdin.write_all(text.as_bytes());
        });
    }
    let mut out = child.stdout.take().expect("piped stdout");
    let mut err = child.stderr.take().expect("piped stderr");
    let read_out = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out.read_to_end(&mut buf);
        buf
    });
    let read_err = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = err.read_to_end(&mut buf);
        buf
    });
    let started = Instant::now();
    let mut timed_out = false;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if timeout.is_some_and(|t| started.elapsed() >= t) {
            timed_out = true;
            let _ = child.kill();
            break child.wait()?;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let text = |h: std::thread::JoinHandle<Vec<u8>>| String::from_utf8_lossy(&h.join().unwrap_or_default()).into_owned();
    Ok(Output { code: status.code(), stdout: text(read_out), stderr: text(read_err), timed_out })
}

/// Runs and returns trimmed stdout; any non-zero exit is an error carrying stderr.
pub fn run_ok(cmd: &mut Command) -> Result<String> {
    let shown = format!("{cmd:?}");
    let out = run(cmd, None)?;
    if !out.success() {
        bail!("{shown} failed (exit {:?}): {}", out.code, out.stderr.trim());
    }
    Ok(out.stdout.trim().to_owned())
}

/// The last `max` characters, cut on a char boundary.
pub fn tail(text: &str, max: usize) -> String {
    let skip = text.chars().count().saturating_sub(max);
    text.chars().skip(skip).collect()
}

/// Removes a scratch folder after use. A folder that cannot be removed is left behind, and said so in `errors`.
pub fn remove_scratch(db: &cockpit_core::Db, dir: &std::path::Path) {
    if let Err(e) = std::fs::remove_dir_all(dir) {
        if e.kind() != std::io::ErrorKind::NotFound {
            db.log_error("scratch.remove", &format!("{}: {e}", dir.display()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_output_and_times_out() {
        let out = run(Command::new("sh").args(["-c", "echo hi; echo no >&2; exit 3"]), None).unwrap();
        assert_eq!((out.code, out.stdout.trim(), out.stderr.trim()), (Some(3), "hi", "no"));
        let out = run(Command::new("sh").args(["-c", "sleep 5"]), Some(Duration::from_millis(100))).unwrap();
        assert!(out.timed_out && !out.success());
        let echoed = run_with_input(&mut Command::new("cat"), Some("- starts like a flag"), None).unwrap();
        assert_eq!(echoed.stdout, "- starts like a flag");
        assert!(run_ok(Command::new("sh").args(["-c", "exit 1"])).is_err());
        assert_eq!(tail("héllo", 3), "llo");
    }

    #[test]
    fn a_scratch_folder_that_cannot_be_removed_is_reported_and_a_missing_one_is_not() {
        let (dir, db) = crate::test_db();
        remove_scratch(&db, &dir.path().join("gone"));
        let not_a_folder = dir.path().join("file");
        std::fs::write(&not_a_folder, "x").unwrap();
        remove_scratch(&db, &not_a_folder);
        let logged: Vec<String> = db.conn().unwrap().prepare("SELECT message FROM errors WHERE origin = 'scratch.remove'").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        assert_eq!(logged.len(), 1, "{logged:?}");
        assert!(logged[0].contains("file"));
    }
}
