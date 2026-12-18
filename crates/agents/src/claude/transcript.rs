//! Reads Claude Code transcripts (`~/.claude/projects/<slug>/<session-id>.jsonl`) for display.
//!
//! The format is internal to Claude Code and changes between versions, so this parser is
//! display-only and defensive: a line that is not JSON, or a record type it does not know,
//! is skipped and never an error. Nothing here is a source of truth.
use crate::types::{Block, Message, Role, SessionSummary, TodoItem, TodoStatus, ToolDetail};
use anyhow::{Context, Result};
use cockpit_core::sessions::SessionService;
use cockpit_core::tools::Builtin;
use cockpit_core::types::Harness;
use cockpit_core::Db;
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

/// A session's transcript: the path its row recorded (hooks report it) when that file is there, else found by
/// scanning the project folders under `root`. Prefer this over `find_transcript` wherever the database is at hand:
/// the scan reads every project folder.
pub fn locate_transcript(db: &Db, root: &Path, session_id: &str) -> Result<Option<PathBuf>> {
    let recorded = SessionService::new(db).get(session_id)?.and_then(|s| s.transcript_path).map(PathBuf::from).filter(|p| p.is_file());
    match recorded {
        Some(path) => Ok(Some(path)),
        None => find_transcript(root, session_id),
    }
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
    /// The last thing the agent said, trimmed to a couple of lines. After a blocking `Stop` hook the answer stays what
    /// was said before the block; with nothing said before it, the reply to the hook is the answer.
    pub last_reply: Option<String>,
    /// The uuid of the last assistant record, whatever it held: which message the transcript has been written up to.
    pub last_assistant: Option<String>,
}

const LAST_REPLY_CHARS: usize = 280;

#[derive(Default)]
struct Scan {
    title: Option<String>,
    custom_title: bool,
    last_reply: Option<String>,
    /// A `Stop` hook blocked the turn and the agent has not worked since.
    stop_blocked: bool,
    /// The agent has said something in this turn (since the last prompt): the reply to a block is then not the answer.
    turn_answered: bool,
    last_assistant: Option<String>,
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
            if scan.first_prompt.is_none() && m.role == Role::User {
                // What the user typed, without blocks the harness or the app added (a project's brief comes after it).
                let typed: Vec<&str> = m.blocks.iter().filter_map(|b| if let Block::Text { text } = b { Some(text.as_str()) } else { None }).filter(|t| !t.trim().is_empty() && !t.trim_start().starts_with('<')).collect();
                if !typed.is_empty() {
                    scan.first_prompt = Some(truncate(&typed.join(" ").split_whitespace().collect::<Vec<_>>().join(" "), SUMMARY_CHARS));
                }
            }
            if m.role == Role::Assistant {
                scan.last_assistant = m.id.clone().or(scan.last_assistant.take());
            }
            if m.blocks.iter().any(|b| matches!(b, Block::StopHookBlock { .. })) {
                scan.stop_blocked = true;
            } else if m.blocks.iter().any(|b| matches!(b, Block::ToolCall { .. })) {
                scan.stop_blocked = false;
            } else if m.role == Role::User && !said.trim().is_empty() {
                (scan.stop_blocked, scan.turn_answered) = (false, false);
            }
            if m.role == Role::Assistant && !said.trim().is_empty() && !(scan.stop_blocked && scan.turn_answered) {
                scan.last_reply = Some(truncate(&said.split_whitespace().collect::<Vec<_>>().join(" "), LAST_REPLY_CHARS));
                scan.turn_answered = true;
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
    Ok(Names { title: scan.title, first_prompt: scan.first_prompt, last_reply: scan.last_reply, last_assistant: scan.last_assistant })
}

/// Every displayable message in a transcript, in file order.
/// Read a line at a time: a transcript can be over 100 MB, and only its messages are kept.
pub fn read_messages(path: &Path) -> Result<Vec<Message>> {
    read_messages_at(path, None)
}

/// `read_messages` for a conversation that may have been rewound and not continued yet.
/// The file is read twice, a line at a time: once for how its records link (`Link`, a few strings
/// each), once for the messages on the live branch. Nothing the size of the file is held.
pub fn read_messages_at(path: &Path, rewound: Option<&RewindPoint>) -> Result<Vec<Message>> {
    let session_id = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_owned();
    let mut links = Vec::new();
    each_line(path, |line| links.push(Link::of_line(line)))?;
    let live = live_branch(&links, rewound);
    drop(links);
    let (mut at, mut messages) = (0, Vec::new());
    each_line(path, |line| {
        // A line written since the first pass continues the branch.
        if live.get(at).copied().unwrap_or(true) {
            messages.extend(parse_line(&String::from_utf8_lossy(line), &session_id));
        }
        at += 1;
    })?;
    Ok(messages)
}

/// The thread of the subagent an `Agent` tool call (`tool_use_id`) started, read from the file Claude
/// Code keeps it in: `<session>/subagents/agent-<agentId>.jsonl` next to the session's transcript.
/// Empty when there is no such file (the call is not a subagent, or the transcript predates the layout).
pub fn read_subagent_messages(transcript: &Path, tool_use_id: &str) -> Result<Vec<Message>> {
    let Some(path) = subagent_file(transcript, tool_use_id)? else { return Ok(Vec::new()) };
    let session_id = transcript.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_owned();
    let mut messages = Vec::new();
    // A subagent thread is not rewound: every line is on it.
    each_line(&path, |line| {
        if let Ok(record) = serde_json::from_slice::<Value>(line) {
            messages.extend(parse_record_in(&record, &session_id, true));
        }
    })?;
    Ok(messages)
}

/// The subagent file for an `Agent` tool call. Each `agent-<id>.meta.json` names the `toolUseId` that
/// started it; without one, the call's result in the parent transcript names the `agentId`.
fn subagent_file(transcript: &Path, tool_use_id: &str) -> Result<Option<PathBuf>> {
    let dir = transcript.with_extension("").join("subagents");
    let Ok(entries) = std::fs::read_dir(&dir) else { return Ok(None) };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(stem) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".meta.json")) else { continue };
        let Ok(meta) = std::fs::read(&path) else { continue };
        let Ok(meta) = serde_json::from_slice::<Value>(&meta) else { continue };
        if meta.get("toolUseId").and_then(Value::as_str) == Some(tool_use_id) {
            let file = dir.join(format!("{stem}.jsonl"));
            return Ok(file.is_file().then_some(file));
        }
    }
    let needle = format!("\"tool_use_id\":\"{tool_use_id}\"");
    let mut agent_id = None;
    each_line(transcript, |line| {
        if agent_id.is_some() || !line.windows(needle.len()).any(|w| w == needle.as_bytes()) {
            return;
        }
        let Ok(record) = serde_json::from_slice::<Value>(line) else { return };
        let answers = record.pointer("/message/content").and_then(Value::as_array).is_some_and(|c| c.iter().any(|b| b.get("tool_use_id").and_then(Value::as_str) == Some(tool_use_id)));
        if answers {
            agent_id = record.pointer("/toolUseResult/agentId").and_then(Value::as_str).map(str::to_owned);
        }
    })?;
    Ok(agent_id
        .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .map(|id| dir.join(format!("agent-{id}.jsonl")))
        .filter(|file| file.is_file()))
}

