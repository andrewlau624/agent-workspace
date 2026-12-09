use super::store::TerminalCommandStore;
use super::types::{Attached, CommandSource, CommandSuggestion, OpenTerminal, RepoCommands, TerminalEvent, TerminalInfo};
use crate::exec;
use anyhow::{anyhow, Context, Result};
use cockpit_core::Db;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use portable_pty::{native_pty_system, Child, ChildKiller, CommandBuilder, MasterPty, PtySize};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// Output is collected for this long before it is sent, so a burst becomes a few large messages.
pub const BATCH_WINDOW: Duration = Duration::from_millis(8);
/// Unsent bytes held per terminal. When full, the reader stops reading and the PTY applies backpressure.
pub const MAX_PENDING_BYTES: usize = 1 << 20;
pub const SCROLLBACK_LINES: usize = 5_000;
const SCROLLBACK_BYTES: usize = 4 << 20;
/// Batches a subscriber may fall behind before the terminal waits for it.
const SUBSCRIBER_QUEUE: usize = 64;

/// The last `SCROLLBACK_LINES` lines of raw output, replayed when a view re-attaches.
#[derive(Default)]
pub(crate) struct Scrollback {
    bytes: VecDeque<u8>,
    lines: usize,
}

impl Scrollback {
    pub(crate) fn push(&mut self, chunk: &[u8]) {
        self.lines += chunk.iter().filter(|b| **b == b'\n').count();
        self.bytes.extend(chunk);
        // Trim whole lines from the front; the byte cap also bounds output that never breaks a line.
        while self.lines > SCROLLBACK_LINES || self.bytes.len() > SCROLLBACK_BYTES {
            match self.bytes.pop_front() {
                Some(b'\n') => self.lines -= 1,
                Some(_) => {}
                None => break,
            }
        }
    }

    pub(crate) fn snapshot(&self) -> Vec<u8> {
        self.bytes.iter().copied().collect()
    }
}

#[derive(Default)]
struct State {
    pending: Vec<u8>,
    scrollback: Scrollback,
    /// Numbered so a dropped one can be found again after sending outside the lock.
    subscribers: Vec<(u64, SyncSender<TerminalEvent>)>,
    next_subscriber: u64,
    /// The PTY reached end of file (the process is gone).
    eof: bool,
    closed: bool,
    /// Set once the process was reaped.
    exit: Option<Option<u32>>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// Signalled when `pending` gained bytes or the PTY hit EOF.
    wake: Condvar,
    /// Signalled when `pending` was drained or the terminal closed.
    space: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

struct Terminal {
    info: Mutex<TerminalInfo>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    shared: Arc<Shared>,
}

/// Owns every open terminal. `Send + Sync`: keep one in the app's state.
#[derive(Default)]
pub struct TerminalService {
    terminals: Mutex<HashMap<String, Arc<Terminal>>>,
}

fn read_loop(mut reader: Box<dyn Read + Send>, shared: Arc<Shared>) {
    let mut buf = [0u8; 16 * 1024];
    loop {
        // macOS reports the child's exit as EIO on the master; both it and 0 mean "done".
        let n = reader.read(&mut buf).unwrap_or(0);
        let mut state = shared.lock();
        if n == 0 {
            state.eof = true;
            shared.wake.notify_all();
            return;
        }
        while state.pending.len() >= MAX_PENDING_BYTES && !state.closed {
            state = shared.space.wait(state).unwrap_or_else(|p| p.into_inner());
        }
        if state.closed {
            state.eof = true;
            shared.wake.notify_all();
            return;
        }
        state.pending.extend_from_slice(&buf[..n]);
        shared.wake.notify_all();
    }
}

fn flush_loop(mut child: Box<dyn Child + Send + Sync>, shared: Arc<Shared>) {
    loop {
        {
            let mut state = shared.lock();
            while state.pending.is_empty() && !state.eof {
                state = shared.wake.wait(state).unwrap_or_else(|p| p.into_inner());
            }
            if state.pending.is_empty() {
                break;
            }
        }
        std::thread::sleep(BATCH_WINDOW);
        let (chunk, subscribers) = {
            let mut state = shared.lock();
            let chunk = std::mem::take(&mut state.pending);
            state.scrollback.push(&chunk);
            shared.space.notify_all();
            (chunk, state.subscribers.clone())
        };
        // Sent outside the lock: a slow view blocks here, `pending` fills, and the reader stops.
        let gone: Vec<u64> = subscribers.iter().filter(|(_, s)| s.send(TerminalEvent::Output { bytes: chunk.clone() }).is_err()).map(|(id, _)| *id).collect();
        if !gone.is_empty() {
            shared.lock().subscribers.retain(|(id, _)| !gone.contains(id));
        }
    }
    let code = child.wait().ok().map(|status| status.exit_code());
    let subscribers = {
        let mut state = shared.lock();
        state.exit = Some(code);
        std::mem::take(&mut state.subscribers)
    };
    for (_, s) in subscribers {
        let _ = s.send(TerminalEvent::Exit { code });
    }
}

impl TerminalService {
    pub fn new() -> Self {
        Self::default()
    }

