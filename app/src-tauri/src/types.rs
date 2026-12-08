//! Shapes that exist only at the app boundary. Everything else crosses as the
//! `cockpit_core` structs themselves; app/src/types.ts mirrors both by hand.
use cockpit_agents::types::PermissionMode;
use cockpit_core::remedy::{remedy_of, Remedy};
use cockpit_core::types::Harness;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
pub struct AppInfo {
    pub version: &'static str,
    pub cockpit_home: String,
    pub db_path: String,
}

/// What the new-session dialog sends. `cwd: None` starts the session in a scratch folder.
#[derive(Debug, Clone, Deserialize)]
pub struct StartSessionRequest {
    pub harness: Harness,
    pub cwd: Option<String>,
    pub prompt: String,
    pub model: Option<String>,
    pub permission_mode: Option<PermissionMode>,
    /// The project the session belongs to. Without `cwd` the session starts where the project
    /// works: its primary worktree (created if missing) or primary folder, with the project's other
    /// worktrees and folders as additional directories.
    pub work_item_id: Option<String>,
    pub workspace_id: Option<String>,
    /// More folders the agent may work in.
    #[serde(default)]
    pub additional_dirs: Vec<String>,
    /// Images and PDFs sent with the first prompt (Claude Code).
    #[serde(default)]
    pub attachments: Vec<cockpit_agents::types::Attachment>,
    /// The agent profile to start from. What the request itself names (model, permission mode) wins over the profile.
    #[serde(default)]
    pub profile_id: Option<String>,
    /// Connectors left out of this session only (the composer's choice). Their processes are not started.
    #[serde(default)]
    pub connectors_off: Vec<String>,
}

/// A note the user writes: into a project, kept from a session, or on its own.
#[derive(Debug, Clone, Deserialize)]
pub struct NewNote {
    pub title: String,
    pub markdown: String,
    pub work_item_id: Option<String>,
    /// The session it was kept from (a selected assistant message, say).
    pub session_id: Option<String>,
}

/// Event name the watcher emits when another connection changed the database.
pub const DB_CHANGED: &str = "cockpit://db-changed";

/// How a command fails: its message, and what the user can do about it when the error carries an
/// `Actionable` (`cockpit_core::remedy`). Without a remedy it crosses as the plain string every
/// command has always rejected with; with one, as `{ message, remedy }` (`api.ts` turns it into a
/// `CommandError`).
#[derive(Debug, Clone, PartialEq)]
pub struct CmdError {
    pub message: String,
    pub remedy: Option<Remedy>,
}

impl CmdError {
    /// The whole error chain, and the remedy found anywhere in it.
    pub fn from_anyhow(error: &anyhow::Error) -> Self {
        CmdError { message: format!("{error:#}"), remedy: remedy_of(error) }
    }
}

impl From<String> for CmdError {
    fn from(message: String) -> Self {
        CmdError { message, remedy: None }
    }
}

/// For callers that still reject with a plain string: they keep the message.
impl From<CmdError> for String {
    fn from(error: CmdError) -> Self {
        error.message
    }
}

impl Serialize for CmdError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        match &self.remedy {
            None => s.serialize_str(&self.message),
            Some(remedy) => {
                let mut out = s.serialize_struct("CmdError", 2)?;
                out.serialize_field("message", &self.message)?;
                out.serialize_field("remedy", remedy)?;
                out.end()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cockpit_core::remedy::Actionable;

    #[test]
    fn an_error_crosses_as_a_string_unless_it_says_what_to_do() {
        let plain = CmdError::from_anyhow(&anyhow::anyhow!("no session s1"));
        assert_eq!(serde_json::to_value(&plain).unwrap(), serde_json::json!("no session s1"));
        let link = Remedy::LinkRepository { repo: "acme/web".into() };
        let actionable = anyhow::Error::from(Actionable { message: "no clone".into(), remedy: link }).context("starting work");
        assert_eq!(serde_json::to_value(CmdError::from_anyhow(&actionable)).unwrap(), serde_json::json!({"message": "starting work: no clone", "remedy": {"action": "link_repository", "repo": "acme/web"}}));
    }
}
