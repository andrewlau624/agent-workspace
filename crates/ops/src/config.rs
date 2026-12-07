//! `~/.cockpit/config.toml`. Other crates may keep their own sections there; this crate reads
//! `[github]`, `[workspaces]` and `[automations]` and ignores the rest.
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Config {
    #[serde(default)]
    pub github: GithubConfig,
    #[serde(default)]
    pub workspaces: WorkspacesConfig,
    #[serde(default)]
    pub automations: AutomationsConfig,
}

/// Guards shared by every automation (`[automations]`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AutomationsConfig {
    /// USD of agent runs per local day; at the cap, scheduled and triggered agent runs stop starting.
    #[serde(default = "default_daily_budget")]
    pub daily_budget: f64,
    /// Agent runs going at once (RAM).
    #[serde(default = "default_max_concurrent")]
    pub max_concurrent: u32,
    /// `owner/name` → the project's own test command, used by `verify` and before publishing
    /// when the automation names none.
    #[serde(default)]
    pub verify: BTreeMap<String, String>,
}

fn default_daily_budget() -> f64 {
    5.0
}

fn default_max_concurrent() -> u32 {
    2
}

impl Default for AutomationsConfig {
    fn default() -> Self {
        Self { daily_budget: default_daily_budget(), max_concurrent: default_max_concurrent(), verify: BTreeMap::new() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GithubConfig {
    /// `owner/name` repositories to poll.
    #[serde(default)]
    pub repos: Vec<String>,
    /// Your GitHub login. Defaults to the `gh` account.
    #[serde(default)]
    pub login: Option<String>,
    /// Review bots, matched case-insensitively as a substring of the author login.
    #[serde(default = "default_bots")]
    pub bots: Vec<String>,
    /// Drop events you authored. Your agents post through your `gh` login, so this is the
    /// loop guard (idea: Paradev automations docs). Events carrying the agent marker are
    /// always dropped.
    #[serde(default = "yes")]
    pub ignore_self: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WorkspacesConfig {
    /// Where worktrees are created. Defaults to `$COCKPIT_HOME/worktrees`.
    #[serde(default)]
    pub root: Option<String>,
    /// `owner/name` → local clone, so a workflow can open a worktree for a PR.
    #[serde(default)]
    pub repos: BTreeMap<String, String>,
}

fn default_bots() -> Vec<String> {
    vec!["greptile".into(), "coderabbit".into()]
}

fn yes() -> bool {
    true
}

impl Default for GithubConfig {
    fn default() -> Self {
        Self { repos: vec![], login: None, bots: default_bots(), ignore_self: true }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        cockpit_core::paths::home().join("config.toml")
    }

    /// A missing file is an empty config; a malformed one is an error.
    pub fn load() -> Result<Self> {
        Self::load_from(&Self::path())
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        let cfg: Config = toml::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
        for repo in cfg.github.repos.iter().chain(cfg.workspaces.repos.keys()) {
            let parts: Vec<&str> = repo.split('/').collect();
            if parts.len() != 2 || parts.iter().any(|p| p.is_empty() || p.contains('*')) {
                bail!("{}: repo `{repo}` must be `owner/name`", path.display());
            }
        }
        Ok(cfg)
    }

    pub fn worktree_root(&self) -> PathBuf {
        match &self.workspaces.root {
            Some(root) => expand_tilde(root),
            None => cockpit_core::paths::home().join("worktrees"),
        }
    }

    pub fn repo_path(&self, repo: &str) -> Option<PathBuf> {
        self.workspaces.repos.get(repo).map(|p| expand_tilde(p))
    }
}

pub fn expand_tilde(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => dirs::home_dir().expect("no home directory").join(rest),
        None => PathBuf::from(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_defaults_and_rejects_bad_repos() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert_eq!(Config::load_from(&path).unwrap(), Config::default());
        std::fs::write(&path, "[learn]\nx = 1\n[github]\nrepos = [\"a/b\"]\n[workspaces.repos]\n\"a/b\" = \"/tmp/b\"\n").unwrap();
        let cfg = Config::load_from(&path).unwrap();
        assert_eq!(cfg.github.repos, ["a/b"]);
        assert!(cfg.github.ignore_self);
        assert_eq!(cfg.repo_path("a/b").unwrap(), PathBuf::from("/tmp/b"));
        std::fs::write(&path, "[github]\nrepos = [\"a/*\"]\n").unwrap();
        assert!(Config::load_from(&path).unwrap_err().to_string().contains("owner/name"));
        std::fs::write(&path, "[github]\nrepoz = []\n").unwrap();
        assert!(Config::load_from(&path).is_err());
    }
}
