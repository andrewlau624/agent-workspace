//! The one wrapper for model calls in this crate. Never called from a hook.
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub trait CheapModel {
    /// Sends one prompt and returns the model's text answer.
    fn complete(&self, prompt: &str) -> Result<String>;
}

/// Shells out to `claude -p --model <model> --output-format json` (the user's subscription login).
pub struct ClaudeCli {
    pub model: String,
    pub timeout: Duration,
}

impl Default for ClaudeCli {
    fn default() -> Self {
        Self { model: "haiku".into(), timeout: Duration::from_secs(180) }
    }
}

impl CheapModel for ClaudeCli {
    fn complete(&self, prompt: &str) -> Result<String> {
        // No tools, no skills, nothing saved; a neutral cwd so no project CLAUDE.md is loaded.
        let mut child = Command::new("claude")
            .args(["-p", "--model", &self.model, "--output-format", "json", "--no-session-persistence", "--disable-slash-commands", "--tools", ""])
            .env(crate::INTERNAL_ENV, "1")
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("spawn `claude` (is Claude Code on PATH?)")?;
        child.stdin.take().context("claude stdin")?.write_all(prompt.as_bytes())?;
        let started = Instant::now();
        while child.try_wait()?.is_none() {
            if started.elapsed() > self.timeout {
                let _ = child.kill();
                bail!("`claude -p` timed out after {}s", self.timeout.as_secs());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let out = child.wait_with_output()?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let parsed: Option<Value> = serde_json::from_str(stdout.trim()).ok();
        let Some(v) = parsed else {
            bail!("`claude -p` exited {} without JSON: {} {}", out.status, clip(&stdout, 300), clip(&String::from_utf8_lossy(&out.stderr), 300));
        };
        let text = v.get("result").and_then(Value::as_str).unwrap_or_default();
        if v.get("is_error").and_then(Value::as_bool).unwrap_or(false) || !out.status.success() {
            bail!("`claude -p` failed ({}): {}", out.status, clip(text, 500));
        }
        Ok(text.to_owned())
    }
}

/// The first JSON object in a model answer (models wrap JSON in prose or code fences).
pub fn extract_json(text: &str) -> Result<Value> {
    let start = text.find('{').context("model answer has no JSON object")?;
    let end = text.rfind('}').context("model answer has no JSON object")?;
    anyhow::ensure!(end > start, "model answer has no JSON object");
    serde_json::from_str(&text[start..=end]).with_context(|| format!("model answer is not valid JSON: {}", clip(text, 200)))
}

/// At most `max` characters, on a char boundary.
pub fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_owned(),
    }
}

#[cfg(test)]
pub mod fake {
    use super::*;
    use std::cell::RefCell;

    /// Returns canned answers in order and records the prompts it was given.
    pub struct FakeModel {
        pub answers: RefCell<Vec<Result<String>>>,
        pub prompts: RefCell<Vec<String>>,
    }

    impl FakeModel {
        pub fn new(answers: Vec<Result<String>>) -> Self {
            Self { answers: RefCell::new(answers), prompts: RefCell::new(vec![]) }
        }
    }

    impl CheapModel for FakeModel {
        fn complete(&self, prompt: &str) -> Result<String> {
            self.prompts.borrow_mut().push(prompt.to_owned());
            let mut a = self.answers.borrow_mut();
            anyhow::ensure!(!a.is_empty(), "FakeModel ran out of answers");
            a.remove(0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_json_from_fenced_answer() {
        let v = extract_json("Here you go:\n```json\n{\"a\": {\"b\": 1}}\n```").unwrap();
        assert_eq!(v["a"]["b"], 1);
        assert!(extract_json("no json").is_err());
        assert_eq!(clip("héllo", 2), "hé…");
    }
}