/// The images and documents of the last user message that has any (what the user pasted into the
/// chat), as Claude got them. Empty when there is none.
pub fn last_user_attachments(path: &Path) -> Result<Vec<crate::types::Attachment>> {
    let mut last = Vec::new();
    each_line(path, |line| {
        // Most lines carry no pasted file; only those are parsed.
        if !line.windows(8).any(|w| w == b"\"base64\"") {
            return;
        }
        let Ok(record) = serde_json::from_slice::<Value>(line) else { return };
        let flag = |k: &str| record.get(k).and_then(Value::as_bool).unwrap_or(false);
        if record.get("type").and_then(Value::as_str) != Some("user") || flag("isSidechain") || flag("isMeta") {
            return;
        }
        let Some(Value::Array(blocks)) = record.pointer("/message/content") else { return };
        let found: Vec<crate::types::Attachment> = blocks
            .iter()
            .filter(|b| matches!(b.get("type").and_then(Value::as_str), Some("image" | "document")))
            .filter_map(|b| {
                let source = b.get("source").filter(|s| s.get("type").and_then(Value::as_str) == Some("base64"))?;
                Some(crate::types::Attachment { media_type: source.get("media_type")?.as_str()?.to_owned(), data: source.get("data")?.as_str()?.to_owned(), name: None })
            })
            .collect();
        if !found.is_empty() {
            last = found;
        }
    })?;
    Ok(last)
}

/// Calls `f` with every line of the file, holding one line at a time.
fn each_line(path: &Path, mut f: impl FnMut(&[u8])) -> Result<()> {
    use std::io::BufRead;
    let file = std::fs::File::open(path).with_context(|| format!("read transcript {}", path.display()))?;
    let mut reader = std::io::BufReader::with_capacity(64 * 1024, file);
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line).with_context(|| format!("read transcript {}", path.display()))? == 0 {
            return Ok(());
        }
        f(&line);
    }
}

/// A `pr-link` record: Claude Code writes one when the session opens a pull request or pushes to one
/// (`{"type":"pr-link","sessionId","prNumber","prUrl","prRepository","timestamp"}`).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrLinkRecord {
    pub pr_url: String,
    pub timestamp: Option<String>,
}

/// The `pr-link` records of the transcript's complete lines after byte `offset`, and the offset to read from next time
/// (a line still being written is left for then). A file shorter than `offset` was rewritten and is read from its start.
pub fn pr_links_after(path: &Path, offset: u64) -> Result<(Vec<PrLinkRecord>, u64)> {
    let mut file = std::fs::File::open(path).with_context(|| format!("read transcript {}", path.display()))?;
    let len = file.metadata().with_context(|| format!("read transcript {}", path.display()))?.len();
    let start = if len < offset { 0 } else { offset };
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).with_context(|| format!("read transcript {}", path.display()))?;
    let Some(end) = bytes.iter().rposition(|b| *b == b'\n') else { return Ok((vec![], start)) };
    let mut links = vec![];
    for line in bytes[..end].split(|b| *b == b'\n') {
        // Every record is a JSON object with a `type`; the others are not ours to read here.
        let Ok(record) = serde_json::from_slice::<Value>(line) else { continue };
        if record.get("type").and_then(Value::as_str) == Some("pr-link") {
            links.push(serde_json::from_value(record).with_context(|| format!("a pr-link record of {} has no prUrl", path.display()))?);
        }
    }
    Ok((links, start + end as u64 + 1))
}

fn read_records(path: &Path) -> Result<Vec<Value>> {
    let bytes = std::fs::read(path).with_context(|| format!("read transcript {}", path.display()))?;
    Ok(String::from_utf8_lossy(&bytes).lines().filter_map(|line| serde_json::from_str(line.trim()).ok()).collect())
}

fn record_parent<'a>(record: &'a Value) -> Option<&'a str> {
    ["parentUuid", "logicalParentUuid"].iter().find_map(|k| record.get(*k).and_then(Value::as_str))
}

/// Which records belong to the conversation as it stands. A transcript is a tree: every record
/// names its parent, and resuming from an earlier entry (a conversation rewind) appends a new branch
/// and leaves the old one in the file. The live branch is the chain from the last record up to the
/// root, plus what hangs off it sideways: the other tool calls of a response that made several at
/// once, and their results. Records that name no parent (older transcripts, a compaction boundary)
/// continue with the record before them. Records with no uuid cannot be placed and are kept.
///
/// A conversation that was rewound and not continued yet has nothing new in its file: `rewound`
/// names the entry it now ends at, and holds for as long as the file still ends where it did then.
fn on_live_branch(records: &[Value], rewound: Option<&RewindPoint>) -> Vec<bool> {
    live_branch(&records.iter().map(Link::of).collect::<Vec<_>>(), rewound)
}

/// What `live_branch` needs of one record: how it links to the others, without its content.
#[derive(Debug, Default)]
struct Link {
    uuid: Option<String>,
    parent: Option<String>,
    sidechain: bool,
    assistant: bool,
    /// A user record that carries a tool result.
    tool_result: bool,
    /// The API response an assistant record is part of.
    response: Option<String>,
}

impl Link {
    fn of(record: &Value) -> Self {
        let kind = |k: &str| record.get("type").and_then(Value::as_str) == Some(k);
        Self {
            uuid: record.get("uuid").and_then(Value::as_str).map(str::to_owned),
            parent: record_parent(record).map(str::to_owned),
            sidechain: record.get("isSidechain").and_then(Value::as_bool).unwrap_or(false),
            assistant: kind("assistant"),
            tool_result: kind("user") && record.pointer("/message/content").and_then(Value::as_array).is_some_and(|c| c.iter().any(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))),
            response: record.pointer("/message/id").and_then(Value::as_str).map(str::to_owned),
        }
    }

    /// A line that is not a record links to nothing: it cannot be placed and is kept (it shows nothing).
    fn of_line(line: &[u8]) -> Self {
        serde_json::from_str::<Value>(String::from_utf8_lossy(line).trim()).map(|record| Self::of(&record)).unwrap_or_default()
    }
}

fn live_branch(records: &[Link], rewound: Option<&RewindPoint>) -> Vec<bool> {
    let linked = |i: usize| records[i].uuid.is_some() && !records[i].sidechain;
    let position: std::collections::HashMap<&str, usize> = records.iter().enumerate().filter_map(|(i, r)| Some((r.uuid.as_deref()?, i))).collect();
    let parent_of = |i: usize| records[i].parent.as_deref().and_then(|p| position.get(p).copied()).filter(|j| *j < i);
    let mut keep = vec![false; records.len()];
    let mut at = (0..records.len()).rev().find(|i| linked(*i));
    if let (Some(point), Some(last)) = (rewound, at) {
        if records[last].uuid.as_deref() == Some(point.old_leaf.as_str()) {
            at = position.get(point.resume_at.as_str()).copied().or(at);
        }
    }
    while let Some(i) = at {
        keep[i] = true;
        at = parent_of(i).or_else(|| (0..i).rev().find(|j| linked(*j)));
    }
    let responses: std::collections::HashSet<&str> = records.iter().zip(&keep).filter(|(r, keep)| **keep && r.assistant).filter_map(|(r, _)| r.response.as_deref()).collect();
    for i in 0..records.len() {
        if keep[i] {
            continue;
        }
        let record = &records[i];
        keep[i] = !linked(i) || (record.assistant && record.response.as_deref().is_some_and(|id| responses.contains(id))) || (record.tool_result && parent_of(i).is_some_and(|j| keep[j]));
    }
    keep
}

