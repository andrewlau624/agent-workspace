//! Signing a connector in from the app. `claude mcp login <name>` opens the browser for the server's OAuth sign-in and
//! returns when the user is done, so it runs as a job in the background with its own time limit (`SIGN_IN_TIMEOUT`), not
//! on the 90 s path of the other CLI calls. The job's state is kept in memory, one per connector, for the app to poll
//! (`connector_sign_in_status`). Once signed in, every live session that has the connector waiting on sign-in (or
//! failed) reconnects it through the sidecar's `mcp_reconnect`, as `session_connector_reconnect` does.
use super::live::{session_connector_reconnect, state_of, SessionConnectorState};
use super::service::{CliRunner, CliTimedOut, ConnectorService};
use crate::service::AgentService;
use anyhow::Result;
use cockpit_core::text_enum;
use cockpit_core::Db;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;
use strum::{Display, EnumString};

/// How long a sign-in may take: the person has a browser tab to finish.
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);

text_enum!(
    /// `Running`: the CLI is waiting on the browser. `SignedIn`: it returned successfully. `Failed`: it returned an error
    /// (`message` has its words). `TimedOut`: nobody finished within `SIGN_IN_TIMEOUT`; the CLI was stopped.
    SignInState { Running, SignedIn, Failed, TimedOut }
);

/// A live session whose reconnect after signing in did not work.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReconnectFailure {
    pub session_id: String,
    pub error: String,
}

/// One connector's sign-in, as the app polls it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectorSignIn {
    pub name: String,
    pub state: SignInState,
    /// The CLI's words (secrets masked) when it failed, or the time limit when it timed out.
    pub message: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
    /// The live sessions that reconnected the connector after the sign-in.
    pub reconnected: Vec<String>,
    pub reconnect_failed: Vec<ReconnectFailure>,
}

/// The sign-in jobs of this app run, by connector name. One app-wide instance (Tauri state).
#[derive(Default)]
pub struct SignInService {
    jobs: Mutex<HashMap<String, ConnectorSignIn>>,
}

impl SignInService {
    /// Starts a job for `name`. Refused while one for it is still running (a second browser tab would race the first).
    pub fn begin(&self, name: &str) -> Result<ConnectorSignIn> {
        let mut jobs = self.jobs.lock().expect("sign-in jobs");
        anyhow::ensure!(jobs.get(name).is_none_or(|j| j.state != SignInState::Running), "signing in to {name} is already under way: finish it in the browser");
        let job = ConnectorSignIn { name: name.to_owned(), state: SignInState::Running, message: None, started_at: cockpit_core::now(), finished_at: None, reconnected: vec![], reconnect_failed: vec![] };
        jobs.insert(name.to_owned(), job.clone());
        Ok(job)
    }

    /// The last sign-in of `name` in this app run; `None` when there was none.
    pub fn get(&self, name: &str) -> Option<ConnectorSignIn> {
        self.jobs.lock().expect("sign-in jobs").get(name).cloned()
    }

    fn update(&self, name: &str, f: impl FnOnce(&mut ConnectorSignIn)) -> Result<ConnectorSignIn> {
        let mut jobs = self.jobs.lock().expect("sign-in jobs");
        let job = jobs.get_mut(name).ok_or_else(|| anyhow::anyhow!("no sign-in to {name} was started"))?;
        f(job);
        Ok(job.clone())
    }

    /// Runs the login (blocking until the CLI returns or `cli`'s time limit stops it) and records how it ended.
    pub fn login(&self, db: &Db, cli: &dyn CliRunner, name: &str, cwd: Option<&Path>) -> Result<SignInState> {
        let outcome = ConnectorService::new(db, cli).login(name, cwd);
        let (state, message) = match outcome {
            Ok(_) => (SignInState::SignedIn, None),
            Err(e) => match e.chain().find_map(|c| c.downcast_ref::<CliTimedOut>()) {
                Some(t) => (SignInState::TimedOut, Some(format!("Nobody finished signing in within {} minutes", t.seconds / 60))),
                None => (SignInState::Failed, Some(format!("{e:#}"))),
            },
        };
        self.update(name, |job| {
            (job.state, job.message, job.finished_at) = (state, message, Some(cockpit_core::now()));
        })?;
        Ok(state)
    }

