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
        Ok(read_section(config)?.and_then(|l| l.auto_apply).unwrap_or(AutoApply::Delta))
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Section {
    auto_apply: Option<AutoApply>,
    owners: Option<Vec<String>>,
}

/// The `[learn]` section of `config.toml`; `None` when the file or the section is missing.
fn read_section(config: &Path) -> anyhow::Result<Option<Section>> {
    #[derive(Deserialize)]
    struct File {
        learn: Option<Section>,
    }
    if !config.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(config).with_context(|| format!("read {}", config.display()))?;
    let file: File = toml::from_str(&text).with_context(|| format!("parse {}", config.display()))?;
    Ok(file.learn)
}

/// Accounts whose repos count as the user's own: `[learn] owners` in config.toml, else
/// `git config github.user`, else none (then only repos without a remote count as owned).
pub fn load_owners(config: &Path) -> anyhow::Result<Vec<String>> {
    if let Some(owners) = read_section(config)?.and_then(|l| l.owners) {
        return Ok(owners);
    }
    let out = std::process::Command::new("git").args(["config", "--global", "github.user"]).output();
    Ok(out.ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).filter(|s| !s.is_empty()).into_iter().collect())
}

/// Hard line budget for `profile.md` (spec §7; agentmaxx's lessons.py loads it at session start).
pub const PROFILE_BUDGET: usize = 150;
pub const PROFILE_FILE: &str = "profile.md";
pub const PROFILE_TEMPLATE: &str = "# Agent profile\n\nPreferences learned from corrections. Managed by `cockpit learn`: one rule per line, hard budget 150 lines.\n\n## Code\n\n## Explanations\n";

#[derive(Debug, Clone)]
pub struct Paths {
    /// `$COCKPIT_PROFILE_DIR` or `~/.agent-profile` (a git repo, created on first write).
    pub profile_dir: PathBuf,
    /// `$COCKPIT_LESSONS_PY` or `~/.claude/agentmaxx/hooks/lessons.py`.
    pub lessons_py: PathBuf,
    /// `$COCKPIT_RULES_DIR` or `~/.claude/agentmaxx/rules`: the rule registry, one `<id>.json` per enforced rule.
    pub rules_dir: PathBuf,
    /// `$COCKPIT_RULES_PY` or `~/.claude/agentmaxx/hooks/rules.py`: its `prove <id>` command gates approval.
    pub rules_py: PathBuf,
    /// `$COCKPIT_CLAUDE_DIR` or `~/.claude` (user skills live in `<dir>/skills`).
    pub claude_dir: PathBuf,
    /// `$COCKPIT_CLAUDE_BIN` or `claude`.
    pub claude_bin: String,
    /// `$COCKPIT_LEARN_MODEL` or `haiku`.
    pub model: String,
    pub auto_apply: AutoApply,
    /// Accounts that own the user's repos (`[learn] owners`). A learned convention is written to a repo's
    /// shared AGENTS.md only in a repo they own; elsewhere it goes to the user's lessons for that repo.
    pub owners: Vec<String>,
}

impl Paths {
    pub fn from_env() -> anyhow::Result<Self> {
        let home = PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?);
        let path = |key: &str, default: PathBuf| std::env::var_os(key).map(PathBuf::from).unwrap_or(default);
        let text = |key: &str, default: &str| std::env::var(key).unwrap_or_else(|_| default.to_owned());
        Ok(Paths {
            profile_dir: path("COCKPIT_PROFILE_DIR", home.join(".agent-profile")),
            lessons_py: path("COCKPIT_LESSONS_PY", home.join(".claude/agentmaxx/hooks/lessons.py")),
            rules_dir: path("COCKPIT_RULES_DIR", home.join(".claude/agentmaxx/rules")),
            rules_py: path("COCKPIT_RULES_PY", home.join(".claude/agentmaxx/hooks/rules.py")),
            claude_dir: path("COCKPIT_CLAUDE_DIR", home.join(".claude")),
            claude_bin: text("COCKPIT_CLAUDE_BIN", "claude"),
            model: text("COCKPIT_LEARN_MODEL", "haiku"),
            auto_apply: AutoApply::load(&cockpit_core::paths::home().join("config.toml"))?,
            owners: load_owners(&cockpit_core::paths::home().join("config.toml"))?,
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
