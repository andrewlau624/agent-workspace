//! Connectors: the user's MCP servers as the Claude CLI reports them (`claude mcp list|get`), and
//! changes made by running the CLI (`claude mcp add|remove`) on an explicit call. No config file is
//! read or written here. GitHub is the `gh` CLI's login (`gh auth status`).
use super::catalog::catalog;
use super::types::*;
use anyhow::{bail, Context, Result};
use cockpit_core::Db;
use regex::Regex;
use rusqlite::OptionalExtension;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CliOutput {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

impl CliOutput {
    /// What the CLI said went wrong: stderr, else stdout.
    fn message(&self) -> String {
        let text = if self.stderr.trim().is_empty() { &self.stdout } else { &self.stderr };
        mask_secrets(text.trim())
    }
}

/// Runs a command-line tool. Tests give a fake; the app gives `SystemCli`.
pub trait CliRunner: Send + Sync {
    /// `Err` = the program could not be run at all (not installed); a failing exit is `ok: false`.
    fn run(&self, program: &str, args: &[String], cwd: Option<&Path>) -> Result<CliOutput>;
}

/// A command `SystemCli` stopped because it ran past its time limit (typed, so a caller can tell waiting too long from failing).
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{command} did not finish in {seconds}s")]
pub struct CliTimedOut {
    pub command: String,
    pub seconds: u64,
}

/// Set on every `claude` the connector service runs. `claude mcp list` ends a session like any other, so it fires the
/// user's Claude Code hooks; `cockpit hook` sees this and records nothing, instead of a chat that never was.
pub const INTERNAL_ENV: &str = "COCKPIT_CONNECTORS_INTERNAL";

/// The real `claude` and `gh` on PATH (`$COCKPIT_CLAUDE_PATH` names another `claude`), with a time limit:
/// `claude mcp list` waits on every server's health check.
pub struct SystemCli {
    pub timeout: Duration,
}

impl Default for SystemCli {
    fn default() -> Self {
        SystemCli { timeout: Duration::from_secs(90) }
    }
}

impl CliRunner for SystemCli {
    fn run(&self, program: &str, args: &[String], cwd: Option<&Path>) -> Result<CliOutput> {
        let program = match (program, std::env::var_os("COCKPIT_CLAUDE_PATH")) {
            ("claude", Some(path)) => PathBuf::from(path),
            _ => PathBuf::from(program),
        };
        let mut command = Command::new(&program);
        command.args(args).env(INTERNAL_ENV, "1").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        let mut child = command.spawn().with_context(|| format!("run {}", program.display()))?;
        let read = |pipe: Option<Box<dyn Read + Send>>| {
            std::thread::spawn(move || {
                let mut text = String::new();
                if let Some(mut pipe) = pipe {
                    let _ = pipe.read_to_string(&mut text);
                }
                text
            })
        };
        let stdout = read(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
        let stderr = read(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
        let started = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if started.elapsed() > self.timeout {
                let _ = child.kill();
                let _ = child.wait();
                return Err(CliTimedOut { command: format!("{} {}", program.display(), args.join(" ")), seconds: self.timeout.as_secs() }.into());
            }
            std::thread::sleep(Duration::from_millis(40));
        };
        Ok(CliOutput { ok: status.success(), stdout: stdout.join().unwrap_or_default(), stderr: stderr.join().unwrap_or_default() })
    }
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("regex"))
}

/// Hides what should not be shown or stored: URL query values, bearer tokens, and the values of
/// settings whose name says they are a secret.
pub fn mask_secrets(text: &str) -> String {
    static QUERY: OnceLock<Regex> = OnceLock::new();
    static BEARER: OnceLock<Regex> = OnceLock::new();
    static NAMED: OnceLock<Regex> = OnceLock::new();
    let text = re(&QUERY, r"([?&][A-Za-z0-9_.\-]+)=[^&\s]+").replace_all(text, "$1=•••");
    let text = re(&BEARER, r"(?i)(bearer\s+)\S+").replace_all(&text, "$1•••");
    re(&NAMED, r"(?i)\b([A-Z0-9_]*(?:KEY|TOKEN|SECRET|PASSWORD)[A-Z0-9_]*\s*[=:]\s*)\S+").replace_all(&text, "$1•••").into_owned()
}

/// Known limit: health is read from the words of `claude mcp list` / `get`, which the no-heuristics rule would forbid
/// if a typed source existed. None does for the user's whole list: neither command has a JSON output (Claude Code
/// 2.1.332), and the SDK's typed `McpServerStatus.status` exists only inside a running session (`live.rs` uses it there).
/// Likewise there is no typed signal for "this server cannot register an OAuth client on its own" (no dynamic client
/// registration): `McpServerStatus` carries only an `error` string, so the app does not offer "add with a client ID".
fn health_of(status: &str) -> ConnectorHealth {
    let s = status.to_lowercase();
    if s.contains("pending") {
        ConnectorHealth::Pending
    } else if s.contains("needs auth") || s.contains("authentication") {
        ConnectorHealth::NeedsAuth
    } else if s.contains("fail") || s.contains("error") {
        ConnectorHealth::Failed
    } else if s.contains("not checked") {
        ConnectorHealth::NotChecked
    } else if s.contains("disabled") {
        ConnectorHealth::Disabled
    } else if s.contains("connected") {
        ConnectorHealth::Connected
    } else {
        ConnectorHealth::Unknown
    }
}

/// Drops the leading status mark (✓ ✗ ! ⏸ -) the CLI puts before its words.
fn status_words(status: &str) -> String {
    status.trim().trim_start_matches(|c: char| !c.is_alphanumeric()).trim().to_owned()
}

fn transport_of(target: &str) -> (String, ConnectorTransport) {
    for (suffix, transport) in [(" (HTTP)", ConnectorTransport::Http), (" (SSE)", ConnectorTransport::Sse)] {
        if let Some(rest) = target.strip_suffix(suffix) {
            return (rest.to_owned(), transport);
        }
    }
    let transport = if target.starts_with("http://") || target.starts_with("https://") { ConnectorTransport::Http } else { ConnectorTransport::Stdio };
    (target.to_owned(), transport)
}

/// `claude mcp list` → one connector per `name: target - status` line. Lines of any other shape
/// (the "Checking…" banner, "No MCP servers configured") are not servers.
pub fn parse_list(stdout: &str) -> Vec<Connector> {
    static LINE: OnceLock<Regex> = OnceLock::new();
    // The status starts at the first " - <mark> " whose mark is one the CLI uses; a target may itself contain " - ".
    let line_re = re(&LINE, r"^(?P<name>[^:]+): (?P<target>.*?) - (?P<status>[✓✔✗✘!⏸⚠\-] .+)$");
    let known = catalog();
    let mut list = stdout
        .lines()
        .filter_map(|line| {
            let line = line.trim_end();
            let (name, target, status) = match line_re.captures(line) {
                Some(c) => (c["name"].to_owned(), c["target"].to_owned(), c["status"].to_owned()),
                None => {
                    let (name, rest) = line.split_once(": ")?;
                    let (target, status) = rest.rsplit_once(" - ")?;
                    (name.to_owned(), target.to_owned(), status.to_owned())
                }
            };
            if name.starts_with(' ') || name.trim().is_empty() {
                return None;
            }
            let (target, transport) = transport_of(target.trim());
            let catalog_id = known.iter().find(|e| e.kind == CatalogKind::Mcp && (e.claude_ai_name.as_deref() == Some(name.trim()) || e.id == name.to_lowercase() || e.target.as_deref().is_some_and(|t| t.starts_with("http") && target.starts_with(t)) || e.args.last().is_some_and(|pkg| pkg.contains('/') && target.contains(pkg.trim_end_matches("@latest"))))).map(|e| e.id.clone());
            Some(Connector { name: name.trim().to_owned(), target: mask_secrets(&target), transport, health: health_of(&status), status_text: status_words(&status), scope: None, scope_text: None, catalog_id, superseded_by: None })
        })
        .collect::<Vec<_>>();
    mark_superseded(&mut list, &known);
    list
}

/// Marks each server that is a catalogue entry whose claude.ai connector is listed too (by the entry's `claude_ai_name`),
/// other than that connector itself.
fn mark_superseded(list: &mut [Connector], known: &[CatalogEntry]) {
    let natives: Vec<(String, String)> = known.iter().filter_map(|e| Some((e.id.clone(), e.claude_ai_name.clone()?))).filter(|(_, native)| list.iter().any(|c| &c.name == native)).collect();
    for c in list.iter_mut() {
        c.superseded_by = natives.iter().find(|(id, native)| c.catalog_id.as_deref() == Some(id.as_str()) && &c.name != native).map(|(_, native)| native.clone());
    }
}

fn scope_of(text: &str) -> ConnectorScope {
    let s = text.to_lowercase();
    if s.starts_with("user") {
        ConnectorScope::User
    } else if s.starts_with("local") {
        ConnectorScope::Local
    } else if s.starts_with("project") {
        ConnectorScope::Project
    } else {
        ConnectorScope::Other
    }
}

/// `claude mcp get <name>` → the `Key: value` lines under the server's name.
pub fn parse_get(name: &str, stdout: &str) -> ConnectorDetail {
    let mut fields: Vec<(String, String)> = Vec::new();
    for line in stdout.lines().filter(|l| l.starts_with(' ')) {
        match line.trim().split_once(':') {
            Some((key, value)) if !key.contains(' ') || key.len() < 24 => fields.push((key.trim().to_owned(), mask_secrets(value.trim()))),
            // A continuation line (an environment variable or header under its heading) belongs to the field above.
            _ => {
                if let Some(last) = fields.last_mut() {
                    last.1 = format!("{} {}", last.1, mask_secrets(line.trim())).trim().to_owned();
                }
            }
        }
    }
    let field = |key: &str| fields.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.clone()).filter(|v| !v.is_empty());
    let status = field("Status").unwrap_or_default();
    let scope_text = field("Scope");
    ConnectorDetail {
        name: name.to_owned(),
        scope: scope_text.as_deref().map(scope_of),
        scope_text,
        health: health_of(&status),
        status_text: status_words(&status),
        transport: field("Type").and_then(|t| t.to_lowercase().parse().ok()),
        command: field("Command"),
        args: field("Args"),
        url: field("URL"),
        login_command: format!("claude mcp login {}", shell_word(name)),
        fields,
    }
}

