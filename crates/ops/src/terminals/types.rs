use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

#[derive(Debug, Clone)]
pub struct OpenTerminal {
    pub cwd: PathBuf,
    /// Program and arguments. `None` starts the user's login shell.
    pub cmd: Option<Vec<String>>,
    pub cols: u16,
    pub rows: u16,
    pub env: Vec<(String, String)>,
}

impl OpenTerminal {
    pub fn shell(cwd: impl Into<PathBuf>) -> Self {
        Self { cwd: cwd.into(), cmd: None, cols: 80, rows: 24, env: vec![] }
    }

    pub fn command(cwd: impl Into<PathBuf>, cmd: &[&str]) -> Self {
        Self { cmd: Some(cmd.iter().map(|s| s.to_string()).collect()), ..Self::shell(cwd) }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TerminalEvent {
    /// Raw PTY bytes, batched over a few milliseconds.
    Output { bytes: Vec<u8> },
    /// The process ended; no more events follow.
    Exit { code: Option<u32> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerminalInfo {
    pub id: String,
    pub cwd: String,
    pub cmd: Option<Vec<String>>,
    pub cols: u16,
    pub rows: u16,
    pub running: bool,
    /// The command "Run…" typed into its shell when it opened (`TerminalService::run`); `None` for a plain shell.
    pub command: Option<String>,
}

/// What a (re)attaching view gets: the retained scrollback to replay, then live events.
/// The channel is bounded. Read it promptly or drop it: a full channel pauses the terminal's
/// process (backpressure) rather than dropping output.
pub struct Attached {
    pub scrollback: Vec<u8>,
    pub events: Receiver<TerminalEvent>,
}

cockpit_core::text_enum!(
    /// Where a suggested command comes from: a `scripts` entry of the folder's `package.json`, or a target of its
    /// Makefile as `make` lists them.
    CommandSource { PackageScript, MakeTarget }
);

/// A command the folder itself declares.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandSuggestion {
    /// As typed in the shell: `npm run test`, `make test-impacted`.
    pub command: String,
    pub source: CommandSource,
}

/// What "Run…" offers for one place.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepoCommands {
    /// The memory key: the place's repo (`owner/name`), or its path outside git.
    pub repo: String,
    /// The command last run from "Run…" in this repo.
    pub remembered: Option<String>,
    /// `package.json` scripts, then Makefile targets, each by name.
    pub suggestions: Vec<CommandSuggestion>,
}
