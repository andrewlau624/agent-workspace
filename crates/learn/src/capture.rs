//! Capture: cheap, model-free detection of corrections, and the PR review pull.
use anyhow::{bail, Context, Result};
use cockpit_core::Db;
use regex::Regex;
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::sync::OnceLock;

/// Prompts longer than this are tasks, not corrections (same cut as lessons.py).
pub const MAX_PROMPT_CHARS: usize = 600;
/// How much of the corrected assistant message is kept as evidence.
pub const EVIDENCE_CHARS: usize = 600;
const TRANSCRIPT_TAIL_BYTES: u64 = 262_144;

struct Patterns {
    no_opener: Regex,
    no_then_url: Regex,
    no_then_question: Regex,
    rest: Regex,
}

/// Port of `CORRECTION` from the user's agentmaxx hook (`~/.claude/agentmaxx/hooks/lessons.py`),
/// which was tuned on 73 hand-labelled prompts. The `regex` crate has no lookahead, so the two
/// negative lookaheads on the "no/nope/nah/wrong" opener are separate patterns checked in code.
fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| {
        let re = |s: &str| Regex::new(&format!("(?i){s}")).expect("static regex");
        Patterns {
            no_opener: re(r"^(?:no|nope|nah|wrong)\b[\s,.!-]*\w"),
            no_then_url: re(r"^(?:no|nope|nah|wrong)\b[\s,.!-]*(?:\S+\s+)?https?://"),
            no_then_question: re(r"^(?:no|nope|nah|wrong)\b.{0,120}\?\s*$"),
            rest: re(concat!(
                r"^(?:stop|undo|shorter)\b",
                r"|^(?:wait|actually|hold on)\b[\s,.!-]*(?:but|no|not|i|i'?m|im|you|you'?re|the|on|it|it'?s|its|this|that|edit|please|",
                r"stop|don'?t|use|we|let'?s|just|make)\b",
                r"|^still\b[\s,]*(?:not|no|a lot|too|the same|same|broken|wrong|doesn'?t|isn'?t|says|shows|has|have|fails|failing|getting|seeing)\b",
                r"|^just (?:do|run|fix)\b",
                r"|^it'?s (?:not|still)\b",
                r"|^this is not\b",
                r"|\b(?:that'?s (?:wrong|not (?:what|right))|you (?:forgot|missed|didn'?t|keep|always|never)|you'?re (?:forgetting|ignoring|missing|not)|",
                r"i (?:said|told you|asked (?:you|for)|meant|didn'?t (?:ask|say|want))|don'?t (?:do|use|add|ever)|never (?:do|use)|always (?:use|do|add|run)|",
                r"instead of|not like that|why did you|not a (?:big )?fan|stop (?:saying|asking|doing|using|adding)|too (?:long|verbose))\b",
            )),
        }
    })
}

/// Regex prefilter: does this prompt read like a correction or critique of the previous turn?
pub fn looks_like_correction(prompt: &str) -> bool {
    if prompt.chars().count() >= MAX_PROMPT_CHARS {
        return false;
    }
    let p = patterns();
    (p.no_opener.is_match(prompt) && !p.no_then_url.is_match(prompt) && !p.no_then_question.is_match(prompt)) || p.rest.is_match(prompt)
}

/// Tail (last `limit` chars) of the newest assistant text in a Claude Code transcript: the thing
/// being corrected. Reads only the last 256 KB. Ported from lessons.py `last_assistant_text`.
/// `Ok(None)` when the transcript has no assistant text yet.
pub fn last_assistant_text(transcript_path: &str, limit: usize) -> Result<Option<String>> {
    let mut file = std::fs::File::open(transcript_path).with_context(|| format!("open transcript {transcript_path}"))?;
    let len = file.metadata()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TRANSCRIPT_TAIL_BYTES)))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let tail = String::from_utf8_lossy(&bytes);
    for line in tail.lines().rev() {
        if !line.contains("\"assistant\"") {
            continue;
        }
        let Ok(record) = serde_json::from_str::<Value>(line) else { continue };
        if record.get("type").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let text = match record.pointer("/message/content") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(blocks)) => blocks
                .iter()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(" "),
            _ => continue,
        };
        let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !flat.is_empty() {
            let chars: Vec<char> = flat.chars().collect();
            return Ok(Some(chars[chars.len().saturating_sub(limit)..].iter().collect()));
        }
    }
    Ok(None)
}