/// `gh auth status` → the active account. Token lines are never kept.
pub fn parse_gh_status(ok: bool, text: &str) -> GithubConnector {
    static ACCOUNT: OnceLock<Regex> = OnceLock::new();
    let account_re = re(&ACCOUNT, r"Logged in to (\S+) (?:account|as) (\S+)");
    let mut github = GithubConnector { installed: true, ..Default::default() };
    let mut current: Option<(String, String)> = None;
    let mut active_seen = false;
    for line in text.lines() {
        if let Some(c) = account_re.captures(line) {
            current = Some((c[1].to_owned(), c[2].to_owned()));
            github.accounts.push(c[2].to_owned());
            // Older gh prints one account and no "Active account" line.
            if github.account.is_none() {
                (github.host, github.account) = (Some(c[1].to_owned()), Some(c[2].to_owned()));
            }
        } else if line.contains("Active account: true") {
            if let Some((host, account)) = &current {
                (github.host, github.account) = (Some(host.clone()), Some(account.clone()));
                active_seen = true;
                github.scopes.clear();
            }
        } else if let Some((_, scopes)) = line.split_once("Token scopes:") {
            let is_active = current.as_ref().map(|c| Some(&c.1) == github.account.as_ref()).unwrap_or(false);
            if is_active && (active_seen || github.accounts.len() == 1) {
                github.scopes = scopes.split(',').map(|s| s.trim().trim_matches('\'').to_owned()).filter(|s| !s.is_empty()).collect();
            }
        }
    }
    if let Some(active) = github.account.clone() {
        github.accounts.sort_by_key(|a| *a != active);
    }
    github.authenticated = ok && github.account.is_some();
    github.message = if github.authenticated {
        format!("Signed in to {} as {}", github.host.clone().unwrap_or_default(), github.account.clone().unwrap_or_default())
    } else {
        let said: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.to_lowercase().contains("token")).take(3).collect();
        if said.is_empty() { "Not signed in. Run `gh auth login` in a terminal.".to_owned() } else { said.join(" ") }
    };
    github
}

