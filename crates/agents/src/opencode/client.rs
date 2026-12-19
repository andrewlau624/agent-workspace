//! HTTP + SSE client for the shared OpenCode background server (OpenCode 2.x, `/api/...`).
//!
//! Verified live on 2026-12-06 against `opencode2 v0.0.0-beta-19425` (`~/.opencode/bin/opencode2`):
//! - The background server is started with `<bin> service start`, listens on
//!   `http://127.0.0.1:49374`, and uses HTTP basic auth: user `opencode`, password from
//!   `~/.config/opencode/service.json` (`{"password": ...}`).
//! - List endpoints return `{"data": [...], "cursor": {"next", "previous"}}`, newest first,
//!   paged with `?limit=&cursor=`.
//! - Permission and form request lists are scoped by `?location[directory]=<dir>`.
//! - `GET /api/event` is SSE (`data: {json}` frames, `: heartbeat` comments) with no replay; every
//!   (re)connect starts with `server.connected`, which is the cue to resync.
//! - Errors are `{"_tag": "...", "message": "..."}` with a 4xx/5xx status.
use anyhow::{Context, Result};
use futures::StreamExt;
use reqwest::{Method, RequestBuilder, StatusCode};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_URL: &str = "http://127.0.0.1:49374";
pub const DEFAULT_USER: &str = "opencode";
const PAGE: u32 = 100;
const MAX_PAGES: usize = 20;

/// A non-2xx answer from the server; callers that branch on a status downcast to this.
#[derive(Debug, thiserror::Error)]
#[error("opencode {what}: HTTP {status}: {message}")]
pub struct HttpError {
    what: String,
    pub status: StatusCode,
    message: String,
}

#[derive(Debug, Clone)]
pub struct OpenCodeConfig {
    pub base_url: String,
    pub username: String,
    pub password: Option<String>,
}

impl OpenCodeConfig {
    /// `$COCKPIT_OPENCODE_URL` / `$COCKPIT_OPENCODE_PASSWORD`, else the defaults and the service.json password.
    pub fn discover() -> Self {
        let password = std::env::var("COCKPIT_OPENCODE_PASSWORD").ok().or_else(|| {
            let path = dirs::home_dir()?.join(".config/opencode/service.json");
            let config: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
            config.get("password")?.as_str().map(str::to_owned)
        });
        OpenCodeConfig {
            base_url: std::env::var("COCKPIT_OPENCODE_URL").unwrap_or_else(|_| DEFAULT_URL.into()),
            username: DEFAULT_USER.into(),
            password,
        }
    }
}

/// The OpenCode CLI: `opencode` on PATH, else the installer's `~/.opencode/bin/opencode{,2}`.
/// (`/Applications/OpenCode.app` is the Electron desktop app; it bundles no CLI.)
pub fn find_binary() -> Option<PathBuf> {
    let installer = dirs::home_dir().map(|h| h.join(".opencode/bin")).into_iter().collect::<Vec<_>>();
    cockpit_core::env::find_program(&["opencode", "opencode2"], &installer)
}

/// The `provider/model` ids OpenCode can run (`GET /api/model` on its background server, started if needed).
pub async fn list_models() -> Result<Vec<OpenCodeModel>> {
    let client = OpenCodeClient::new(OpenCodeConfig::discover())?;
    client.ensure_server().await?;
    client.models().await
}

/// A model the server lists, with the price its metadata publishes.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenCodeModel {
    /// `providerID/modelID`.
    pub reference: String,
    pub price: Option<crate::routing::types::ListPrice>,
}

/// `GET /api/model`: `{"location": ..., "data": [Model.Info]}`.
#[derive(Debug, serde::Deserialize)]
struct ModelList {
    data: Vec<ModelInfo>,
}

/// The fields used from a `Model.Info`.
#[derive(Debug, serde::Deserialize)]
struct ModelInfo {
    id: String,
    #[serde(rename = "providerID")]
    provider_id: String,
    enabled: bool,
    /// Price tiers; the entry without a `tier` is the list price.
    #[serde(default)]
    cost: Vec<ModelCost>,
}

