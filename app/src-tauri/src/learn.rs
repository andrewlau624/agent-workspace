//! Tauri commands backed by `cockpit_learn`: parse → service → shape. No logic here.
use cockpit_core::Db;
use cockpit_ops::work_items::ProjectHost;
use cockpit_ops::workflows::WorkflowHost;
use cockpit_learn::config::Paths;
use cockpit_learn::distill::ClaudeDistiller;
use cockpit_learn::evaluate::CliEvaluator;
use cockpit_learn::service::LearnService;
use cockpit_agents::timing::TurnTimingService;
use cockpit_learn::types::{HeldCall, Learnings};
use tauri::State;

type CmdResult<T> = Result<T, String>;

/// `cockpit learn process --limit` default.
const PROCESS_LIMIT: usize = 20;
/// How far back each drain looks for turns held by foreground commands (a session is queued once, so a
/// look-back longer than the drain's period costs nothing but a query).
const HELD_LOOKBACK_HOURS: i64 = 24;

/// Runs this crate's migrations and registers its managed state. Called once from `lib.rs` setup.
pub fn init(_app: &mut tauri::App, db: &Db) -> anyhow::Result<()> {
    cockpit_learn::init(db)
}

/// Ops' side of learning into an automation (which one started a session, and the workflow file check).
fn automations(db: &Db) -> WorkflowHost {
    WorkflowHost::new(db.clone(), cockpit_core::paths::workflows_dir())
}

/// Runs the rule registry's `prove` when a registry rule is approved.
fn evaluator() -> anyhow::Result<CliEvaluator> {
    Ok(CliEvaluator { claude_bin: Paths::from_env()?.claude_bin })
}

/// The service as the CLI builds it: paths from the environment on every call, automations through ops.
fn service<'a>(db: &'a Db, automations: &'a WorkflowHost, evaluator: &'a CliEvaluator) -> anyhow::Result<LearnService<'a>> {
    Ok(LearnService::new(db, Paths::from_env()?).with_automations(automations).with_evaluator(evaluator))
}

/// What `cockpit learn process` does (calls a model, blocking, may take a minute): one-rule changes are
/// written as they are made, bigger ones wait on the Learnings page. The background loop runs it on a
/// blocking thread, one drain at a time.
pub fn process(db: &Db) -> anyhow::Result<()> {
    queue_held_turns(db)?;
    let paths = Paths::from_env()?;
    let distiller = ClaudeDistiller { bin: paths.claude_bin.clone(), model: paths.model.clone() };
    let evaluator = CliEvaluator { claude_bin: paths.claude_bin.clone() };
    LearnService::new(db, paths).with_automations(&automations(db)).with_projects(&ProjectHost::new(db.clone())).with_evaluator(&evaluator).process(&distiller, PROCESS_LIMIT).map(|_| ())
}

/// Hands /learn what the agents crate measured: per session, the foreground commands that held its turn.
/// The two crates share no types, so the calls are copied across here; the wording and the dedup are learn's.
fn queue_held_turns(db: &Db) -> anyhow::Result<()> {
    let since = (chrono::Utc::now() - chrono::Duration::hours(HELD_LOOKBACK_HOURS)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let host = automations(db);
    let evaluator = evaluator()?;
    let learn = service(db, &host, &evaluator)?;
    for held in TurnTimingService::new(db).held_calls(&since)? {
        let calls: Vec<HeldCall> = held.calls.into_iter().map(|c| HeldCall { tool: c.tool, summary: c.summary, ms: c.ms, finished: c.finished }).collect();
        learn.capture_held_turns(&held.session_id, held.cwd.as_deref(), &calls)?;
    }
    Ok(())
}

/// Applying and undoing write files and run git, so every command runs off the UI thread.
/// The UI shows the whole error chain; nothing is swallowed.
async fn blocking<T: Send + 'static>(db: State<'_, Db>, f: impl FnOnce(&Db) -> anyhow::Result<T> + Send + 'static) -> CmdResult<T> {
    let db = db.inner().clone();
    let joined = tauri::async_runtime::spawn_blocking(move || f(&db)).await;
    joined.map_err(|e| format!("learn task: {e}"))?.map_err(|e| format!("{e:#}"))
}

/// The Learnings page: proposals that wait (oldest first) and applied changes (newest first).
#[tauri::command]
pub async fn learn_list(db: State<'_, Db>) -> CmdResult<Learnings> {
    blocking(db, |db| service(db, &automations(db), &evaluator()?)?.learnings()).await
}

/// Applies a proposal that waits.
#[tauri::command]
pub async fn learn_apply(db: State<'_, Db>, id: String) -> CmdResult<()> {
    blocking(db, move |db| service(db, &automations(db), &evaluator()?)?.approve(&id, None).map(|_| ())).await
}

