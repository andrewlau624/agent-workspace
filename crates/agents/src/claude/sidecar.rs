//! Spawns and supervises the one Claude Agent SDK sidecar (`sidecar/claude/index.ts`) and speaks
//! newline-delimited JSON-RPC 2.0 with it over stdio. One process serves every app-driven session.
//!
//! Supervision is lazy: the process starts on the first request, and is started again on the next
//! request after it dies. When it dies, in-flight requests fail and a `sidecar_exited` event is
//! broadcast so the adapter can mark its sessions failed.
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{broadcast, oneshot, Mutex};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// Event type broadcast (by this module, not the sidecar) when the process goes away.
pub const SIDECAR_EXITED: &str = "sidecar_exited";

type PendingMap = Arc<StdMutex<HashMap<u64, oneshot::Sender<Result<Value>>>>>;
type Writer = Box<dyn AsyncWrite + Send + Unpin>;

/// How to launch the sidecar.
#[derive(Debug, Clone)]
pub struct SidecarConfig {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl SidecarConfig {
    /// Finds the sidecar script and a runtime for it.
    /// Script: `$COCKPIT_SIDECAR_DIR`, else `sidecar/claude` next to an ancestor of the running
    /// executable (dev builds and a bundled app), else this crate's source checkout.
    /// Runtime: `$COCKPIT_SIDECAR_RUNTIME`, else `bun`, else `node` (>= 22.6, type stripping).
    /// `$COCKPIT_SIDECAR_BIN` names a sidecar compiled into one executable (`bun build --compile`,
    /// what the app bundle carries) and wins over both: it needs neither a script nor a runtime.
    pub fn discover() -> Result<Self> {
        if let Some(bin) = std::env::var_os("COCKPIT_SIDECAR_BIN") {
            return Ok(SidecarConfig { program: PathBuf::from(bin), args: Vec::new(), env: Vec::new() });
        }
        let script = sidecar_dir()?.join("index.ts");
        let (program, mut args) = runtime()?;
        args.push(script.to_string_lossy().into_owned());
        Ok(SidecarConfig { program, args, env: Vec::new() })
    }
}

fn sidecar_dir() -> Result<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = std::env::var_os("COCKPIT_SIDECAR_DIR") {
        candidates.push(PathBuf::from(dir));
    }
    if let Ok(exe) = std::env::current_exe() {
        candidates.extend(exe.ancestors().skip(1).take(5).map(|a| a.join("sidecar").join("claude")));
    }
    candidates.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sidecar/claude"));
    for dir in &candidates {
        if dir.join("index.ts").is_file() {
            anyhow::ensure!(
                dir.join("node_modules/@anthropic-ai/claude-agent-sdk").is_dir(),
                "sidecar dependencies are not installed: run `bun install` in {}",
                dir.display()
            );
            return Ok(dir.clone());
        }
    }
    bail!("sidecar/claude/index.ts not found (set COCKPIT_SIDECAR_DIR); looked in {candidates:?}")
}

fn runtime() -> Result<(PathBuf, Vec<String>)> {
    if let Some(explicit) = std::env::var_os("COCKPIT_SIDECAR_RUNTIME") {
        let program = PathBuf::from(explicit);
        let is_node = program.file_name().is_some_and(|n| n.to_string_lossy().starts_with("node"));
        return Ok((program, if is_node { vec!["--experimental-strip-types".into()] } else { Vec::new() }));
    }
    if let Some(bun) = which("bun") {
        return Ok((bun, Vec::new()));
    }
    if let Some(node) = which("node") {
        return Ok((node, vec!["--experimental-strip-types".into()]));
    }
    bail!("neither bun nor node is on PATH; install one or set COCKPIT_SIDECAR_RUNTIME")
}

