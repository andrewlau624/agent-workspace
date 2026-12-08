//! JSON-RPC client for one long-lived `codex app-server` over stdio.
//!
//! Verified live on 2026-12-08 against `codex-cli 0.142.5` (the CLI bundled in Codex.app):
//! - One JSON object per line in each direction, without a `jsonrpc` field. Requests are
//!   `{id, method, params}`, answers `{id, result}` or `{id, error: {code, message}}`,
//!   notifications `{method, params}`. The server also sends requests (approvals, questions) that
//!   the client answers with the same `{id, result}` shape.
//! - The session opens with `initialize {clientInfo, capabilities}` and the `initialized` notification.
//! - Thread and turn ids are UUIDs; times are Unix seconds.
//!
//! The process is started on first use and again after it exits. `Incoming::Exited` tells the
//! adapter that every thread it had loaded and every request the server had sent are gone.
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};

/// Where Codex.app keeps the CLI it bundles; searched after PATH.
pub const APP_BUNDLE_DIR: &str = "/Applications/Codex.app/Contents/Resources";
/// `thread/start` waits for the thread's MCP servers to begin starting; give it room.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

/// The Codex CLI: `$COCKPIT_CODEX_BIN`, else `codex` on PATH, else the one inside Codex.app.
pub fn find_binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("COCKPIT_CODEX_BIN").map(PathBuf::from) {
        return path.is_file().then_some(path);
    }
    cockpit_core::env::find_program(&["codex"], &[PathBuf::from(APP_BUNDLE_DIR)])
}

/// What the server sent that is not the answer to one of our requests.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Notification { method: String, params: Value },
    /// A request the client must answer with `respond` (approvals, questions, elicitations).
    Request { id: Value, method: String, params: Value },
    /// The server process exited: its loaded threads and the requests it had sent are void.
    Exited,
}

pub type Handler = Arc<dyn Fn(Incoming) + Send + Sync>;

type Pending = Arc<Mutex<HashMap<i64, oneshot::Sender<Result<Value>>>>>;

struct Conn {
    out: mpsc::UnboundedSender<String>,
    pending: Pending,
    alive: Arc<AtomicBool>,
}

pub struct CodexClient {
    bin: Option<PathBuf>,
    handler: Handler,
    conn: Mutex<Option<Arc<Conn>>>,
    /// Held while a process is being started, so two first calls start one.
    spawning: tokio::sync::Mutex<()>,
    next_id: AtomicI64,
}

/// A JSON-RPC error answer as an `anyhow` error that names the method.
fn rpc_error(method: &str, error: &Value) -> anyhow::Error {
    let message = error.get("message").and_then(Value::as_str).map(str::to_owned).unwrap_or_else(|| error.to_string());
    anyhow::anyhow!("codex {method}: {message}")
}

impl CodexClient {
    pub fn new(bin: Option<PathBuf>, handler: Handler) -> Self {
        CodexClient { bin, handler, conn: Mutex::default(), spawning: tokio::sync::Mutex::const_new(()), next_id: AtomicI64::new(1) }
    }

    pub fn installed(&self) -> bool {
        self.bin.is_some()
    }

    fn live(&self) -> Option<Arc<Conn>> {
        self.conn.lock().unwrap().as_ref().filter(|c| c.alive.load(Ordering::SeqCst)).cloned()
    }

    async fn connection(&self) -> Result<Arc<Conn>> {
        if let Some(conn) = self.live() {
            return Ok(conn);
        }
        let _guard = self.spawning.lock().await;
        if let Some(conn) = self.live() {
            return Ok(conn);
        }
        let conn = self.spawn().await?;
        *self.conn.lock().unwrap() = Some(conn.clone());
        Ok(conn)
    }