    fn get(&self, id: &str) -> Result<Arc<Terminal>> {
        self.terminals.lock().unwrap_or_else(|p| p.into_inner()).get(id).cloned().ok_or_else(|| anyhow!("no terminal {id}"))
    }

    /// Starts a process on a new PTY and returns the terminal's id.
    pub fn open(&self, req: OpenTerminal) -> Result<String> {
        anyhow::ensure!(req.cwd.is_dir(), "terminal cwd {} is not a directory", req.cwd.display());
        let pair = native_pty_system().openpty(PtySize { rows: req.rows, cols: req.cols, pixel_width: 0, pixel_height: 0 }).context("open pty")?;
        let mut cmd = match &req.cmd {
            Some(argv) => {
                let (program, args) = argv.split_first().context("terminal cmd is empty")?;
                let mut cmd = CommandBuilder::new(program);
                cmd.args(args);
                cmd
            }
            None => CommandBuilder::new_default_prog(),
        };
        cmd.cwd(&req.cwd);
        cmd.env("TERM", "xterm-256color");
        for (k, v) in &req.env {
            cmd.env(k, v);
        }
        let child = pair.slave.spawn_command(cmd).with_context(|| format!("start {:?} in {}", req.cmd, req.cwd.display()))?;
        // Close our copy of the slave so the master sees EOF when the process exits.
        drop(pair.slave);
        let reader = pair.master.try_clone_reader().context("pty reader")?;
        let writer = pair.master.take_writer().context("pty writer")?;
        let killer = child.clone_killer();
        let shared = Arc::new(Shared::default());
        let id = cockpit_core::new_id();
        let info = TerminalInfo { id: id.clone(), cwd: req.cwd.to_string_lossy().into_owned(), cmd: req.cmd.clone(), cols: req.cols, rows: req.rows, running: true, command: None };
        let terminal = Arc::new(Terminal { info: Mutex::new(info), master: Mutex::new(pair.master), writer: Mutex::new(writer), killer: Mutex::new(killer), shared: shared.clone() });
        let for_reader = shared.clone();
        std::thread::Builder::new().name(format!("pty-read-{id}")).spawn(move || read_loop(reader, for_reader))?;
        std::thread::Builder::new().name(format!("pty-flush-{id}")).spawn(move || flush_loop(child, shared))?;
        self.terminals.lock().unwrap_or_else(|p| p.into_inner()).insert(id.clone(), terminal);
        Ok(id)
    }

    /// Opens a terminal and types `command` into it, as the user would: its output stays in that terminal, and the shell
    /// stays for the next command (and the up arrow brings this one back).
    pub fn run(&self, req: OpenTerminal, command: &str) -> Result<String> {
        let command = command.trim();
        anyhow::ensure!(!command.is_empty(), "no command to run");
        let id = self.open(req)?;
        self.get(&id)?.info.lock().unwrap_or_else(|p| p.into_inner()).command = Some(command.to_owned());
        self.write(&id, format!("{command}\r").as_bytes())?;
        Ok(id)
    }

