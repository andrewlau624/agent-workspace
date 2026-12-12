use super::store::RepoSetupStore;
use super::types::{RepoSetup, SetupState, SetupStep, SetupStepKind, WorktreeSetup};
use crate::exec;
use crate::workspaces::{Workspace, WorkspaceService};
use anyhow::{bail, ensure, Context, Result};
use cockpit_core::attention::record_problem;
use cockpit_core::remedy::{Problem, Remedy};
use cockpit_core::types::WorkspaceKind;
use cockpit_core::Db;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// The `errors.origin` of a failed setup.
pub const SETUP_PROBLEM: &str = "worktree.setup";
/// How long one `Run` step may take before it is killed and counted as failed.
const STEP_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// How much of what the steps printed is kept.
const OUTPUT_TAIL: usize = 16 * 1024;

pub struct RepoSetupService<'a> {
    db: &'a Db,
    store: RepoSetupStore<'a>,
}

/// The last `max` bytes of `text`, cut at a character boundary.
fn tail(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut start = text.len() - max;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

/// Runs `command` in `dir` through the user's shell, whose environment the app captured at boot (`cockpit_core::env`).
fn run_step(shell: &Path, dir: &Path, command: &str) -> Result<exec::Output> {
    exec::run(Command::new(shell).arg("-c").arg(command).current_dir(dir), Some(STEP_TIMEOUT))
}

impl<'a> RepoSetupService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db, store: RepoSetupStore { db } }
    }

    /// The repo's recipe; no steps when it has none.
    pub fn get(&self, repo: &str) -> Result<RepoSetup> {
        self.store.recipe(repo)
    }

    /// Replaces the repo's recipe. Each step's text is trimmed; an empty one is refused.
    pub fn set(&self, repo: &str, steps: &[SetupStep]) -> Result<RepoSetup> {
        ensure!(!repo.trim().is_empty(), "a setup recipe needs a repository");
        let steps: Vec<SetupStep> = steps.iter().map(|s| SetupStep { kind: s.kind, text: s.text.trim().to_owned() }).collect();
        if let Some(n) = steps.iter().position(|s| s.text.is_empty()) {
            bail!("step {} of the setup recipe of {repo} is empty", n + 1);
        }
        self.store.set_recipe(repo, &steps)?;
        self.get(repo)
    }

    /// Queues the recipe's `Run` steps for a worktree the app just made. Nothing when the repo has none.
    pub fn queue(&self, workspace: &Workspace) -> Result<Option<WorktreeSetup>> {
        ensure!(workspace.kind == WorkspaceKind::Worktree, "workspace {} is a {}, not a worktree", workspace.id, workspace.kind);
        let repo = workspace.repo.as_deref().with_context(|| format!("worktree {} has no repo", workspace.id))?;
        let path = workspace.path.as_deref().with_context(|| format!("worktree {} has no folder", workspace.id))?;
        if self.get(repo)?.of_kind(SetupStepKind::Run).next().is_none() {
            return Ok(None);
        }
        let setup = WorktreeSetup {
            workspace_id: workspace.id.clone(),
            repo: repo.to_owned(),
            path: path.to_owned(),
            work_item_id: workspace.work_item_id.clone(),
            state: SetupState::Pending,
            output: String::new(),
            queued_at: cockpit_core::now(),
            started_at: None,
            finished_at: None,
        };
        self.store.queue(&setup)?;
        Ok(Some(setup))
    }

    /// Queues the setup of a worktree again (after it failed, or after the recipe changed).
    pub fn retry(&self, workspace_id: &str) -> Result<WorktreeSetup> {
        let setup = self.store.get(workspace_id)?.with_context(|| format!("worktree {workspace_id} has no setup to run again"))?;
        ensure!(!matches!(setup.state, SetupState::Pending | SetupState::Running), "the setup of {} is already {}", setup.path, setup.state);
        let again = WorktreeSetup { state: SetupState::Pending, output: String::new(), queued_at: cockpit_core::now(), started_at: None, finished_at: None, ..setup };
        self.store.queue(&again)?;
        Ok(again)
    }

    pub fn worktree(&self, workspace_id: &str) -> Result<Option<WorktreeSetup>> {
        self.store.get(workspace_id)
    }

    /// The setups of a project's worktrees.
    pub fn of_work_item(&self, work_item_id: &str) -> Result<Vec<WorktreeSetup>> {
        self.store.of_work_item(work_item_id)
    }

    /// Forgets the setup of a worktree that is being removed.
    pub fn forget(&self, workspace_id: &str) -> Result<()> {
        self.store.delete(workspace_id)
    }

    /// Setups left running when the app quit: failed, and news like any other failed setup. Call once at app start,
    /// before `run_pending`.
    pub fn fail_interrupted(&self, workspaces: &WorkspaceService) -> Result<usize> {
        let interrupted = self.store.in_state(SetupState::Running)?;
        for setup in &interrupted {
            let output = format!("{}\n[stopped: the app quit while setup ran]\n", setup.output);
            self.store.finish(&setup.workspace_id, SetupState::Failed, tail(&output, OUTPUT_TAIL), &cockpit_core::now())?;
            self.report(workspaces, setup, format!("Setup of {} in {} stopped when the app quit", setup.repo, setup.path))?;
        }
        Ok(interrupted.len())
    }

    /// Runs every queued setup, one after another, and returns them as they ended. A setup whose worktree is gone is
    /// dropped. A failed or partial one is recorded as a problem with a "Retry setup" remedy, on the worktree's
    /// project and on the session working there.
    pub fn run_pending(&self, workspaces: &WorkspaceService) -> Result<Vec<WorktreeSetup>> {
        let mut done = vec![];
        for setup in self.store.in_state(SetupState::Pending)? {
            if workspaces.get(&setup.workspace_id)?.is_none() {
                self.store.delete(&setup.workspace_id)?;
                continue;
            }
            if !self.store.claim(&setup.workspace_id, &cockpit_core::now())? {
                continue;
            }
            let (state, output, first_failure) = self.run_steps(&setup)?;
            self.store.finish(&setup.workspace_id, state, tail(&output, OUTPUT_TAIL), &cockpit_core::now())?;
            if let Some(failure) = first_failure {
                let message = match state {
                    SetupState::Partial => format!("Setup of {} in {} partly failed: {failure}", setup.repo, setup.path),
                    _ => format!("Setup of {} in {} failed: {failure}", setup.repo, setup.path),
                };
                self.report(workspaces, &setup, message)?;
            }
            done.push(self.store.get(&setup.workspace_id)?.with_context(|| format!("setup of {} disappeared", setup.workspace_id))?);
        }
        Ok(done)
    }

    /// Runs the recipe's `Run` steps in order, each whatever the one before did. The state, what they printed, and
    /// the first failure.
    fn run_steps(&self, setup: &WorktreeSetup) -> Result<(SetupState, String, Option<String>)> {
        let dir = PathBuf::from(&setup.path);
        if !dir.is_dir() {
            let failure = format!("its folder {} no longer exists", setup.path);
            return Ok((SetupState::Failed, format!("[{failure}]\n"), Some(failure)));
        }
        let shell = PathBuf::from(std::env::var_os("SHELL").context("SHELL is not set, so the setup recipe has no shell to run in")?);
        let recipe = self.get(&setup.repo)?;
        let (mut output, mut worked, mut failed, mut first_failure) = (String::new(), 0, 0, None);
        for command in recipe.of_kind(SetupStepKind::Run) {
            output.push_str(&format!("$ {command}\n"));
            let failure = match run_step(&shell, &dir, command) {
                Ok(out) => {
                    output.push_str(&out.stdout);
                    output.push_str(&out.stderr);
                    match (out.timed_out, out.code) {
                        (true, _) => Some(format!("`{command}` took longer than {} minutes and was stopped", STEP_TIMEOUT.as_secs() / 60)),
                        (false, Some(0)) => None,
                        (false, Some(code)) => Some(format!("`{command}` exited with {code}")),
                        (false, None) => Some(format!("`{command}` was killed by a signal")),
                    }
                }
                Err(e) => Some(format!("`{command}` could not start: {e:#}")),
            };
            match failure {
                Some(failure) => {
                    output.push_str(&format!("[{failure}]\n"));
                    failed += 1;
                    first_failure.get_or_insert(failure);
                }
                None => {
                    output.push_str("[ok]\n");
                    worked += 1;
                }
            }
        }
        let state = match (worked, failed) {
            (_, 0) => SetupState::Ok,
            (0, _) => SetupState::Failed,
            _ => SetupState::Partial,
        };
        Ok((state, output, first_failure))
    }

    /// A setup that did not work is news on the worktree's project and on the session working there.
    fn report(&self, workspaces: &WorkspaceService, setup: &WorktreeSetup, message: String) -> Result<()> {
        let session = match workspaces.get(&setup.workspace_id)? {
            Some(workspace) => workspaces.live_sessions(&workspace)?.into_iter().next().map(|s| s.id),
            None => None,
        };
        let problem = Problem { message, remedy: Some(Remedy::RetrySetup { workspace_id: setup.workspace_id.clone() }) };
        record_problem(self.db, SETUP_PROBLEM, &problem, session.as_deref(), setup.work_item_id.as_deref())
    }

    /// What a session is told about the recipes of the repos it works in (`repos`: each repo, with the worktree of it
    /// the session has, if any): the `Tell` steps, and the `Run` steps with how they went in that worktree.
    pub fn brief_lines(&self, repos: &[(String, Option<String>)]) -> Result<Vec<String>> {
        let mut lines = vec![];
        for (repo, workspace_id) in repos {
            let recipe = self.get(repo)?;
            if recipe.steps.is_empty() {
                continue;
            }
            lines.push(format!("My setup notes for {repo}:"));
            lines.extend(recipe.of_kind(SetupStepKind::Tell).map(|t| format!("- {t}")));
            let run: Vec<String> = recipe.of_kind(SetupStepKind::Run).map(|c| format!("`{c}`")).collect();
            if run.is_empty() {
                continue;
            }
            let setup = workspace_id.as_deref().map(|id| self.worktree(id)).transpose()?.flatten();
            let how = match setup.map(|s| (s.state, s.path)) {
                None => "the app did not run them in this checkout".to_owned(),
                Some((SetupState::Pending | SetupState::Running, path)) => format!("in {path} they were still running when this session started; a command that needs what they set up may fail until they finish"),
                Some((SetupState::Ok, path)) => format!("in {path} they all worked"),
                Some((SetupState::Failed | SetupState::Partial, path)) => format!("in {path} they did not all work (the log is on the project's overview); tell me before working around it"),
            };
            lines.push(format!("- The app runs {} in each new worktree of {repo}: {how}.", run.join(", ")));
        }
        Ok(lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_db;
    use crate::workspaces::service::tests::temp_repo;
    use crate::workspaces::CreateWorktree;

    fn step(kind: SetupStepKind, text: &str) -> SetupStep {
        SetupStep { kind, text: text.into() }
    }

    fn add_project(db: &Db, id: &str) {
        db.conn().unwrap().execute("INSERT INTO work_items (id, source, title, status, created_at, updated_at) VALUES (?1, 'manual', 'Fix it', 'open', ?2, ?2)", rusqlite::params![id, cockpit_core::now()]).unwrap();
    }

    #[test]
    fn a_recipe_is_kept_in_order_and_an_empty_step_is_refused() {
        let (_dir, db) = test_db();
        let svc = RepoSetupService::new(&db);
        assert!(svc.get("acme/web").unwrap().steps.is_empty());
        let steps = [step(SetupStepKind::Run, " bun install "), step(SetupStepKind::Tell, "Test with `bun test src`.")];
        assert_eq!(svc.set("acme/web", &steps).unwrap().steps, [step(SetupStepKind::Run, "bun install"), step(SetupStepKind::Tell, "Test with `bun test src`.")]);
        let err = svc.set("acme/web", &[step(SetupStepKind::Tell, "x"), step(SetupStepKind::Run, "  ")]).unwrap_err().to_string();
        assert!(err.contains("step 2"), "{err}");
        assert_eq!(svc.get("acme/web").unwrap().steps.len(), 2, "a refused recipe leaves the old one");
        svc.set("acme/web", &[]).unwrap();
        assert!(svc.get("acme/web").unwrap().steps.is_empty());
    }

    #[test]
    fn a_new_worktree_runs_the_recipe_and_a_failure_is_news_with_a_retry() {
        let (dir, db) = test_db();
        let repo = temp_repo(dir.path());
        add_project(&db, "p1");
        let workspaces = WorkspaceService::new(&db, dir.path().join("worktrees"));
        let svc = RepoSetupService::new(&db);

        // No `Run` steps: nothing is queued.
        svc.set("repo", &[step(SetupStepKind::Tell, "Lint with `make lint`.")]).unwrap();
        let plain = workspaces.create(&CreateWorktree { repo_path: repo.clone(), branch: Some("plain".into()), ..Default::default() }).unwrap();
        assert_eq!(svc.worktree(&plain.id).unwrap(), None);

        // One step works and one fails: partial, each step's output kept, and the project hears it with a retry.
        svc.set("repo", &[step(SetupStepKind::Run, "echo installed > marker.txt && echo done"), step(SetupStepKind::Run, "echo broken >&2; exit 3"), step(SetupStepKind::Tell, "Lint with `make lint`.")]).unwrap();
        let ws = workspaces.create(&CreateWorktree { repo_path: repo.clone(), work_item_id: Some("p1".into()), branch: Some("feat/x".into()), ..Default::default() }).unwrap();
        assert_eq!(svc.worktree(&ws.id).unwrap().unwrap().state, SetupState::Pending);
        let pending = svc.brief_lines(&[("repo".into(), Some(ws.id.clone()))]).unwrap().join("\n");
        assert!(pending.contains("- Lint with `make lint`.") && pending.contains("still running"), "{pending}");

        let done = svc.run_pending(&workspaces).unwrap();
        assert_eq!(done.len(), 1);
        let setup = &done[0];
        assert_eq!(setup.state, SetupState::Partial);
        assert!(setup.output.contains("$ echo installed") && setup.output.contains("done\n[ok]") && setup.output.contains("broken") && setup.output.contains("exited with 3"), "{}", setup.output);
        assert_eq!(std::fs::read_to_string(Path::new(ws.path.as_deref().unwrap()).join("marker.txt")).unwrap(), "installed\n", "run in the worktree");
        let (message, remedy, project): (String, String, Option<String>) = db.conn().unwrap().query_row("SELECT message, remedy, work_item_id FROM errors WHERE origin = ?1", [SETUP_PROBLEM], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert!(message.contains("partly failed") && message.contains("exited with 3"), "{message}");
        assert_eq!(serde_json::from_str::<Remedy>(&remedy).unwrap(), Remedy::RetrySetup { workspace_id: ws.id.clone() });
        assert_eq!(project.as_deref(), Some("p1"));
        assert!(svc.brief_lines(&[("repo".into(), Some(ws.id.clone()))]).unwrap().join("\n").contains("did not all work"));
        assert_eq!(svc.of_work_item("p1").unwrap().len(), 1);

        // Retried with a fixed recipe: queued again, then ok.
        svc.set("repo", &[step(SetupStepKind::Run, "true")]).unwrap();
        assert_eq!(svc.retry(&ws.id).unwrap().state, SetupState::Pending);
        assert!(svc.retry(&ws.id).unwrap_err().to_string().contains("already pending"));
        assert_eq!(svc.run_pending(&workspaces).unwrap()[0].state, SetupState::Ok);
        assert!(svc.run_pending(&workspaces).unwrap().is_empty());

        // Removing the worktree forgets its setup.
        workspaces.remove(&ws.id, true).unwrap();
        assert_eq!(svc.worktree(&ws.id).unwrap(), None);
    }

    #[test]
    fn a_setup_the_app_quit_during_fails_and_a_gone_worktree_is_dropped() {
        let (dir, db) = test_db();
        let repo = temp_repo(dir.path());
        let workspaces = WorkspaceService::new(&db, dir.path().join("worktrees"));
        let svc = RepoSetupService::new(&db);
        svc.set("repo", &[step(SetupStepKind::Run, "true")]).unwrap();
        let ws = workspaces.create(&CreateWorktree { repo_path: repo.clone(), branch: Some("a".into()), ..Default::default() }).unwrap();
        assert!(svc.store.claim(&ws.id, &cockpit_core::now()).unwrap());
        assert_eq!(svc.fail_interrupted(&workspaces).unwrap(), 1);
        let setup = svc.worktree(&ws.id).unwrap().unwrap();
        assert_eq!(setup.state, SetupState::Failed);
        assert!(setup.output.contains("app quit"));

        // The worktree's row went away some other way (a project deleted): its queued setup is dropped, not run.
        svc.retry(&ws.id).unwrap();
        db.conn().unwrap().execute("DELETE FROM workspaces WHERE id = ?1", [&ws.id]).unwrap();
        assert!(svc.run_pending(&workspaces).unwrap().is_empty());
        assert_eq!(svc.worktree(&ws.id).unwrap(), None);
    }

    #[test]
    fn the_tail_is_cut_at_a_character() {
        assert_eq!(tail("abc", 10), "abc");
        assert_eq!(tail("aé", 1), "");
        assert_eq!(tail("abcdé", 3), "dé");
    }
}
