//! Reads Claude Code transcripts (`~/.claude/projects/<slug>/<session-id>.jsonl`) for display.
//!
//! The format is internal to Claude Code and changes between versions, so this parser is
//! display-only and defensive: a line that is not JSON, or a record type it does not know,
//! is skipped and never an error. Nothing here is a source of truth.
use crate::types::{Block, Message, Role, SessionSummary};
use anyhow::{Context, Result};
use cockpit_core::types::Harness;
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

/// How much of each end of a transcript `list_sessions` reads. Transcripts reach tens of MB.
const SCAN_BYTES: u64 = 256 * 1024;
const SUMMARY_CHARS: usize = 140;
const FOLLOW_POLL: Duration = Duration::from_millis(250);

/// `$COCKPIT_CLAUDE_PROJECTS` or `~/.claude/projects`.
pub fn default_projects_root() -> PathBuf {
    match std::env::var_os("COCKPIT_CLAUDE_PROJECTS") {
        Some(p) => PathBuf::from(p),
        None => dirs::home_dir().expect("no home directory").join(".claude").join("projects"),
    }
}

/// The folder name Claude Code derives from a working directory: every non-alphanumeric char becomes `-`.
pub fn project_slug(dir: &Path) -> String {
    dir.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// Finds a session's transcript in any project folder.
pub fn find_transcript(root: &Path, session_id: &str) -> Result<Option<PathBuf>> {
    anyhow::ensure!(
        !session_id.is_empty() && session_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
        "invalid session id {session_id:?}"
    );
    let Ok(projects) = std::fs::read_dir(root) else { return Ok(None) };
    for project in projects.flatten() {
        let candidate = project.path().join(format!("{session_id}.jsonl"));
        if candidate.is_file() {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

/// Sessions under `root`, most recently modified first. `dir` limits it to one working directory.
pub fn list_sessions(root: &Path, dir: Option<&Path>) -> Result<Vec<SessionSummary>> {
    let project_dirs: Vec<PathBuf> = match dir {
        Some(d) => vec![root.join(project_slug(d))],
        None => match std::fs::read_dir(root) {
            Ok(entries) => entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect(),
            Err(_) => Vec::new(), // no Claude Code data on this machine
        },
    };
    let mut found: Vec<(std::time::SystemTime, SessionSummary)> = Vec::new();
    for project in project_dirs {
        let Ok(entries) = std::fs::read_dir(&project) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else { continue };
            let Ok(meta) = entry.metadata() else { continue };
            let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
            // A transcript that cannot be read still gets listed, with what the file system knows.
            let scan = scan_summary(&path, meta.len()).unwrap_or_default();
            found.push((
                modified,
                SessionSummary {
                    id,
                    harness: Harness::ClaudeCode,
                    title: scan.title.or(scan.first_prompt),
                    cwd: scan.cwd,
                    branch: scan.branch,
                    updated_at: chrono::DateTime::<chrono::Utc>::from(modified).to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                    created_at: scan.created_at,
                    transcript_path: Some(path.to_string_lossy().into_owned()),
                },
            ));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    Ok(found.into_iter().map(|(_, s)| s).collect())
}

/// What a transcript says the session is about.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Names {
    /// Claude Code's own title: the user's `/rename`, else the generated one, else a compaction summary.
    pub title: Option<String>,
    pub first_prompt: Option<String>,
    /// The last thing the agent said, trimmed to a couple of lines.
    pub last_reply: Option<String>,
}

const LAST_REPLY_CHARS: usize = 280;

#[derive(Default)]
struct Scan {
    title: Option<String>,
    custom_title: bool,
    last_reply: Option<String>,
    first_prompt: Option<String>,
    cwd: Option<String>,
    branch: Option<String>,
    created_at: Option<String>,
}

/// Reads the head (cwd, branch, first prompt) and the tail (latest title) of a transcript.
fn scan_summary(path: &Path, len: u64) -> Result<Scan> {
    let mut file = std::fs::File::open(path)?;
    let mut scan = Scan::default();
    let mut head = Vec::new();
    file.by_ref().take(SCAN_BYTES).read_to_end(&mut head)?;
    let note = |record: &Value, scan: &mut Scan| {
        let text = |k: &str| record.get(k).and_then(Value::as_str).map(str::to_owned);
        match record.get("type").and_then(Value::as_str) {
            // A title the user gave with `/rename` is never replaced by a generated one.
            Some("ai-title") if !scan.custom_title => scan.title = text("aiTitle").or(scan.title.take()),
            Some("custom-title") => {
                if let Some(title) = text("customTitle") {
                    scan.title = Some(title);
                    scan.custom_title = true;
                }
            }
            Some("summary") if scan.title.is_none() => scan.title = text("summary"),
            _ => {}
        }
        if scan.cwd.is_none() {
            scan.cwd = text("cwd");
        }
        // Outside a git repository Claude Code records the literal "HEAD".
        if let Some(branch) = text("gitBranch").filter(|b| !b.is_empty() && b != "HEAD") {
            scan.branch = Some(branch);
        }
        if scan.created_at.is_none() {
            scan.created_at = text("timestamp");
        }
        if let Some(m) = parse_record(record, "") {
            let said = m.text();
            if scan.first_prompt.is_none() && m.role == Role::User && !said.trim().is_empty() && !said.trim_start().starts_with('<') {
                scan.first_prompt = Some(truncate(&said.split_whitespace().collect::<Vec<_>>().join(" "), SUMMARY_CHARS));
            }
            if m.role == Role::Assistant && !said.trim().is_empty() {
                scan.last_reply = Some(truncate(&said.split_whitespace().collect::<Vec<_>>().join(" "), LAST_REPLY_CHARS));
            }
        }
    };
    for line in String::from_utf8_lossy(&head).lines() {
        if let Ok(record) = serde_json::from_str::<Value>(line) {
            note(&record, &mut scan);
        }
    }
    if len > SCAN_BYTES {
        file.seek(SeekFrom::Start(len.saturating_sub(SCAN_BYTES).max(SCAN_BYTES)))?;
        let mut tail = Vec::new();
        file.read_to_end(&mut tail)?;
        // The first line of the tail is usually cut in half; it fails to parse and is skipped.
        for line in String::from_utf8_lossy(&tail).lines() {
            if let Ok(record) = serde_json::from_str::<Value>(line) {
                note(&record, &mut scan);
            }
        }
    }
    Ok(scan)
}

/// The working directory a transcript records, if any.
pub fn session_cwd(path: &Path) -> Result<Option<String>> {
    Ok(scan_summary(path, std::fs::metadata(path)?.len())?.cwd)
}

/// What the user first asked in a transcript, on one line: what a session without a title is called.
pub fn first_prompt(path: &Path) -> Result<Option<String>> {
    Ok(scan_summary(path, std::fs::metadata(path)?.len())?.first_prompt)
}

pub fn names(path: &Path) -> Result<Names> {
    let scan = scan_summary(path, std::fs::metadata(path)?.len())?;
    Ok(Names { title: scan.title, first_prompt: scan.first_prompt, last_reply: scan.last_reply })
}

/// Every displayable message in a transcript, in file order.
/// Read a line at a time: a transcript can be over 100 MB, and only its messages are kept.
pub fn read_messages(path: &Path) -> Result<Vec<Message>> {
    use std::io::BufRead;
    let session_id = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_owned();
    let file = std::fs::File::open(path).with_context(|| format!("read transcript {}", path.display()))?;
    let mut reader = std::io::BufReader::with_capacity(64 * 1024, file);
    let (mut line, mut messages) = (Vec::new(), Vec::new());
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line).with_context(|| format!("read transcript {}", path.display()))? == 0 {
            return Ok(messages);
        }
        messages.extend(parse_line(&String::from_utf8_lossy(&line), &session_id));
    }
}

/// The displayable messages in the last `max_bytes` of a transcript, in file order (a line cut by the
/// window is left out). For previews of where a session is now: the cost does not grow with the transcript.
pub fn tail_messages(path: &Path, max_bytes: u64) -> Result<Vec<Message>> {
    let session_id = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_owned();
    let mut file = std::fs::File::open(path).with_context(|| format!("read transcript {}", path.display()))?;
    let start = file.metadata()?.len().saturating_sub(max_bytes);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let whole_lines = match start {
        0 => &text[..],
        _ => text.split_once('\n').map(|(_, rest)| rest).unwrap_or(""),
    };
    Ok(whole_lines.lines().filter_map(|line| parse_line(line, &session_id)).collect())
}

/// One JSONL line → a message, or `None` for anything that is not a displayable chat record.
pub fn parse_line(line: &str, session_id: &str) -> Option<Message> {
    let record: Value = serde_json::from_str(line.trim()).ok()?;
    parse_record(&record, session_id)
}

fn parse_record(record: &Value, session_id: &str) -> Option<Message> {
    let role = match record.get("type")?.as_str()? {
        "user" => Role::User,
        "assistant" => Role::Assistant,
        _ => return None, // attachment, system, api-request, queue-operation, file-history-snapshot, ...
    };
    let flag = |k: &str| record.get(k).and_then(Value::as_bool).unwrap_or(false);
    if flag("isSidechain") || flag("isMeta") {
        return None; // subagent threads and injected context are not part of the visible conversation
    }
    let blocks = normalize_content(record.get("message")?.get("content")?);
    if blocks.is_empty() {
        return None;
    }
    let text = |k: &str| record.get(k).and_then(Value::as_str).map(str::to_owned);
    Some(Message {
        id: text("uuid"),
        session_id: text("sessionId").unwrap_or_else(|| session_id.to_owned()),
        role,
        blocks,
        timestamp: text("timestamp"),
    })
}

/// Normalizes an Anthropic Messages API `content` value (a string or an array of blocks).
/// Used for transcript records and for live SDK messages, which share the shape.
pub fn normalize_content(content: &Value) -> Vec<Block> {
    match content {
        Value::String(s) if !s.trim().is_empty() => vec![Block::Text { text: s.clone() }],
        Value::Array(items) => items.iter().filter_map(normalize_block).collect(),
        _ => Vec::new(),
    }
}

fn normalize_block(block: &Value) -> Option<Block> {
    let text = |k: &str| block.get(k).and_then(Value::as_str).map(str::to_owned);
    match block.get("type")?.as_str()? {
        "text" => text("text").filter(|t| !t.trim().is_empty()).map(|text| Block::Text { text }),
        "thinking" => text("thinking").filter(|t| !t.trim().is_empty()).map(|text| Block::Thinking { text }),
        "tool_use" | "server_tool_use" | "mcp_tool_use" => {
            let name = text("name")?;
            let input = block.get("input").cloned().unwrap_or(Value::Null);
            Some(Block::ToolCall { id: text("id").unwrap_or_default(), input_summary: summarize_input(&name, &input), name, input })
        }
        "tool_result" | "mcp_tool_result" => Some(Block::ToolResult {
            tool_call_id: text("tool_use_id").unwrap_or_default(),
            text: result_text(block.get("content").unwrap_or(&Value::Null)),
            is_error: block.get("is_error").and_then(Value::as_bool).unwrap_or(false),
        }),
        "image" => Some(Block::Text { text: "[image]".into() }),
        "document" => Some(Block::Text { text: "[document]".into() }),
        _ => None,
    }
}

fn result_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(|item| match item.get("type").and_then(Value::as_str) {
                Some("text") => item.get("text").and_then(Value::as_str).map(str::to_owned),
                Some(other) => Some(format!("[{other}]")),
                None => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A one-line description of a tool call: the argument a person would look for first.
pub fn summarize_input(name: &str, input: &Value) -> String {
    const KEYS: &[&str] = &["command", "file_path", "notebook_path", "path", "pattern", "query", "url", "skill", "description", "prompt", "subject", "question"];
    let picked = KEYS.iter().find_map(|k| input.get(*k).and_then(Value::as_str).filter(|v| !v.is_empty()));
    let summary = match picked {
        Some(v) => v.to_owned(),
        None if name == "AskUserQuestion" => input.pointer("/questions/0/question").and_then(Value::as_str).unwrap_or_default().to_owned(),
        None if input.is_null() || input.as_object().is_some_and(|o| o.is_empty()) => String::new(),
        None => input.to_string(),
    };
    truncate(&summary.split_whitespace().collect::<Vec<_>>().join(" "), SUMMARY_CHARS)
}

pub(crate) fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Where `follow` starts reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowFrom {
    Start,
    End,
    /// The last this-many bytes (from the first whole line in them), then what is written after.
    Tail(u64),
}

/// The most a follower reads from the file in one pass. A transcript is read in pieces of this size,
/// so opening a 100 MB one holds a few MB at a time instead of the file twice over.
const FOLLOW_CHUNK: u64 = 2 * 1024 * 1024;

/// Yields messages as the transcript grows (the live transcript view). Polls the file size, so it
/// needs no watcher and survives the file not existing yet, being truncated or being replaced.
/// The background task stops when the returned stream is dropped.
pub fn follow(path: PathBuf, from: FollowFrom) -> ReceiverStream<Message> {
    let (tx, rx) = mpsc::channel(256);
    let session_id = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_owned();
    tokio::spawn(async move {
        let len_now = || async { tokio::fs::metadata(&path).await.map(|m| m.len()).unwrap_or(0) };
        let mut offset = match from {
            FollowFrom::Start => 0,
            FollowFrom::End => len_now().await,
            FollowFrom::Tail(bytes) => len_now().await.saturating_sub(bytes),
        };
        // A tail starts inside a line: the rest of that line is not a record.
        let mut skip_line = matches!(from, FollowFrom::Tail(_)) && offset > 0;
        let mut partial: Vec<u8> = Vec::new();
        loop {
            let mut more = false;
            match read_from(&path, offset, FOLLOW_CHUNK).await {
                Ok(Some((bytes, len))) => {
                    if len < offset {
                        offset = 0; // truncated or replaced: start over
                        partial.clear();
                        skip_line = false;
                        continue;
                    }
                    offset += bytes.len() as u64;
                    more = offset < len;
                    partial.extend_from_slice(&bytes);
                    drop(bytes);
                    // Only complete lines are parsed; a half-written last line waits for its newline.
                    let mut done = 0;
                    while let Some(newline) = partial[done..].iter().position(|b| *b == b'\n') {
                        let message = if skip_line { None } else { parse_line(&String::from_utf8_lossy(&partial[done..done + newline]), &session_id) };
                        skip_line = false;
                        done += newline + 1;
                        if let Some(message) = message {
                            if tx.send(message).await.is_err() {
                                return;
                            }
                        }
                    }
                    partial.drain(..done);
                    if partial.capacity() > 2 * FOLLOW_CHUNK as usize && partial.len() <= FOLLOW_CHUNK as usize {
                        partial.shrink_to_fit(); // a long line has passed: its buffer is not kept for the life of the follow
                    }
                }
                Ok(None) | Err(_) => {} // not there yet, or a transient read error: try again
            }
            if more {
                if tx.is_closed() {
                    return;
                }
                continue; // the rest of the file, without waiting
            }
            tokio::select! {
                _ = tx.closed() => return,
                _ = tokio::time::sleep(FOLLOW_POLL) => {}
            }
        }
    });
    ReceiverStream::new(rx)
}

/// Up to `max` bytes from `offset`, plus the file length. `None` if the file does not exist.
async fn read_from(path: &Path, offset: u64, max: u64) -> Result<Option<(Vec<u8>, u64)>> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let mut file = match tokio::fs::File::open(path).await {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let len = file.metadata().await?.len();
    let mut bytes = Vec::new();
    if len > offset {
        file.seek(SeekFrom::Start(offset)).await?;
        file.take(max).read_to_end(&mut bytes).await?;
    }
    Ok(Some((bytes, len)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;
    use std::io::Write;

    const USER: &str = r#"{"type":"user","uuid":"u1","sessionId":"s1","cwd":"/work/app","gitBranch":"main","timestamp":"2026-12-06T10:00:00.000Z","message":{"role":"user","content":"fix the login bug"}}"#;
    const ASSISTANT: &str = r#"{"type":"assistant","uuid":"a1","sessionId":"s1","timestamp":"2026-12-06T10:00:02.000Z","message":{"role":"assistant","content":[{"type":"thinking","thinking":"look first"},{"type":"text","text":"Reading it."},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"rg  login\n src","description":"search"}}]}}"#;
    const RESULT: &str = r#"{"type":"user","uuid":"u2","sessionId":"s1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":[{"type":"text","text":"no matches"},{"type":"image","source":{}}]}]}}"#;

    #[test]
    fn parses_known_records() {
        let user = parse_line(USER, "x").unwrap();
        assert_eq!((user.role, user.text().as_str(), user.session_id.as_str()), (Role::User, "fix the login bug", "s1"));
        assert_eq!(user.timestamp.as_deref(), Some("2026-12-06T10:00:00.000Z"));
        let assistant = parse_line(ASSISTANT, "x").unwrap();
        assert_eq!(assistant.blocks.len(), 3);
        assert_eq!(assistant.blocks[0], Block::Thinking { text: "look first".into() });
        let Block::ToolCall { name, input_summary, id, .. } = &assistant.blocks[2] else { panic!() };
        assert_eq!((name.as_str(), input_summary.as_str(), id.as_str()), ("Bash", "rg login src", "t1"));
        let result = parse_line(RESULT, "x").unwrap();
        assert_eq!(result.blocks[0], Block::ToolResult { tool_call_id: "t1".into(), text: "no matches\n[image]".into(), is_error: true });
    }

    #[test]
    fn unknown_or_broken_lines_are_skipped() {
        for line in [
            "",
            "not json",
            "{\"type\":\"user\"",
            r#"{"type":"api-request","params":{}}"#,
            r#"{"type":"some-future-record","message":{"content":"x"}}"#,
            r#"{"type":"user","isMeta":true,"message":{"content":"injected"}}"#,
            r#"{"type":"assistant","isSidechain":true,"message":{"content":[{"type":"text","text":"sub"}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"hologram","data":1}]}}"#,
            r#"{"type":"assistant","message":"not an object"}"#,
            r#"[1,2,3]"#,
        ] {
            assert!(parse_line(line, "s").is_none(), "{line}");
        }
    }

    #[test]
    fn lists_sessions_newest_first_and_reads_messages() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join(project_slug(Path::new("/work/app")));
        std::fs::create_dir_all(&project).unwrap();
        assert_eq!(project.file_name().unwrap(), "-work-app");
        std::fs::write(project.join("old.jsonl"), format!("{USER}\n")).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(project.join("new.jsonl"), format!("garbage\n{USER}\n{ASSISTANT}\n{RESULT}\n{{\"type\":\"ai-title\",\"aiTitle\":\"Fix login\"}}\n")).unwrap();
        std::fs::write(project.join("notes.txt"), "ignored").unwrap();

        let all = list_sessions(root.path(), None).unwrap();
        assert_eq!(all.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["new", "old"]);
        assert_eq!(all[0].title.as_deref(), Some("Fix login"));
        assert_eq!(all[1].title.as_deref(), Some("fix the login bug"));
        assert_eq!(first_prompt(&project.join("new.jsonl")).unwrap().as_deref(), Some("fix the login bug"));
        assert_eq!((all[0].cwd.as_deref(), all[0].branch.as_deref()), (Some("/work/app"), Some("main")));
        assert_eq!(list_sessions(root.path(), Some(Path::new("/work/app"))).unwrap().len(), 2);
        assert!(list_sessions(root.path(), Some(Path::new("/elsewhere"))).unwrap().is_empty());
        assert!(list_sessions(&root.path().join("missing"), None).unwrap().is_empty());

        let path = find_transcript(root.path(), "new").unwrap().unwrap();
        assert_eq!(read_messages(&path).unwrap().len(), 3);
        assert!(find_transcript(root.path(), "nope").unwrap().is_none());
        assert!(find_transcript(root.path(), "../etc/passwd").is_err());
    }

    /// `n` assistant records with ids `m0..`, each about `pad` bytes.
    fn long_transcript(n: usize, pad: usize) -> String {
        let filler = "x".repeat(pad);
        (0..n).map(|i| format!("{{\"type\":\"assistant\",\"uuid\":\"m{i}\",\"sessionId\":\"s1\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"{filler}\"}}]}}}}\n")).collect()
    }

    #[tokio::test]
    async fn a_transcript_larger_than_one_read_is_followed_whole_and_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        // 5 MB in 1 KB records, and one record longer than a whole read.
        let big_line = long_transcript(1, 3 * FOLLOW_CHUNK as usize).replace("\"m0\"", "\"big\"");
        std::fs::write(&path, format!("{}{big_line}{}", long_transcript(5000, 1000), long_transcript(3, 10).replace("\"uuid\":\"m", "\"uuid\":\"z"))).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() > 5 * FOLLOW_CHUNK);
        let started = std::time::Instant::now();
        let ids: Vec<String> = follow(path.clone(), FollowFrom::Start).take(5004).map(|m| m.id.unwrap()).collect().await;
        // The pieces follow each other without the poll's wait in between.
        assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
        assert_eq!((ids[0].as_str(), ids[4999].as_str(), ids[5000].as_str(), ids[5003].as_str()), ("m0", "m4999", "big", "z2"));
        assert_eq!(read_messages(&path).unwrap().len(), 5004);
    }

    #[tokio::test]
    async fn a_tail_starts_at_the_first_whole_line_in_it_and_then_follows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        let text = long_transcript(100, 1000);
        std::fs::write(&path, &text).unwrap();
        let record = text.len() as u64 / 100;
        // Two and a half records from the end: the half is dropped, never parsed as a record.
        let mut stream = follow(path.clone(), FollowFrom::Tail(record * 5 / 2));
        let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        let mut ids = Vec::new();
        for _ in 0..2 {
            ids.push(tokio::time::timeout(Duration::from_secs(5), stream.next()).await.unwrap().unwrap().id.unwrap());
        }
        writeln!(file, "{RESULT}").unwrap();
        ids.push(tokio::time::timeout(Duration::from_secs(5), stream.next()).await.unwrap().unwrap().id.unwrap());
        assert_eq!(ids, ["m98", "m99", "u2"]);
        assert_eq!(tail_messages(&path, record * 5 / 2).unwrap().iter().map(|m| m.id.clone().unwrap()).collect::<Vec<_>>(), ["m98", "m99", "u2"]);
        // A tail longer than the file is the whole file, first line included.
        assert_eq!(tail_messages(&path, u64::MAX).unwrap().len(), 101);
        assert_eq!(follow(path.clone(), FollowFrom::Tail(u64::MAX)).take(1).next().await.unwrap().id.as_deref(), Some("m0"));
    }

    #[tokio::test]
    async fn follow_yields_new_messages_as_the_file_grows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        std::fs::write(&path, format!("{USER}\n")).unwrap();
        let mut stream = follow(path.clone(), FollowFrom::End);
        tokio::time::sleep(Duration::from_millis(50)).await;

        let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        let (first_half, second_half) = ASSISTANT.split_at(40);
        write!(file, "{first_half}").unwrap(); // a half-written line must not be parsed yet
        file.flush().unwrap();
        assert!(tokio::time::timeout(Duration::from_millis(600), stream.next()).await.is_err());
        writeln!(file, "{second_half}\n{{\"type\":\"future-thing\"}}\n{RESULT}").unwrap();

        async fn next(s: &mut ReceiverStream<Message>) -> Message {
            tokio::time::timeout(Duration::from_secs(5), s.next()).await.unwrap().unwrap()
        }
        assert_eq!(next(&mut stream).await.id.as_deref(), Some("a1"));
        assert_eq!(next(&mut stream).await.id.as_deref(), Some("u2"));

        // Truncation restarts from the top.
        std::fs::write(&path, format!("{USER}\n")).unwrap();
        assert_eq!(next(&mut stream).await.id.as_deref(), Some("u1"));
    }
}
