//! The git clones an archived chat left in its scratch folder. A chat started without a folder runs in
//! `<scratch>/<id>` (`cockpit_agents::launch::session_dir`), made for that chat alone; clones agents made there are
//! never cleaned up otherwise. Only a clone that loses nothing is removed: no uncommitted work, every commit and tag
//! on a remote, no stash, and nothing else in the scratch folder is touched.
use super::service::ChatTidyService;
use crate::exec;
use crate::workflows::store::RunStore;
use crate::workspaces::WorkspaceService;
use anyhow::{Context, Result};
use cockpit_core::sessions::SessionService;
use std::path::{Path, PathBuf};
use std::process::Command;

/// `errors.origin` of a clone that was kept because it could not be judged, or could not be removed.
const ORIGIN: &str = "chat_tidy.scratch";

impl ChatTidyService<'_> {
    /// Removes the clean, fully pushed git clones directly inside an archived chat's scratch folder; returns the ones
    /// removed. Does nothing for a chat whose folder is not one of ours (`<scratch>/<id>`), or while a session or an
    /// automation run is still at work in it. A clone that cannot be judged is kept and logged.
    pub fn clean_scratch(&self, session_id: &str) -> Result<Vec<PathBuf>> {
        let Some(session) = SessionService::new(self.db).get(session_id)? else { return Ok(vec![]) };
        let Some(dir) = session.cwd.as_deref().and_then(|cwd| std::fs::canonicalize(cwd).ok()) else { return Ok(vec![]) };
        let root = match std::fs::canonicalize(&self.scratch) {
            Ok(root) => root,
            Err(_) => return Ok(vec![]),
        };
        if dir.parent() != Some(root.as_path()) {
            return Ok(vec![]);
        }
        let dir_text = dir.to_string_lossy();
        if !SessionService::new(self.db).live_under(&dir_text)?.is_empty() || !(RunStore { db: self.db }).active_in(&dir_text)?.is_empty() {
            return Ok(vec![]);
        }
        let mut removed = vec![];
        for entry in std::fs::read_dir(&dir).with_context(|| format!("read {}", dir.display()))? {
            let path = entry?.path();
            // A real directory with its own `.git` folder: a clone. A symlink, a file or a linked worktree (`.git` is a file) is not ours to judge.
            let is_clone = path.symlink_metadata()?.is_dir() && path.join(".git").symlink_metadata().is_ok_and(|m| m.is_dir());
            if !is_clone {
                continue;
            }
            match self.loses_nothing(&path) {
                Ok(true) => {
                    cockpit_core::paths::remove_scratch(self.db, &path);
                    removed.push(path);
                }
                Ok(false) => {}
                Err(e) => self.db.log_error(ORIGIN, &format!("{} kept: {e:#}", path.display())),
            }
        }
        Ok(removed)
    }

    /// `clean_scratch` for a chat that was just archived: a failure is logged, never the archive's.
    pub fn clean_scratch_logged(&self, session_id: &str) {
        if let Err(e) = self.clean_scratch(session_id) {
            self.db.log_error(ORIGIN, &format!("{session_id}: {e:#}"));
        }
    }

    /// Whether removing the clone loses nothing: clean (the worktree removal's own dirty check), at least one remote,
    /// every ref (branches, tags, stash) reachable from a remote ref, and no linked worktree elsewhere.
    fn loses_nothing(&self, clone: &Path) -> Result<bool> {
        if !WorkspaceService::new(self.db, self.scratch.clone()).dirty_paths(clone)?.is_empty() {
            return Ok(false);
        }
        let git = |args: &[&str]| exec::run_ok(Command::new("git").arg("-C").arg(clone).args(args));
        if git(&["remote"])?.trim().is_empty() || !git(&["rev-list", "-n", "1", "--all", "--not", "--remotes"])?.trim().is_empty() {
            return Ok(false);
        }
        Ok(git(&["worktree", "list", "--porcelain"])?.lines().filter(|l| l.starts_with("worktree ")).count() == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_db;
    use cockpit_core::sessions::{LaunchedRow, SessionService};
    use cockpit_core::types::{Harness, SessionOrigin, SessionState, StartedBy};

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    /// A chat whose scratch folder holds clones of one bare origin: `pushed`, `dirty`, `ahead` (an unpushed commit),
    /// `stashed`, and `local` (no remote), plus a plain `notes.txt`.
    struct Rig {
        _tmp: tempfile::TempDir,
        db: cockpit_core::Db,
        scratch: PathBuf,
        dir: PathBuf,
    }

    impl Rig {
        fn new(state: SessionState) -> Self {
            let (tmp, db) = test_db();
            let root = tmp.path().canonicalize().unwrap();
            let (scratch, origin) = (root.join("scratch"), root.join("origin.git"));
            let dir = scratch.join("chat1");
            std::fs::create_dir_all(&dir).unwrap();
            git(&root, &["init", "-q", "--bare", "-b", "main", origin.to_str().unwrap()]);
            let seed = root.join("seed");
            git(&root, &["clone", "-q", origin.to_str().unwrap(), seed.to_str().unwrap()]);
            git(&seed, &["commit", "-q", "--allow-empty", "-m", "first"]);
            git(&seed, &["push", "-q", "origin", "HEAD:main"]);
            for name in ["pushed", "dirty", "ahead", "stashed"] {
                git(&root, &["clone", "-q", origin.to_str().unwrap(), dir.join(name).to_str().unwrap()]);
            }
            std::fs::write(dir.join("dirty/new.txt"), "x").unwrap();
            git(&dir.join("ahead"), &["commit", "-q", "--allow-empty", "-m", "unpushed"]);
            std::fs::write(dir.join("stashed/f.txt"), "x").unwrap();
            git(&dir.join("stashed"), &["add", "f.txt"]);
            git(&dir.join("stashed"), &["stash", "-q"]);
            std::fs::create_dir_all(dir.join("local")).unwrap();
            git(&dir.join("local"), &["init", "-q", "-b", "main"]);
            std::fs::write(dir.join("notes.txt"), "keep").unwrap();
            let row = LaunchedRow { id: "chat1", harness: Harness::ClaudeCode, origin: SessionOrigin::App, state, cwd: dir.to_str().unwrap(), model: None, title: None, work_item_id: None, workspace_id: None, repo: None, branch: None, parent_session_id: None, started_by: StartedBy::User };
            SessionService::write_launched(&db.conn().unwrap(), &row).unwrap();
            Rig { _tmp: tmp, db, scratch, dir }
        }

        fn clean(&self) -> Vec<String> {
            let removed = ChatTidyService::new(&self.db, self.scratch.clone()).clean_scratch("chat1").unwrap();
            removed.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect()
        }
    }

    #[test]
    fn only_a_clean_fully_pushed_clone_is_removed_and_nothing_else_in_the_folder() {
        let rig = Rig::new(SessionState::Idle);
        cockpit_core::archive::ArchiveService::new(&rig.db).archive(cockpit_core::archive::Archivable::Session, "chat1", cockpit_core::types::ArchivedBy::User, None).unwrap();
        assert_eq!(rig.clean(), ["pushed"]);
        assert!(!rig.dir.join("pushed").exists());
        for kept in ["dirty", "ahead", "stashed", "local", "notes.txt"] {
            assert!(rig.dir.join(kept).exists(), "{kept} must stay");
        }
    }

    #[test]
    fn nothing_is_removed_while_a_session_is_still_in_the_folder() {
        let rig = Rig::new(SessionState::Working);
        // Archived but still working: it is at work in the folder.
        cockpit_core::archive::ArchiveService::new(&rig.db).archive(cockpit_core::archive::Archivable::Session, "chat1", cockpit_core::types::ArchivedBy::User, None).unwrap();
        assert!(rig.clean().is_empty());
        assert!(rig.dir.join("pushed").exists());
    }

    #[test]
    fn a_chat_that_runs_outside_the_scratch_folder_is_left_alone() {
        let rig = Rig::new(SessionState::Idle);
        // The chat's folder is one of the clones, not `<scratch>/<id>`: not a folder made for it.
        rig.db.conn().unwrap().execute("UPDATE sessions SET cwd = ?1 WHERE id = 'chat1'", [rig.dir.join("pushed").to_str().unwrap()]).unwrap();
        assert!(rig.clean().is_empty());
        assert!(rig.dir.join("pushed").exists());
    }
}