    /// Sends input (keystrokes, pasted text) to the process.
    pub fn write(&self, id: &str, data: &[u8]) -> Result<()> {
        let terminal = self.get(id)?;
        let mut writer = terminal.writer.lock().unwrap_or_else(|p| p.into_inner());
        writer.write_all(data).and_then(|_| writer.flush()).with_context(|| format!("write to terminal {id}"))
    }

    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> Result<()> {
        let terminal = self.get(id)?;
        terminal.master.lock().unwrap_or_else(|p| p.into_inner()).resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }).with_context(|| format!("resize terminal {id}"))?;
        let mut info = terminal.info.lock().unwrap_or_else(|p| p.into_inner());
        (info.cols, info.rows) = (cols, rows);
        Ok(())
    }

    /// Subscribes to output. Returns the scrollback so far plus a channel of what follows;
    /// nothing is lost or repeated between the two. A terminal that already exited yields its
    /// scrollback and a single `Exit` event.
    pub fn attach(&self, id: &str) -> Result<Attached> {
        let terminal = self.get(id)?;
        let (tx, rx) = sync_channel(SUBSCRIBER_QUEUE);
        let mut state = terminal.shared.lock();
        let scrollback = state.scrollback.snapshot();
        match state.exit {
            Some(code) => {
                let _ = tx.send(TerminalEvent::Exit { code });
            }
            None => {
                let id = state.next_subscriber;
                state.next_subscriber += 1;
                state.subscribers.push((id, tx));
            }
        }
        Ok(Attached { scrollback, events: rx })
    }

    pub fn list(&self) -> Vec<TerminalInfo> {
        let terminals = self.terminals.lock().unwrap_or_else(|p| p.into_inner());
        let mut out: Vec<TerminalInfo> = terminals
            .values()
            .map(|t| {
                let mut info = t.info.lock().unwrap_or_else(|p| p.into_inner()).clone();
                info.running = t.shared.lock().exit.is_none();
                info
            })
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Kills the process and forgets the terminal. Subscribers receive `Exit`.
    pub fn close(&self, id: &str) -> Result<()> {
        let terminal = self.terminals.lock().unwrap_or_else(|p| p.into_inner()).remove(id).ok_or_else(|| anyhow!("no terminal {id}"))?;
        // Already-exited processes make kill fail; that is fine.
        let _ = terminal.killer.lock().unwrap_or_else(|p| p.into_inner()).kill();
        let mut state = terminal.shared.lock();
        state.closed = true;
        terminal.shared.space.notify_all();
        Ok(())
    }
}

/// How long `make` may take to list its targets.
const MAKE_LIST_TIMEOUT: Duration = Duration::from_secs(5);

/// The commands "Run…" offers in a place: the one last run in its repo, and the ones the folder declares.
pub struct TerminalCommandService<'a> {
    db: &'a Db,
}

/// The part of `package.json` that names commands.
#[derive(Deserialize)]
struct PackageJson {
    #[serde(default)]
    scripts: BTreeMap<String, String>,
    /// `bun@1.2.0`: the tool that runs its scripts (npm when absent).
    #[serde(rename = "packageManager")]
    package_manager: Option<String>,
}

impl<'a> TerminalCommandService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// What to offer in `folder`, a place of `repo`. A `package.json` that does not parse or a `make` that fails is an
    /// `errors` row, and the rest is still offered: "Run…" takes any command typed.
    pub fn commands(&self, repo: &str, folder: &Path) -> Result<RepoCommands> {
        anyhow::ensure!(folder.is_dir(), "{} is not a folder", folder.display());
        let mut suggestions = vec![];
        match package_scripts(folder) {
            Ok(found) => suggestions.extend(found),
            Err(e) => self.db.log_error("terminals", &format!("{e:#}")),
        }
        match make_targets(folder) {
            Ok(found) => suggestions.extend(found),
            Err(e) => self.db.log_error("terminals", &format!("{e:#}")),
        }
        Ok(RepoCommands { repo: repo.to_owned(), remembered: TerminalCommandStore { db: self.db }.get(repo)?, suggestions })
    }

    /// Remembers `command` as the one to offer next time in `repo`.
    pub fn remember(&self, repo: &str, command: &str) -> Result<()> {
        let command = command.trim();
        anyhow::ensure!(!command.is_empty(), "no command to remember");
        TerminalCommandStore { db: self.db }.set(repo, command)
    }
}

