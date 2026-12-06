//! Finds installed skills on disk and works out their version. Read-only.
use super::types::{SkillInfo, SkillSource};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

/// Prefix Claude Code gives the skills it syncs into `~/.claude/skills/synced` (as seen in its skill list).
const SYNCED_PREFIX: &str = "anthropic-skills";

/// `name` and `description` from SKILL.md frontmatter. Handles plain, quoted and block (`|`, `>`) scalars.
pub fn parse_frontmatter(text: &str) -> (Option<String>, String) {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (None, String::new());
    }
    let front: Vec<&str> = lines.take_while(|l| l.trim() != "---").collect();
    let field = |key: &str| -> Option<String> {
        let at = front.iter().position(|l| l.strip_prefix(key).is_some_and(|r| r.starts_with(':')))?;
        let inline = front[at][key.len() + 1..].trim();
        if inline.is_empty() || matches!(inline.trim_end_matches(['-', '+']), "|" | ">") {
            let block: Vec<&str> = front[at + 1..].iter().take_while(|l| l.starts_with([' ', '\t']) || l.trim().is_empty()).map(|l| l.trim()).collect();
            return Some(block.join(" ").trim().to_owned());
        }
        Some(inline.trim_matches(['"', '\'']).to_owned())
    };
    (field("name").filter(|n| !n.is_empty()), field("description").unwrap_or_default())
}

fn rfc3339(secs: i64) -> Option<String> {
    Some(chrono::DateTime::from_timestamp(secs, 0)?.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

fn in_git_repo(dir: &Path) -> bool {
    dir.ancestors().any(|d| d.join(".git").exists())
}

/// `(version, changed_at)` for a skill directory: the last commit that touched it when it is
/// tracked in git, otherwise a hash of SKILL.md's mtime and size.
pub fn version_of(dir: &Path) -> (Option<String>, Option<String>) {
    let real = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    if in_git_repo(&real) {
        let out = Command::new("git").arg("-C").arg(&real).args(["log", "-1", "--format=%h %ct", "--", "."]).output();
        if let Ok(out) = out {
            let line = String::from_utf8_lossy(&out.stdout);
            if let Some((sha, secs)) = line.trim().split_once(' ') {
                return (Some(format!("git:{sha}")), secs.parse().ok().and_then(rfc3339));
            }
        }
    }
    let Ok(meta) = std::fs::metadata(real.join("SKILL.md")) else { return (None, None) };
    let secs = meta.modified().ok().and_then(|m| m.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    // FNV-1a over mtime and size: stable across runs, changes when the file does.
    let hash = secs.to_le_bytes().iter().chain(meta.len().to_le_bytes().iter()).fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100000001b3));
    (Some(format!("mtime:{:08x}", hash as u32)), rfc3339(secs as i64))
}

/// Directories holding a SKILL.md under `root`, at most `depth` levels down. Does not look
/// inside a skill directory, and skips hidden directories (`.trash`, `.git`).
fn skill_dirs(root: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    for dir in dirs {
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if name.starts_with('.') || name == "node_modules" {
            continue;
        }
        if dir.join("SKILL.md").is_file() {
            out.push(dir);
        } else if depth > 1 {
            skill_dirs(&dir, depth - 1, out);
        }
    }
}

fn read_skill(dir: &Path, source: SkillSource, prefix: Option<&str>) -> Option<SkillInfo> {
    let text = std::fs::read_to_string(dir.join("SKILL.md")).ok()?;
    let (name, description) = parse_frontmatter(&text);
    let name = name.unwrap_or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    let (version, version_changed_at) = version_of(dir);
    Some(SkillInfo {
        name: prefix.map_or(name.clone(), |p| format!("{p}:{name}")),
        source,
        path: dir.to_string_lossy().into_owned(),
        description,
        version,
        version_changed_at,
    })
}

/// The project skill directories that apply to `cwd`: `.claude/skills` in it and its ancestors.
/// The user's own `~/.claude/skills` is an ancestor's `.claude/skills` too; it is not a project's.
pub fn project_skill_roots(claude_home: &Path, cwd: &Path) -> Vec<PathBuf> {
    let user_root = claude_home.join("skills");
    let same = |a: &Path, b: &Path| a == b || std::fs::canonicalize(a).ok().zip(std::fs::canonicalize(b).ok()).is_some_and(|(x, y)| x == y);
    cwd.ancestors().map(|d| d.join(".claude").join("skills")).filter(|d| d.is_dir() && !same(d, &user_root)).collect()
}

/// Every installed skill: project skills (for the given directories), `~/.claude/skills`,
/// synced skills and the skills of installed plugins. The first definition of a name wins.
pub fn scan(claude_home: &Path, project_dirs: &[PathBuf]) -> Vec<SkillInfo> {
    let mut found: Vec<SkillInfo> = vec![];
    let mut add = |root: &Path, depth: usize, source: SkillSource, prefix: Option<&str>| {
        let mut dirs = vec![];
        skill_dirs(root, depth, &mut dirs);
        found.extend(dirs.iter().filter_map(|d| read_skill(d, source, prefix)));
    };
    for project in project_dirs {
        for root in project_skill_roots(claude_home, project) {
            add(&root, 1, SkillSource::Project, None);
        }
    }
    let user_root = claude_home.join("skills");
    add(&user_root, 1, SkillSource::User, None);
    add(&user_root.join("synced"), 2, SkillSource::Synced, Some(SYNCED_PREFIX));

    // installed_plugins.json: {"plugins": {"<plugin>@<marketplace>": [{"installPath": "..."}]}}
    let manifest = std::fs::read_to_string(claude_home.join("plugins").join("installed_plugins.json")).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok());
    if let Some(plugins) = manifest.as_ref().and_then(|m| m.get("plugins")).and_then(Value::as_object) {
        for (key, installs) in plugins {
            let plugin = key.split('@').next().unwrap_or(key);
            for install in installs.as_array().into_iter().flatten() {
                if let Some(path) = install.get("installPath").and_then(Value::as_str) {
                    add(Path::new(path), 4, SkillSource::Plugin, Some(plugin));
                }
            }
        }
    }
    let mut seen = HashSet::new();
    found.retain(|s| seen.insert(s.name.clone()));
    found
}

