//! Ops' side of learning into an automation: which automation started a session, and whether a changed
//! workflow file still loads (`cockpit_core::automation::Automations`). The learn crate reaches them
//! through that trait; the app and the CLI hand a `WorkflowHost` to it.
use super::service::load_dir;
use super::types::{Step, Workflow};
use anyhow::{Context, Result};
use cockpit_core::automation::{AutomationStep, Automations, SessionAutomation};
use cockpit_core::Db;
use std::path::{Path, PathBuf};

pub struct WorkflowHost {
    db: Db,
    /// The workflow files (`cockpit_core::paths::workflows_dir()`).
    dir: PathBuf,
}

impl WorkflowHost {
    pub fn new(db: Db, dir: PathBuf) -> Self {
        WorkflowHost { db, dir }
    }
}

impl Automations for WorkflowHost {
    fn of_session(&self, session_id: &str) -> Result<Option<SessionAutomation>> {
        let Some(name) = crate::sources::session_source(&self.db, session_id)?.and_then(|s| s.workflow) else { return Ok(None) };
        let Some((file, workflow)) = load_dir(&self.dir)?.into_iter().find(|(path, _)| path.file_stem().is_some_and(|s| s == name.as_str())) else { return Ok(None) };
        let step = match workflow?.step {
            Step::Agent { .. } => AutomationStep::Prompt,
            Step::Shell { .. } => AutomationStep::Run,
            Step::Review { .. } => AutomationStep::Review,
        };
        Ok(Some(SessionAutomation { name, file, step }))
    }

    fn check(&self, file: &Path, text: &str) -> Result<()> {
        let stem = file.file_stem().and_then(|s| s.to_str()).with_context(|| format!("{} has no file name", file.display()))?;
        Workflow::parse(text, stem).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_is_traced_to_its_workflow_file_and_a_changed_file_is_checked() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        let workflows = dir.path().join("workflows");
        std::fs::create_dir_all(&workflows).unwrap();
        let fix = "name: ci-fix\ntrigger: { github: [ci_failed] }\nprompt: |\n  Fix {{ check.name }}.\n";
        std::fs::write(workflows.join("ci-fix.yaml"), fix).unwrap();
        std::fs::write(workflows.join("nightly.yaml"), "name: nightly\ntrigger: manual\nrun: make nightly\n").unwrap();
        db.conn().unwrap().execute_batch(
            "INSERT INTO workflow_runs (id, workflow, reason, status, session_id, started_at) VALUES ('r1', 'ci-fix', '{\"type\":\"manual\"}', 'succeeded', 's-fix', '2026-01-01T00:00:00Z');
             INSERT INTO workflow_runs (id, workflow, reason, status, session_id, started_at) VALUES ('r2', 'nightly', '{\"type\":\"manual\"}', 'succeeded', 's-night', '2026-01-01T00:00:00Z');
             INSERT INTO workflow_runs (id, workflow, reason, status, session_id, started_at) VALUES ('r3', 'deleted', '{\"type\":\"manual\"}', 'succeeded', 's-gone', '2026-01-01T00:00:00Z');",
        )
        .unwrap();
        let host = WorkflowHost::new(db, workflows.clone());
        assert_eq!(host.of_session("s-fix").unwrap(), Some(SessionAutomation { name: "ci-fix".into(), file: workflows.join("ci-fix.yaml"), step: AutomationStep::Prompt }));
        assert_eq!(host.of_session("s-night").unwrap().unwrap().step, AutomationStep::Run);
        assert_eq!(host.of_session("s-gone").unwrap(), None, "its file is gone");
        assert_eq!(host.of_session("typed-by-the-owner").unwrap(), None);

        let file = workflows.join("ci-fix.yaml");
        host.check(&file, &format!("{fix}\n  ## Learned corrections\n\n  - Rerun the job first\n")).unwrap();
        assert!(host.check(&file, &format!("{fix}  - Use {{{{ nope }}}}\n")).unwrap_err().to_string().contains("unknown variable"));
        std::fs::write(&file, "name: ci-fix\nprompt: [\n").unwrap();
        assert!(host.of_session("s-fix").is_err(), "a file that no longer loads is an error, not a silent miss");
    }
}