    /// Reconnects `name` in every live session that has it waiting on sign-in or failed, and records which did.
    pub async fn reconnect(&self, agents: &AgentService, name: &str) -> Result<ConnectorSignIn> {
        let (mut done, mut failed) = (vec![], vec![]);
        for id in agents.live_claude_sessions() {
            let status = match agents.mcp_live(&id, "mcp_status", json!({})).await {
                Ok(Some(answer)) => answer,
                Ok(None) => continue,
                Err(e) => {
                    failed.push(ReconnectFailure { session_id: id, error: format!("{e:#}") });
                    continue;
                }
            };
            if !waits_on(&status, name) {
                continue;
            }
            match session_connector_reconnect(agents, &id, name).await {
                Ok(()) => done.push(id),
                Err(e) => failed.push(ReconnectFailure { session_id: id, error: format!("{e:#}") }),
            }
        }
        self.update(name, |job| (job.reconnected, job.reconnect_failed) = (done, failed))
    }
}

/// Whether a session's `mcp_status` answer has `name` signed out or failed: what a reconnect after signing in brings back.
/// A connected one is left alone, and one switched off stays off.
fn waits_on(status: &Value, name: &str) -> bool {
    status.get("servers").and_then(Value::as_array).into_iter().flatten().any(|s| {
        s.get("name").and_then(Value::as_str) == Some(name) && matches!(state_of(s.get("status").and_then(Value::as_str).unwrap_or_default()), SessionConnectorState::NeedsAuth | SessionConnectorState::Failed)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::service::CliOutput;
    use std::path::PathBuf;

    /// `claude mcp login`, answering by the connector's name; records the calls.
    #[derive(Default)]
    struct Login {
        calls: Mutex<Vec<(Vec<String>, Option<PathBuf>)>>,
    }

    impl CliRunner for Login {
        fn run(&self, _program: &str, args: &[String], cwd: Option<&Path>) -> Result<CliOutput> {
            self.calls.lock().unwrap().push((args.to_vec(), cwd.map(Path::to_owned)));
            match args[2].as_str() {
                "sentry" => Ok(CliOutput { ok: true, stdout: "Authentication successful".into(), stderr: String::new() }),
                "slow" => Err(anyhow::Error::from(CliTimedOut { command: "claude mcp login slow".into(), seconds: 300 }).context("the Claude CLI (`claude`) could not be run")),
                _ => Ok(CliOutput { ok: false, stdout: String::new(), stderr: format!("Server {} is not an HTTP or SSE server (token=abc)", args[2]) }),
            }
        }
    }

    #[test]
    fn a_sign_in_runs_the_cli_login_and_ends_in_a_typed_state() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        let jobs = SignInService::default();
        let cli = Login::default();
        assert!(jobs.get("sentry").is_none());
        assert_eq!(jobs.begin("sentry").unwrap().state, SignInState::Running);
        assert!(jobs.begin("sentry").unwrap_err().to_string().contains("already under way"), "one at a time per connector");
        assert_eq!(jobs.login(&db, &cli, "sentry", Some(dir.path())).unwrap(), SignInState::SignedIn);
        assert_eq!(cli.calls.lock().unwrap()[0], (vec!["mcp".to_owned(), "login".into(), "sentry".into()], Some(dir.path().to_owned())));
        let done = jobs.get("sentry").unwrap();
        assert_eq!((done.state, done.message.as_deref(), done.finished_at.is_some()), (SignInState::SignedIn, None, true));
        assert_eq!(jobs.begin("sentry").unwrap().state, SignInState::Running, "a finished one can be run again");

        jobs.begin("slow").unwrap();
        assert_eq!(jobs.login(&db, &cli, "slow", Some(dir.path())).unwrap(), SignInState::TimedOut);
        assert_eq!(jobs.get("slow").unwrap().message.as_deref(), Some("Nobody finished signing in within 5 minutes"));

        jobs.begin("ctx").unwrap();
        assert_eq!(jobs.login(&db, &cli, "ctx", Some(dir.path())).unwrap(), SignInState::Failed);
        let failed = jobs.get("ctx").unwrap().message.unwrap();
        assert!(failed.contains("not an HTTP or SSE server") && !failed.contains("abc"), "the CLI's words, secrets masked: {failed}");
        assert!(jobs.login(&db, &cli, "never-begun", None).is_err());
    }

    #[test]
    fn only_sessions_waiting_on_the_connector_reconnect() {
        let status = json!({ "live": true, "servers": [{ "name": "sentry", "status": "needs-auth" }, { "name": "slack", "status": "connected" }, { "name": "notion", "status": "disabled" }, { "name": "linear", "status": "failed" }] });
        assert!(waits_on(&status, "sentry") && waits_on(&status, "linear"));
        assert!(!waits_on(&status, "slack") && !waits_on(&status, "notion") && !waits_on(&status, "figma"));
        assert!(!waits_on(&json!({ "live": false }), "sentry"));
    }
}
