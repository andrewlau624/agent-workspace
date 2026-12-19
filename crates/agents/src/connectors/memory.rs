//! What local connectors cost in memory, measured from the process table: a stdio connector is one
//! process tree per session that has it (spike B0: 90 to 115 MB for an `npx` server, 9 MB for the
//! cockpit's own). Remote connectors have no local process.
use super::policy::{cost, kind_of, known, ConnectorKind};
use anyhow::{Context, Result};
use cockpit_core::Db;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::process::Command;

#[derive(Debug, Clone, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub rss_kb: u64,
    pub command: String,
}

/// The process table. Tests give a fixed one.
pub trait ProcTable: Send + Sync {
    fn list(&self) -> Result<Vec<Proc>>;
}

/// `ps -axo pid=,ppid=,rss=,command=`.
pub struct SystemProcs;

impl ProcTable for SystemProcs {
    fn list(&self) -> Result<Vec<Proc>> {
        let out = Command::new("ps").args(["-axo", "pid=,ppid=,rss=,command="]).output().context("run ps")?;
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| {
                let mut parts = line.split_whitespace();
                let (pid, ppid, rss_kb) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
                Some(Proc { pid, ppid, rss_kb, command: parts.collect::<Vec<_>>().join(" ") })
            })
            .collect())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectorMemory {
    pub name: String,
    pub kind: ConnectorKind,
    /// `None` for a remote connector.
    pub per_session_mb: Option<f64>,
    /// `per_session_mb` is the 90 MB assumption: no copy has been measured yet.
    pub estimated: bool,
    /// Copies running now, under any Claude Code process on this Mac.
    pub live_copies: u32,
    pub live_mb: f64,
}

/// What in a connector's command line tells its process apart: the package or URL it runs
/// (`@upstash/context7-mcp`, `https://mcp.example.com/mcp` without its query), else the command without its folder.
pub fn marker(target: &str) -> Option<String> {
    let target = target.trim();
    if target.is_empty() {
        return None;
    }
    let distinctive = target.split_whitespace().skip(1).filter(|arg| !arg.starts_with('-') && (arg.contains('/') || arg.contains('@'))).last();
    Some(match distinctive {
        Some(arg) => arg.split('?').next().unwrap_or(arg).trim_end_matches("@latest").to_owned(),
        // A plain command: its file name and arguments, wherever it is installed (`cockpit mcp`).
        None => {
            let (program, rest) = target.split_once(' ').unwrap_or((target, ""));
            format!("{} {rest}", program.rsplit('/').next().unwrap_or(program)).trim().to_owned()
        }
    })
}

fn mb(kb: u64) -> f64 {
    (kb as f64 / 102.4).round() / 10.0
}

/// The process trees that are copies of the connector: `(top pid, MB of the tree)`. With `under`,
/// only copies below that process (one session's CLI).
pub fn copies(procs: &[Proc], marker: &str, under: Option<u32>) -> Vec<(u32, f64)> {
    let command_of = |pid: u32| procs.iter().find(|p| p.pid == pid).map(|p| p.command.as_str()).unwrap_or_default();
    let below = |pid: u32, root: u32| {
        let (mut at, mut hops) = (pid, 0);
        while at != root && at > 1 && hops < 64 {
            at = procs.iter().find(|p| p.pid == at).map_or(0, |p| p.ppid);
            hops += 1;
        }
        at == root
    };
    let tree_kb = |root: u32| procs.iter().filter(|p| below(p.pid, root)).map(|p| p.rss_kb).sum::<u64>();
    procs
        .iter()
        // The top of each tree: its parent is not part of the same connector. `claude mcp ...` lines name a server without being one.
        .filter(|p| p.command.contains(marker) && !command_of(p.ppid).contains(marker) && !p.command.contains(" mcp add ") && !p.command.contains(" mcp get "))
        .filter(|p| under.is_none_or(|root| below(p.pid, root)))
        .map(|p| (p.pid, mb(tree_kb(p.pid))))
        .collect()
}

/// The Claude Code process hosting a session: its command line names the session id.
pub fn session_pid(procs: &[Proc], session_id: &str) -> Option<u32> {
    procs.iter().find(|p| p.command.contains(session_id) && p.command.contains("claude")).map(|p| p.pid)
}

/// How long a measurement stands before a smaller or equal one may replace it: resident size drifts by the second,
/// and every write bumps the table's change topic, which makes each open view read again.
const REMEASURE_AFTER: chrono::Duration = chrono::Duration::minutes(10);

/// Keeps a measurement of one copy. A look across every session only ever raises the figure
/// (idle copies read low); a session's own copy, measured right after it worked, replaces it.
/// Either way a figure that is not larger than the stored one waits `REMEASURE_AFTER` before it is stored.
pub fn record(db: &Db, name: &str, mb: f64, replace: bool) -> Result<()> {
    let keep = if replace { "excluded.per_session_mb" } else { "MAX(per_session_mb, excluded.per_session_mb)" };
    let stale_before = (chrono::Utc::now() - REMEASURE_AFTER).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    db.conn()?.execute(
        &format!("INSERT INTO connector_memory (name, per_session_mb, measured_at) VALUES (?1, ?2, ?3) ON CONFLICT(name) DO UPDATE SET per_session_mb = {keep}, measured_at = excluded.measured_at WHERE excluded.per_session_mb > per_session_mb OR measured_at < ?4"),
        params![name, mb, cockpit_core::now(), stale_before],
    )?;
    Ok(())
}