/// `<tool> run <name>` for each script of the folder's `package.json`, by name; none when it has no `package.json`.
fn package_scripts(folder: &Path) -> Result<Vec<CommandSuggestion>> {
    let file = folder.join("package.json");
    if !file.is_file() {
        return Ok(vec![]);
    }
    let text = std::fs::read_to_string(&file).with_context(|| format!("read {}", file.display()))?;
    let package: PackageJson = serde_json::from_str(&text).with_context(|| format!("parse {}", file.display()))?;
    let tool = package.package_manager.as_deref().map(|pm| pm.split('@').next().unwrap_or(pm).to_owned()).filter(|t| !t.is_empty()).unwrap_or_else(|| "npm".to_owned());
    Ok(package.scripts.into_keys().map(|name| CommandSuggestion { command: format!("{tool} run {name}"), source: CommandSource::PackageScript }).collect())
}

/// `make <target>` for each target of the folder's makefile, as `make -pRrq` prints its database; none when `make`
/// finds no makefile there. Special (`.PHONY`), pattern and variable-assignment rules, and file names with a path, are
/// not targets one runs.
fn make_targets(folder: &Path) -> Result<Vec<CommandSuggestion>> {
    // The names GNU make looks for, in its order: without one, `make` has no targets here.
    if !["GNUmakefile", "makefile", "Makefile"].iter().any(|name| folder.join(name).is_file()) {
        return Ok(vec![]);
    }
    let make = cockpit_core::env::find_program(&["make"], &[]).context("`make` was not found on PATH")?;
    // `-q`: question mode, nothing is built; it exits 1 when the default goal is out of date, so the status says nothing.
    let out = exec::run(Command::new(make).arg("-C").arg(folder).args(["-pRrq", ":"]), Some(MAKE_LIST_TIMEOUT))?;
    Ok(parse_make_database(&out.stdout).into_iter().map(|t| CommandSuggestion { command: format!("make {t}"), source: CommandSource::MakeTarget }).collect())
}

/// The targets in the `# Files` section of `make -p`'s database, by name, once each.
fn parse_make_database(db: &str) -> Vec<String> {
    let mut targets = std::collections::BTreeSet::new();
    let mut in_files = false;
    let mut not_a_target = false;
    for line in db.lines() {
        if line == "# Files" {
            in_files = true;
            continue;
        }
        if line.starts_with("# files hash-table stats") {
            in_files = false;
        }
        if !in_files {
            continue;
        }
        if line == "# Not a target:" {
            not_a_target = true;
            continue;
        }
        let skip = std::mem::take(&mut not_a_target);
        if skip || line.starts_with(['#', '\t', '.', ' ']) || line.is_empty() {
            continue;
        }
        let Some((name, rest)) = line.split_once(':') else { continue };
        // `name := value` is a variable; `a/b:` a file; `%.o:` a pattern.
        if name.is_empty() || rest.starts_with('=') || name.contains(['/', '%', '$', '=', ' ']) {
            continue;
        }
        targets.insert(name.to_owned());
    }
    targets.into_iter().collect()
}

