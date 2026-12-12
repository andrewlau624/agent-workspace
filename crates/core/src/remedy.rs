//! Failures that come with the one thing the user can do about them. An `Actionable` travels inside
//! an `anyhow` chain like any error; the app finds it there (`remedy_of`) and offers its `Remedy` as a
//! button on the toast or banner that reports the failure.
use serde::{Deserialize, Serialize};

/// What the user can do about a failure. The app maps each to a place to open (`app/src/lib/remedy.ts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Remedy {
    /// Link the local clone of `repo` (`owner/name`): Settings → Repositories, with `repo` named.
    LinkRepository { repo: String },
    /// Turn the connector `name` off everywhere (`cockpit_agents::connectors::policy::set_paused`): a server that cannot
    /// connect is then left out of new and reopened sessions, and is no longer news.
    PauseConnector { name: String },
    /// Sign the connector `name` in from the app (`claude mcp login`, then the live sessions that have it reconnect).
    SignInConnector { name: String },
    /// Open Settings → Connectors: the connector a read needs is missing or not working, and nothing narrower fixes it.
    OpenConnectors,
    /// Run the setup recipe of the worktree `workspace_id` again (`cockpit_ops::repo_setup::RepoSetupService::retry`).
    RetrySetup { workspace_id: String },
}

/// An error that says what to do about it.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct Actionable {
    pub message: String,
    pub remedy: Remedy,
}

/// The remedy of the first `Actionable` in the error's chain, if any.
pub fn remedy_of(error: &anyhow::Error) -> Option<Remedy> {
    error.chain().find_map(|cause| cause.downcast_ref::<Actionable>()).map(|a| a.remedy.clone())
}

/// A failure that did not stop the work it happened in (a repo left out of a session's place),
/// kept typed so its remedy reaches whoever reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub message: String,
    pub remedy: Option<Remedy>,
}

impl Problem {
    pub fn plain(message: impl Into<String>) -> Self {
        Problem { message: message.into(), remedy: None }
    }

    pub fn from_error(error: &anyhow::Error) -> Self {
        Problem { message: format!("{error:#}"), remedy: remedy_of(error) }
    }

    /// One error for several problems: their messages joined, carrying the first remedy among them.
    pub fn into_error(problems: &[Problem]) -> anyhow::Error {
        let message = problems.iter().map(|p| p.message.as_str()).collect::<Vec<_>>().join("; ");
        match problems.iter().find_map(|p| p.remedy.clone()) {
            Some(remedy) => Actionable { message, remedy }.into(),
            None => anyhow::anyhow!(message),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;

    #[test]
    fn the_remedy_survives_context_and_joining() {
        let link = Remedy::LinkRepository { repo: "acme/web".into() };
        let wrapped = Err::<(), _>(Actionable { message: "no clone".into(), remedy: link.clone() }).context("starting work").unwrap_err();
        assert_eq!(remedy_of(&wrapped), Some(link.clone()));
        assert_eq!(format!("{wrapped:#}"), "starting work: no clone");
        assert_eq!(remedy_of(&anyhow::anyhow!("plain")), None);

        let joined = Problem::into_error(&[Problem::plain("branch unknown"), Problem::from_error(&wrapped)]);
        assert_eq!((joined.to_string(), remedy_of(&joined)), ("branch unknown; starting work: no clone".to_owned(), Some(link)));
        assert_eq!(remedy_of(&Problem::into_error(&[Problem::plain("a")])), None);
        assert_eq!(serde_json::to_value(Remedy::LinkRepository { repo: "acme/web".into() }).unwrap(), serde_json::json!({"action": "link_repository", "repo": "acme/web"}));
    }
}
