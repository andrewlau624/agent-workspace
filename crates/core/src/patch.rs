//! Unified diffs (`git diff`, `gh pr diff`) split into files and hunks: the one parser for every diff the app shows.
use serde::{Deserialize, Serialize};

/// One hunk of a file change, as `diff -u` counts lines. `lines` start with ` `, `-` or `+`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DiffHunk {
    #[serde(alias = "oldStart")]
    pub old_start: u32,
    #[serde(alias = "oldLines")]
    pub old_lines: u32,
    #[serde(alias = "newStart")]
    pub new_start: u32,
    #[serde(alias = "newLines")]
    pub new_lines: u32,
    pub lines: Vec<String>,
}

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

/// Splits `git diff` output (default `a/` `b/` prefixes, rename detection) into files.
pub fn parse_patch(patch: &str) -> Vec<FileChange> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_a_pull_request_diff_into_files_with_hunks() {
        let diff = "diff --git a/src/a.rs b/src/a.rs\nindex 1..2 100644\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,2 +1,3 @@ fn a\n fn a() {}\n-fn b() {}\n+fn b() { 1 }\n+fn c() {}\ndiff --git a/new.md b/new.md\nnew file mode 100644\n--- /dev/null\n+++ b/new.md\n@@ -0,0 +1 @@\n+hello\n\\ No newline at end of file\n";
        let files = parse_patch(diff);
        let summary: Vec<_> = files.iter().map(|f| (f.path.as_str(), f.status, f.insertions, f.deletions, f.hunks.len())).collect();
        assert_eq!(summary, vec![("src/a.rs", ChangeStatus::Modified, 2, 1, 1), ("new.md", ChangeStatus::Added, 1, 0, 1)]);
        assert_eq!(files[0].hunks[0], DiffHunk { old_start: 1, old_lines: 2, new_start: 1, new_lines: 3, lines: vec![" fn a() {}".into(), "-fn b() {}".into(), "+fn b() { 1 }".into(), "+fn c() {}".into()] });
    }
}