/// PATH lookup, plus the usual install locations: a GUI app's PATH does not include the shell's.
pub(crate) fn which(name: &str) -> Option<PathBuf> {
    let home = dirs::home_dir().unwrap_or_default();
    let path_dirs = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default();
    let extra = [PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin"), home.join(".bun/bin"), home.join(".local/bin")];
    path_dirs.into_iter().chain(extra).map(|d| d.join(name)).find(|p| p.is_file())
}

/// A JSON-RPC peer over any byte stream. Tests drive it over an in-memory pipe.
struct Connection {
    writer: Mutex<Writer>,
    pending: PendingMap,
    next_id: AtomicU64,
}

impl Connection {
    /// Starts the reader task. When the peer's output ends, pending requests fail and `sidecar_exited` is broadcast.
    fn open<R>(reader: R, writer: Writer, events: broadcast::Sender<Value>) -> Arc<Self>
    where
        R: AsyncRead + Send + Unpin + 'static,
    {
        let pending: PendingMap = Arc::default();
        let connection = Arc::new(Connection { writer: Mutex::new(writer), pending: pending.clone(), next_id: AtomicU64::new(1) });
        tokio::spawn(async move {
            let mut lines = BufReader::new(reader).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                // A line that is not protocol JSON (a stray console.log) is ignored, not fatal.
                let Ok(frame) = serde_json::from_str::<Value>(&line) else { continue };
                if let Some(id) = frame.get("id").and_then(Value::as_u64) {
                    let Some(waiter) = pending.lock().unwrap().remove(&id) else { continue };
                    let outcome = match frame.get("error") {
                        Some(error) => Err(anyhow!("sidecar: {}", error.get("message").and_then(Value::as_str).unwrap_or("unknown error"))),
                        None => Ok(frame.get("result").cloned().unwrap_or(Value::Null)),
                    };
                    let _ = waiter.send(outcome);
                } else if frame.get("method").and_then(Value::as_str) == Some("event") {
                    let _ = events.send(frame.get("params").cloned().unwrap_or(Value::Null));
                }
            }
            for (_, waiter) in pending.lock().unwrap().drain() {
                let _ = waiter.send(Err(anyhow!("sidecar exited before answering")));
            }
            let _ = events.send(json!({ "type": SIDECAR_EXITED, "sessionId": "" }));
        });
        connection
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let mut frame = serde_json::to_vec(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        frame.push(b'\n');
        let written = async {
            let mut writer = self.writer.lock().await;
            writer.write_all(&frame).await?;
            writer.flush().await
        }
        .await;
        if let Err(e) = written {
            self.pending.lock().unwrap().remove(&id);
            return Err(e).context("write to sidecar");
        }
        match tokio::time::timeout(REQUEST_TIMEOUT, rx).await {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(_)) => bail!("sidecar dropped request {method}"),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                bail!("sidecar did not answer {method} within {REQUEST_TIMEOUT:?}")
            }
        }
    }
}

struct Running {
    child: Option<Child>,
    connection: Arc<Connection>,
}

pub struct Sidecar {
    config: Option<SidecarConfig>,
    /// Discover the script and runtime on first use, so observing sessions works without them.
    lazy: bool,
    running: Mutex<Option<Running>>,
    events: broadcast::Sender<Value>,
    /// Extra environment for the next spawn (limits the app applies before the sidecar exists).
    spawn_env: std::sync::Mutex<Vec<(String, String)>>,
}

impl Sidecar {
    /// Nothing is spawned until the first request.
    pub fn new(config: SidecarConfig) -> Self {
        Sidecar { config: Some(config), lazy: false, running: Mutex::new(None), events: broadcast::channel(1024).0, spawn_env: Default::default() }
    }

    /// Like `new(SidecarConfig::discover()?)`, but discovery (and its errors) wait for the first request.
    pub fn lazy() -> Self {
        Sidecar { config: None, lazy: true, running: Mutex::new(None), events: broadcast::channel(1024).0, spawn_env: Default::default() }
    }

    /// A sidecar whose "process" is the given byte streams. For tests.
    #[cfg(test)]
    pub(crate) fn over<R>(reader: R, writer: Writer) -> Self
    where
        R: AsyncRead + Send + Unpin + 'static,
    {
        let events = broadcast::channel(1024).0;
        let connection = Connection::open(reader, writer, events.clone());
        Sidecar { config: None, lazy: false, running: Mutex::new(Some(Running { child: None, connection })), events, spawn_env: Default::default() }
    }