fn shell_word(word: &str) -> String {
    if !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=@".contains(c)) {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

fn shown(program: &str, args: &[String]) -> String {
    mask_secrets(&std::iter::once(program.to_owned()).chain(args.iter().map(|a| shell_word(a))).collect::<Vec<_>>().join(" "))
}

fn scope_arg(scope: ConnectorScope) -> Result<&'static str> {
    Ok(match scope {
        ConnectorScope::Local => "local",
        ConnectorScope::Project => "project",
        ConnectorScope::User => "user",
        ConnectorScope::Other => bail!("this server is not kept in a scope the Claude CLI can change (it comes from claude.ai, a plugin or managed settings)"),
    })
}

/// The arguments of `claude mcp add` for a request. The name comes before `-e`/`-H`, which take
/// several values and would otherwise swallow it.
pub fn add_args(req: &AddConnector) -> Result<Vec<String>> {
    static NAME: OnceLock<Regex> = OnceLock::new();
    let name = req.name.trim();
    anyhow::ensure!(re(&NAME, r"^[A-Za-z0-9][A-Za-z0-9_\-]{0,63}$").is_match(name), "a connector name is letters, digits, - and _ (got {name:?})");
    let target = req.target.trim();
    anyhow::ensure!(!target.is_empty(), "a connector needs a URL or a command");
    let scope = scope_arg(req.scope.unwrap_or(ConnectorScope::Project))?;
    let mut args: Vec<String> = ["mcp", "add", "--scope", scope, "--transport", &req.transport.to_string(), name].iter().map(|s| (*s).to_owned()).collect();
    match req.transport {
        ConnectorTransport::Stdio => {
            anyhow::ensure!(req.headers.is_empty(), "headers are for http and sse servers");
            for (key, value) in &req.env {
                args.extend(["-e".to_owned(), format!("{key}={value}")]);
            }
            args.push("--".to_owned());
            args.push(target.to_owned());
            args.extend(req.args.iter().cloned());
        }
        ConnectorTransport::Http | ConnectorTransport::Sse => {
            anyhow::ensure!(target.starts_with("http://") || target.starts_with("https://"), "an {} server needs an http(s) URL", req.transport);
            anyhow::ensure!(req.args.is_empty() && req.env.is_empty(), "arguments and environment are for stdio servers");
            args.push(target.to_owned());
            for (key, value) in &req.headers {
                args.extend(["--header".to_owned(), format!("{key}: {value}")]);
            }
        }
    }
    Ok(args)
}

/// The last list, kept in a file (not the database, whose every write wakes the app's watcher) so the Connectors
/// page draws at once on the next start while `claude mcp list` (10 to 30 s with many servers) runs behind it.
pub fn save_cache(path: &Path, list: &ConnectorList) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec(list)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// The server that is catalogue entry `id` in `list`, in its best state (connected, then needs sign-in, then failed, then
/// any other), when the list has one. Several servers can be one entry (a claude.ai connector and a local one).
pub fn catalog_connector<'l>(list: &'l ConnectorList, id: &str) -> Option<&'l Connector> {
    let rank = |h: ConnectorHealth| match h {
        ConnectorHealth::Connected => 0,
        ConnectorHealth::NeedsAuth => 1,
        ConnectorHealth::Failed => 2,
        ConnectorHealth::Pending | ConnectorHealth::NotChecked | ConnectorHealth::Disabled | ConnectorHealth::Unknown => 3,
    };
    list.connectors.iter().filter(|c| c.catalog_id.as_deref() == Some(id)).min_by_key(|c| rank(c.health))
}