/// The skill used in the turn being corrected: the newest `Skill` tool use in this session since
/// the prompt before the current one (the current `UserPromptSubmit` is already in `events`).
pub fn active_skill(db: &Db, session_id: &str) -> Result<Option<String>> {
    let conn = db.conn()?;
    let turn_start: i64 = conn.query_row(
        "SELECT COALESCE(MIN(id), 0) FROM (SELECT id FROM events WHERE session_id = ?1 AND name = 'UserPromptSubmit' ORDER BY id DESC LIMIT 2)",
        [session_id],
        |r| r.get(0),
    )?;
    let mut stmt = conn.prepare(
        "SELECT json_extract(payload, '$.tool_input.skill') FROM events
         WHERE session_id = ?1 AND id >= ?2 AND name IN ('PreToolUse', 'PostToolUse') AND json_extract(payload, '$.tool_name') = 'Skill'
         ORDER BY id DESC LIMIT 1",
    )?;
    let mut rows = stmt.query(rusqlite::params![session_id, turn_start])?;
    Ok(match rows.next()? {
        Some(row) => row.get::<_, Option<String>>(0)?,
        None => None,
    })
}

/// GitHub access through the user's `gh` login, behind a trait so tests fake it.
pub trait Gh {
    fn graphql(&self, query: &str, vars: &[(&str, String)]) -> Result<Value>;
}

pub struct GhCli;