impl Drop for TerminalService {
    fn drop(&mut self) {
        let ids: Vec<String> = self.terminals.lock().unwrap_or_else(|p| p.into_inner()).keys().cloned().collect();
        for id in ids {
            let _ = self.close(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const WAIT: Duration = Duration::from_secs(20);

    /// Scrollback plus everything up to `Exit` (or until `until` shows up in the output).
    fn collect(attached: Attached, until: Option<&str>) -> (String, Option<Option<u32>>) {
        let mut bytes = attached.scrollback;
        let deadline = Instant::now() + WAIT;
        loop {
            if until.is_some_and(|needle| String::from_utf8_lossy(&bytes).contains(needle)) {
                return (String::from_utf8_lossy(&bytes).into_owned(), None);
            }
            match attached.events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(TerminalEvent::Output { bytes: more }) => bytes.extend(more),
                Ok(TerminalEvent::Exit { code }) => return (String::from_utf8_lossy(&bytes).into_owned(), Some(code)),
                Err(e) => panic!("terminal produced no event in time ({e}); got {:?}", String::from_utf8_lossy(&bytes)),
            }
        }
    }

    #[test]
    fn runs_a_command_and_reports_exit() {
        let dir = tempfile::tempdir().unwrap();
        let svc = TerminalService::new();
        let id = svc.open(OpenTerminal::command(dir.path(), &["sh", "-c", "pwd; echo done; exit 3"])).unwrap();
        let (out, exit) = collect(svc.attach(&id).unwrap(), None);
        assert!(out.contains("done") && out.contains(dir.path().file_name().unwrap().to_str().unwrap()), "{out:?}");
        assert_eq!(exit, Some(Some(3)));
        // Re-attaching after the end replays the scrollback and the exit.
        let (again, exit) = collect(svc.attach(&id).unwrap(), None);
        assert!(again.contains("done"));
        assert_eq!(exit, Some(Some(3)));
        assert!(!svc.list()[0].running);
        assert!(svc.open(OpenTerminal::shell(dir.path().join("missing"))).is_err());
    }

    #[test]
    fn writes_resizes_reattaches_and_closes() {
        let dir = tempfile::tempdir().unwrap();
        let svc = TerminalService::new();
        let id = svc.open(OpenTerminal::command(dir.path(), &["sh"])).unwrap();
        svc.resize(&id, 100, 40).unwrap();
        svc.write(&id, b"stty size; echo first-$((1+1))\n").unwrap();
        let (out, _) = collect(svc.attach(&id).unwrap(), Some("first-2"));
        assert!(out.contains("40 100"), "{out:?}");
        // The first view is gone (receiver dropped); a new one gets the history, then live output.
        svc.write(&id, b"echo second-$((2+2))\n").unwrap();
        let (out, _) = collect(svc.attach(&id).unwrap(), Some("second-4"));
        assert!(out.contains("first-2") && out.contains("second-4"));
        assert_eq!(svc.list().len(), 1);
        let attached = svc.attach(&id).unwrap();
        svc.close(&id).unwrap();
        assert!(collect(attached, None).1.is_some(), "close ends the stream with Exit");
        assert!(svc.write(&id, b"x").is_err() && svc.list().is_empty());
    }

    #[test]
    fn run_types_the_command_into_the_shell_and_keeps_it() {
        let dir = tempfile::tempdir().unwrap();
        let svc = TerminalService::new();
        let id = svc.run(OpenTerminal::command(dir.path(), &["sh"]), "  echo ran-$((1+2))  ").unwrap();
        let (out, _) = collect(svc.attach(&id).unwrap(), Some("ran-3"));
        assert!(out.contains("ran-3"), "{out:?}");
        assert_eq!(svc.list()[0].command.as_deref(), Some("echo ran-$((1+2))"));
        // The shell is still there for the next command.
        svc.write(&id, b"echo again-$((2+2))\n").unwrap();
        assert!(collect(svc.attach(&id).unwrap(), Some("again-4")).0.contains("again-4"));
        assert!(svc.run(OpenTerminal::command(dir.path(), &["sh"]), " ").is_err());
        assert_eq!(svc.list().len(), 1, "a blank command opens nothing");
    }

    #[test]
    fn run_remembers_one_command_per_repo_and_offers_the_folders_own() {
        let (dir, db) = crate::test_db();
        let svc = TerminalCommandService::new(&db);
        let (server, site) = (dir.path().join("server"), dir.path().join("site"));
        std::fs::create_dir_all(&server).unwrap();
        std::fs::create_dir_all(&site).unwrap();
        std::fs::write(server.join("Makefile"), "VAR := 1\n.PHONY: test-impacted lint\ntest-impacted:\n\techo t\nlint: test-impacted\n\techo l\n%.o: %.c\n\tcc $<\nbuild/out:\n\ttouch $@\n").unwrap();
        std::fs::write(site.join("package.json"), r#"{"name": "site", "packageManager": "bun@1.2.0", "scripts": {"test": "bun test", "dev": "next dev"}}"#).unwrap();
        let offered = |repo: &str, folder: &Path| svc.commands(repo, folder).unwrap();

        let first = offered("o/server", &server);
        assert_eq!(first.remembered, None);
        assert_eq!(first.suggestions.iter().map(|s| (s.command.as_str(), s.source)).collect::<Vec<_>>(), [("make lint", CommandSource::MakeTarget), ("make test-impacted", CommandSource::MakeTarget)]);
        assert_eq!(offered("o/site", &site).suggestions.iter().map(|s| (s.command.as_str(), s.source)).collect::<Vec<_>>(), [("bun run dev", CommandSource::PackageScript), ("bun run test", CommandSource::PackageScript)]);

        // Each repo keeps its own command; every worktree of the repo is offered it; the last one wins.
        svc.remember("o/server", " make lint ").unwrap();
        svc.remember("o/server", "make test-impacted").unwrap();
        svc.remember("o/site", "bun test").unwrap();
        let other_worktree = dir.path().join("server-fix");
        std::fs::create_dir_all(&other_worktree).unwrap();
        assert_eq!(offered("o/server", &other_worktree).remembered.as_deref(), Some("make test-impacted"));
        assert_eq!(offered("o/site", &site).remembered.as_deref(), Some("bun test"));
        assert!(svc.remember("o/site", "  ").is_err());
        assert_eq!(offered("o/site", &site).remembered.as_deref(), Some("bun test"));

        // A package.json that does not parse is an error row; the Makefile's targets are still offered. No package
        // manager named: npm runs the scripts.
        std::fs::write(server.join("package.json"), "{ not json").unwrap();
        assert_eq!(offered("o/server", &server).suggestions.len(), 2);
        let logged: i64 = db.conn().unwrap().query_row("SELECT COUNT(*) FROM errors WHERE origin = 'terminals' AND message LIKE 'parse %package.json%'", [], |r| r.get(0)).unwrap();
        assert_eq!(logged, 1);
        std::fs::write(server.join("package.json"), r#"{"scripts": {"ci": "x"}}"#).unwrap();
        assert_eq!(offered("o/server", &server).suggestions[0].command, "npm run ci");
        assert!(svc.commands("o/server", &dir.path().join("gone")).is_err());
    }

    #[test]
    fn slow_reader_loses_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let svc = TerminalService::new();
        // ~3 MB, far more than the pending buffer plus the subscriber queue can hold.
        let id = svc.open(OpenTerminal::command(dir.path(), &["sh", "-c", "yes 0123456789abcdef | head -c 3000000; echo; echo THE-END"])).unwrap();
        let attached = svc.attach(&id).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        let mut total = attached.scrollback.len();
        let mut tail = Vec::new();
        let mut batches = 0;
        loop {
            match attached.events.recv_timeout(WAIT).expect("stream stalled") {
                TerminalEvent::Output { bytes } => {
                    total += bytes.len();
                    batches += 1;
                    tail = bytes;
                }
                TerminalEvent::Exit { code } => {
                    assert_eq!(code, Some(0));
                    break;
                }
            }
        }
        assert!(total >= 3_000_000, "only {total} bytes arrived");
        assert!(String::from_utf8_lossy(&tail).contains("THE-END"));
        assert!(batches < 3_000_000 / 1024, "output should arrive in batches, got {batches}");
    }

    #[test]
    fn scrollback_keeps_the_last_lines() {
        let mut sb = Scrollback::default();
        for i in 0..SCROLLBACK_LINES + 1000 {
            sb.push(format!("line {i}\n").as_bytes());
        }
        let text = String::from_utf8(sb.snapshot()).unwrap();
        assert_eq!(text.lines().count(), SCROLLBACK_LINES);
        assert!(text.starts_with("line 1000\n") && text.ends_with(&format!("line {}\n", SCROLLBACK_LINES + 999)));
        // One endless line cannot grow the buffer without bound.
        let mut sb = Scrollback::default();
        sb.push(&vec![b'x'; SCROLLBACK_BYTES + 10]);
        assert!(sb.snapshot().len() <= SCROLLBACK_BYTES);
    }
}