/// Every known connector with what a copy costs and what is running now. A connector with a
/// running copy is measured (and the figure kept); one that has never run is the 90 MB estimate.
/// `live_mb` is what the copies hold in memory now, which is less than copies x cost when some are idle.
pub fn memory(db: &Db, table: &dyn ProcTable) -> Result<Vec<ConnectorMemory>> {
    let procs = table.list()?;
    let mut out = Vec::new();
    for (name, target, transport) in known(db)? {
        let kind = kind_of(transport);
        if kind != ConnectorKind::Local {
            out.push(ConnectorMemory { name, kind, per_session_mb: None, estimated: false, live_copies: 0, live_mb: 0.0 });
            continue;
        }
        let running = marker(&target).map(|m| copies(&procs, &m, None)).unwrap_or_default();
        let live_mb = (running.iter().map(|c| c.1).sum::<f64>() * 10.0).round() / 10.0;
        // The largest copy is what one costs while it works: macOS compresses the memory of idle
        // copies (measured: 0.2 MB resident for a server whose session sat idle, 88 MB under a
        // session that just ran), so an average over every copy would understate it.
        if let Some(largest) = running.iter().map(|c| c.1).reduce(f64::max) {
            record(db, &name, largest, false)?;
        }
        let (per_session_mb, estimated) = cost(db, &name)?;
        out.push(ConnectorMemory { name, kind, per_session_mb: Some(per_session_mb), estimated, live_copies: running.len() as u32, live_mb });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(Vec<Proc>);
    impl ProcTable for Fixed {
        fn list(&self) -> Result<Vec<Proc>> {
            Ok(self.0.clone())
        }
    }
    fn p(pid: u32, ppid: u32, mb: u64, command: &str) -> Proc {
        Proc { pid, ppid, rss_kb: mb * 1024, command: command.into() }
    }

    #[test]
    fn copies_are_counted_per_session_and_the_measurement_replaces_the_estimate() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        for (name, target, transport) in [("context7", "npx -y @upstash/context7-mcp", "stdio"), ("unframer", "npx -y mcp-remote@latest https://mcp.unframer.co/mcp?id=•••&secret=•••", "stdio"), ("cockpit", "/usr/local/bin/cockpit mcp", "stdio"), ("sentry", "https://mcp.sentry.dev/mcp", "http"), ("playwright", "npx -y @playwright/mcp@latest", "stdio")] {
            db.conn().unwrap().execute("INSERT INTO connector_names (name, seen_at, target, transport) VALUES (?1, 'now', ?2, ?3)", [name, target, transport]).unwrap();
        }
        assert_eq!(marker("npx -y mcp-remote@latest https://mcp.unframer.co/mcp?id=•••&secret=•••").as_deref(), Some("https://mcp.unframer.co/mcp"));
        assert_eq!((marker("npx -y @playwright/mcp@latest").as_deref(), marker("/usr/local/bin/cockpit mcp").as_deref(), marker(" ")), (Some("@playwright/mcp"), Some("cockpit mcp"), None));
        // Two sessions, each with its own context7 (npm exec + node) and cockpit; one also has the remote bridge.
        let procs = vec![
            p(10, 1, 130, "claude --session-id aaaa-1111 --output-format stream-json"),
            p(11, 10, 40, "npm exec @upstash/context7-mcp"),
            p(12, 11, 60, "node /x/.bin/context7-mcp @upstash/context7-mcp"),
            p(13, 10, 9, "/usr/local/bin/cockpit mcp"),
            p(20, 1, 140, "claude --resume bbbb-2222"),
            p(21, 20, 45, "npm exec @upstash/context7-mcp"),
            p(22, 21, 65, "node /x/.bin/context7-mcp @upstash/context7-mcp"),
            p(23, 20, 110, "npm exec mcp-remote@latest https://mcp.unframer.co/mcp?id=abc&secret=def"),
            p(30, 1, 5, "claude mcp get @upstash/context7-mcp"),
        ];
        let all = memory(&db, &Fixed(procs.clone())).unwrap();
        let of = |name: &str| all.iter().find(|m| m.name == name).unwrap().clone();
        assert_eq!(of("context7"), ConnectorMemory { name: "context7".into(), kind: ConnectorKind::Local, per_session_mb: Some(110.0), estimated: false, live_copies: 2, live_mb: 210.0 });
        assert_eq!((of("unframer").live_copies, of("unframer").live_mb, of("cockpit").per_session_mb), (1, 110.0, Some(9.0)));
        assert_eq!(of("sentry"), ConnectorMemory { name: "sentry".into(), kind: ConnectorKind::Remote, per_session_mb: None, estimated: false, live_copies: 0, live_mb: 0.0 });
        assert_eq!((of("playwright").per_session_mb, of("playwright").estimated, of("playwright").live_copies), (Some(90.0), true, 0));
        // One session's share, and the figure outlives the processes.
        let one = session_pid(&procs, "bbbb-2222").unwrap();
        assert_eq!(copies(&procs, "@upstash/context7-mcp", Some(one)), [(21, 110.0)]);
        assert!(session_pid(&procs, "cccc").is_none());
        let later = memory(&db, &Fixed(vec![])).unwrap();
        assert_eq!(later.iter().find(|m| m.name == "context7").map(|m| (m.per_session_mb, m.estimated, m.live_copies)), Some((Some(110.0), false, 0)));
    }
}