/// Where a conversation was rewound to, until its next message is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewindPoint {
    /// The entry the conversation now ends at.
    pub resume_at: String,
    /// The last entry of the file when it was rewound. A file that ends elsewhere has moved on.
    pub old_leaf: String,
}

/// The uuid of the transcript's last conversation entry.
pub fn leaf(path: &Path) -> Result<Option<String>> {
    Ok(read_records(path)?.iter().rev().find(|r| r.get("uuid").is_some() && !r.get("isSidechain").and_then(Value::as_bool).unwrap_or(false)).and_then(|r| r.get("uuid")?.as_str().map(str::to_owned)))
}

/// A prompt the session can be rewound to.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct Checkpoint {
    /// The prompt's uuid: what `rewind` takes.
    pub message_id: String,
    pub prompt: String,
    pub timestamp: Option<String>,
    /// Claude Code backed up files for this prompt, so they can be restored to how they were when it
    /// was sent. `false` for prompts sent before checkpointing was on (or from a terminal without it).
    pub files: bool,
    /// The entry before the prompt: where the conversation resumes when it is rewound to here.
    /// `None` for the first prompt of a session, which cannot be rewound past.
    pub resume_at: Option<String>,
}

/// The prompts of the conversation as it stands, oldest first.
pub fn checkpoints(path: &Path, rewound: Option<&RewindPoint>) -> Result<Vec<Checkpoint>> {
    let records = read_records(path)?;
    let live = on_live_branch(&records, rewound);
    let text = |r: &Value, k: &str| r.get(k).and_then(Value::as_str).map(str::to_owned);
    let backed_up: std::collections::HashSet<&str> = records.iter().filter(|r| r.get("type").and_then(Value::as_str) == Some("file-history-snapshot")).filter_map(|r| r.get("messageId").and_then(Value::as_str)).collect();
    // Hook output and other attachments sit between a prompt and the entry it answers: the
    // conversation resumes from the last chat entry before the prompt.
    let chat = |r: &Value| matches!(r.get("type").and_then(Value::as_str), Some("user" | "assistant"));
    Ok(records
        .iter()
        .enumerate()
        .filter(|(i, _)| live[*i])
        .filter_map(|(i, record)| {
            let prompt = prompt_text(record)?;
            let message_id = text(record, "uuid")?;
            let resume_at = (0..i).rev().find(|j| live[*j] && chat(&records[*j]) && records[*j].get("uuid").is_some() && !records[*j].get("isSidechain").and_then(Value::as_bool).unwrap_or(false)).and_then(|j| text(&records[j], "uuid"));
            Some(Checkpoint { files: backed_up.contains(message_id.as_str()), message_id, prompt: truncate(&crate::inspect::transcript::as_typed(&prompt).split_whitespace().collect::<Vec<_>>().join(" "), 200), timestamp: text(record, "timestamp"), resume_at })
        })
        .collect())
}

/// What the user typed, for a record that is one of their prompts (not a tool result, not injected context).
fn prompt_text(record: &Value) -> Option<String> {
    let flag = |k: &str| record.get(k).and_then(Value::as_bool).unwrap_or(false);
    if record.get("type")?.as_str()? != "user" || flag("isSidechain") || flag("isMeta") {
        return None;
    }
    let text = match record.pointer("/message/content")? {
        Value::String(s) => s.clone(),
        Value::Array(blocks) if !blocks.iter().any(|b| b.get("type").and_then(Value::as_str) == Some("tool_result")) => {
            blocks.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n")
        }
        _ => return None,
    };
    (!text.trim().is_empty() && !text.starts_with("<local-command-")).then_some(text)
}

/// The session's checklist as it stands after these messages: the last `TodoWrite` list, or the
/// task list built up by `TaskCreate` / `TaskUpdate` calls.
pub fn checklist(messages: &[Message]) -> Vec<TodoItem> {
    let mut items: Vec<TodoItem> = Vec::new();
    let status = |v: Option<&Value>| v.and_then(Value::as_str).and_then(|s| s.parse::<TodoStatus>().ok());
    for block in messages.iter().flat_map(|m| &m.blocks) {
        match block {
            Block::ToolCall { name, input, .. } if Builtin::from_name(name) == Some(Builtin::TodoWrite) => {
                if let Some(todos) = input.get("todos").and_then(Value::as_array) {
                    items = todos.iter().filter_map(todo_item).collect();
                }
            }
            // The result of a create names the new task's id; an update's input says what changed.
            Block::ToolCall { name, input, .. } if Builtin::from_name(name) == Some(Builtin::TaskUpdate) => {
                let Some(id) = input.get("taskId").and_then(Value::as_str) else { continue };
                if input.get("status").and_then(Value::as_str) == Some("deleted") {
                    items.retain(|t| t.id.as_deref() != Some(id));
                } else if let Some(item) = items.iter_mut().find(|t| t.id.as_deref() == Some(id)) {
                    item.status = status(input.get("status")).unwrap_or(item.status);
                    if let Some(subject) = input.get("subject").and_then(Value::as_str) {
                        item.content = subject.to_owned();
                    }
                    if let Some(active) = input.get("activeForm").and_then(Value::as_str) {
                        item.active_form = Some(active.to_owned());
                    }
                }
            }
            Block::ToolResult { detail: Some(ToolDetail::Todos { todos }), .. } => items = todos.clone(),
            Block::ToolResult { detail: Some(ToolDetail::TaskChange { id, content, status }), .. } => match items.iter_mut().find(|t| t.id.as_deref() == Some(id.as_str())) {
                Some(item) => {
                    item.status = status.unwrap_or(item.status);
                    if let Some(content) = content {
                        item.content = content.clone();
                    }
                }
                None => items.push(TodoItem { id: Some(id.clone()), content: content.clone().unwrap_or_default(), status: status.unwrap_or(TodoStatus::Pending), active_form: None }),
            },
            _ => {}
        }
    }
    items
}

fn todo_item(todo: &Value) -> Option<TodoItem> {
    let text = |k: &str| todo.get(k).and_then(Value::as_str).map(str::to_owned);
    Some(TodoItem {
        id: text("id").or_else(|| text("taskId")),
        content: text("content").or_else(|| text("subject"))?,
        status: text("status").and_then(|s| s.parse().ok()).unwrap_or(TodoStatus::Pending),
        active_form: text("activeForm"),
    })
}

