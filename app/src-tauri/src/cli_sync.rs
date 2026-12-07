//! The `cockpit` CLI follows the app: the bundle carries a release `cockpit` built from the same
//! workspace version, and on launch it replaces `~/.local/bin/cockpit` when that one is missing or
//! older. Only for users who use the CLI: it must already exist, or the Claude Code hooks must name
//! it (scripts/install.sh). Failures go to the errors table; nothing is shown.
use cockpit_core::Db;
use std::path::{Path, PathBuf};
use std::process::Command;

const ORIGIN: &str = "cli-sync";

pub fn spawn(db: Db) {
    let Some(bundled) = crate::boot::bundled("cockpit") else { return };
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let _ = std::thread::Builder::new().name("cli-sync".into()).spawn(move || {
        let target = home.join(".local/bin/cockpit");
        if let Err(e) = sync(&bundled, &target, hooks_installed(&home)) {
            db.log_error(ORIGIN, &format!("could not update {}: {e:#}", target.display()));
        }
    });
}

fn sync(bundled: &Path, target: &Path, hooks: bool) -> anyhow::Result<()> {
    let exists = target.exists();
    let installed = if exists { installed_version(target) } else { None };
    if !needs_install(exists, hooks, installed.as_deref(), env!("CARGO_PKG_VERSION")) {
        return Ok(());
    }
    replace(bundled, target)
}

/// Whether to install the bundled CLI over what is at `~/.local/bin/cockpit`.
/// A binary that does not answer `--version` (or answers something unreadable) is replaced.
fn needs_install(exists: bool, hooks: bool, installed: Option<&str>, bundled: &str) -> bool {
    if !exists {
        return hooks;
    }
    match (installed.and_then(parse_version), parse_version(bundled)) {
        (Some(have), Some(ours)) => have < ours,
        (None, Some(_)) => true,
        (_, None) => false,
    }
}

/// `0.4.1` from `cockpit 0.4.1`, `0.4.1`, or `0.4.1-beta.2` (a pre-release counts as its release).
fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let word = text.split_whitespace().last()?;
    let core = word.trim_start_matches('v').split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

fn installed_version(target: &Path) -> Option<String> {
    let out = Command::new(target).arg("--version").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The hooks scripts/install.sh registers run `~/.local/bin/cockpit hook`.
fn hooks_installed(home: &Path) -> bool {
    std::fs::read_to_string(home.join(".claude/settings.json")).is_ok_and(|s| s.contains(".local/bin/cockpit hook"))
}

/// Copies next to the target, then renames over it: the old file is unlinked, never written in place
/// (macOS kills a binary whose signed pages changed), and a hook running meanwhile finds one or the other.
fn replace(bundled: &Path, target: &Path) -> anyhow::Result<()> {
    use anyhow::Context;
    use std::os::unix::fs::PermissionsExt;
    let dir = target.parent().context("target has no folder")?;
    std::fs::create_dir_all(dir)?;
    let fresh = dir.join(".cockpit.new");
    let _ = std::fs::remove_file(&fresh);
    std::fs::copy(bundled, &fresh).with_context(|| format!("copy {}", bundled.display()))?;
    std::fs::set_permissions(&fresh, std::fs::Permissions::from_mode(0o755))?;
    unquarantine(&fresh);
    std::fs::rename(&fresh, target).with_context(|| format!("move into {}", target.display()))?;
    Ok(())
}

/// A downloaded app's files carry the quarantine flag, and the copy would too: a quarantined, ad-hoc
/// signed CLI is refused when run from a terminal.
fn unquarantine(path: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return };
    // SAFETY: both arguments are valid NUL-terminated strings; a missing attribute is an ignored error.
    unsafe { libc::removexattr(c_path.as_ptr(), c"com.apple.quarantine".as_ptr(), 0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_versions() {
        assert_eq!(parse_version("cockpit 0.4.1"), Some((0, 4, 1)));
        assert_eq!(parse_version("0.10.0\n"), Some((0, 10, 0)));
        assert_eq!(parse_version("cockpit 1.2.3-beta.1"), Some((1, 2, 3)));
        assert_eq!(parse_version("v2.0.0"), Some((2, 0, 0)));
        assert_eq!(parse_version("cockpit 1.2"), None);
        assert_eq!(parse_version("cockpit 1.2.3.4"), None);
        assert_eq!(parse_version("garbage"), None);
        assert_eq!(parse_version(""), None);
    }

    #[test]
    fn installs_only_what_is_missing_or_older() {
        // Missing: only for a user whose hooks name it.
        assert!(!needs_install(false, false, None, "0.2.0"));
        assert!(needs_install(false, true, None, "0.2.0"));
        // Older, by any part, compared as numbers (0.10 > 0.9).
        assert!(needs_install(true, false, Some("cockpit 0.1.9"), "0.2.0"));
        assert!(needs_install(true, false, Some("cockpit 0.9.0"), "0.10.0"));
        assert!(needs_install(true, false, Some("cockpit 0.2.0"), "1.0.0"));
        // Same or newer (a dev build ahead of the app) stays.
        assert!(!needs_install(true, true, Some("cockpit 0.2.0"), "0.2.0"));
        assert!(!needs_install(true, false, Some("cockpit 0.3.0"), "0.2.0"));
        // Present but not answering: replaced.
        assert!(needs_install(true, false, None, "0.2.0"));
        assert!(needs_install(true, false, Some("Killed: 9"), "0.2.0"));
    }

    #[test]
    fn replaces_by_rename() {
        let dir = tempfile::tempdir().unwrap();
        let bundled = dir.path().join("bundled");
        std::fs::write(&bundled, b"new").unwrap();
        let target = dir.path().join("bin/cockpit");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, b"old").unwrap();
        use std::os::unix::fs::MetadataExt;
        let old_inode = std::fs::metadata(&target).unwrap().ino();
        replace(&bundled, &target).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert_ne!(std::fs::metadata(&target).unwrap().ino(), old_inode, "a new file, not the old one rewritten");
        assert!(!target.parent().unwrap().join(".cockpit.new").exists());
    }
}