/// Drops a proposal that waits; nothing was written for it.
#[tauri::command]
pub async fn learn_dismiss(db: State<'_, Db>, id: String) -> CmdResult<()> {
    blocking(db, move |db| service(db, &automations(db), &evaluator()?)?.reject(&id).map(|_| ())).await
}

/// Takes an applied change back out of its target. The answer is what the undo left in place, when something is.
#[tauri::command]
pub async fn learn_undo(db: State<'_, Db>, id: String) -> CmdResult<Option<String>> {
    blocking(db, move |db| service(db, &automations(db), &evaluator()?)?.undo(&id).map(|p| LearnService::undo_notice(&p))).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use cockpit_agents::timing::types::{ToolTiming, TurnTiming};
    use cockpit_core::types::Harness;
    use cockpit_learn::types::CandidateSource;

    #[test]
    fn a_turn_held_by_a_foreground_command_reaches_learn_once() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("cockpit.db")).unwrap();
        cockpit_agents::init(&db).unwrap();
        cockpit_learn::init(&db).unwrap();
        let poll = ToolTiming { tool_use_id: "t1".into(), tool: "Bash".into(), input: serde_json::json!({ "command": "sleep 300; gh run view 7" }), started_at_ms: 1_800_000_000_000, ms: 300_000, finished: true, ..Default::default() };
        TurnTimingService::new(&db).record("s1", Harness::ClaudeCode, &TurnTiming { duration_ms: 320_000, tools: vec![poll], ..Default::default() }).unwrap();

        queue_held_turns(&db).unwrap();
        queue_held_turns(&db).unwrap();
        let queued = service(&db, &automations(&db), &evaluator().unwrap()).unwrap().store().candidates(None).unwrap();
        assert_eq!(queued.len(), 1, "{queued:?}");
        assert_eq!((queued[0].source, queued[0].session_id.as_deref()), (CandidateSource::Measured, Some("s1")));
        assert!(queued[0].evidence.contains("sleep 300; gh run view 7"), "{}", queued[0].evidence);
    }

    struct OneRule;
    impl cockpit_learn::distill::Distiller for OneRule {
        fn distill(&self, _: &cockpit_learn::types::Candidate, _: &[cockpit_learn::types::Rule]) -> anyhow::Result<cockpit_learn::types::Distilled> {
            Ok(serde_json::from_value(serde_json::json!({ "verdict": "accept", "rule": "Rerun only the failing job first", "kind": "workflow", "scope": "global", "level": "prose", "confidence": 0.6 }))?)
        }
        fn rewrite_skill(&self, _: &str, _: &[String]) -> anyhow::Result<String> {
            unreachable!("no structural review here")
        }
    }

    #[test]
    fn a_correction_in_an_automations_session_improves_its_workflow_file_through_ops() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("cockpit.db")).unwrap();
        cockpit_ops::init(&db).unwrap();
        cockpit_learn::init(&db).unwrap();
        let workflows = dir.path().join("workflows");
        std::fs::create_dir_all(&workflows).unwrap();
        let file = workflows.join("ci-fix.yaml");
        let text = "name: ci-fix\ntrigger: { github: [ci_failed] }\nprompt: |\n  Fix {{ check.name }}.\n";
        std::fs::write(&file, text).unwrap();
        db.conn().unwrap().execute("INSERT INTO workflow_runs (id, workflow, reason, status, session_id, started_at) VALUES ('r1', 'ci-fix', '{\"type\":\"manual\"}', 'succeeded', 's1', '2026-01-01T00:00:00Z')", []).unwrap();
        let claude = dir.path().join("claude");
        let paths = Paths { profile_dir: dir.path().join("profile"), lessons_py: dir.path().join("lessons.py"), rules_dir: dir.path().join("rules"), rules_py: dir.path().join("rules.py"), claude_dir: claude, claude_bin: "false".into(), model: "none".into(), auto_apply: cockpit_learn::config::AutoApply::Delta, owners: vec![] };
        let host = WorkflowHost::new(db.clone(), workflows);
        let learn = LearnService::new(&db, paths).with_automations(&host);
        learn.enqueue(cockpit_learn::service::NewCandidate { source: CandidateSource::Explicit, quote: "only rerun the failing job", evidence: "", session_id: Some("s1"), cwd: None, skill: None, source_ref: None }).unwrap();

        let id = learn.process(&OneRule, 10).unwrap().proposed.remove(0);
        let changed = std::fs::read_to_string(&file).unwrap();
        assert!(changed.ends_with("  Fix {{ check.name }}.\n\n  ## Learned corrections\n\n  - Rerun only the failing job first\n"), "{changed}");
        cockpit_ops::workflows::Workflow::load(&file).expect("still a valid automation");
        learn.undo(&id).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    }
}
