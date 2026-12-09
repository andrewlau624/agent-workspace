//! What /learn needs from the automations side, as a trait. The ops crate owns automation runs and
//! workflow files and implements it; the learn crate (which cannot depend on ops) routes a rule learned
//! in an automation's session to that automation's prompt through it. The app and the CLI hand ops'
//! implementation to learn.
use crate::text_enum;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use strum::{Display, EnumString};

text_enum!(
    /// An automation's step: only a `prompt` (agent) step has a prompt to learn into; a `run` (shell) step and
    /// a two-pass `review` step have none.
    AutomationStep { Prompt, Run, Review }
);

/// The automation whose run started a session.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionAutomation {
    /// The workflow's name (its file stem).
    pub name: String,
    /// Its workflow file.
    pub file: PathBuf,
    pub step: AutomationStep,
}

/// Implemented by ops (`workflows::WorkflowHost`).
pub trait Automations {
    /// The automation whose run started `session_id`; `None` for a session the user (or another session)
    /// started, or whose automation's file is gone. Fails when the file no longer loads.
    fn of_session(&self, session_id: &str) -> Result<Option<SessionAutomation>>;
    /// Fails, saying why, when `text` would not load as the workflow file `file`.
    fn check(&self, file: &Path, text: &str) -> Result<()>;
}