/// US$ per million tokens.
#[derive(Debug, serde::Deserialize)]
struct ModelCost {
    input: f64,
    output: f64,
    tier: Option<Value>,
}

impl ModelList {
    /// The enabled models. An empty list is an error: the server answers `[]` until its providers have loaded.
    fn into_models(self) -> Result<Vec<OpenCodeModel>> {
        let models: Vec<OpenCodeModel> = self
            .data
            .into_iter()
            .filter(|m| m.enabled)
            .map(|m| OpenCodeModel {
                reference: format!("{}/{}", m.provider_id, m.id),
                price: m.cost.iter().find(|c| c.tier.is_none()).map(|c| crate::routing::types::ListPrice { input_per_m: c.input, output_per_m: c.output }),
            })
            .collect();
        anyhow::ensure!(!models.is_empty(), "OpenCode listed no enabled models");
        Ok(models)
    }
}

/// One decoded SSE event: `{id, type, data, location?}`.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerEvent {
    pub kind: String,
    pub data: Value,
}

#[derive(Debug, Clone)]
pub struct OpenCodeClient {
    http: reqwest::Client,
    config: OpenCodeConfig,
}

impl OpenCodeClient {
    pub fn new(config: OpenCodeConfig) -> Result<Self> {
        let http = reqwest::Client::builder().connect_timeout(Duration::from_secs(3)).build()?;
        Ok(OpenCodeClient { http, config })
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.config.base_url.trim_end_matches('/')))
            .basic_auth(&self.config.username, self.config.password.as_deref())
    }

    async fn send(&self, request: RequestBuilder, what: &str) -> Result<Value> {
        let response = request.timeout(Duration::from_secs(30)).send().await.with_context(|| format!("opencode {what}: is the server running? ({})", self.config.base_url))?;
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        if !status.is_success() {
            let message = serde_json::from_str::<Value>(&body).ok().and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_owned)).unwrap_or(body);
            return Err(HttpError { what: what.to_owned(), status, message }.into());
        }
        if body.trim().is_empty() {
            return Ok(Value::Null); // 204
        }
        serde_json::from_str(&body).with_context(|| format!("opencode {what}: response is not JSON"))
    }

    async fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Value> {
        self.send(self.request(Method::GET, path).query(query), &format!("GET {path}")).await
    }

    async fn post(&self, path: &str, body: Value) -> Result<Value> {
        self.send(self.request(Method::POST, path).json(&body), &format!("POST {path}")).await
    }

    /// Follows `cursor.next` until the list ends or `max_items` is reached.
    async fn get_all(&self, path: &str, max_items: usize) -> Result<Vec<Value>> {
        let mut items = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut query = vec![("limit", PAGE.to_string())];
            if let Some(c) = &cursor {
                query.push(("cursor", c.clone()));
            }
            let page = self.get(path, &query).await?;
            let data = page.get("data").and_then(Value::as_array).cloned().unwrap_or_default();
            let got = data.len();
            items.extend(data);
            cursor = page.pointer("/cursor/next").and_then(Value::as_str).map(str::to_owned);
            if got < PAGE as usize || cursor.is_none() || items.len() >= max_items {
                break;
            }
        }
        items.truncate(max_items);
        Ok(items)
    }

    /// The enabled models. The first call after the server starts can come back empty, so one empty answer is retried.
    pub async fn models(&self) -> Result<Vec<OpenCodeModel>> {
        let mut list = self.get_model_list().await?;
        if list.data.is_empty() {
            tokio::time::sleep(Duration::from_secs(2)).await;
            list = self.get_model_list().await?;
        }
        list.into_models()
    }

    async fn get_model_list(&self) -> Result<ModelList> {
        serde_json::from_value(self.get("/api/model", &[]).await?).context("opencode GET /api/model: unexpected response shape")
    }

    pub async fn health(&self) -> Result<Value> {
        self.get("/api/health", &[]).await
    }

    /// Starts the background server with the CLI if it is not answering. Returns its version.
    pub async fn ensure_server(&self) -> Result<String> {
        if self.health().await.is_err() {
            let bin = find_binary().context("the OpenCode server is not running and no opencode binary was found (looked on PATH and in ~/.opencode/bin)")?;
            let status = tokio::process::Command::new(&bin).args(["service", "start"]).status().await.with_context(|| format!("run {} service start", bin.display()))?;
            anyhow::ensure!(status.success(), "`{} service start` failed: {status}", bin.display());
            let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
            while self.health().await.is_err() {
                anyhow::ensure!(tokio::time::Instant::now() < deadline, "the OpenCode server did not come up at {}", self.config.base_url);
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        }
        Ok(self.health().await?.get("version").and_then(Value::as_str).unwrap_or("unknown").to_owned())
    }

    /// Newest first. The server ignores a directory filter on this endpoint, so callers filter on `location.directory`.
    pub async fn sessions(&self, max_items: usize) -> Result<Vec<Value>> {
        self.get_all("/api/session", max_items).await
    }

    /// Ids of sessions with an execution in flight.
    pub async fn active_session_ids(&self) -> Result<Vec<String>> {
        let active = self.get("/api/session/active", &[]).await?;
        Ok(active.get("data").and_then(Value::as_object).map(|m| m.keys().cloned().collect()).unwrap_or_default())
    }

    /// Oldest first (the server returns newest first).
    pub async fn messages(&self, session_id: &str) -> Result<Vec<Value>> {
        let mut messages = self.get_all(&format!("/api/session/{session_id}/message"), 2000).await?;
        messages.reverse();
        Ok(messages)
    }

    pub async fn create_session(&self, dir: &Path) -> Result<String> {
        let created = self.post("/api/session", json!({ "location": { "directory": dir } })).await?;
        Ok(created.pointer("/data/id").and_then(Value::as_str).context("opencode create session: no data.id")?.to_owned())
    }

    /// `model` is `providerID/modelID`, e.g. `opencode-go/deepseek-v4.1-flash`.
    pub async fn set_model(&self, session_id: &str, model: &str) -> Result<()> {
        let (provider, id) = model.split_once('/').with_context(|| format!("opencode model must be providerID/modelID, got {model:?}"))?;
        self.post(&format!("/api/session/{session_id}/model"), json!({ "model": { "providerID": provider, "id": id } })).await?;
        Ok(())
    }

    /// Adds (or replaces) an MCP server at runtime in one directory's instance and connects it.
    /// Nothing is written to a config file; the server is gone when the OpenCode server restarts.
    pub async fn add_mcp(&self, dir: &Path, name: &str, config: &Value) -> Result<()> {
        let path = format!("/api/mcp/{name}");
        let request = self.request(Method::PUT, &path).query(&[("location[directory]", dir.to_string_lossy())]).json(&json!({ "config": config }));
        self.send(request, &format!("PUT {path}")).await?;
        Ok(())
    }

    /// The names of one directory's MCP servers that are connected.
    pub async fn connected_mcp(&self, dir: &Path) -> Result<Vec<String>> {
        let list = self.get("/api/mcp", &[("location[directory]", dir.to_string_lossy().into_owned())]).await?;
        let servers = list.get("data").and_then(Value::as_array).context("opencode GET /api/mcp: no data")?;
        Ok(servers.iter().filter(|s| s.pointer("/status/status").and_then(Value::as_str) == Some("connected")).filter_map(|s| s.get("name").and_then(Value::as_str).map(str::to_owned)).collect())
    }

    /// Removes a runtime MCP server from one directory's instance, stopping its process. `false`
    /// when the directory had no server by that name.
    pub async fn remove_mcp(&self, dir: &Path, name: &str) -> Result<bool> {
        let path = format!("/api/mcp/{name}");
        let request = self.request(Method::DELETE, &path).query(&[("location[directory]", dir.to_string_lossy())]);
        match self.send(request, &format!("DELETE {path}")).await {
            Ok(_) => Ok(true),
            Err(e) if e.downcast_ref::<HttpError>().is_some_and(|h| h.status == StatusCode::NOT_FOUND) => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub async fn prompt(&self, session_id: &str, text: &str) -> Result<()> {
        self.post(&format!("/api/session/{session_id}/prompt"), json!({ "text": text })).await?;
        Ok(())
    }

    /// Forks the whole conversation into a new session and returns its id.
    pub async fn fork(&self, session_id: &str) -> Result<String> {
        let forked = self.post(&format!("/api/session/{session_id}/fork"), json!({ "boundary": { "type": "through" } })).await?;
        Ok(forked.pointer("/data/id").and_then(Value::as_str).context("opencode fork: no data.id")?.to_owned())
    }

    pub async fn interrupt(&self, session_id: &str) -> Result<bool> {
        let result = self.post(&format!("/api/session/{session_id}/interrupt"), json!({})).await?;
        Ok(result.get("interrupted").and_then(Value::as_bool).unwrap_or(false))
    }

    pub async fn permission_requests(&self, dir: &str) -> Result<Vec<Value>> {
        let list = self.get("/api/permission/request", &[("location[directory]", dir.to_owned())]).await?;
        Ok(list.get("data").and_then(Value::as_array).cloned().unwrap_or_default())
    }

    /// `reply` is `once`, `always` or `reject`.
    pub async fn permission_reply(&self, session_id: &str, request_id: &str, reply: &str, message: Option<&str>) -> Result<()> {
        let mut body = json!({ "reply": reply });
        if let Some(m) = message {
            body["message"] = json!(m);
        }
        self.post(&format!("/api/session/{session_id}/permission/{request_id}/reply"), body).await?;
        Ok(())
    }

    pub async fn form_requests(&self, dir: &str) -> Result<Vec<Value>> {
        let list = self.get("/api/form/request", &[("location[directory]", dir.to_owned())]).await?;
        Ok(list.get("data").and_then(Value::as_array).cloned().unwrap_or_default())
    }

    pub async fn form_reply(&self, session_id: &str, form_id: &str, answer: &Value) -> Result<()> {
        self.post(&format!("/api/session/{session_id}/form/{form_id}/reply"), json!({ "answer": answer })).await?;
        Ok(())
    }

    pub async fn form_cancel(&self, session_id: &str, form_id: &str) -> Result<()> {
        self.post(&format!("/api/session/{session_id}/form/{form_id}/cancel"), json!({})).await?;
        Ok(())
    }

    /// Reads one SSE connection until it ends, calling `on_event` per event. Returns when the server closes it.
    pub async fn read_events(&self, mut on_event: impl FnMut(ServerEvent)) -> Result<()> {
        let response = self.request(Method::GET, "/api/event").header("accept", "text/event-stream").send().await.context("opencode GET /api/event")?;
        anyhow::ensure!(response.status().is_success(), "opencode GET /api/event: HTTP {}", response.status());
        let mut body = response.bytes_stream();
        let mut decoder = SseDecoder::default();
        while let Some(chunk) = body.next().await {
            for event in decoder.push(&chunk.context("opencode event stream")?) {
                on_event(event);
            }
        }
        Ok(())
    }
}

/// Incremental `text/event-stream` decoder: frames end at a blank line; only `data:` lines matter.
#[derive(Default)]
pub struct SseDecoder {
    buffer: Vec<u8>,
}

impl SseDecoder {
    pub fn push(&mut self, chunk: &[u8]) -> Vec<ServerEvent> {
        self.buffer.extend_from_slice(chunk);
        let mut events = Vec::new();
        loop {
            let Some(end) = find_frame_end(&self.buffer) else { break };
            let frame: Vec<u8> = self.buffer.drain(..end.0 + end.1).collect();
            let text = String::from_utf8_lossy(&frame[..end.0]);
            let data: Vec<&str> = text.lines().filter_map(|l| l.strip_prefix("data:")).map(|d| d.strip_prefix(' ').unwrap_or(d)).collect();
            if data.is_empty() {
                continue; // comment (heartbeat) or a field this client does not use
            }
            // An event this client cannot parse is skipped: newer servers add event types freely.
            let Ok(json) = serde_json::from_str::<Value>(&data.join("\n")) else { continue };
            let Some(kind) = json.get("type").and_then(Value::as_str) else { continue };
            events.push(ServerEvent { kind: kind.to_owned(), data: json.get("data").cloned().unwrap_or(Value::Null) });
        }
        events
    }
}

/// Position and length of the first blank-line separator (`\n\n` or `\r\n\r\n`).
fn find_frame_end(buffer: &[u8]) -> Option<(usize, usize)> {
    let lf = buffer.windows(2).position(|w| w == b"\n\n").map(|p| (p, 2));
    let crlf = buffer.windows(4).position(|w| w == b"\r\n\r\n").map(|p| (p, 4));
    match (lf, crlf) {
        (Some(a), Some(b)) => Some(if a.0 < b.0 { a } else { b }),
        (a, b) => a.or(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_decoder_handles_split_frames_heartbeats_and_junk() {
        let mut decoder = SseDecoder::default();
        assert!(decoder.push(b"data: {\"id\":\"e1\",\"type\":\"server.conn").is_empty());
        let events = decoder.push(b"ected\",\"data\":{}}\n\n: heartbeat\n\ndata: not json\n\ndata: {\"type\":\"session.text.ended\",\"data\":{\"text\":\"ok\"}}\r\n\r\ndata: {\"type\":");
        assert_eq!(events.len(), 2);
        assert_eq!(events[0], ServerEvent { kind: "server.connected".into(), data: json!({}) });
        assert_eq!(events[1].data["text"], "ok");
        assert_eq!(decoder.push(b"\"x.y\"}\n\n")[0].kind, "x.y");
    }

    /// The shape `GET /api/model` returns (trimmed from opencode 2026-12).
    #[test]
    fn model_list_gives_each_enabled_reference_and_its_untiered_price() {
        let body = json!({"location": {}, "data": [
            {"id": "amazon-ergo-1.0", "providerID": "opencode", "enabled": true, "status": "active",
             "cost": [{"input": 0.1, "output": 0.5, "cache": {"read": 0.01, "write": 0.125}}, {"tier": {"type": "context", "size": 100000}, "input": 0.5, "output": 2.5}]},
            {"id": "free", "providerID": "local", "enabled": true},
            {"id": "off", "providerID": "local", "enabled": false}]});
        let models = serde_json::from_value::<ModelList>(body).unwrap().into_models().unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!((models[0].reference.as_str(), models[0].price.map(|p| (p.input_per_m, p.output_per_m))), ("opencode/amazon-ergo-1.0", Some((0.1, 0.5))));
        assert_eq!((models[1].reference.as_str(), models[1].price), ("local/free", None));
        assert!(serde_json::from_value::<ModelList>(json!({"data": []})).unwrap().into_models().is_err());
        assert!(serde_json::from_value::<ModelList>(json!({"data": [{"id": 3}]})).is_err());
    }

    /// Serves one canned response on a local port and returns a client pointed at it.
    async fn client_answering(status_line: &'static str, body: &'static str) -> OpenCodeClient {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let _ = socket.read(&mut buf).await.unwrap();
            let reply = format!("HTTP/1.1 {status_line}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            socket.write_all(reply.as_bytes()).await.unwrap();
        });
        OpenCodeClient::new(OpenCodeConfig { base_url, username: DEFAULT_USER.into(), password: None }).unwrap()
    }

    #[tokio::test]
    async fn remove_mcp_is_false_on_404_and_an_error_on_any_other_failure() {
        let missing = client_answering("404 Not Found", r#"{"message":"no such server"}"#).await;
        assert!(!missing.remove_mcp(Path::new("/tmp"), "x").await.unwrap());
        // A body that merely says "HTTP 404" must not be read as a 404.
        let broken = client_answering("500 Internal Server Error", r#"{"message":"HTTP 404"}"#).await;
        let error = broken.remove_mcp(Path::new("/tmp"), "x").await.unwrap_err();
        assert_eq!(error.downcast_ref::<HttpError>().map(|h| h.status), Some(StatusCode::INTERNAL_SERVER_ERROR));
        let removed = client_answering("200 OK", "{}").await;
        assert!(removed.remove_mcp(Path::new("/tmp"), "x").await.unwrap());
    }

    /// Against the real server on this machine: `cargo test -p cockpit-agents live_models -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore = "needs the OpenCode server"]
    async fn live_models_lists_the_servers_models() {
        let models = list_models().await.unwrap();
        println!("{} models, first: {:?}", models.len(), models[0]);
    }
}
