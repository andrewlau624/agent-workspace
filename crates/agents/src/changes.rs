//! What a session's working folder has changed, read from git: the working tree against the point
//! where the branch left the default branch, plus the files git does not track yet.
use crate::types::DiffHunk;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

/// A file with more changed lines than this is listed with its counts but without hunks.
const MAX_HUNK_LINES: u32 = 2000;
/// An untracked file larger than this is listed but not read.
const MAX_UNTRACKED_BYTES: u64 = 200 * 1024;
/// Untracked files past this many are listed but not read (an unignored build folder).
const MAX_UNTRACKED_READS: usize = 500;
/// Git looks for a NUL in this many leading bytes to call a file binary.
const BINARY_SNIFF_BYTES: usize = 8000;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChangeStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FileChange {
    /// Relative to the repository root, `/`-separated.
    pub path: String,
    pub status: ChangeStatus,
    pub insertions: u32,
    pub deletions: u32,
    pub binary: bool,
    /// Empty for a binary file and for one over the size caps.
    pub hunks: Vec<DiffHunk>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SessionChanges {
    pub is_repo: bool,
    /// `None` on a detached HEAD.
    pub branch: Option<String>,
    /// What the working tree is compared with: the default branch's name when the comparison starts
    /// where the current branch left it, else `HEAD`. `None` in a repository with no commit.
    pub base: Option<String>,
    pub insertions: u32,
    pub deletions: u32,
    pub files: Vec<FileChange>,
}

/// The changes in the repository that holds `folder`. A folder outside any repository (or a missing
/// one) is `is_repo: false`, not an error.
pub fn session_changes(folder: &Path) -> Result<SessionChanges> {
    let Some(root) = git(folder, &["rev-parse", "--show-toplevel"]) else { return Ok(SessionChanges::default()) };
    let root = Path::new(&root);
    let branch = git(root, &["symbolic-ref", "--short", "-q", "HEAD"]);
    let (base, against) = if git(root, &["rev-parse", "--verify", "-q", "HEAD^{commit}"]).is_none() {
        (None, git(root, &["hash-object", "-t", "tree", "/dev/null"]).context("empty tree id")?)
    } else {
        match fork_point(root, branch.as_deref()) {
            Some((name, commit)) => (Some(name), commit),
            None => (Some("HEAD".to_string()), "HEAD".to_string()),
        }
    };
    let patch = git_bytes(root, &["-c", "core.quotepath=false", "diff", "--no-color", "--no-ext-diff", "--no-textconv", "-M", "--src-prefix=a/", "--dst-prefix=b/", &against, "--"])?;
    let mut files = parse_patch(&String::from_utf8_lossy(&patch));
    let untracked = git_bytes(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let untracked = String::from_utf8_lossy(&untracked);
    for (i, path) in untracked.split('\0').filter(|p| !p.is_empty()).enumerate() {
        files.push(untracked_file(root, path, i < MAX_UNTRACKED_READS));
    }
    for file in &mut files {
        if file.insertions + file.deletions > MAX_HUNK_LINES {
            file.hunks.clear();
        }
    }
    Ok(SessionChanges {
        is_repo: true,
        branch,
        base,
        insertions: files.iter().map(|f| f.insertions).sum(),
        deletions: files.iter().map(|f| f.deletions).sum(),
        files,
    })
}

/// The default branch's name and the commit where HEAD left it; `None` when HEAD is on the default
/// branch, when no default branch is found, or when the two share no history.
fn fork_point(root: &Path, branch: Option<&str>) -> Option<(String, String)> {
    let remote_head = git(root, &["symbolic-ref", "--short", "-q", "refs/remotes/origin/HEAD"]);
    let default = remote_head.as_deref().into_iter().chain(["main", "master"]).find(|name| git(root, &["rev-parse", "--verify", "-q", &format!("{name}^{{commit}}")]).is_some())?;
    if branch == Some(default.strip_prefix("origin/").unwrap_or(default)) {
        return None;
    }
    let commit = git(root, &["merge-base", "HEAD", default])?;
    Some((default.to_string(), commit))
}

fn git_command(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    // A reader must not take the index lock from the agent working in the same folder.
    command.arg("-C").arg(dir).args(args).env("GIT_OPTIONAL_LOCKS", "0").stdin(Stdio::null());
    command
}

/// Trimmed stdout of a git call that succeeded with output; `None` otherwise.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = git_command(dir, args).stderr(Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (output.status.success() && !text.is_empty()).then_some(text)
}

fn git_bytes(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = git_command(dir, args).output().context("run git")?;
    if !output.status.success() {
        bail!("git {} failed: {}", args.join(" "), String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(output.stdout)
}

/// Splits `git diff` output (default `a/` `b/` prefixes, rename detection) into files.
fn parse_patch(patch: &str) -> Vec<FileChange> {
    let mut files: Vec<FileChange> = Vec::new();
    let mut current: Option<FileChange> = None;
    let mut in_hunk = false;
    for line in patch.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            finish(&mut files, current.take());
            in_hunk = false;
            current = Some(FileChange { path: header_path(rest), status: ChangeStatus::Modified, insertions: 0, deletions: 0, binary: false, hunks: Vec::new() });
            continue;
        }
        let Some(file) = current.as_mut() else { continue };
        if let Some(hunk) = line.strip_prefix("@@ ").and_then(hunk_header) {
            in_hunk = true;
            file.hunks.push(hunk);
        } else if in_hunk {
            match line.as_bytes().first() {
                Some(b'+') => file.insertions += 1,
                Some(b'-') => file.deletions += 1,
                Some(b' ') => {}
                // `\ No newline at end of file`
                _ => continue,
            }
            if let Some(hunk) = file.hunks.last_mut() {
                hunk.lines.push(line.to_string());
            }
        } else if line.starts_with("new file mode ") {
            file.status = ChangeStatus::Added;
        } else if line.starts_with("deleted file mode ") {
            file.status = ChangeStatus::Deleted;
        } else if let Some(to) = line.strip_prefix("rename to ") {
            file.status = ChangeStatus::Renamed;
            file.path = unquote(to);
        } else if line.starts_with("Binary files ") || line == "GIT binary patch" {
            file.binary = true;
        }
    }
    finish(&mut files, current);
    files
}

/// A file whose type changed (file to symlink) comes as a deletion then an addition of one path:
/// that is one modified file.
fn finish(files: &mut Vec<FileChange>, file: Option<FileChange>) {
    let Some(file) = file else { return };
    match files.last_mut().filter(|last| last.path == file.path) {
        Some(last) => {
            last.status = ChangeStatus::Modified;
            last.insertions += file.insertions;
            last.deletions += file.deletions;
            last.binary |= file.binary;
            last.hunks.extend(file.hunks);
        }
        None => files.push(file),
    }
}

/// The path in `a/<path> b/<path>` (each side quoted when git had to escape it). The two sides are
/// the same path except in a rename, whose `rename to` line replaces this.
fn header_path(rest: &str) -> String {
    let half = rest.get(..rest.len().saturating_sub(1) / 2).unwrap_or(rest);
    let path = unquote(half);
    path.strip_prefix("a/").map(str::to_string).unwrap_or(path)
}

/// Undoes git's C-style quoting of a path with a quote, backslash or control character in it.
fn unquote(text: &str) -> String {
    let Some(inner) = text.strip_prefix('"').and_then(|t| t.strip_suffix('"')) else { return text.to_string() };
    let mut out = Vec::with_capacity(inner.len());
    let mut bytes = inner.bytes().peekable();
    while let Some(byte) = bytes.next() {
        if byte != b'\\' {
            out.push(byte);
            continue;
        }
        match bytes.next() {
            Some(b'n') => out.push(b'\n'),
            Some(b't') => out.push(b'\t'),
            Some(b'r') => out.push(b'\r'),
            Some(b'a') => out.push(7),
            Some(b'b') => out.push(8),
            Some(b'f') => out.push(12),
            Some(b'v') => out.push(11),
            Some(digit @ b'0'..=b'7') => {
                let mut value = u32::from(digit - b'0');
                for _ in 0..2 {
                    match bytes.peek() {
                        Some(next @ b'0'..=b'7') => value = value * 8 + u32::from(next - b'0'),
                        _ => break,
                    }
                    bytes.next();
                }
                out.push(value as u8);
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parses `-12,3 +14,5 @@ ...` (the text after `@@ `); a missing count is 1.
fn hunk_header(rest: &str) -> Option<DiffHunk> {
    let mut parts = rest.split(' ');
    let range = |part: &str, sign: char| -> Option<(u32, u32)> {
        let part = part.strip_prefix(sign)?;
        let (start, lines) = part.split_once(',').unwrap_or((part, "1"));
        Some((start.parse().ok()?, lines.parse().ok()?))
    };
    let (old_start, old_lines) = range(parts.next()?, '-')?;
    let (new_start, new_lines) = range(parts.next()?, '+')?;
    Some(DiffHunk { old_start, old_lines, new_start, new_lines, lines: Vec::new() })
}

/// An untracked file as an addition: its text as one hunk, unless it is binary, too large, not a
/// regular file, or `read` is off.
fn untracked_file(root: &Path, path: &str, read: bool) -> FileChange {
    let mut file = FileChange { path: path.to_string(), status: ChangeStatus::Added, insertions: 0, deletions: 0, binary: false, hunks: Vec::new() };
    let full = root.join(path);
    let small_file = std::fs::symlink_metadata(&full).is_ok_and(|m| m.is_file() && m.len() <= MAX_UNTRACKED_BYTES);
    if !read || !small_file {
        return file;
    }
    let mut bytes = Vec::new();
    let Ok(_) = std::fs::File::open(&full).and_then(|f| f.take(MAX_UNTRACKED_BYTES).read_to_end(&mut bytes)) else { return file };
    let sniffed = &bytes[..bytes.len().min(BINARY_SNIFF_BYTES)];
    let Some(text) = std::str::from_utf8(&bytes).ok().filter(|_| !sniffed.contains(&0)) else {
        file.binary = true;
        return file;
    };
    let lines: Vec<String> = text.lines().map(|line| format!("+{line}")).collect();
    file.insertions = lines.len() as u32;
    if !lines.is_empty() {
        file.hunks.push(DiffHunk { old_start: 0, old_lines: 0, new_start: 1, new_lines: file.insertions, lines });
    }
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(dir: &Path, args: &[&str]) {
        let status = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).status().unwrap();
        assert!(status.success(), "git {args:?}");
    }

    #[test]
    fn session_changes_reports_branch_work_against_the_default_branch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        run(root, &["init", "-q", "-b", "main"]);
        std::fs::write(root.join("keep.txt"), "one\ntwo\nthree\n").unwrap();
        std::fs::write(root.join("gone.txt"), "bye\n").unwrap();
        std::fs::write(root.join("old name.txt"), "a\nb\nc\nd\n").unwrap();
        std::fs::write(root.join(".gitignore"), "ignored.log\n").unwrap();
        run(root, &["add", "."]);
        run(root, &["commit", "-q", "-m", "base"]);
        run(root, &["checkout", "-q", "-b", "feature"]);
        // One change committed on the branch, the rest left in the working tree: both count.
        std::fs::write(root.join("committed.txt"), "c\n").unwrap();
        run(root, &["add", "."]);
        run(root, &["commit", "-q", "-m", "branch work"]);
        std::fs::write(root.join("keep.txt"), "one\n2\nthree\nfour\n").unwrap();
        std::fs::remove_file(root.join("gone.txt")).unwrap();
        run(root, &["mv", "old name.txt", "new name.txt"]);
        std::fs::write(root.join("blob.bin"), [0u8, 1, 2, 0]).unwrap();
        std::fs::write(root.join("ignored.log"), "noise\n").unwrap();
        std::fs::create_dir(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/new.txt"), "x\ny\n").unwrap();

        // Asked from a subfolder, paths are still relative to the repository root.
        let changes = session_changes(&root.join("sub")).unwrap();
        assert!(changes.is_repo);
        assert_eq!(changes.branch.as_deref(), Some("feature"));
        assert_eq!(changes.base.as_deref(), Some("main"));
        let summary: Vec<_> = changes.files.iter().map(|f| (f.path.as_str(), f.status, f.insertions, f.deletions, f.binary, f.hunks.len())).collect();
        assert_eq!(
            summary,
            vec![
                ("committed.txt", ChangeStatus::Added, 1, 0, false, 1),
                ("gone.txt", ChangeStatus::Deleted, 0, 1, false, 1),
                ("keep.txt", ChangeStatus::Modified, 2, 1, false, 1),
                ("new name.txt", ChangeStatus::Renamed, 0, 0, false, 0),
                ("blob.bin", ChangeStatus::Added, 0, 0, true, 0),
                ("sub/new.txt", ChangeStatus::Added, 2, 0, false, 1),
            ]
        );
        assert_eq!((changes.insertions, changes.deletions), (5, 2));
        let hunk = |path: &str| changes.files.iter().find(|f| f.path == path).unwrap().hunks[0].clone();
        let lines = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(hunk("keep.txt"), DiffHunk { old_start: 1, old_lines: 3, new_start: 1, new_lines: 4, lines: lines(&[" one", "-two", "+2", " three", "+four"]) });
        assert_eq!(hunk("gone.txt"), DiffHunk { old_start: 1, old_lines: 1, new_start: 0, new_lines: 0, lines: lines(&["-bye"]) });
        assert_eq!(hunk("sub/new.txt"), DiffHunk { old_start: 0, old_lines: 0, new_start: 1, new_lines: 2, lines: lines(&["+x", "+y"]) });
        assert_eq!(serde_json::to_value(&changes.files[3]).unwrap()["status"], "renamed");

        // On the default branch itself the comparison is with the last commit.
        run(root, &["checkout", "-q", "-f", "main"]);
        std::fs::write(root.join("keep.txt"), "one\ntwo\n").unwrap();
        let changes = session_changes(root).unwrap();
        assert_eq!((changes.branch.as_deref(), changes.base.as_deref()), (Some("main"), Some("HEAD")));
        assert!(changes.files.iter().any(|f| f.path == "keep.txt" && f.status == ChangeStatus::Modified && f.deletions == 1));
        assert!(!changes.files.iter().any(|f| f.path == "committed.txt"));
    }

    #[test]
    fn session_changes_outside_a_repo_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "a\n").unwrap();
        assert_eq!(session_changes(dir.path()).unwrap(), SessionChanges::default());
        assert_eq!(session_changes(&dir.path().join("missing")).unwrap(), SessionChanges::default());
    }

    #[test]
    fn session_changes_caps_large_files_and_unquotes_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        run(root, &["init", "-q", "-b", "main"]);
        // No commit yet: everything staged is an addition, compared with nothing.
        std::fs::write(root.join("quo\"te.txt"), "q\n").unwrap();
        run(root, &["add", "."]);
        std::fs::write(root.join("long.txt"), "l\n".repeat(MAX_HUNK_LINES as usize + 1)).unwrap();
        std::fs::write(root.join("huge.txt"), "h".repeat(MAX_UNTRACKED_BYTES as usize + 1)).unwrap();
        let changes = session_changes(root).unwrap();
        assert_eq!((changes.branch.as_deref(), changes.base.as_deref()), (Some("main"), None));
        let summary: Vec<_> = changes.files.iter().map(|f| (f.path.as_str(), f.status, f.insertions, f.hunks.len())).collect();
        assert_eq!(
            summary,
            vec![("quo\"te.txt", ChangeStatus::Added, 1, 1), ("huge.txt", ChangeStatus::Added, 0, 0), ("long.txt", ChangeStatus::Added, MAX_HUNK_LINES + 1, 0)]
        );
    }
}