/// The list `save_cache` kept; `None` when there is none yet. A file that cannot be read or no longer parses is an
/// error, so a corrupt cache is never taken for "nothing is wrong".
pub fn load_cache(path: &Path) -> Result<Option<ConnectorList>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
    };
    serde_json::from_slice(&bytes).map(Some).with_context(|| format!("{} is not a connector list", path.display()))
}

pub struct ConnectorService<'a> {
    db: &'a Db,
    cli: &'a dyn CliRunner,
}

impl<'a> ConnectorService<'a> {
    pub fn new(db: &'a Db, cli: &'a dyn CliRunner) -> Self {
        Self { db, cli }
    }

    /// Project and local servers belong to a folder; without one the CLI runs in the cockpit home and shows the user's own.
    fn dir(&self, cwd: Option<&Path>) -> Result<PathBuf> {
        match cwd {
            Some(dir) => {
                anyhow::ensure!(dir.is_dir(), "{} is not a folder", dir.display());
                Ok(dir.to_owned())
            }
            None => {
                let home = cockpit_core::paths::home();
                std::fs::create_dir_all(&home)?;
                Ok(home)
            }
        }
    }

    fn claude(&self, args: &[String], cwd: &Path) -> Result<CliOutput> {
        self.cli.run("claude", args, Some(cwd)).context("the Claude CLI (`claude`) could not be run; is Claude Code installed?")
    }

    /// The servers `claude mcp list` shows from `cwd`, in its order, with its health check.
    /// `scopes` also asks `claude mcp get` for each one's scope (one more CLI call per server, run side by side).
    pub fn list(&self, cwd: Option<&Path>, scopes: bool) -> Result<ConnectorList> {
        let dir = self.dir(cwd)?;
        let out = self.claude(&["mcp".into(), "list".into()], &dir)?;
        anyhow::ensure!(out.ok, "claude mcp list failed: {}", out.message());
        let mut connectors = parse_list(&out.stdout);
        if scopes {
            let details: Vec<Option<ConnectorDetail>> = std::thread::scope(|s| {
                let handles: Vec<_> = connectors.iter().map(|c| s.spawn(|| self.get(&c.name, Some(&dir)).ok())).collect();
                handles.into_iter().map(|h| h.join().ok().flatten()).collect()
            });
            for (connector, detail) in connectors.iter_mut().zip(details) {
                if let Some(detail) = detail {
                    (connector.scope, connector.scope_text) = (detail.scope, detail.scope_text);
                }
            }
        }
        self.remember(&connectors)?;
        let github = self.github();
        let catalog = self.catalog(&connectors, &github);
        Ok(ConnectorList { connectors, github, catalog, cwd: cwd.map(|c| c.to_string_lossy().into_owned()), checked_at: cockpit_core::now() })
    }

    /// Keeps the names for profiles ("only these servers" needs to know the others). Only a new name or a changed
    /// target is written: every write wakes the app's database watcher, and a list that wrote each time made every open
    /// view read again, the Connectors page included, which then never finished its own slow list.
    fn remember(&self, connectors: &[Connector]) -> Result<()> {
        let conn = self.db.conn()?;
        for c in connectors {
            let same: bool = conn
                .query_row("SELECT target = ?2 AND transport = ?3 FROM connector_names WHERE name = ?1", rusqlite::params![c.name, c.target, c.transport], |r| r.get(0))
                .optional()?
                .unwrap_or(false);
            if same {
                continue;
            }
            conn.execute(
                "INSERT INTO connector_names (name, seen_at, target, transport) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(name) DO UPDATE SET seen_at = excluded.seen_at, target = excluded.target, transport = excluded.transport",
                rusqlite::params![c.name, cockpit_core::now(), c.target, c.transport],
            )?;
        }
        Ok(())
    }

    pub fn get(&self, name: &str, cwd: Option<&Path>) -> Result<ConnectorDetail> {
        let dir = self.dir(cwd)?;
        let out = self.claude(&["mcp".into(), "get".into(), name.to_owned()], &dir)?;
        anyhow::ensure!(out.ok && out.stdout.lines().any(|l| l.starts_with(' ')), "{}", if out.message().is_empty() { format!("no MCP server named {name}") } else { out.message() });
        Ok(parse_get(name, &out.stdout))
    }

    /// Runs `claude mcp add`. Project scope unless the request names another; project and local scope need the project's folder.
    pub fn add(&self, req: &AddConnector, cwd: Option<&Path>) -> Result<ConnectorChange> {
        let args = add_args(req)?;
        let scope = req.scope.unwrap_or(ConnectorScope::Project);
        anyhow::ensure!(scope == ConnectorScope::User || cwd.is_some(), "adding a connector to a project needs the project's folder; choose a project, or ask for it everywhere (user scope)");
        let dir = self.dir(cwd)?;
        let out = self.claude(&args, &dir)?;
        anyhow::ensure!(out.ok, "{}", out.message());
        self.remember(&[Connector { name: req.name.trim().to_owned(), target: String::new(), transport: req.transport, health: ConnectorHealth::Unknown, status_text: String::new(), scope: None, scope_text: None, catalog_id: None, superseded_by: None }])?;
        Ok(ConnectorChange { name: req.name.trim().to_owned(), scope: Some(scope), command: shown("claude", &args), message: mask_secrets(out.stdout.trim()) })
    }

