//! The always-on memory guard (docs/audit/memory.md): what the app and every process it is
//! responsible for use right now, and the cap on how many agent sessions keep a process.
//!
//! Numbers are the kernel's `phys_footprint` (what Activity Monitor shows as "Memory"), read with
//! `proc_pid_rusage`: one syscall per process, no subprocess, well under a millisecond in all.
use crate::agents::Agents;
use crate::commands::{shape, CmdResult};
use cockpit_core::Db;
use rusqlite::OptionalExtension;
use serde::Serialize;
use tauri::State;

/// `kv` key of the cap on live agent sessions.
const MAX_LIVE_KEY: &str = "agents.max_live";
/// Each live session is a `claude` process plus the user's stdio MCP servers (measured: 345 MB).
pub const DEFAULT_MAX_LIVE: u32 = 4;
const MAX_LIVE_CEILING: u32 = 64;

/// Megabytes by owner. `total` is their sum: everything that goes away when the app quits.
#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct MemoryUsage {
    pub app_mb: f64,
    /// WebKit's helper processes for this app's window (WebContent, GPU, Networking).
    pub webview_mb: f64,
    pub sidecar_mb: f64,
    /// Everything the sidecar started: `claude` processes and the MCP servers they run.
    pub agents_mb: f64,
    pub agent_processes: u32,
    /// Shells and what runs in them.
    pub terminals_mb: f64,
    pub total_mb: f64,
    /// Sessions that have a Claude Code process right now; `None` while no sidecar runs.
    pub live_sessions: Option<u32>,
    pub max_live: u32,
}

/// One process, as the kernel reports it.
#[derive(Debug, Clone)]
pub struct Proc {
    pub pid: i32,
    pub ppid: i32,
    /// The process macOS holds responsible for it (the app, for its WebKit helpers).
    pub responsible: i32,
    pub name: String,
    pub footprint: u64,
}

/// Sorts processes into the app, its WebKit helpers, the sidecar, what the sidecar started, and the rest
/// of the app's descendants (terminals). `app_responsible` is who macOS holds responsible for the app
/// itself: the app when it was opened normally, the terminal when it was started from a shell
/// (`tauri dev`), in which case WebKit helpers are recognised by name among that terminal's processes.
pub fn attribute(procs: &[Proc], app: i32, app_responsible: i32) -> MemoryUsage {
    use std::collections::{HashMap, HashSet};
    const MB: f64 = 1024.0 * 1024.0;
    let mut children: HashMap<i32, Vec<&Proc>> = HashMap::new();
    for p in procs {
        children.entry(p.ppid).or_default().push(p);
    }
    let descendants = |root: i32| {
        let (mut found, mut stack) = (Vec::new(), vec![root]);
        let mut seen = HashSet::from([root]);
        while let Some(pid) = stack.pop() {
            for child in children.get(&pid).into_iter().flatten() {
                if seen.insert(child.pid) {
                    found.push(*child);
                    stack.push(child.pid);
                }
            }
        }
        found
    };
    let mut usage = MemoryUsage::default();
    let mut mine: HashSet<i32> = HashSet::from([app]);
    let sidecars: Vec<i32> = children.get(&app).into_iter().flatten().filter(|p| matches!(p.name.as_str(), "bun" | "node" | "cockpit-sidecar")).map(|p| p.pid).collect();
    let mut by_sidecar: HashSet<i32> = HashSet::new();
    for sidecar in &sidecars {
        by_sidecar.extend(descendants(*sidecar).iter().map(|p| p.pid));
    }
    for p in descendants(app) {
        mine.insert(p.pid);
        let mb = p.footprint as f64 / MB;
        if sidecars.contains(&p.pid) {
            usage.sidecar_mb += mb;
        } else if by_sidecar.contains(&p.pid) {
            usage.agents_mb += mb;
            usage.agent_processes += 1;
        } else {
            usage.terminals_mb += mb;
        }
    }
    for p in procs {
        if p.pid == app {
            usage.app_mb = p.footprint as f64 / MB;
        } else if !mine.contains(&p.pid) && (p.responsible == app || (app_responsible != app && p.responsible == app_responsible && p.name.starts_with("com.apple.WebKit."))) {
            usage.webview_mb += p.footprint as f64 / MB;
        }
    }
    usage.total_mb = usage.app_mb + usage.webview_mb + usage.sidecar_mb + usage.agents_mb + usage.terminals_mb;
    usage
}

#[cfg(target_os = "macos")]
mod sys {
    use super::Proc;

    extern "C" {
        /// libquarantine/libsystem: the pid macOS attributes this process to (its "responsible" process).
        fn responsibility_get_pid_responsible_for_pid(pid: libc::pid_t) -> libc::pid_t;
    }

    pub fn responsible(pid: i32) -> i32 {
        // SAFETY: takes a pid by value and returns a pid or a negative error.
        unsafe { responsibility_get_pid_responsible_for_pid(pid) }
    }