/// A tool's structured output (`tool_use_result` / `toolUseResult`) in the shape the UI draws.
pub fn tool_detail(result: &Value) -> Option<ToolDetail> {
    /// A structured result with no shape of its own is passed on whole only when it is small.
    const OTHER_MAX_BYTES: usize = 8 * 1024;
    let fields = result.as_object()?;
    let text = |k: &str| fields.get(k).and_then(Value::as_str).map(str::to_owned);
    if let (Some(file_path), Some(patch)) = (text("filePath"), fields.get("structuredPatch")) {
        let created = fields.get("type").and_then(Value::as_str) == Some("create") || (fields.contains_key("originalFile") && fields["originalFile"].is_null());
        return Some(ToolDetail::FileChange {
            file_path,
            created,
            hunks: serde_json::from_value(patch.clone()).unwrap_or_default(),
            old_string: text("oldString"),
            new_string: text("newString"),
            content: if created { text("content") } else { None },
        });
    }
    if let Some(todos) = fields.get("newTodos").or_else(|| fields.get("tasks")).and_then(Value::as_array) {
        return Some(ToolDetail::Todos { todos: todos.iter().filter_map(todo_item).collect() });
    }
    if let Some(task) = fields.get("task").filter(|t| t.get("id").is_some()) {
        let id = task.get("id").map(|id| id.as_str().map(str::to_owned).unwrap_or_else(|| id.to_string()))?;
        return Some(ToolDetail::TaskChange { id, content: task.get("subject").and_then(Value::as_str).map(str::to_owned), status: task.get("status").and_then(Value::as_str).and_then(|s| s.parse().ok()) });
    }
    if let Some(id) = text("taskId") {
        let status = fields.get("statusChange").and_then(|c| c.get("to")).and_then(Value::as_str).and_then(|s| s.parse().ok());
        return Some(ToolDetail::TaskChange { id, content: None, status });
    }
    if let Some(stdout) = text("stdout") {
        return Some(ToolDetail::Command { stdout, stderr: text("stderr").unwrap_or_default(), interrupted: fields.get("interrupted").and_then(Value::as_bool).unwrap_or(false), background_task_id: text("backgroundTaskId") });
    }
    (result.to_string().len() <= OTHER_MAX_BYTES).then(|| ToolDetail::Other { raw: result.clone() })
}

/// `normalize_content`, with the record's structured tool result attached to its tool-result block.
pub fn normalize_with_result(content: &Value, tool_use_result: Option<&Value>) -> Vec<Block> {
    let mut blocks = normalize_content(content);
    let detail = tool_use_result.and_then(tool_detail);
    let mut results = blocks.iter_mut().filter_map(|b| if let Block::ToolResult { detail, .. } = b { Some(detail) } else { None });
    // One record holds one tool result; with more than one there is no telling whose the output is.
    if let (Some(slot), None) = (results.next(), results.next()) {
        *slot = detail;
    }
    blocks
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
    let records: Vec<Value> = whole_lines.lines().filter_map(|line| serde_json::from_str(line.trim()).ok()).collect();
    let live = on_live_branch(&records, None);
    Ok(records.iter().zip(live).filter(|(_, live)| *live).filter_map(|(record, _)| parse_record(record, &session_id)).collect())
}

/// One JSONL line → a message, or `None` for anything that is not a displayable chat record.
pub fn parse_line(line: &str, session_id: &str) -> Option<Message> {
    let record: Value = serde_json::from_str(line.trim()).ok()?;
    parse_record(&record, session_id)
}

fn parse_record(record: &Value, session_id: &str) -> Option<Message> {
    parse_record_in(record, session_id, false)
}