impl Gh for GhCli {
    fn graphql(&self, query: &str, vars: &[(&str, String)]) -> Result<Value> {
        let mut cmd = std::process::Command::new("gh");
        cmd.args(["api", "graphql", "-f", &format!("query={query}")]);
        for (key, value) in vars {
            cmd.args(["-f", &format!("{key}={value}")]);
        }
        let out = cmd.output().context("run gh (is the GitHub CLI installed?)")?;
        if !out.status.success() {
            bail!("gh api graphql failed: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        serde_json::from_slice(&out.stdout).context("gh api graphql did not return JSON")
    }
}

/// Review threads on the viewer's own pull requests in one repo.
pub const REVIEW_THREADS_QUERY: &str = "query($q: String!) { viewer { login } search(query: $q, type: ISSUE, first: 30) { nodes { ... on PullRequest { number reviewThreads(first: 50) { nodes { isResolved comments(first: 20) { nodes { author { login } body path diffHunk url } } } } } } } }";

/// One review comment worth learning from.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewComment {
    pub url: String,
    pub body: String,
    pub evidence: String,
}

/// Reviewer comments on the user's PRs. Resolved threads only unless `include_unresolved`
/// (a resolved thread is one the user acted on or agreed with: the highest-signal corrections).
pub fn review_comments(gh: &dyn Gh, repo: &str, include_unresolved: bool) -> Result<Vec<ReviewComment>> {
    anyhow::ensure!(repo.split('/').filter(|p| !p.is_empty()).count() == 2, "--repo must be owner/name, got {repo}");
    let data = gh.graphql(REVIEW_THREADS_QUERY, &[("q", format!("repo:{repo} is:pr author:@me sort:updated-desc"))])?;
    if let Some(errors) = data.get("errors") {
        bail!("GitHub GraphQL error: {errors}");
    }
    let me = data.pointer("/data/viewer/login").and_then(Value::as_str).context("GraphQL response has no viewer.login")?;
    let prs = data.pointer("/data/search/nodes").and_then(Value::as_array).context("GraphQL response has no search.nodes")?;
    let mut found = Vec::new();
    for pr in prs {
        let threads = pr.pointer("/reviewThreads/nodes").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        for thread in threads {
            if !include_unresolved && thread.get("isResolved").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let comments = thread.pointer("/comments/nodes").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
            for comment in comments {
                let text = |key: &str| comment.get(key).and_then(Value::as_str).unwrap_or_default();
                let author = comment.pointer("/author/login").and_then(Value::as_str).unwrap_or_default();
                if author == me || author.ends_with("[bot]") || text("body").trim().is_empty() {
                    continue;
                }
                let hunk: Vec<&str> = text("diffHunk").lines().collect();
                let hunk_tail = hunk[hunk.len().saturating_sub(8)..].join("\n");
                found.push(ReviewComment { url: text("url").to_owned(), body: text("body").to_owned(), evidence: format!("{}\n{hunk_tail}", text("path")) });
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefilter_matches_corrections_only() {
        // Labelled examples from the comment above CORRECTION in lessons.py.
        for yes in ["no i meant the other file", "wait but you're editing the wrong one", "still not a fan", "its not loading", "No, use pnpm not npm",
            "that's not what I asked for", "you forgot the tests", "stop adding comments", "this is too verbose", "why did you delete that"] {
            assert!(looks_like_correction(yes), "should match: {yes}");
        }
        for no in ["no", "no https://example.com/x", "no X?", "wait yesterday i was sick", "add a login page", "what does this function do?",
            "run the tests", "nope see https://example.com"] {
            assert!(!looks_like_correction(no), "should not match: {no}");
        }
        assert!(!looks_like_correction(&format!("no, {}", "x ".repeat(400))));
    }

    #[test]
    fn transcript_tail_is_the_newest_assistant_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        std::fs::write(&path, concat!(
            r#"{"type":"user","message":{"content":"hi"}}"#, "\n",
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"old answer"}]}}"#, "\n",
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash"},{"type":"text","text":"I ran   npm install for you."}]}}"#, "\n",
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash"}]}}"#, "\n",
            "not json \"assistant\"\n",
        )).unwrap();
        let p = path.to_str().unwrap();
        assert_eq!(last_assistant_text(p, 600).unwrap().as_deref(), Some("I ran npm install for you."));
        assert_eq!(last_assistant_text(p, 8).unwrap().as_deref(), Some("for you."));
        std::fs::write(&path, "{\"type\":\"user\"}\n").unwrap();
        assert_eq!(last_assistant_text(p, 600).unwrap(), None);
        assert!(last_assistant_text("/nonexistent/x.jsonl", 600).is_err());
    }

    struct FakeGh(Value);
    impl Gh for FakeGh {
        fn graphql(&self, query: &str, vars: &[(&str, String)]) -> Result<Value> {
            assert!(query.contains("reviewThreads"));
            assert_eq!(vars[0].1, "repo:o/n is:pr author:@me sort:updated-desc");
            Ok(self.0.clone())
        }
    }

    #[test]
    fn review_pull_keeps_reviewer_comments_on_resolved_threads() {
        let comment = |login: &str, body: &str, n: u32| serde_json::json!({"author": {"login": login}, "body": body, "path": "src/a.rs", "diffHunk": "@@ -1 +1 @@\n+let x = y.unwrap();", "url": format!("https://github.com/o/n/pull/1#r{n}")});
        let gh = FakeGh(serde_json::json!({"data": {"viewer": {"login": "me"}, "search": {"nodes": [{"number": 1, "reviewThreads": {"nodes": [
            {"isResolved": true, "comments": {"nodes": [comment("rev", "Don't unwrap here, return the error", 1), comment("me", "done", 2), comment("ci[bot]", "lint", 3)]}},
            {"isResolved": false, "comments": {"nodes": [comment("rev", "nit: rename", 4)]}},
        ]}}, {}]}}}));
        let resolved = review_comments(&gh, "o/n", false).unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].body, "Don't unwrap here, return the error");
        assert!(resolved[0].evidence.starts_with("src/a.rs\n") && resolved[0].evidence.contains("unwrap()"));
        assert_eq!(review_comments(&gh, "o/n", true).unwrap().len(), 2);
        assert!(review_comments(&gh, "nope", false).is_err());
        assert!(review_comments(&FakeGh(serde_json::json!({"errors": [{"message": "bad"}]})), "o/n", false).is_err());
    }
}
