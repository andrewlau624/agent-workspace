//! File suggestions for `@` mentions. The SDK has no call for them (its `file_suggestions` control
//! request is not exported), so the list comes from the folder itself: `git ls-files` where the
//! folder is in a repository (tracked and untracked files, `.gitignore` respected), else a bounded
//! walk that skips hidden and dependency folders.
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// A folder's listing is reused for this long, so typing a query lists the folder once.
const LISTING_TTL: Duration = Duration::from_secs(5);
/// A walk outside a repository stops after this many entries.
const WALK_MAX: usize = 50_000;
const WALK_SKIP: &[&str] = &["node_modules", "target", "dist", "build", "__pycache__", "venv"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FileSuggestion {
    /// Relative to the folder that was searched, `/`-separated; a folder ends in `/`.
    pub path: String,
    pub is_dir: bool,
}

type Listing = Arc<Vec<String>>;

fn cache() -> &'static Mutex<HashMap<PathBuf, (Instant, Listing)>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (Instant, Listing)>>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

/// Up to `limit` files and folders under `cwd` that match `query`, best first. An empty query
/// lists the shallowest entries. Matching ignores case: a name that starts with the query beats a
/// name that contains it, which beats a path that contains it, which beats the query's letters
/// appearing in order.
pub fn file_suggest(cwd: &Path, query: &str, limit: usize) -> Result<Vec<FileSuggestion>> {
    anyhow::ensure!(cwd.is_dir(), "{} is not a folder", cwd.display());
    let listing = listing(cwd)?;
    let query = query.trim().trim_start_matches("./").to_lowercase();
    let mut scored: Vec<(i64, &String)> = listing.iter().filter_map(|path| Some((score(path, &query)?, path))).collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    Ok(scored.into_iter().take(limit).map(|(_, path)| FileSuggestion { path: path.clone(), is_dir: path.ends_with('/') }).collect())
}

fn listing(cwd: &Path) -> Result<Listing> {
    if let Some((at, listing)) = cache().lock().unwrap().get(cwd) {
        if at.elapsed() < LISTING_TTL {
            return Ok(listing.clone());
        }
    }
    let files = match git_files(cwd) {
        Some(files) => files,
        None => walk(cwd),
    };
    // Every folder that holds a listed file is an entry too, so `@src/` can be completed.
    let mut entries: BTreeSet<String> = BTreeSet::new();
    for file in files {
        let mut end = 0;
        while let Some(slash) = file[end..].find('/') {
            end += slash + 1;
            entries.insert(file[..end].to_owned());
        }
        entries.insert(file);
    }
    let listing: Listing = Arc::new(entries.into_iter().collect());
    let mut cache = cache().lock().unwrap();
    // A folder asked about once would otherwise stay listed for as long as the app runs.
    cache.retain(|_, (at, _)| at.elapsed() < LISTING_TTL);
    cache.insert(cwd.to_path_buf(), (Instant::now(), listing.clone()));
    Ok(listing)
}

/// Tracked and untracked-but-not-ignored files, relative to `cwd`. `None` outside a repository or without git.
fn git_files(cwd: &Path) -> Option<Vec<String>> {
    let output = std::process::Command::new("git").arg("-C").arg(cwd).args(["ls-files", "--cached", "--others", "--exclude-standard", "-z"]).stderr(std::process::Stdio::null()).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).split('\0').filter(|p| !p.is_empty()).map(str::to_owned).collect())
}

fn walk(cwd: &Path) -> Vec<String> {
    let mut files = Vec::new();
    let mut folders = vec![cwd.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || WALK_SKIP.contains(&name.as_str()) {
                continue;
            }
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                folders.push(entry.path());
            } else if let Ok(relative) = entry.path().strip_prefix(cwd) {
                files.push(relative.to_string_lossy().replace('\\', "/"));
            }
            if files.len() >= WALK_MAX {
                return files;
            }
        }
    }
    files
}

fn score(path: &str, query: &str) -> Option<i64> {
    let lower = path.to_lowercase();
    let length = lower.len() as i64;
    if query.is_empty() {
        let depth = lower.trim_end_matches('/').matches('/').count() as i64;
        return Some(-(depth * 1000 + length));
    }
    let name = lower.trim_end_matches('/').rsplit('/').next().unwrap_or(&lower);
    if name == query || lower.trim_end_matches('/') == query {
        return Some(10_000 - length);
    }
    // Among names that match, the one with the least besides the query first.
    let extra = (name.len() as i64 - query.len() as i64).max(0) * 50;
    if name.starts_with(query) {
        return Some(8_000 - extra - length);
    }
    if name.contains(query) {
        return Some(6_000 - extra - length);
    }
    if lower.contains(query) {
        return Some(4_000 - length);
    }
    // The query's letters in order, anywhere in the path.
    let mut rest = lower.chars();
    query.chars().all(|c| rest.any(|p| p == c)).then_some(1_000 - length)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(found: &[FileSuggestion]) -> Vec<&str> {
        found.iter().map(|f| f.path.as_str()).collect()
    }

    #[test]
    fn a_listing_that_has_expired_leaves_the_cache_when_another_folder_is_listed() {
        let (old, new) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let long_ago = Instant::now().checked_sub(LISTING_TTL * 2).expect("the machine has been up for a few seconds");
        cache().lock().unwrap().insert(old.path().to_path_buf(), (long_ago, Arc::default()));
        listing(new.path()).unwrap();
        let cache = cache().lock().unwrap();
        assert!(!cache.contains_key(old.path()) && cache.contains_key(new.path()));
    }

    #[test]
    fn suggests_files_best_match_first_and_respects_gitignore() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for file in ["src/main.rs", "src/views/Session.tsx", "docs/session-notes.md", "target/debug/session.o", "README.md", ".env"] {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            std::fs::write(root.join(file), "x").unwrap();
        }
        std::fs::write(root.join(".gitignore"), "target/\n.env\n").unwrap();
        let git = std::process::Command::new("git").arg("-C").arg(root).args(["init", "-q"]).status().is_ok_and(|s| s.success());

        let found = file_suggest(root, "session", 10).unwrap();
        // The name that starts with the query first; the ignored build output never.
        assert_eq!(paths(&found)[..2], ["src/views/Session.tsx", "docs/session-notes.md"]);
        assert!(!paths(&found).iter().any(|p| p.starts_with("target/")), "{found:?}");
        if git {
            assert!(file_suggest(root, ".env", 10).unwrap().is_empty());
        }
        // Folders are entries, an empty query lists the top of the tree, letters in order match.
        assert_eq!(file_suggest(root, "views", 3).unwrap()[0], FileSuggestion { path: "src/views/".into(), is_dir: true });
        let top = file_suggest(root, "", 4).unwrap();
        assert!(paths(&top).contains(&"README.md") && paths(&top).contains(&"src/"), "{top:?}");
        assert_eq!(paths(&file_suggest(root, "smrs", 1).unwrap()), ["src/main.rs"]);
        assert!(file_suggest(&root.join("missing"), "x", 5).is_err());
    }
}