    /// Adds a catalogue entry under its own id. GitHub is not an MCP server: it reports what to run instead.
    pub fn add_from_catalog(&self, id: &str, scope: Option<ConnectorScope>, cwd: Option<&Path>) -> Result<ConnectorChange> {
        let entry = catalog().into_iter().find(|e| e.id == id).with_context(|| format!("no catalogue connector {id}"))?;
        match (entry.kind, entry.transport, entry.target) {
            (CatalogKind::Mcp, Some(transport), Some(target)) => self.add(&AddConnector { name: entry.id, transport, target, args: entry.args, env: Default::default(), headers: Default::default(), scope }, cwd),
            _ => bail!("{} is connected through its own CLI: run `{}` in a terminal", entry.name, entry.add_command),
        }
    }

    /// Runs `claude mcp login <name>`: the CLI opens the browser for the server's OAuth sign-in and returns when it is
    /// done (it has no other flags but `--no-browser`, which asks for a pasted URL and so is not for the app). The caller
    /// gives a `cli` with a time limit long enough for a person to sign in.
    pub fn login(&self, name: &str, cwd: Option<&Path>) -> Result<ConnectorChange> {
        let args: Vec<String> = vec!["mcp".into(), "login".into(), name.to_owned()];
        let dir = self.dir(cwd)?;
        let out = self.claude(&args, &dir)?;
        anyhow::ensure!(out.ok, "{}", out.message());
        Ok(ConnectorChange { name: name.to_owned(), scope: None, command: shown("claude", &args), message: mask_secrets(out.stdout.trim()) })
    }

    /// Runs `claude mcp remove`. Without a scope the CLI removes it from whichever scope has it.
    pub fn remove(&self, name: &str, scope: Option<ConnectorScope>, cwd: Option<&Path>) -> Result<ConnectorChange> {
        let mut args: Vec<String> = vec!["mcp".into(), "remove".into(), name.to_owned()];
        if let Some(scope) = scope {
            args.extend(["--scope".to_owned(), scope_arg(scope)?.to_owned()]);
        }
        let dir = self.dir(cwd)?;
        let out = self.claude(&args, &dir)?;
        anyhow::ensure!(out.ok, "{}", out.message());
        self.db.conn()?.execute("DELETE FROM connector_names WHERE name = ?1", [name])?;
        Ok(ConnectorChange { name: name.to_owned(), scope, command: shown("claude", &args), message: mask_secrets(out.stdout.trim()) })
    }

    /// The catalogue, each entry marked when the user already has it (`connectors` = a list just fetched).
    pub fn catalog(&self, connectors: &[Connector], github: &GithubConnector) -> Vec<CatalogStatus> {
        catalog()
            .into_iter()
            .map(|entry| {
                let found = connectors.iter().find(|c| c.catalog_id.as_deref() == Some(&entry.id));
                let installed = if entry.kind == CatalogKind::Cli { github.authenticated } else { found.is_some() };
                CatalogStatus { installed, installed_as: found.map(|c| c.name.clone()).filter(|n| *n != entry.id), entry }
            })
            .collect()
    }

