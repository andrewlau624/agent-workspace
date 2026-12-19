use crate::Db;
use std::path::{Path, PathBuf};

/// `$COCKPIT_HOME`, else `~/.cockpit`. In test builds (this crate's `cfg(test)`, or any crate that turns on the
/// `test-home` feature through its `[dev-dependencies]`) the fallback is a throwaway dir made once per test process
/// instead, so a test never reads or writes the owner's real `~/.cockpit`. `cargo run` and the app never build tests,
/// so they keep `~/.cockpit`.
pub fn home() -> PathBuf {
    match std::env::var_os("COCKPIT_HOME") {
        Some(p) => PathBuf::from(p),
        None => default_home(),
    }
}

#[cfg(not(any(test, feature = "test-home")))]
fn default_home() -> PathBuf {
    dirs::home_dir().expect("no home directory").join(".cockpit")
}

/// Kept (not deleted on exit) because a `static` is never dropped; it lives in the OS temp dir.
#[cfg(any(test, feature = "test-home"))]
fn default_home() -> PathBuf {
    static HOME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    HOME.get_or_init(|| tempfile::Builder::new().prefix("cockpit-test-home-").tempdir().expect("create test COCKPIT_HOME").keep()).clone()
}

/// Where Claude Code keeps its conversations: `$COCKPIT_CLAUDE_PROJECTS`, else `~/.claude/projects`.
pub fn claude_projects_root() -> PathBuf {
    match std::env::var_os("COCKPIT_CLAUDE_PROJECTS") {
        Some(p) => PathBuf::from(p),
        None => dirs::home_dir().expect("no home directory").join(".claude").join("projects"),
    }
}

/// The folder name under `claude_projects_root` for a working directory: Claude Code names it from the directory as the
/// system spells it (symlinks resolved), every non-alphanumeric char as `-`. A directory that is not there is taken as given.
pub fn claude_project_slug(dir: &Path) -> String {
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    dir.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// Where a session started with no folder runs: one fresh folder per session under here.
pub fn scratch() -> PathBuf {
    home().join("scratch")
}

/// Removes a scratch folder after use. A folder that cannot be removed is left behind, and said so in `errors`.
pub fn remove_scratch(db: &Db, dir: &Path) {
    if let Err(e) = std::fs::remove_dir_all(dir) {
        if e.kind() != std::io::ErrorKind::NotFound {
            db.log_error("scratch.remove", &format!("{}: {e}", dir.display()));
        }
    }
}

pub fn db_path() -> PathBuf {
    home().join("cockpit.db")
}

pub fn workflows_dir() -> PathBuf {
    home().join("workflows")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_project_folder_name_is_made_from_the_real_path() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().canonicalize().unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(claude_project_slug(&link), claude_project_slug(&real));
        assert_eq!(claude_project_slug(&real), real.to_string_lossy().replace(|c: char| !c.is_ascii_alphanumeric(), "-"));
        assert_eq!(claude_project_slug(Path::new("/work/app")), "-work-app");
    }

    #[test]
    fn a_scratch_folder_that_cannot_be_removed_is_reported_and_a_missing_one_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        remove_scratch(&db, &dir.path().join("gone"));
        let not_a_folder = dir.path().join("file");
        std::fs::write(&not_a_folder, "x").unwrap();
        remove_scratch(&db, &not_a_folder);
        let logged: Vec<String> = db.conn().unwrap().prepare("SELECT message FROM errors WHERE origin = 'scratch.remove'").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        assert_eq!(logged.len(), 1, "{logged:?}");
        assert!(logged[0].contains("file"));
    }
}