/// `parse_record`; `subagent` reads a subagent's own file, where every record is a sidechain one.
fn parse_record_in(record: &Value, session_id: &str, subagent: bool) -> Option<Message> {
    let role = match record.get("type")?.as_str()? {
        "user" => Role::User,
        "assistant" => Role::Assistant,
        // What a local slash command printed (`/context`, `/cost`): newer Claude Code stores it as a system
        // record, older as a user message. Both read as the user-side `<local-command-stdout>` text.
        "system" if record.get("subtype").and_then(Value::as_str) == Some("local_command") => {
            let content = record.get("content")?.as_str()?;
            if !content.starts_with("<local-command-stdout>") {
                return None;
            }
            let text = |k: &str| record.get(k).and_then(Value::as_str).map(str::to_owned);
            return Some(Message {
                id: text("uuid"),
                session_id: text("sessionId").unwrap_or_else(|| session_id.to_owned()),
                role: Role::User,
                blocks: vec![Block::Text { text: content.to_owned() }],
                timestamp: text("timestamp"),
            });
        }
        "attachment" => return queued_prompt(record, session_id).or_else(|| stop_hook_block(record, session_id)),
        _ => return None, // system, api-request, queue-operation, file-history-snapshot, ...
    };
    let flag = |k: &str| record.get(k).and_then(Value::as_bool).unwrap_or(false);
    if (flag("isSidechain") && !subagent) || flag("isMeta") || flag("isCompactSummary") {
        return None; // subagent threads, injected context and the summary a compaction leaves for the model are not part of the visible conversation
    }
    let blocks = normalize_with_result(record.get("message")?.get("content")?, record.get("toolUseResult"));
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

/// A `Stop` hook that refused to let the turn end: Claude Code records it as a `hook_blocking_error` attachment
/// (and a `stop_hook_summary` system record, which carries nothing more the UI needs).
fn stop_hook_block(record: &Value, session_id: &str) -> Option<Message> {
    let attachment = record.get("attachment")?;
    if attachment.get("type")?.as_str()? != "hook_blocking_error" || attachment.get("hookEvent")?.as_str()? != "Stop" {
        return None;
    }
    let error = attachment.get("blockingError")?;
    let field = |k: &str| error.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
    let text = |k: &str| record.get(k).and_then(Value::as_str).map(str::to_owned);
    Some(Message {
        id: text("uuid"),
        session_id: text("sessionId").unwrap_or_else(|| session_id.to_owned()),
        role: Role::System,
        blocks: vec![Block::StopHookBlock { command: field("command"), reason: field("blockingError") }],
        timestamp: text("timestamp"),
    })
}

/// A message the user sent while a turn ran. Claude Code takes it into the running turn and stores it only as a
/// `queued_command` attachment, never as a `user` record, so without this it never shows in the conversation.
/// Only the user's own prompts: a peer's message or a task notification (`origin.kind` set, or `commandMode`
/// `task-notification`) is context for the model, not something the user said.
fn queued_prompt(record: &Value, session_id: &str) -> Option<Message> {
    let attachment = record.get("attachment")?;
    if attachment.get("type")?.as_str()? != "queued_command" || attachment.get("commandMode")?.as_str()? != "prompt" {
        return None;
    }
    let flag = |v: &Value, k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
    let human = match attachment.get("origin").and_then(|o| o.get("kind")).and_then(Value::as_str) {
        None | Some("human") => true,
        Some(_) => false,
    };
    if !human || flag(attachment, "isMeta") || flag(record, "isSidechain") {
        return None;
    }
    let blocks = normalize_content(attachment.get("prompt")?);
    if blocks.is_empty() {
        return None;
    }
    let text = |k: &str| record.get(k).and_then(Value::as_str).map(str::to_owned);
    Some(Message { id: text("uuid"), session_id: text("sessionId").unwrap_or_else(|| session_id.to_owned()), role: Role::User, blocks, timestamp: text("timestamp") })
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
            detail: None,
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
    follow_at(path, from, None)
}

/// `follow` for a conversation that may have been rewound and not continued yet.
pub fn follow_at(path: PathBuf, from: FollowFrom, rewound: Option<RewindPoint>) -> ReceiverStream<Message> {
    follow_with(path, from, rewound, None)
}

/// The file offset at each of a follower's poll waits, for tests to see where it waited.
type Waits = Option<std::sync::Arc<std::sync::Mutex<Vec<u64>>>>;

fn follow_with(path: PathBuf, from: FollowFrom, rewound: Option<RewindPoint>, waits: Waits) -> ReceiverStream<Message> {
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
        // The file as it is when the follow starts is filtered to the conversation's live branch
        // (see `on_live_branch`): `live` says which of its lines, counted from `offset`, are on it.
        // What is appended afterwards continues that branch. `FollowFrom::End` reads nothing old.
        let mut scan = from != FollowFrom::End;
        let (mut live, mut line_no): (Vec<bool>, usize) = (Vec::new(), 0);
        loop {
            if std::mem::take(&mut scan) {
                live = live_branch(&scan_links(&path, offset, skip_line).await, rewound.as_ref());
                line_no = 0;
            }
            let mut more = false;
            match read_from(&path, offset, FOLLOW_CHUNK).await {
                Ok(Some((bytes, len))) => {
                    if len < offset {
                        offset = 0; // truncated or replaced: start over
                        partial.clear();
                        skip_line = false;
                        scan = true;
                        continue;
                    }
                    offset += bytes.len() as u64;
                    more = offset < len;
                    partial.extend_from_slice(&bytes);
                    drop(bytes);
                    // Only complete lines are parsed; a half-written last line waits for its newline.
                    let mut done = 0;
                    while let Some(newline) = partial[done..].iter().position(|b| *b == b'\n') {
                        let message = match std::mem::take(&mut skip_line) {
                            true => None,
                            false => {
                                let on_branch = live.get(line_no).copied().unwrap_or(true);
                                line_no += 1;
                                on_branch.then(|| parse_line(&String::from_utf8_lossy(&partial[done..done + newline]), &session_id)).flatten()
                            }
                        };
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
            if let Some(waits) = &waits {
                waits.lock().unwrap().push(offset);
            }
            tokio::select! {
                _ = tx.closed() => return,
                _ = tokio::time::sleep(FOLLOW_POLL) => {}
            }
        }
    });
    ReceiverStream::new(rx)
}

/// How the whole lines from `offset` to the file's end link to each other, read in pieces so that
/// a long transcript is never held at once. Line `n` here is line `n` of a follow from `offset`.
async fn scan_links(path: &Path, mut offset: u64, mut skip_line: bool) -> Vec<Link> {
    let (mut links, mut partial) = (Vec::new(), Vec::new());
    while let Ok(Some((bytes, len))) = read_from(path, offset, FOLLOW_CHUNK).await {
        if bytes.is_empty() {
            break;
        }
        offset += bytes.len() as u64;
        partial.extend_from_slice(&bytes);
        drop(bytes);
        let mut done = 0;
        while let Some(newline) = partial[done..].iter().position(|b| *b == b'\n') {
            if !std::mem::take(&mut skip_line) {
                links.push(Link::of_line(&partial[done..done + newline]));
            }
            done += newline + 1;
        }
        partial.drain(..done);
        if offset >= len {
            break;
        }
    }
    links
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

    /// A session that answered a prompt with two tool calls at once, ran `/context`, and was then
    /// rewound to before `/context` and continued: the shape Claude Code 2.1.337 writes.
    fn rewound_transcript(continued: bool) -> String {
        let mut lines = vec![
            r#"{"type":"user","uuid":"u1","parentUuid":null,"message":{"role":"user","content":"rename it"}}"#,
            r#"{"type":"file-history-snapshot","messageId":"u1","snapshot":{}}"#,
            r#"{"type":"assistant","uuid":"a1","parentUuid":"u1","message":{"id":"msg_1","role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"/w/note.txt"}}]}}"#,
            r#"{"type":"assistant","uuid":"a2","parentUuid":"a1","message":{"id":"msg_1","role":"assistant","content":[{"type":"tool_use","id":"t2","name":"Edit","input":{"file_path":"/w/note.txt"}}]}}"#,
            r#"{"type":"user","uuid":"r2","parentUuid":"a2","toolUseResult":{"filePath":"/w/note.txt","oldString":"hello world","newString":"hello cockpit","originalFile":"hello world\n","structuredPatch":[{"oldStart":1,"oldLines":1,"newStart":1,"newLines":1,"lines":["-hello world","+hello cockpit"]}],"userModified":false,"replaceAll":false},"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t2","content":"updated"}]}}"#,
            r#"{"type":"user","uuid":"r1","parentUuid":"a1","toolUseResult":{"type":"text","file":{"filePath":"/w/note.txt"}},"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"hello world"}]}}"#,
            r#"{"type":"attachment","uuid":"x1","parentUuid":"r1"}"#,
            r#"{"type":"assistant","uuid":"a3","parentUuid":"x1","message":{"id":"msg_2","role":"assistant","content":[{"type":"text","text":"Renamed."}]}}"#,
            r#"{"type":"system","uuid":"s1","parentUuid":"a3","subtype":"stop_hook_summary"}"#,
            r#"{"type":"user","uuid":"u2","parentUuid":"s1","message":{"role":"user","content":"/context"}}"#,
            r#"{"type":"assistant","uuid":"a4","parentUuid":"u2","message":{"id":"msg_3","role":"assistant","content":[{"type":"text","text":"Context Usage"}]}}"#,
        ];
        if continued {
            lines.push(r#"{"type":"user","uuid":"u3","parentUuid":"a3","message":{"role":"user","content":"now undo it"}}"#);
            lines.push(r#"{"type":"assistant","uuid":"a5","parentUuid":"u3","message":{"id":"msg_4","role":"assistant","content":[{"type":"text","text":"Undone."}]}}"#);
        }
        lines.join("\n") + "\n"
    }

    /// What Claude Code 2.1.332 writes when messages arrive during a turn: only an attachment, no `user` record.
    #[test]
    fn a_message_sent_during_a_turn_shows_as_the_users_and_a_notification_or_peer_message_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        let lines = [
            r#"{"type":"user","uuid":"u1","parentUuid":null,"message":{"role":"user","content":"ship it"}}"#,
            r#"{"type":"assistant","uuid":"a1","parentUuid":"u1","message":{"id":"msg_1","role":"assistant","content":[{"type":"text","text":"Pushing."}]}}"#,
            r#"{"type":"attachment","uuid":"q1","parentUuid":"a1","timestamp":"2026-12-10T19:09:38.701Z","attachment":{"type":"queued_command","prompt":"into pull 7164 instead","commandMode":"prompt","rowSource":"local","hostsOwnTurn":true}}"#,
            r#"{"type":"queue-operation","operation":"remove","content":"into pull 7164 instead"}"#,
            r#"{"type":"attachment","uuid":"q2","parentUuid":"q1","attachment":{"type":"queued_command","prompt":"<task-notification>done</task-notification>","commandMode":"task-notification","origin":{"kind":"task-notification"}}}"#,
            r#"{"type":"attachment","uuid":"q3","parentUuid":"q2","attachment":{"type":"queued_command","prompt":"<agent-message from=\"a1\">report</agent-message>","commandMode":"prompt","origin":{"kind":"peer","from":"a1"},"isMeta":true}}"#,
            r#"{"type":"attachment","uuid":"q4","parentUuid":"q3","attachment":{"type":"queued_command","prompt":"and close the old one","commandMode":"prompt","origin":{"kind":"human"}}}"#,
            r#"{"type":"assistant","uuid":"a2","parentUuid":"q4","message":{"id":"msg_2","role":"assistant","content":[{"type":"text","text":"On 7164."}]}}"#,
        ];
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        let messages = read_messages(&path).unwrap();
        let shown: Vec<(String, Role, String)> = messages.iter().map(|m| (m.id.clone().unwrap(), m.role.clone(), match &m.blocks[0] { Block::Text { text } => text.clone(), other => panic!("{other:?}") })).collect();
        assert_eq!(
            shown,
            [
                ("u1".into(), Role::User, "ship it".into()),
                ("a1".into(), Role::Assistant, "Pushing.".into()),
                ("q1".into(), Role::User, "into pull 7164 instead".into()),
                ("q4".into(), Role::User, "and close the old one".into()),
                ("a2".into(), Role::Assistant, "On 7164.".into()),
            ]
        );
        assert_eq!(messages[2].timestamp.as_deref(), Some("2026-12-10T19:09:38.701Z"));
    }

    #[test]
    fn a_rewound_conversation_reads_without_the_branch_it_left_behind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        let ids = |messages: Vec<Message>| messages.into_iter().map(|m| m.id.unwrap()).collect::<Vec<_>>();
        std::fs::write(&path, rewound_transcript(true)).unwrap();
        // Both tool calls of the one response and both results stay, although only one pair is on the parent chain.
        assert_eq!(ids(read_messages(&path).unwrap()), ["u1", "a1", "a2", "r2", "r1", "a3", "u3", "a5"]);

        // Rewound and not continued yet: the file still ends on the old branch, the stored point says where it stops.
        std::fs::write(&path, rewound_transcript(false)).unwrap();
        assert_eq!(ids(read_messages(&path).unwrap()).last().unwrap(), "a4");
        let point = RewindPoint { resume_at: "a3".into(), old_leaf: leaf(&path).unwrap().unwrap() };
        assert_eq!(point.old_leaf, "a4");
        assert_eq!(ids(read_messages_at(&path, Some(&point)).unwrap()), ["u1", "a1", "a2", "r2", "r1", "a3"]);
        let prompts = checkpoints(&path, Some(&point)).unwrap();
        assert_eq!(prompts, [Checkpoint { message_id: "u1".into(), prompt: "rename it".into(), timestamp: None, files: true, resume_at: None }]);
        assert_eq!(checkpoints(&path, None).unwrap()[1], Checkpoint { message_id: "u2".into(), prompt: "/context".into(), timestamp: None, files: false, resume_at: Some("a3".into()) });
        // Once the conversation went on, the file ends elsewhere and the old point no longer applies.
        std::fs::write(&path, rewound_transcript(true)).unwrap();
        assert_eq!(ids(read_messages_at(&path, Some(&point)).unwrap()).last().unwrap(), "a5");
    }

    #[tokio::test]
    async fn follow_from_the_start_skips_the_abandoned_branch_and_then_tails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        std::fs::write(&path, rewound_transcript(true)).unwrap();
        let mut stream = follow(path.clone(), FollowFrom::Start);
        let mut seen = Vec::new();
        for _ in 0..8 {
            seen.push(tokio::time::timeout(Duration::from_secs(5), stream.next()).await.unwrap().unwrap().id.unwrap());
        }
        assert_eq!(seen, ["u1", "a1", "a2", "r2", "r1", "a3", "u3", "a5"]);
        let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, r#"{{"type":"user","uuid":"u4","parentUuid":"a5","message":{{"role":"user","content":"thanks"}}}}"#).unwrap();
        assert_eq!(tokio::time::timeout(Duration::from_secs(5), stream.next()).await.unwrap().unwrap().id.unwrap(), "u4");
    }

    #[test]
    fn structured_tool_results_become_details_and_a_checklist() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        std::fs::write(&path, rewound_transcript(true)).unwrap();
        let messages = read_messages(&path).unwrap();
        let Block::ToolResult { detail: Some(ToolDetail::FileChange { file_path, created, hunks, old_string, .. }), .. } = &messages[3].blocks[0] else { panic!("{:?}", messages[3]) };
        assert_eq!((file_path.as_str(), *created, hunks[0].lines.as_slice(), old_string.as_deref()), ("/w/note.txt", false, ["-hello world".to_owned(), "+hello cockpit".to_owned()].as_slice(), Some("hello world")));
        assert!(matches!(&messages[4].blocks[0], Block::ToolResult { detail: Some(ToolDetail::Other { .. }), .. }));

        use serde_json::json;
        assert!(matches!(tool_detail(&json!({"type": "create", "filePath": "/w/new.txt", "content": "hi\n", "structuredPatch": [], "originalFile": null})), Some(ToolDetail::FileChange { created: true, content: Some(c), .. }) if c == "hi\n"));
        assert!(matches!(tool_detail(&json!({"stdout": "ok", "stderr": "", "interrupted": false})), Some(ToolDetail::Command { stdout, .. }) if stdout == "ok"));
        assert_eq!(tool_detail(&json!("plain text")), None);
        assert_eq!(tool_detail(&json!({"blob": "x".repeat(10_000)})), None);

        let call = |name: &str, input: Value| Block::ToolCall { id: "t".into(), name: name.into(), input_summary: String::new(), input };
        let result = |detail: Value| Block::ToolResult { tool_call_id: "t".into(), text: String::new(), is_error: false, detail: tool_detail(&detail) };
        let message = |blocks: Vec<Block>| Message { id: None, session_id: "s".into(), role: Role::Assistant, blocks, timestamp: None };
        // TodoWrite replaces the list; the task tools build one up.
        let todos = checklist(&[message(vec![call("TodoWrite", json!({"todos": [{"content": "Write tests", "status": "in_progress", "activeForm": "Writing tests"}, {"content": "Ship", "status": "pending", "activeForm": "Shipping"}]}))])]);
        assert_eq!((todos.len(), todos[0].status, todos[0].active_form.as_deref()), (2, TodoStatus::InProgress, Some("Writing tests")));
        let tasks = checklist(&[message(vec![
            result(json!({"task": {"id": "1", "subject": "Read the code"}})),
            result(json!({"task": {"id": "2", "subject": "Fix it"}})),
            call("TaskUpdate", json!({"taskId": "1", "status": "completed"})),
            call("TaskUpdate", json!({"taskId": "2", "status": "deleted"})),
        ])]);
        assert_eq!(tasks, [TodoItem { id: Some("1".into()), content: "Read the code".into(), status: TodoStatus::Completed, active_form: None }]);
    }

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
        assert_eq!(result.blocks[0], Block::ToolResult { tool_call_id: "t1".into(), text: "no matches\n[image]".into(), is_error: true, detail: None });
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
            r#"{"type":"user","isCompactSummary":true,"message":{"content":"This session is being continued from a previous conversation"}}"#,
            r#"{"type":"assistant","isSidechain":true,"message":{"content":[{"type":"text","text":"sub"}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"hologram","data":1}]}}"#,
            r#"{"type":"assistant","message":"not an object"}"#,
            r#"[1,2,3]"#,
        ] {
            assert!(parse_line(line, "s").is_none(), "{line}");
        }
    }

    /// The turn shape of a research report followed by a blocking `Stop` hook and the agent's reply to it.
    fn stop_blocked_transcript(worked_after: bool) -> String {
        let mut lines = vec![
            r#"{"type":"user","uuid":"u1","parentUuid":null,"message":{"role":"user","content":"research it"}}"#.to_owned(),
            r#"{"type":"assistant","uuid":"a1","parentUuid":"u1","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"The report\n\nStandardize on shadcn."}]}}"#.to_owned(),
            r#"{"type":"attachment","uuid":"h1","parentUuid":"a1","timestamp":"2026-12-18T22:12:16.404Z","attachment":{"type":"hook_blocking_error","hookName":"Stop","hookEvent":"Stop","blockingError":{"blockingError":"verify fails (exit 127)","command":"python3 verify.py"}}}"#.to_owned(),
            r#"{"type":"system","uuid":"h2","parentUuid":"h1","subtype":"stop_hook_summary","hookErrors":["verify fails (exit 127)"]}"#.to_owned(),
        ];
        if worked_after {
            lines.push(r#"{"type":"assistant","uuid":"a2","parentUuid":"h2","message":{"id":"m2","role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"npm test"}}]}}"#.to_owned());
        }
        lines.push(r#"{"type":"assistant","uuid":"a3","parentUuid":"h2","message":{"id":"m3","role":"assistant","content":[{"type":"text","text":"The hook failure is unrelated: jest is not installed."}]}}"#.to_owned());
        lines.join("\n") + "\n"
    }

    #[test]
    fn a_blocking_stop_hook_is_a_system_message_and_leaves_the_answer_before_it_as_the_last_reply() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        std::fs::write(&path, stop_blocked_transcript(false)).unwrap();
        let messages = read_messages(&path).unwrap();
        let blocked: Vec<_> = messages.iter().filter(|m| m.role == Role::System).collect();
        assert_eq!(blocked.len(), 1);
        assert_eq!(blocked[0].blocks, vec![Block::StopHookBlock { command: "python3 verify.py".into(), reason: "verify fails (exit 127)".into() }]);
        assert_eq!(names(&path).unwrap().last_reply.as_deref(), Some("The report Standardize on shadcn."));
        // A Stop hook that ran without blocking is not a message.
        assert!(parse_line(r#"{"type":"attachment","uuid":"h","attachment":{"type":"hook_success","hookEvent":"Stop"}}"#, "s").is_none());
    }

    #[test]
    fn with_nothing_said_before_a_blocking_stop_hook_the_reply_to_it_is_the_answer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        let lines = [
            r#"{"type":"user","uuid":"u1","message":{"role":"user","content":"do it"}}"#,
            r#"{"type":"attachment","uuid":"h1","attachment":{"type":"hook_blocking_error","hookEvent":"Stop","blockingError":{"blockingError":"no","command":"v"}}}"#,
            r#"{"type":"assistant","uuid":"a1","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"Reply."}]}}"#,
            r#"{"type":"attachment","uuid":"h2","attachment":{"type":"hook_blocking_error","hookEvent":"Stop","blockingError":{"blockingError":"again","command":"v"}}}"#,
            r#"{"type":"assistant","uuid":"a2","message":{"id":"m2","role":"assistant","content":[{"type":"text","text":"Second reply."}]}}"#,
        ];
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        let names = names(&path).unwrap();
        assert_eq!((names.last_reply.as_deref(), names.last_assistant.as_deref()), (Some("Reply."), Some("a2")));
    }

    #[test]
    fn work_after_a_blocking_stop_hook_makes_what_follows_the_last_reply() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        std::fs::write(&path, stop_blocked_transcript(true)).unwrap();
        assert_eq!(names(&path).unwrap().last_reply.as_deref(), Some("The hook failure is unrelated: jest is not installed."));
    }

    #[test]
    fn reads_what_a_local_command_printed_from_its_system_record() {
        let line = r#"{"type":"system","subtype":"local_command","uuid":"u1","timestamp":"t","content":"<local-command-stdout>## Context Usage</local-command-stdout>"}"#;
        let m = parse_line(line, "s").expect("a /context output is part of the conversation");
        assert_eq!((m.role, m.id.as_deref()), (Role::User, Some("u1")));
        assert!(matches!(&m.blocks[..], [Block::Text { text }] if text.starts_with("<local-command-stdout>## Context Usage")));
        // Other system records stay out.
        assert!(parse_line(r#"{"type":"system","subtype":"local_command","content":"<local-command-caveat>x</local-command-caveat>"}"#, "s").is_none());
        assert!(parse_line(r#"{"type":"system","subtype":"compact_boundary","content":"Conversation compacted"}"#, "s").is_none());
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
        // A project's brief rides with the first prompt as a `<system-reminder>` block: the session is named by what was typed.
        let briefed = r#"{"type":"user","uuid":"u9","sessionId":"s9","cwd":"/work/app","timestamp":"2026-12-06T10:00:00.000Z","message":{"role":"user","content":[{"type":"text","text":"which pull request is this?"},{"type":"text","text":"<system-reminder>\nThis session belongs to my project \"Zebra\".\n</system-reminder>"}]}}"#;
        let briefed_path = root.path().join("briefed.jsonl");
        std::fs::write(&briefed_path, format!("{briefed}\n")).unwrap();
        assert_eq!(first_prompt(&briefed_path).unwrap().as_deref(), Some("which pull request is this?"));
        assert_eq!((all[0].cwd.as_deref(), all[0].branch.as_deref()), (Some("/work/app"), Some("main")));
        assert_eq!(list_sessions(root.path(), Some(Path::new("/work/app"))).unwrap().len(), 2);
        assert!(list_sessions(root.path(), Some(Path::new("/elsewhere"))).unwrap().is_empty());
        assert!(list_sessions(&root.path().join("missing"), None).unwrap().is_empty());

        let path = find_transcript(root.path(), "new").unwrap().unwrap();
        assert_eq!(read_messages(&path).unwrap().len(), 3);
        assert!(find_transcript(root.path(), "nope").unwrap().is_none());
        assert!(find_transcript(root.path(), "../etc/passwd").is_err());
    }

    #[test]
    fn a_recorded_transcript_path_is_used_before_scanning() {
        use cockpit_core::sessions::SessionSeen;
        use cockpit_core::types::{SessionOrigin, SessionState};
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let (empty_root, elsewhere) = (dir.path().join("projects"), dir.path().join("elsewhere"));
        std::fs::create_dir_all(&empty_root).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let recorded = elsewhere.join("s1.jsonl");
        std::fs::write(&recorded, "{}\n").unwrap();
        let seen = |id, path: Option<&str>| SessionService::new(&db).seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin: SessionOrigin::Terminal, state: SessionState::Idle, cwd: None, transcript_path: path }).unwrap();
        seen("s1", Some(recorded.to_str().unwrap()));
        // Nothing under the projects root: only the recorded path can find it.
        assert_eq!(find_transcript(&empty_root, "s1").unwrap(), None);
        assert_eq!(locate_transcript(&db, &empty_root, "s1").unwrap(), Some(recorded.clone()));

        // A recorded file that is gone falls back to the scan.
        std::fs::remove_file(&recorded).unwrap();
        let project = empty_root.join("-work-app");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("s1.jsonl"), "{}\n").unwrap();
        assert_eq!(locate_transcript(&db, &empty_root, "s1").unwrap(), Some(project.join("s1.jsonl")));
        // No row at all: the scan, and its id check.
        assert_eq!(locate_transcript(&db, &empty_root, "nobody").unwrap(), None);
        assert!(locate_transcript(&db, &empty_root, "../x").is_err());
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
        let waits: Waits = Some(Default::default());
        let ids: Vec<String> = follow_with(path.clone(), FollowFrom::Start, None, waits.clone()).take(5004).map(|m| m.id.unwrap()).collect().await;
        // The pieces follow each other without the poll's wait in between: the follower does not
        // wait before it has read to the end of the file (if it has waited at all yet).
        let len = std::fs::metadata(&path).unwrap().len();
        let first_wait = waits.unwrap().lock().unwrap().first().copied();
        assert!(first_wait.is_none_or(|at| at == len), "waited at byte {first_wait:?} of {len}");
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

    /// A session with two `Agent` calls laid out as Claude Code 2.1 writes them: the first subagent has a
    /// `.meta.json` naming its call, the second only the `agentId` in the call's result.
    fn subagent_session() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("s1.jsonl");
        std::fs::write(&transcript, [
            r#"{"type":"assistant","uuid":"a1","parentUuid":null,"sessionId":"s1","message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_A","name":"Agent","input":{"description":"look","prompt":"Look around."}},{"type":"tool_use","id":"toolu_B","name":"Agent","input":{"description":"dig","prompt":"Dig in."}}]}}"#,
            r#"{"type":"user","uuid":"r1","parentUuid":"a1","sessionId":"s1","toolUseResult":{"agentId":"aaa111","status":"completed"},"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_A","content":"done"}]}}"#,
            r#"{"type":"user","uuid":"r2","parentUuid":"a1","sessionId":"s1","toolUseResult":{"agentId":"bbb222","status":"async_launched"},"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_B","content":"launched"}]}}"#,
        ].join("\n") + "\n").unwrap();
        let subagents = dir.path().join("s1").join("subagents");
        std::fs::create_dir_all(&subagents).unwrap();
        std::fs::write(subagents.join("agent-aaa111.meta.json"), r#"{"agentType":"Explore","description":"look","toolUseId":"toolu_A"}"#).unwrap();
        std::fs::write(subagents.join("agent-aaa111.jsonl"), [
            r#"{"parentUuid":null,"isSidechain":true,"agentId":"aaa111","sessionId":"s1","type":"user","uuid":"x1","message":{"role":"user","content":"Look around."}}"#,
            r#"{"parentUuid":"x1","isSidechain":true,"agentId":"aaa111","sessionId":"s1","type":"attachment","uuid":"x2"}"#,
            r#"{"type":"api-request","params":{}}"#,
            r#"{"parentUuid":"x2","isSidechain":true,"agentId":"aaa111","sessionId":"s1","type":"assistant","uuid":"x3","message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_g","name":"Grep","input":{"pattern":"fn main"}}]}}"#,
            r#"{"parentUuid":"x3","isSidechain":true,"agentId":"aaa111","sessionId":"s1","type":"user","uuid":"x4","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_g","content":"src/main.rs:1"}]}}"#,
            r#"{"parentUuid":"x4","isSidechain":true,"agentId":"aaa111","sessionId":"s1","type":"assistant","uuid":"x5","message":{"role":"assistant","content":[{"type":"text","text":"Found it."}]}}"#,
        ].join("\n") + "\n").unwrap();
        std::fs::write(subagents.join("agent-bbb222.jsonl"), r#"{"parentUuid":null,"isSidechain":true,"agentId":"bbb222","sessionId":"s1","type":"user","uuid":"y1","message":{"role":"user","content":"Dig in."}}"#.to_owned() + "\n").unwrap();
        (dir, transcript)
    }

    #[test]
    fn reads_a_subagent_thread_by_the_agent_call_that_started_it() {
        let (_dir, transcript) = subagent_session();
        let ids = |messages: Vec<Message>| messages.into_iter().map(|m| m.id.unwrap()).collect::<Vec<_>>();
        let a = read_subagent_messages(&transcript, "toolu_A").unwrap();
        assert_eq!(ids(a.clone()), ["x1", "x3", "x4", "x5"]);
        assert_eq!(a[0].session_id, "s1");
        assert!(matches!(&a[1].blocks[..], [Block::ToolCall { name, .. }] if name == "Grep"));
        assert!(matches!(&a[3].blocks[..], [Block::Text { text }] if text == "Found it."));
        // No meta file: the call's result names the agent.
        assert_eq!(ids(read_subagent_messages(&transcript, "toolu_B").unwrap()), ["y1"]);
        // Not an Agent call, or no subagents folder at all.
        assert!(read_subagent_messages(&transcript, "toolu_nope").unwrap().is_empty());
        let lone = _dir.path().join("lone.jsonl");
        std::fs::write(&lone, "").unwrap();
        assert!(read_subagent_messages(&lone, "toolu_A").unwrap().is_empty());
        // The main thread still leaves sidechain records out.
        assert!(read_messages(&_dir.path().join("s1/subagents/agent-aaa111.jsonl")).unwrap().is_empty());
    }

    /// Against a real session on this machine:
    /// `COCKPIT_SUBAGENT_TRANSCRIPT=<session>.jsonl COCKPIT_SUBAGENT_TOOL_USE=toolu_... cargo test -p cockpit-agents real_subagent -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_subagent_thread() {
        let transcript = PathBuf::from(std::env::var("COCKPIT_SUBAGENT_TRANSCRIPT").unwrap());
        let tool_use_id = std::env::var("COCKPIT_SUBAGENT_TOOL_USE").unwrap();
        let messages = read_subagent_messages(&transcript, &tool_use_id).unwrap();
        for m in &messages {
            let kinds: Vec<&str> = m.blocks.iter().map(|b| match b {
                Block::Text { .. } => "text",
                Block::ToolCall { .. } => "tool_call",
                Block::ToolResult { .. } => "tool_result",
                _ => "other",
            }).collect();
            println!("{:?} {:?} {kinds:?}", m.role, m.id);
        }
        println!("{} messages", messages.len());
        assert!(!messages.is_empty());
    }
}