    /// `gh auth status`, as the GitHub connector. Never fails: a missing or signed-out `gh` is a state.
    pub fn github(&self) -> GithubConnector {
        match self.cli.run("gh", &["auth".into(), "status".into()], None) {
            Ok(out) => parse_gh_status(out.ok, &format!("{}\n{}", out.stdout, out.stderr)),
            Err(_) => GithubConnector { message: "The gh CLI is not installed. Install it (brew install gh), then run `gh auth login`.".into(), ..Default::default() },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Answers by the first arguments; records every call.
    #[derive(Default)]
    struct FakeCli {
        calls: Mutex<Vec<(String, Vec<String>, Option<PathBuf>)>>,
        no_gh: bool,
    }

    const LIST: &str = "Checking MCP server health…\n\nclaude.ai Claude Docs: https://api.anthropic.com/v1/pages/mcp - ✔ Connected\ncontext7: npx -y @upstash/context7-mcp - - Not checked (folder not trusted; run `claude` here)\nunframer: npx -y mcp-remote@latest https://mcp.unframer.co/mcp?id=abc123&secret=s3cr3t - ✗ Failed to connect\nsentry: https://mcp.sentry.dev/mcp (HTTP) - ! Needs authentication\nlocal-thing: node ./a - b.js - ⏸ Pending approval\n";
    const GET: &str = "sentry:\n  Scope: Local config (private to you in this project)\n  Status: ! Needs authentication\n  Type: http\n  URL: https://mcp.sentry.dev/mcp\n  Headers:\n    Authorization: Bearer abc.def\n\nTo remove this server, run: claude mcp remove sentry -s local\n";
    const GH: &str = "github.com\n  ✓ Logged in to github.com account octo (keyring)\n  - Active account: false\n  - Token: gho_************\n  - Token scopes: 'gist'\n\n  ✓ Logged in to github.com account hubber (keyring)\n  - Active account: true\n  - Git operations protocol: https\n  - Token: gho_************\n  - Token scopes: 'gist', 'read:org', 'repo'\n";

    #[test]
    fn every_command_the_service_runs_carries_the_marker_that_keeps_hooks_from_recording_it() {
        let out = SystemCli::default().run("sh", &["-c".to_owned(), format!("printf %s \"${INTERNAL_ENV}\"")], None).unwrap();
        assert_eq!(out.stdout, "1");
    }

    impl CliRunner for FakeCli {
        fn run(&self, program: &str, args: &[String], cwd: Option<&Path>) -> Result<CliOutput> {
            self.calls.lock().unwrap().push((program.to_owned(), args.to_vec(), cwd.map(Path::to_owned)));
            let out = |stdout: &str| Ok(CliOutput { ok: true, stdout: stdout.to_owned(), stderr: String::new() });
            match (program, args.get(1).map(String::as_str)) {
                ("gh", _) if self.no_gh => bail!("No such file or directory"),
                ("gh", _) => out(GH),
                ("claude", Some("list")) => out(LIST),
                ("claude", Some("get")) if args[2] == "sentry" => out(GET),
                ("claude", Some("get")) => Ok(CliOutput { ok: true, stdout: format!("No MCP server named \"{}\". Configured servers: sentry", args[2]), stderr: String::new() }),
                ("claude", Some("add")) if args.contains(&"taken".to_owned()) => Ok(CliOutput { ok: false, stdout: String::new(), stderr: "MCP server taken already exists in project config".into() }),
                ("claude", Some("add")) => out("Added stdio MCP server to project config"),
                ("claude", Some("remove")) => out("Removed MCP server"),
                _ => bail!("unexpected call {program} {args:?}"),
            }
        }
    }

    fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        db.migrate(crate::NAMESPACE, crate::MIGRATIONS).unwrap();
        (dir, db)
    }

    #[test]
    fn the_list_is_parsed_line_by_line_with_secrets_masked() {
        let list = parse_list(LIST);
        let row = |i: usize| (list[i].name.as_str(), list[i].transport, list[i].health, list[i].status_text.as_str());
        assert_eq!(list.len(), 5);
        assert_eq!(row(0), ("claude.ai Claude Docs", ConnectorTransport::Http, ConnectorHealth::Connected, "Connected"));
        assert_eq!(row(1), ("context7", ConnectorTransport::Stdio, ConnectorHealth::NotChecked, "Not checked (folder not trusted; run `claude` here)"));
        assert_eq!((list[1].target.as_str(), list[1].catalog_id.as_deref()), ("npx -y @upstash/context7-mcp", Some("context7")));
        assert_eq!((row(2).2, list[2].target.as_str()), (ConnectorHealth::Failed, "npx -y mcp-remote@latest https://mcp.unframer.co/mcp?id=•••&secret=•••"));
        assert_eq!((row(3), list[3].target.as_str(), list[3].catalog_id.as_deref()), (("sentry", ConnectorTransport::Http, ConnectorHealth::NeedsAuth, "Needs authentication"), "https://mcp.sentry.dev/mcp", Some("sentry")));
        assert_eq!((row(4).2, list[4].target.as_str()), (ConnectorHealth::Pending, "node ./a - b.js"));
        assert!(parse_list("No MCP servers configured. Use `claude mcp add` to add a server.\n").is_empty());
    }

    /// Captured from `claude mcp list` 2.1.x (Dec 2026), hosts, ids and query values replaced.
    const REAL: &str = "Checking MCP server health…\n\nclaude.ai Gmail: https://gmailmcp.googleapis.com/mcp/v1 - ✔ Connected\nclaude.ai Pacific Dev: https://example.ngrok-free.dev - ✘ Failed to connect — HTTP 404: Error POSTing to endpoint: {\"type\":\"error\",\"error\":{\"type\":\"not_found_error\",\"message\":\"No MCP endpoint was found at the URL provided.\",\"details\":{\"error_code\":\"mcp_endpoint_not_found\"}},\"request_id\":\"req_x\"}\nclaude.ai Ramp: https://ramp-mcp-remote.ramp.com/mcp - ! Needs authentication\nclaude.ai Linear: https://mcp.linear.app/mcp - ✔ Connected\nclaude.ai Notion: https://mcp.notion.com/mcp - ! Needs authentication\nclaude.ai Asana: https://mcp.asana.com/sse - ✘ Failed to connect — HTTP 410: Error POSTing to endpoint: {\"type\":\"error\"}\ncontext7: npx -y @upstash/context7-mcp - - Not checked (folder not trusted; run `claude` here)\nmcp-unframer-co: npx -y mcp-remote@latest https://mcp.unframer.co/mcp?id=abc&secret=s3 - - Not checked (folder not trusted; run `claude` here)\ncockpit: /Users/me/.local/bin/cockpit mcp - - Not checked (folder not trusted; run `claude` here)\n";

    #[test]
    fn real_cli_output_gives_every_server() {
        let list = parse_list(REAL);
        let names: Vec<&str> = list.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["claude.ai Gmail", "claude.ai Pacific Dev", "claude.ai Ramp", "claude.ai Linear", "claude.ai Notion", "claude.ai Asana", "context7", "mcp-unframer-co", "cockpit"]);
        let health: Vec<ConnectorHealth> = list.iter().map(|c| c.health).collect();
        use ConnectorHealth::*;
        assert_eq!(health, [Connected, Failed, NeedsAuth, Connected, NeedsAuth, Failed, NotChecked, NotChecked, NotChecked]);
        assert_eq!((list[1].target.as_str(), list[1].transport), ("https://example.ngrok-free.dev", ConnectorTransport::Http));
        assert!(list[1].status_text.starts_with("Failed to connect — HTTP 404"), "{}", list[1].status_text);
        assert_eq!((list[6].transport, list[6].catalog_id.as_deref()), (ConnectorTransport::Stdio, Some("context7")));
        assert_eq!(list[7].target, "npx -y mcp-remote@latest https://mcp.unframer.co/mcp?id=•••&secret=•••");
        // claude.ai's own connectors are matched to the catalogue by their URL.
        assert_eq!((list[3].catalog_id.as_deref(), list[4].catalog_id.as_deref()), (Some("linear"), Some("notion")));
    }

