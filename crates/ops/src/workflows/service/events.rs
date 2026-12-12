//! The Events log: every event an automation saw (a GitHub event, a clock occurrence, a connector
//! item, a run by hand) and what became of it. Rows are keyed by (automation, source key), so an
//! event that is queued and later fires, or fires and later fails, stays one row. A run's event is
//! settled from the run when the run closes (`WorkflowService::finish`); the cost and the session
//! come from the run at read time.
use super::WorkflowService;
use crate::github::store::GithubStore;
use crate::scheduler::types::{Due, DueReason};
use crate::workflows::store::{EventNote, EventStore};
use crate::workflows::types::{AutomationEvent, EventOutcome, EventReason, EventSource, RunStatus, WorkflowRun};
use anyhow::Result;

/// How an event is known: its source, its key within the source, and one line saying what it was.
#[derive(Debug, Clone, PartialEq)]
pub struct EventIdentity {
    pub source: EventSource,
    pub key: String,
    pub title: String,
}

impl WorkflowService<'_> {
    pub(crate) fn event_store(&self) -> EventStore<'_> {
        EventStore { db: self.db }
    }

    /// The automation's events, newest first.
    pub fn events(&self, workflow: &str, limit: u32) -> Result<Vec<AutomationEvent>> {
        self.event_store().list(workflow, limit)
    }

    /// The identity of the event behind `reason`. A run by hand is its own event, so it is keyed by its run.
    pub(super) fn event_identity(&self, reason: &DueReason, run_id: &str) -> Result<EventIdentity> {
        Ok(match reason {
            DueReason::Github { event_id } => {
                let title = match (GithubStore { db: self.db }).event(*event_id)? {
                    Some(e) => {
                        let on = e.number.map(|n| format!("{}#{n}", e.repo)).unwrap_or_else(|| e.repo.clone());
                        if e.title.is_empty() { format!("{} on {on}", e.kind) } else { format!("{} on {on}: {}", e.kind, e.title) }
                    }
                    None => format!("GitHub event {event_id}"),
                };
                EventIdentity { source: EventSource::Github, key: format!("github:{event_id}"), title }
            }
            DueReason::Scheduled { at } => EventIdentity { source: EventSource::Schedule, key: format!("schedule:{at}"), title: format!("Scheduled for {at}") },
            DueReason::Connector { connector, item_id, title, .. } => EventIdentity { source: EventSource::Connector, key: format!("connector:{connector}:{item_id}"), title: format!("New in {connector}: {title}") },
            DueReason::Manual => EventIdentity { source: EventSource::Manual, key: format!("manual:{run_id}"), title: "Run by hand".to_owned() },
        })
    }

    /// Records what became of an event that did not start a run.
    pub(super) fn note_due(&self, due: &Due, outcome: EventOutcome, reason: EventReason, detail: Option<String>) -> Result<()> {
        let id = self.event_identity(&due.reason, &cockpit_core::new_id())?;
        self.event_store().note(&due.workflow, &EventNote { source: id.source, source_key: id.key, title: id.title, outcome, reason: Some(reason), detail, run_id: None, session_id: None })
    }

    /// Records that the event behind `run` started it.
    pub(super) fn note_fired(&self, run: &WorkflowRun) -> Result<()> {
        let id = self.event_identity(&run.reason, &run.id)?;
        self.event_store().note(&run.workflow, &EventNote { source: id.source, source_key: id.key, title: id.title, outcome: EventOutcome::Fired, reason: None, detail: None, run_id: Some(run.id.clone()), session_id: None })
    }

    /// Settles the run's event from how the run ended. `delivered_to`: the session a message went
    /// to, when the run reached one instead of starting its own.
    pub(super) fn settle_event(&self, run: &WorkflowRun, delivered_to: Option<&str>) -> Result<()> {
        let (outcome, reason, detail) = match run.status {
            RunStatus::Running | RunStatus::Waiting | RunStatus::Succeeded => (EventOutcome::Fired, None, None),
            RunStatus::Failed => (EventOutcome::Failed, run.failure.map(EventReason::from), run.error.clone()),
            RunStatus::Skipped => (EventOutcome::Skipped, run.skipped_because, run.error.clone()),
        };
        self.event_store().settle_run(&run.id, outcome, reason, detail.as_deref(), delivered_to)?;
        Ok(())
    }
}
