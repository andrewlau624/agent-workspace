use std::path::PathBuf;

/// `$COCKPIT_HOME` or `~/.cockpit`. Tests set `COCKPIT_HOME` to a temp dir.
pub fn home() -> PathBuf {
    match std::env::var_os("COCKPIT_HOME") {
        Some(p) => PathBuf::from(p),
        None => dirs::home_dir().expect("no home directory").join(".cockpit"),
    }
}

/// Where a session started with no folder runs: one fresh folder per session under here.
pub fn scratch() -> PathBuf {
    home().join("scratch")
}

pub fn db_path() -> PathBuf {
    home().join("cockpit.db")
}

pub fn workflows_dir() -> PathBuf {
    home().join("workflows")
}