/// Where a skill named by the `Skill` tool or a slash command lives, without a full scan:
/// the project's `.claude/skills/<name>`, then `~/.claude/skills/<name>`. Hooks use this.
pub fn find_skill_dir(claude_home: &Path, cwd: Option<&Path>, name: &str) -> Option<PathBuf> {
    let bare = name.rsplit(':').next().unwrap_or(name);
    if bare.is_empty() || bare.contains(['/', '\\']) || bare.starts_with('.') {
        return None;
    }
    let roots = cwd.map(|c| project_skill_roots(claude_home, c)).unwrap_or_default().into_iter().chain([claude_home.join("skills")]);
    roots.map(|r| r.join(bare)).find(|d| d.join("SKILL.md").is_file())
}

/// `owner/name` from the git remote of the repository containing `cwd` (read from `.git/config`,
/// no subprocess), else the repository directory's name.
pub fn repo_for_cwd(cwd: &Path) -> Option<String> {
    let root = cwd.ancestors().find(|d| d.join(".git").exists())?;
    let dot_git = root.join(".git");
    // A worktree's `.git` is a file: "gitdir: <main>/.git/worktrees/<name>".
    let git_dir = if dot_git.is_file() {
        let text = std::fs::read_to_string(&dot_git).ok()?;
        let dir = PathBuf::from(text.trim().strip_prefix("gitdir:")?.trim());
        dir.ancestors().find(|d| d.join("config").is_file())?.to_path_buf()
    } else {
        dot_git
    };
    let config = std::fs::read_to_string(git_dir.join("config")).unwrap_or_default();
    let url = config.lines().map(str::trim).find_map(|l| l.strip_prefix("url = "));
    let from_url = url.and_then(|u| {
        let path = u.trim_end_matches('/').trim_end_matches(".git");
        let mut parts = path.rsplit(['/', ':']);
        let (name, owner) = (parts.next()?, parts.next()?);
        (!name.is_empty() && !owner.is_empty()).then(|| format!("{owner}/{name}"))
    });
    from_url.or_else(|| root.file_name().map(|n| n.to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn skill(dir: &Path, body: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("SKILL.md"), body).unwrap();
    }

    #[test]
    fn frontmatter_forms() {
        assert_eq!(parse_frontmatter("---\nname: a\ndescription: Does a thing.\n---\nbody"), (Some("a".into()), "Does a thing.".into()));
        assert_eq!(parse_frontmatter("---\nname: codex\nversion: 1\ndescription: |\n  Line one\n  line two.\nallowed-tools:\n  - Bash\n---\n").1, "Line one line two.");
        assert_eq!(parse_frontmatter("---\ndescription: \"Quoted: yes\"\n---\n"), (None, "Quoted: yes".into()));
        assert_eq!(parse_frontmatter("# no frontmatter"), (None, String::new()));
    }

    #[test]
    fn scans_user_synced_plugin_and_project_skills() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("claude");
        skill(&home.join("skills/codex"), "---\nname: codex\ndescription: Second opinion.\n---\n");
        skill(&home.join("skills/.trash/old"), "---\nname: old\n---\n");
        skill(&home.join("skills/synced/bucket-1/pdf"), "---\nname: pdf\ndescription: PDFs.\n---\n");
        let plugin = tmp.path().join("cache/mem/1.0");
        skill(&plugin.join("skills/recall"), "---\ndescription: Recall memory.\n---\n");
        fs::create_dir_all(home.join("plugins")).unwrap();
        fs::write(home.join("plugins/installed_plugins.json"), serde_json::json!({"version": 2, "plugins": {"mem@market": [{"installPath": plugin}]}}).to_string()).unwrap();
        let project = tmp.path().join("proj/sub");
        skill(&tmp.path().join("proj/.claude/skills/deploy"), "---\nname: deploy\ndescription: Ship it.\n---\n");
        fs::create_dir_all(&project).unwrap();

        let found = scan(&home, std::slice::from_ref(&project));
        let names: Vec<(&str, SkillSource)> = found.iter().map(|s| (s.name.as_str(), s.source)).collect();
        assert_eq!(names, vec![("deploy", SkillSource::Project), ("codex", SkillSource::User), ("anthropic-skills:pdf", SkillSource::Synced), ("mem:recall", SkillSource::Plugin)]);
        assert!(found[1].version.as_deref().unwrap().starts_with("mtime:"));
        assert!(found[1].version_changed_at.is_some());

        // A session started below the directory that holds `.claude` sees the user's skills as user skills.
        let nested = tmp.path().join("deep/er");
        fs::create_dir_all(&nested).unwrap();
        let alt_home = tmp.path().join(".claude");
        skill(&alt_home.join("skills/mine"), "---\nname: mine\n---\n");
        assert_eq!(scan(&alt_home, &[nested]).iter().map(|s| (s.name.as_str(), s.source)).collect::<Vec<_>>(), vec![("mine", SkillSource::User)]);

        assert_eq!(find_skill_dir(&home, Some(&project), "deploy"), Some(tmp.path().join("proj/.claude/skills/deploy")));
        assert_eq!(find_skill_dir(&home, None, "codex"), Some(home.join("skills/codex")));
        assert_eq!(find_skill_dir(&home, None, "../etc"), None);
    }

    #[test]
    fn repo_from_git_config() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("app");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::write(repo.join(".git/config"), "[remote \"origin\"]\n\turl = git@github.com:acme/app.git\n").unwrap();
        assert_eq!(repo_for_cwd(&repo.join("src")).as_deref(), Some("acme/app"));
        fs::write(repo.join(".git/config"), "[core]\n").unwrap();
        assert_eq!(repo_for_cwd(&repo).as_deref(), Some("app"));
        assert_eq!(repo_for_cwd(tmp.path()), None);
    }
}