    #[test]
    fn a_claude_ai_connector_replaces_the_suggestion_and_marks_a_local_copy() {
        let (_dir, db) = db();
        let cli = FakeCli::default();
        // claude.ai's Slack is listed under its own URL; it is the catalogue's Slack by the entry's `claude_ai_name`.
        let list = parse_list("claude.ai Slack: https://slack.example/mcp - ✔ Connected\nslack: https://mcp.slack.com/mcp (HTTP) - ✘ Failed to connect\nclaude.ai Notion: https://mcp.notion.com/mcp - ! Needs authentication\nsentry: https://mcp.sentry.dev/mcp (HTTP) - ✘ Failed to connect\n");
        let of = |name: &str| list.iter().find(|c| c.name == name).unwrap();
        assert_eq!((of("claude.ai Slack").catalog_id.as_deref(), of("claude.ai Slack").superseded_by.as_deref()), (Some("slack"), None));
        assert_eq!((of("slack").catalog_id.as_deref(), of("slack").superseded_by.as_deref()), (Some("slack"), Some("claude.ai Slack")));
        assert_eq!(of("sentry").superseded_by, None, "Sentry has no claude.ai connector in the catalogue");
        let catalog = ConnectorService::new(&db, &cli).catalog(&list, &GithubConnector::default());
        let slack = catalog.iter().find(|c| c.entry.id == "slack").unwrap();
        assert_eq!((slack.installed, slack.installed_as.as_deref()), (true, Some("claude.ai Slack")), "not suggested again");
        // The best of several servers of one entry decides what a read through it can expect.
        let cached = ConnectorList { connectors: list.clone(), github: GithubConnector::default(), catalog: vec![], cwd: None, checked_at: "t".into() };
        assert_eq!(catalog_connector(&cached, "slack").map(|c| c.name.as_str()), Some("claude.ai Slack"));
        assert_eq!(catalog_connector(&cached, "notion").map(|c| c.health), Some(ConnectorHealth::NeedsAuth));
        assert!(catalog_connector(&cached, "linear").is_none());
    }

    #[test]
    fn a_list_that_finds_nothing_new_writes_nothing() {
        let (dir, db) = db();
        let cli = FakeCli::default();
        let svc = ConnectorService::new(&db, &cli);
        svc.list(Some(dir.path()), false).unwrap();
        db.conn().unwrap().execute("UPDATE connector_names SET seen_at = 'before'", []).unwrap();
        db.conn().unwrap().execute("UPDATE connector_names SET target = 'old' WHERE name = 'sentry'", []).unwrap();
        let list = svc.list(Some(dir.path()), false).unwrap();
        let seen: Vec<(String, String)> = {
            let conn = db.conn().unwrap();
            let mut stmt = conn.prepare("SELECT name, seen_at FROM connector_names WHERE seen_at != 'before'").unwrap();
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap();
            rows
        };
        assert_eq!(seen.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["sentry"], "only the changed row is written");
        // The catalogue comes with the list, so the page needs no second CLI run.
        assert!(list.catalog.iter().any(|c| c.entry.id == "sentry" && c.installed));
    }

    #[test]
    fn the_cache_round_trips_and_a_bad_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("connectors.json");
        assert!(load_cache(&path).unwrap().is_none());
        let list = ConnectorList { connectors: parse_list(REAL), github: GithubConnector::default(), catalog: vec![], cwd: None, checked_at: "t".into() };
        save_cache(&path, &list).unwrap();
        assert_eq!(load_cache(&path).unwrap(), Some(list));
        std::fs::write(&path, "{not json").unwrap();
        assert!(load_cache(&path).unwrap_err().to_string().contains("not a connector list"));
        // A cache written before the catalogue was part of the list still reads.
        std::fs::write(&path, r#"{"connectors":[],"github":{"installed":false,"authenticated":false,"account":null,"host":null,"scopes":[],"accounts":[],"message":""},"cwd":null,"checked_at":"t"}"#).unwrap();
        assert!(load_cache(&path).unwrap().is_some());
    }