    /// Raw event params (`{type, sessionId, ...}`) as the sidecar sends them, plus `sidecar_exited`.
    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.events.subscribe()
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let connection = self.ensure_running().await?;
        connection.request(method, params).await
    }

    /// Like `request`, but never starts the sidecar: `None` when no process is up.
    pub async fn request_if_running(&self, method: &str, params: Value) -> Result<Option<Value>> {
        if !self.is_running().await {
            return Ok(None);
        }
        self.request(method, params).await.map(Some)
    }

    /// Sets an environment variable for the next sidecar process (a running one is not affected).
    pub fn set_spawn_env(&self, key: &str, value: &str) {
        let mut env = self.spawn_env.lock().unwrap();
        env.retain(|(k, _)| k != key);
        env.push((key.to_owned(), value.to_owned()));
    }

    /// Whether a sidecar process is currently up (it is started on demand).
    pub async fn is_running(&self) -> bool {
        let mut running = self.running.lock().await;
        match running.as_mut() {
            Some(Running { child: Some(child), .. }) => matches!(child.try_wait(), Ok(None)),
            Some(Running { child: None, .. }) => true,
            None => false,
        }
    }

    async fn ensure_running(&self) -> Result<Arc<Connection>> {
        let mut running = self.running.lock().await;
        if let Some(current) = running.as_mut() {
            let alive = match current.child.as_mut() {
                Some(child) => matches!(child.try_wait(), Ok(None)),
                None => true,
            };
            if alive {
                return Ok(current.connection.clone());
            }
        }
        let config = match &self.config {
            Some(config) => config.clone(),
            None if self.lazy => SidecarConfig::discover()?,
            None => bail!("sidecar connection closed"),
        };
        let mut child = Command::new(&config.program)
            .args(&config.args)
            .envs(config.env.iter().cloned())
            .envs(self.spawn_env.lock().unwrap().iter().cloned())
            .env("COCKPIT_ORIGIN", "app")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("spawn sidecar: {} {}", config.program.display(), config.args.join(" ")))?;
        let stdin = child.stdin.take().context("sidecar stdin")?;
        let stdout = child.stdout.take().context("sidecar stdout")?;
        let connection = Connection::open(stdout, Box::new(stdin), self.events.clone());
        *running = Some(Running { child: Some(child), connection: connection.clone() });
        Ok(connection)
    }

    /// Asks the sidecar to close its sessions and exit; kills it if it does not.
    pub async fn shutdown(&self) {
        let Some(mut current) = self.running.lock().await.take() else { return };
        let _ = tokio::time::timeout(Duration::from_secs(3), current.connection.request("shutdown", json!({}))).await;
        if let Some(mut child) = current.child.take() {
            if tokio::time::timeout(Duration::from_secs(3), child.wait()).await.is_err() {
                let _ = child.kill().await;
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod testing {
    //! An in-process stand-in for the sidecar: answers requests with a closure and lets a test push events.
    use super::*;
    use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

    pub struct FakePeer {
        /// Every request the host sent, in order.
        pub requests: UnboundedReceiver<Value>,
        to_host: UnboundedSender<Vec<u8>>,
    }

    impl FakePeer {
        pub fn emit(&self, params: Value) {
            self.write_raw(&format!("{}\n", json!({ "jsonrpc": "2.0", "method": "event", "params": params })));
        }

        pub fn write_raw(&self, text: &str) {
            self.to_host.send(text.as_bytes().to_vec()).unwrap();
        }
    }

    /// Returns a sidecar wired to a fake peer. `respond` maps (method, params) to a result or an error message.
    pub fn fake_sidecar(respond: impl Fn(&str, &Value) -> Result<Value, String> + Send + 'static) -> (Sidecar, FakePeer) {
        let (host_writes, from_host) = tokio::io::duplex(64 * 1024);
        let (to_host, host_reads) = unbounded_channel::<Vec<u8>>();
        let (seen_tx, requests) = unbounded_channel();
        let replies = to_host.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(from_host).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let request: Value = serde_json::from_str(&line).unwrap();
                let frame = match respond(request["method"].as_str().unwrap(), &request["params"]) {
                    Ok(result) => json!({ "jsonrpc": "2.0", "id": request["id"], "result": result }),
                    Err(message) => json!({ "jsonrpc": "2.0", "id": request["id"], "error": { "code": -32000, "message": message } }),
                };
                let _ = seen_tx.send(request);
                let _ = replies.send(format!("{frame}\n").into_bytes());
            }
        });
        let reader = ChannelReader { rx: host_reads, current: Vec::new() };
        (Sidecar::over(reader, Box::new(host_writes)), FakePeer { requests, to_host })
    }

    struct ChannelReader {
        rx: UnboundedReceiver<Vec<u8>>,
        current: Vec<u8>,
    }

    impl AsyncRead for ChannelReader {
        fn poll_read(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>, buf: &mut tokio::io::ReadBuf<'_>) -> std::task::Poll<std::io::Result<()>> {
            use std::task::Poll;
            if self.current.is_empty() {
                match self.rx.poll_recv(cx) {
                    Poll::Ready(Some(bytes)) => self.current = bytes,
                    Poll::Ready(None) => return Poll::Ready(Ok(())),
                    Poll::Pending => return Poll::Pending,
                }
            }
            let n = buf.remaining().min(self.current.len());
            buf.put_slice(&self.current[..n]);
            self.current.drain(..n);
            Poll::Ready(Ok(()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::fake_sidecar;
    use super::*;

    #[tokio::test]
    async fn requests_get_their_own_answers_and_events_are_broadcast() {
        let (sidecar, mut peer) = fake_sidecar(|method, params| match method {
            "echo" => Ok(params.clone()),
            other => Err(format!("unknown method {other}")),
        });
        let mut events = sidecar.subscribe();
        let (a, b) = tokio::join!(sidecar.request("echo", json!({"n": 1})), sidecar.request("echo", json!({"n": 2})));
        assert_eq!((a.unwrap()["n"].as_i64(), b.unwrap()["n"].as_i64()), (Some(1), Some(2)));
        let error = sidecar.request("nope", json!({})).await.unwrap_err();
        assert!(error.to_string().contains("unknown method nope"), "{error}");

        peer.write_raw("this is not json\n");
        peer.emit(json!({"type": "state", "sessionId": "s1", "state": "working"}));
        assert_eq!(events.recv().await.unwrap()["state"], "working");
        assert_eq!(peer.requests.recv().await.unwrap()["method"], "echo");
    }

    #[tokio::test]
    async fn a_dead_sidecar_fails_pending_requests_and_says_so() {
        let (host_reads, to_host) = tokio::io::duplex(1024);
        let (host_writes, _from_host) = tokio::io::duplex(1024);
        let sidecar = Sidecar::over(host_reads, Box::new(host_writes));
        let mut events = sidecar.subscribe();
        let request = tokio::spawn(async move { sidecar.request("start", json!({})).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        drop(to_host); // the process's stdout closes
        assert!(request.await.unwrap().unwrap_err().to_string().contains("exited"));
        assert_eq!(events.recv().await.unwrap()["type"], SIDECAR_EXITED);
    }

    #[test]
    fn discover_reports_a_missing_runtime_or_script_clearly() {
        // Whatever this machine has, discover either works or explains itself; it never panics.
        // Two shapes: `$COCKPIT_SIDECAR_BIN` (set when this runs under the app) is a compiled
        // sidecar run as is; otherwise a runtime runs the script, which comes last.
        match (SidecarConfig::discover(), std::env::var_os("COCKPIT_SIDECAR_BIN")) {
            (Ok(config), Some(bin)) => assert_eq!((config.program, config.args), (PathBuf::from(bin), Vec::<String>::new())),
            (Ok(config), None) => {
                let script = config.args.last().map(PathBuf::from).expect("a script for the runtime to run");
                assert!(script.ends_with("index.ts") && script.is_file(), "{config:?}");
            }
            (Err(e), bin) => {
                assert!(bin.is_none(), "a compiled sidecar needs no lookup: {e}");
                assert!(e.to_string().contains("sidecar") || e.to_string().contains("bun"), "{e}");
            }
        }
    }
}