    /// Every process of this user the kernel lets us read (others are skipped: they cannot be ours).
    pub fn processes() -> Vec<Proc> {
        // SAFETY: each call writes at most the given number of bytes into a buffer of that size.
        unsafe {
            let count = libc::proc_listallpids(std::ptr::null_mut(), 0);
            if count <= 0 {
                return Vec::new();
            }
            let mut pids = vec![0 as libc::pid_t; count as usize + 64];
            let filled = libc::proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int);
            pids.truncate(filled.max(0) as usize);
            let mut out = Vec::with_capacity(pids.len());
            for pid in pids {
                let mut info: libc::proc_bsdinfo = std::mem::zeroed();
                let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
                if pid <= 0 || libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&mut info as *mut libc::proc_bsdinfo).cast(), size) != size {
                    continue;
                }
                let mut usage: libc::rusage_info_v2 = std::mem::zeroed();
                if libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, (&mut usage as *mut libc::rusage_info_v2).cast()) != 0 {
                    continue;
                }
                let raw = if info.pbi_name[0] != 0 { &info.pbi_name[..] } else { &info.pbi_comm[..] };
                let name: Vec<u8> = raw.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
                out.push(Proc { pid, ppid: info.pbi_ppid as i32, responsible: responsible(pid), name: String::from_utf8_lossy(&name).into_owned(), footprint: usage.ri_phys_footprint });
            }
            out
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod sys {
    pub fn responsible(pid: i32) -> i32 {
        pid
    }
    pub fn processes() -> Vec<super::Proc> {
        Vec::new()
    }
}

fn stored_max_live(db: &Db) -> anyhow::Result<u32> {
    let raw: Option<String> = db.conn()?.query_row("SELECT v FROM kv WHERE k = ?1", [MAX_LIVE_KEY], |r| r.get(0)).optional()?;
    Ok(raw.and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_MAX_LIVE))
}

/// Applies the stored cap before the first session starts. Called once from `lib.rs` setup.
pub fn init(app: &tauri::App, db: &Db) -> anyhow::Result<()> {
    use tauri::Manager;
    let agents = app.state::<Agents>().inner().clone();
    let max_live = stored_max_live(db)?;
    tauri::async_runtime::block_on(async move { agents.set_max_live(max_live).await })
}

/// What the app, its WebKit helpers, the sidecar, the agent processes and the terminals use right now.
#[tauri::command]
pub async fn memory_usage(db: State<'_, Db>, agents: State<'_, Agents>) -> CmdResult<MemoryUsage> {
    let app = std::process::id() as i32;
    let mut usage = attribute(&sys::processes(), app, sys::responsible(app));
    usage.live_sessions = agents.live_count().await;
    usage.max_live = shape(stored_max_live(&db))?;
    Ok(usage)
}

/// Sets the cap on sessions that keep a Claude Code process (0 = no cap) and applies it at once:
/// idle sessions over it are hibernated, longest idle first, and resume in place on their next message.
#[tauri::command]
pub async fn agent_limit_set(db: State<'_, Db>, agents: State<'_, Agents>, max_live: u32) -> CmdResult<u32> {
    if max_live > MAX_LIVE_CEILING {
        return Err(format!("at most {MAX_LIVE_CEILING} live sessions"));
    }
    let stored = db.conn().and_then(|c| {
        c.execute("INSERT INTO kv (k, v) VALUES (?1, ?2) ON CONFLICT(k) DO UPDATE SET v = excluded.v", rusqlite::params![MAX_LIVE_KEY, max_live.to_string()])?;
        Ok(())
    });
    shape(stored)?;
    shape(agents.set_max_live(max_live).await)?;
    Ok(max_live)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: i32, ppid: i32, responsible: i32, name: &str, mb: u64) -> Proc {
        Proc { pid, ppid, responsible, name: name.into(), footprint: mb * 1024 * 1024 }
    }

    #[test]
    fn processes_are_attributed_to_their_owner() {
        let procs = [
            p(100, 1, 100, "cockpit-app", 30),
            p(201, 1, 100, "com.apple.WebKit.WebContent", 90),
            p(202, 1, 100, "com.apple.WebKit.GPU", 20),
            p(300, 100, 100, "bun", 35),
            p(301, 300, 100, "claude", 140),
            p(302, 301, 100, "node", 50),
            p(303, 300, 100, "claude", 140),
            p(400, 100, 100, "zsh", 5),
            p(401, 400, 100, "yes", 1),
            // Not ours: another app and its helper, and an unrelated bun.
            p(900, 1, 900, "Safari", 500),
            p(901, 1, 900, "com.apple.WebKit.WebContent", 700),
            p(950, 1, 950, "bun", 60),
        ];
        let u = attribute(&procs, 100, 100);
        assert_eq!((u.app_mb, u.webview_mb, u.sidecar_mb, u.agents_mb, u.agent_processes, u.terminals_mb), (30.0, 110.0, 35.0, 330.0, 3, 6.0));
        assert_eq!(u.total_mb, 511.0);
    }

    #[test]
    fn started_from_a_shell_the_webkit_helpers_are_found_by_name() {
        // `tauri dev`: the terminal (pid 7) is responsible for the app and everything it starts.
        let procs = [p(7, 1, 7, "Terminal", 80), p(100, 50, 7, "cockpit-app", 30), p(201, 1, 7, "com.apple.WebKit.WebContent", 90), p(60, 7, 7, "zsh", 4)];
        let u = attribute(&procs, 100, 7);
        assert_eq!((u.app_mb, u.webview_mb, u.total_mb), (30.0, 90.0, 120.0));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn this_process_is_listed_with_a_footprint() {
        let me = std::process::id() as i32;
        let procs = sys::processes();
        let mine = procs.iter().find(|p| p.pid == me).expect("the test process is in the list");
        assert!(mine.footprint > 1024 * 1024, "footprint {}", mine.footprint);
        assert!(attribute(&procs, me, sys::responsible(me)).app_mb > 1.0);
    }
}
