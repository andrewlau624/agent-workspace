use std::path::PathBuf;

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