    async fn spawn(&self) -> Result<Arc<Conn>> {
        let bin = self.bin.as_ref().context("Codex is not installed (no `codex` on PATH and no Codex.app)")?;
        let mut child = tokio::process::Command::new(bin)
            .arg("app-server")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("start {} app-server", bin.display()))?;
        let mut stdin = child.stdin.take().context("codex app-server stdin")?;
        let stdout = child.stdout.take().context("codex app-server stdout")?;
        let (out, mut rx) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(line) = rx.recv().await {
                if stdin.write_all(line.as_bytes()).await.is_err() || stdin.write_all(b"\n").await.is_err() || stdin.flush().await.is_err() {
                    return;
                }
            }
        });
        let pending: Pending = Arc::default();
        let alive = Arc::new(AtomicBool::new(true));
        let (reader_pending, reader_alive, handler) = (pending.clone(), alive.clone(), self.handler.clone());
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
                if let Some(incoming) = route(&message, &reader_pending) {
                    handler(incoming);
                }
            }
            reader_alive.store(false, Ordering::SeqCst);
            for (_, waiter) in reader_pending.lock().unwrap().drain() {
                let _ = waiter.send(Err(anyhow::anyhow!("codex app-server exited")));
            }
            let _ = child.kill().await;
            handler(Incoming::Exited);
        });
        let conn = Arc::new(Conn { out, pending, alive });
        self.call(&conn, "initialize", json!({ "clientInfo": { "name": "cockpit", "title": "Agent Cockpit", "version": env!("CARGO_PKG_VERSION") }, "capabilities": null })).await?;
        conn.out.send(json!({ "method": "initialized" }).to_string()).ok().context("codex app-server closed")?;
        Ok(conn)
    }

    async fn call(&self, conn: &Conn, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        conn.pending.lock().unwrap().insert(id, tx);
        if conn.out.send(json!({ "id": id, "method": method, "params": params }).to_string()).is_err() {
            conn.pending.lock().unwrap().remove(&id);
            bail!("codex app-server closed");
        }
        match tokio::time::timeout(REQUEST_TIMEOUT, rx).await {
            Ok(Ok(answer)) => answer.map_err(|e| anyhow::anyhow!("codex {method}: {e:#}")),
            Ok(Err(_)) => bail!("codex {method}: no answer (app-server exited)"),
            Err(_) => {
                conn.pending.lock().unwrap().remove(&id);
                bail!("codex {method}: no answer within {}s", REQUEST_TIMEOUT.as_secs())
            }
        }
    }

    /// Sends a request and waits for its `result`, starting the server first when it is not running.
    pub async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let conn = self.connection().await?;
        self.call(&conn, method, params).await
    }

    /// Whether a server process is running now (no process is started to find out).
    pub fn is_running(&self) -> bool {
        self.live().is_some()
    }

    /// Answers a request the server sent. Fails when the process that sent it is gone.
    pub fn respond(&self, id: &Value, result: Value) -> Result<()> {
        self.send_raw(json!({ "id": id, "result": result }))
    }

    pub fn respond_error(&self, id: &Value, code: i64, message: &str) -> Result<()> {
        self.send_raw(json!({ "id": id, "error": { "code": code, "message": message } }))
    }

    fn send_raw(&self, message: Value) -> Result<()> {
        let conn = self.live().context("codex app-server is not running; the request it sent is gone")?;
        conn.out.send(message.to_string()).ok().context("codex app-server closed")
    }
}

/// One line from the server: an answer completes its waiter; anything else is handed on.
fn route(message: &Value, pending: &Pending) -> Option<Incoming> {
    let method = message.get("method").and_then(Value::as_str);
    match (message.get("id"), method) {
        (Some(id), None) => {
            let waiter = id.as_i64().and_then(|id| pending.lock().unwrap().remove(&id))?;
            let answer = match message.get("error") {
                Some(error) => Err(rpc_error("request", error)),
                None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
            };
            let _ = waiter.send(answer);
            None
        }
        (Some(id), Some(method)) => Some(Incoming::Request { id: id.clone(), method: method.to_owned(), params: message.get("params").cloned().unwrap_or(Value::Null) }),
        (None, Some(method)) => Some(Incoming::Notification { method: method.to_owned(), params: message.get("params").cloned().unwrap_or(Value::Null) }),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_complete_their_waiter_and_the_rest_is_handed_on() {
        let pending: Pending = Arc::default();
        let (tx, mut rx) = oneshot::channel();
        pending.lock().unwrap().insert(7, tx);
        assert_eq!(route(&json!({"id": 7, "result": {"ok": true}}), &pending), None);
        assert_eq!(rx.try_recv().unwrap().unwrap(), json!({"ok": true}));

        let (tx, mut rx) = oneshot::channel();
        pending.lock().unwrap().insert(8, tx);
        route(&json!({"id": 8, "error": {"code": -32600, "message": "thread not found"}}), &pending);
        assert!(format!("{:#}", rx.try_recv().unwrap().unwrap_err()).contains("thread not found"));

        assert_eq!(route(&json!({"id": 9, "result": {}}), &pending), None, "an answer nobody waits for is dropped");
        assert_eq!(
            route(&json!({"id": 0, "method": "item/fileChange/requestApproval", "params": {"threadId": "t"}}), &pending),
            Some(Incoming::Request { id: json!(0), method: "item/fileChange/requestApproval".into(), params: json!({"threadId": "t"}) })
        );
        assert_eq!(route(&json!({"method": "turn/started", "params": {"threadId": "t"}}), &pending), Some(Incoming::Notification { method: "turn/started".into(), params: json!({"threadId": "t"}) }));
    }

    #[tokio::test]
    async fn without_a_binary_requests_fail_without_panicking() {
        let client = CodexClient::new(None, Arc::new(|_| {}));
        assert!(!client.installed() && !client.is_running());
        assert!(format!("{:#}", client.request("model/list", json!({})).await.unwrap_err()).contains("not installed"));
        assert!(client.respond(&json!(1), json!({})).is_err());
    }
}