    #[test]
    fn list_adds_scopes_github_and_remembers_the_names() {
        let (dir, db) = db();
        let cli = FakeCli::default();
        let svc = ConnectorService::new(&db, &cli);
        let list = svc.list(Some(dir.path()), true).unwrap();
        let sentry = list.connectors.iter().find(|c| c.name == "sentry").unwrap();
        assert_eq!((sentry.scope, sentry.scope_text.as_deref()), (Some(ConnectorScope::Local), Some("Local config (private to you in this project)")));
        assert_eq!(list.connectors[1].scope, None, "a failed lookup leaves the scope unknown");
        assert_eq!((list.github.authenticated, list.github.account.as_deref(), list.github.scopes.len(), list.github.accounts[0].as_str()), (true, Some("hubber"), 3, "hubber"));
        assert!(!format!("{:?}", list.github).contains("gho_"));
        assert_eq!(crate::profiles::store::connector_names(&db).unwrap().len(), 5);
        assert!(cli.calls.lock().unwrap().iter().all(|(program, _, cwd)| program == "gh" || cwd.as_deref() == Some(dir.path())));
        let catalog = svc.catalog(&list.connectors, &list.github);
        let installed: Vec<&str> = catalog.iter().filter(|c| c.installed).map(|c| c.entry.id.as_str()).collect();
        assert_eq!(installed, ["github", "sentry", "context7"]);
    }

    #[test]
    fn get_reads_the_fields_and_masks_the_header() {
        let (_dir, db) = db();
        let cli = FakeCli::default();
        let detail = ConnectorService::new(&db, &cli).get("sentry", None).unwrap();
        assert_eq!((detail.scope, detail.health, detail.transport, detail.url.as_deref()), (Some(ConnectorScope::Local), ConnectorHealth::NeedsAuth, Some(ConnectorTransport::Http), Some("https://mcp.sentry.dev/mcp")));
        assert!(!format!("{detail:?}").contains("abc.def"));
        assert_eq!(detail.login_command, "claude mcp login sentry");
        let missing = ConnectorService::new(&db, &cli).get("nope", None).unwrap_err().to_string();
        assert!(missing.contains("No MCP server named"), "{missing}");
    }

    #[test]
    fn add_and_remove_run_the_cli_with_project_scope_by_default() {
        let (dir, db) = db();
        let cli = FakeCli::default();
        let svc = ConnectorService::new(&db, &cli);
        let stdio = AddConnector { name: "pw".into(), transport: ConnectorTransport::Stdio, target: "npx".into(), args: vec!["-y".into(), "@playwright/mcp@latest".into()], env: [("API_KEY".to_owned(), "xyz".to_owned())].into(), headers: Default::default(), scope: None };
        assert!(svc.add(&stdio, None).unwrap_err().to_string().contains("needs the project's folder"));
        assert!(cli.calls.lock().unwrap().is_empty(), "nothing ran");
        let change = svc.add(&stdio, Some(dir.path())).unwrap();
        let (program, args, cwd) = cli.calls.lock().unwrap().last().cloned().unwrap();
        assert_eq!((program.as_str(), cwd.as_deref()), ("claude", Some(dir.path())));
        assert_eq!(args, ["mcp", "add", "--scope", "project", "--transport", "stdio", "pw", "-e", "API_KEY=xyz", "--", "npx", "-y", "@playwright/mcp@latest"]);
        assert_eq!((change.scope, change.command.contains("xyz")), (Some(ConnectorScope::Project), false));
        let http = AddConnector { name: "sentry".into(), transport: ConnectorTransport::Http, target: "https://mcp.sentry.dev/mcp".into(), args: vec![], env: Default::default(), headers: [("X-Org".to_owned(), "a".to_owned())].into(), scope: Some(ConnectorScope::User) };
        assert_eq!(add_args(&http).unwrap(), ["mcp", "add", "--scope", "user", "--transport", "http", "sentry", "https://mcp.sentry.dev/mcp", "--header", "X-Org: a"]);
        svc.add(&http, None).unwrap();
        // Bad requests never reach the CLI; a CLI failure is passed on in its own words.
        assert!(add_args(&AddConnector { name: "bad name".into(), ..http.clone() }).is_err());
        assert!(add_args(&AddConnector { target: "ftp://x".into(), ..http.clone() }).is_err());
        assert!(add_args(&AddConnector { scope: Some(ConnectorScope::Other), ..http.clone() }).is_err());
        assert_eq!(svc.add(&AddConnector { name: "taken".into(), ..stdio.clone() }, Some(dir.path())).unwrap_err().to_string(), "MCP server taken already exists in project config");
        assert!(svc.add_from_catalog("github", None, Some(dir.path())).unwrap_err().to_string().contains("gh auth login"));
        assert_eq!(svc.add_from_catalog("playwright", None, Some(dir.path())).unwrap().name, "playwright");
        svc.remove("pw", Some(ConnectorScope::Project), Some(dir.path())).unwrap();
        assert_eq!(cli.calls.lock().unwrap().last().unwrap().1, ["mcp", "remove", "pw", "--scope", "project"]);
        assert!(!crate::profiles::store::connector_names(&db).unwrap().contains(&"pw".to_owned()));
    }

    #[test]
    fn github_without_gh_or_signed_out_is_a_state_not_an_error() {
        let (_dir, db) = db();
        let cli = FakeCli { no_gh: true, ..Default::default() };
        let github = ConnectorService::new(&db, &cli).github();
        assert_eq!((github.installed, github.authenticated), (false, false));
        let out = parse_gh_status(false, "You are not logged into any GitHub hosts. To log in, run: gh auth login");
        assert_eq!((out.installed, out.authenticated, out.message.contains("gh auth login")), (true, false, true));
    }
}
