//! Where /learn reads and writes outside the database. Every path has an env override so tests and
//! dry runs never touch the real `~/.claude`, `~/.agent-profile` or lessons store.
use anyhow::Context;
use cockpit_core::text_enum;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use strum::{Display, EnumString};

text_enum!(
    /// Which proposals are written the moment they are made, without asking. `[learn] auto_apply`
    /// in `<cockpit home>/config.toml`: "delta" (one-rule changes; the default), "all" or "none".
    /// Whatever is not applied waits on the Learnings page. Every applied change can be undone.
    AutoApply { Delta, All, None }
);

impl AutoApply {
    pub fn covers(self, tier: crate::types::Tier) -> bool {
        match self {
            AutoApply::All => true,
            AutoApply::Delta => tier == crate::types::Tier::Delta,
            AutoApply::None => false,
        }
    }

    /// A missing file or key is the default; a malformed file or an unknown value is an error.
    pub fn load(config: &Path) -> anyhow::Result<Self> {
        #[derive(Deserialize)]
        struct File {
            learn: Option<Section>,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Section {
            auto_apply: Option<AutoApply>,
        }
        if !config.exists() {
            return Ok(AutoApply::Delta);
        }
        let text = std::fs::read_to_string(config).with_context(|| format!("read {}", config.display()))?;
        let file: File = toml::from_str(&text).with_context(|| format!("parse {}", config.display()))?;
        Ok(file.learn.and_then(|l| l.auto_apply).unwrap_or(AutoApply::Delta))
    }
}

/// Hard line budget for `profile.md` (spec §7: it is loaded into every session).
pub const PROFILE_BUDGET: usize = 150;
pub const PROFILE_FILE: &str = "profile.md";
pub const PROFILE_TEMPLATE: &str = "# Agent profile\n\nPreferences learned from corrections. Managed by `cockpit learn`: one rule per line, hard budget 150 lines.\n\n## Code\n\n## Explanations\n";

#[derive(Debug, Clone)]
pub struct Paths {
    /// `$COCKPIT_PROFILE_DIR` or `~/.agent-profile` (a git repo, created on first write).
    pub profile_dir: PathBuf,
    /// `$COCKPIT_LESSONS_PY` or `~/.claude/agentmaxx/hooks/lessons.py`.
    pub lessons_py: PathBuf,
    /// `$COCKPIT_CLAUDE_DIR` or `~/.claude` (user skills live in `<dir>/skills`).
    pub claude_dir: PathBuf,
    /// `$COCKPIT_CLAUDE_BIN` or `claude`.
    pub claude_bin: String,
    /// `$COCKPIT_LEARN_MODEL` or `haiku`.
    pub model: String,
    pub auto_apply: AutoApply,
}

impl Paths {
    pub fn from_env() -> anyhow::Result<Self> {
        let home = PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?);
        let path = |key: &str, default: PathBuf| std::env::var_os(key).map(PathBuf::from).unwrap_or(default);
        let text = |key: &str, default: &str| std::env::var(key).unwrap_or_else(|_| default.to_owned());
        Ok(Paths {
            profile_dir: path("COCKPIT_PROFILE_DIR", home.join(".agent-profile")),
            lessons_py: path("COCKPIT_LESSONS_PY", home.join(".claude/agentmaxx/hooks/lessons.py")),
            claude_dir: path("COCKPIT_CLAUDE_DIR", home.join(".claude")),
            claude_bin: text("COCKPIT_CLAUDE_BIN", "claude"),
            model: text("COCKPIT_LEARN_MODEL", "haiku"),
            auto_apply: AutoApply::load(&cockpit_core::paths::home().join("config.toml"))?,
        })
    }

    pub fn profile_file(&self) -> PathBuf {
        self.profile_dir.join(PROFILE_FILE)
    }

    /// `SKILL.md` of a skill by name: the project's `.claude/skills` first, then the user's.
    /// Plugin skills (`plugin:skill`) are not resolved; their files belong to the plugin.
    pub fn skill_file(&self, name: &str, cwd: Option<&str>) -> Option<PathBuf> {
        if name.is_empty() || name.contains([':', '/', '.']) {
            return None;
        }
        let project = cwd.map(|c| PathBuf::from(c).join(".claude/skills").join(name).join("SKILL.md"));
        let user = self.claude_dir.join("skills").join(name).join("SKILL.md");
        project.into_iter().chain([user]).find(|p| p.is_file())
    }
}
