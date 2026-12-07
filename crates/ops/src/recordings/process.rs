//! Child processes of a verify run: each in its own process group, so the whole tree (a dev
//! server's workers, the agent's MCP server) dies with one signal, and always does on drop.
use anyhow::{Context, Result};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn signal(sig: &str, target: &str) -> bool {
    Command::new("kill").args([sig, "--", target]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

pub fn pid_alive(pid: u32) -> bool {
    signal("-0", &pid.to_string())
}

/// TERM to the group, then KILL to whatever is left after `grace`.
pub fn kill_group(pgid: u32, grace: Duration) {
    let group = format!("-{pgid}");
    if !signal("-TERM", &group) {
        return;
    }
    let until = Instant::now() + grace;
    while Instant::now() < until && signal("-0", &group) {
        std::thread::sleep(Duration::from_millis(50));
    }
    signal("-KILL", &group);
}

/// Kills every process whose command line contains `marker` (a path unique to one run). The
/// browser starts in a group of its own, so the group signal alone would miss it.
pub fn kill_matching(marker: &str) {
    let pkill = |sig: &str| Command::new("pkill").args([sig, "-f", marker]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    if pkill("-TERM") {
        std::thread::sleep(Duration::from_millis(400));
        pkill("-KILL");
    }
}

/// A child that leads its own process group. Dropping it kills the group.
pub struct Group {
    pub child: Child,
    pub pgid: u32,
    done: bool,
}

impl Group {
    pub fn spawn(cmd: &mut Command) -> Result<Self> {
        let program = cmd.get_program().to_string_lossy().into_owned();
        let child = cmd.process_group(0).spawn().with_context(|| format!("cannot start `{program}`"))?;
        Ok(Self { pgid: child.id(), child, done: false })
    }

    /// `Some(code)` once the leader has exited by itself.
    pub fn exited(&mut self) -> Option<Option<i32>> {
        self.child.try_wait().ok().flatten().map(|s| s.code())
    }

    pub fn kill(&mut self) {
        if !self.done {
            self.done = true;
            kill_group(self.pgid, Duration::from_millis(1500));
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropping_a_group_kills_the_grandchildren_too() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("pid");
        let group = Group::spawn(Command::new("sh").arg("-c").arg(format!("sleep 300 & echo $! > '{}'; wait", pidfile.display()))).unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        while !pidfile.exists() || std::fs::read_to_string(&pidfile).unwrap().trim().is_empty() {
            assert!(Instant::now() < until, "the child never wrote its pid");
            std::thread::sleep(Duration::from_millis(20));
        }
        let grandchild: u32 = std::fs::read_to_string(&pidfile).unwrap().trim().parse().unwrap();
        let leader = group.pgid;
        assert!(pid_alive(grandchild) && pid_alive(leader));
        drop(group);
        std::thread::sleep(Duration::from_millis(100));
        assert!(!pid_alive(grandchild) && !pid_alive(leader));
    }
}
