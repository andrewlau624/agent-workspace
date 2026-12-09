//! Who is running a Claude Code session right now. A session someone has open in a terminal must
//! not be resumed from the app at the same time: two processes would write one transcript.
//!
//! Claude Code documents no lock or pid file for a session, so this looks at processes: an
//! interactive `claude` (not the SDK's `--output-format stream-json` child, not a `-p` one-shot)
//! that names the session (`--resume <id>`, `--session-id <id>`), or, for sessions that started
//! in a terminal, one whose working directory is the session's.
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use strum::{Display, EnumString};

cockpit_core::text_enum!(
    /// `App`: this app's sidecar hosts it. `Terminal`: a `claude` process in a terminal has it open.
    /// `None`: nobody; sending a message resumes it in place.
    OwnerKind { App, Terminal, None }
);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionOwner {
    pub owner: OwnerKind,
    /// The terminal process, when `owner` is `terminal`.
    pub pid: Option<u32>,
}

impl SessionOwner {
    pub fn of(owner: OwnerKind) -> Self {
        SessionOwner { owner, pid: None }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub command: String,
}

/// The processes of this user, and the working directory of one. A trait so tests need no real `ps`.
/// `list` fails rather than answer "no processes": an empty answer would let the app resume a session
/// a terminal still has open.
pub trait Processes {
    fn list(&self) -> Result<Vec<Process>>;
    fn cwd(&self, pid: u32) -> Option<PathBuf>;
}

pub struct SystemProcesses;

impl Processes for SystemProcesses {
    fn list(&self) -> Result<Vec<Process>> {
        let out = Command::new("ps").args(["-axo", "pid=,command="]).output().context("run ps to find who has the session open")?;
        ensure!(out.status.success(), "ps exited {}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim());
        Ok(String::from_utf8_lossy(&out.stdout).lines().filter_map(parse_ps_line).collect())
    }

    fn cwd(&self, pid: u32) -> Option<PathBuf> {
        // `-Fn` prints one field per line; the cwd is the line that starts with `n`.
        let out = Command::new("lsof").args(["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"]).output().ok()?;
        String::from_utf8_lossy(&out.stdout).lines().find_map(|l| l.strip_prefix('n')).map(PathBuf::from)
    }
}

pub fn parse_ps_line(line: &str) -> Option<Process> {
    let (pid, command) = line.trim_start().split_once(char::is_whitespace)?;
    Some(Process { pid: pid.parse().ok()?, command: command.trim().to_owned() })
}

/// An interactive Claude Code process: the program is `claude` (or node running its `cli.js`),
/// and it is neither the Agent SDK's stream-json child nor a `-p` one-shot.
pub fn is_interactive_claude(command: &str) -> bool {
    let mut args = command.split_whitespace();
    let Some(program) = args.next() else { return false };
    let name = |p: &str| Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let rest: Vec<&str> = args.collect();
    let is_claude = name(program) == "claude" || (name(program) == "node" && rest.first().is_some_and(|script| name(script) == "claude" || script.contains("claude-code/cli.js")));
    is_claude && !rest.iter().any(|a| matches!(*a, "-p" | "--print" | "stream-json" | "mcp" | "--output-format=stream-json"))
}

fn names_session(command: &str, id: &str) -> bool {
    let args: Vec<&str> = command.split_whitespace().collect();
    args.windows(2).any(|w| matches!(w[0], "--resume" | "-r" | "--session-id") && w[1] == id) || args.iter().any(|a| *a == format!("--resume={id}") || *a == format!("--session-id={id}"))
}

/// The terminal process that has `id` open, if any. `same_cwd_rank` is how many terminal sessions
/// that are not over share `cwd` and were active more recently than this one (0 = it is the latest):
/// with one `claude` in a folder and two unfinished rows for it, only the latest row is the live one.
pub fn terminal_owner(processes: &dyn Processes, id: &str, cwd: Option<&str>, started_in_terminal: bool, same_cwd_rank: usize) -> Result<Option<u32>> {
    let candidates: Vec<Process> = processes.list()?.into_iter().filter(|p| is_interactive_claude(&p.command)).collect();
    if let Some(named) = candidates.iter().find(|p| names_session(&p.command, id)) {
        return Ok(Some(named.pid));
    }
    let Some(cwd) = cwd.filter(|_| started_in_terminal) else { return Ok(None) };
    let cwd = PathBuf::from(cwd);
    let canonical = cwd.canonicalize().unwrap_or(cwd);
    let mut here: Vec<u32> = candidates.iter().filter(|p| processes.cwd(p.pid).is_some_and(|d| d.canonicalize().unwrap_or(d) == canonical)).map(|p| p.pid).collect();
    here.sort_unstable();
    Ok(here.get(same_cwd_rank).copied())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[derive(Default)]
    pub(crate) struct FakeProcesses(pub Vec<(u32, &'static str, &'static str)>);

    impl Processes for FakeProcesses {
        fn list(&self) -> Result<Vec<Process>> {
            Ok(self.0.iter().map(|(pid, command, _)| Process { pid: *pid, command: (*command).to_owned() }).collect())
        }
        fn cwd(&self, pid: u32) -> Option<PathBuf> {
            self.0.iter().find(|(p, _, _)| *p == pid).map(|(_, _, cwd)| PathBuf::from(cwd))
        }
    }

    #[test]
    fn tells_a_terminal_claude_from_sdk_children_and_one_shots() {
        assert_eq!(parse_ps_line("  812 /opt/homebrew/bin/claude --resume abc"), Some(Process { pid: 812, command: "/opt/homebrew/bin/claude --resume abc".into() }));
        assert!(parse_ps_line("PID COMMAND").is_none());
        for (command, interactive) in [
            ("claude", true),
            ("/Users/me/.local/bin/claude --resume abc", true),
            ("node /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js", true),
            ("/x/claude --output-format stream-json --input-format stream-json --verbose", false),
            ("claude -p --output-format json", false),
            ("claude mcp serve", false),
            ("/usr/bin/vim claude.md", false),
            ("bun index.ts", false),
        ] {
            assert_eq!(is_interactive_claude(command), interactive, "{command}");
        }
    }

    struct BrokenPs;
    impl Processes for BrokenPs {
        fn list(&self) -> Result<Vec<Process>> {
            anyhow::bail!("ps: not permitted")
        }
        fn cwd(&self, _: u32) -> Option<PathBuf> {
            None
        }
    }

    #[test]
    fn a_process_list_that_cannot_be_read_is_an_error_not_no_owner() {
        assert!(terminal_owner(&BrokenPs, "s", Some("/work"), true, 0).unwrap_err().to_string().contains("not permitted"));
    }

    #[test]
    fn finds_the_terminal_that_has_a_session_open() {
        let ps = FakeProcesses(vec![
            (10, "claude --output-format stream-json", "/work/app"),
            (20, "claude", "/work/app"),
            (30, "claude --resume app-1", "/elsewhere"),
            (40, "claude -p hi", "/work/api"),
        ]);
        // By name, whatever its origin; by folder only when it started in a terminal.
        assert_eq!(terminal_owner(&ps, "app-1", Some("/work/app"), false, 0).unwrap(), Some(30));
        assert_eq!(terminal_owner(&ps, "term-1", Some("/work/app"), true, 0).unwrap(), Some(20));
        assert_eq!(terminal_owner(&ps, "app-2", Some("/work/app"), false, 0).unwrap(), None, "an app session is not claimed by an unrelated claude in its folder");
        // One claude in the folder, two unfinished rows: the older row is not the one it runs.
        assert_eq!(terminal_owner(&ps, "term-old", Some("/work/app"), true, 1).unwrap(), None);
        assert_eq!(terminal_owner(&ps, "term-2", Some("/work/api"), true, 0).unwrap(), None, "a one-shot is not a terminal session");
        assert_eq!(terminal_owner(&ps, "term-3", None, true, 0).unwrap(), None);
    }
}
