//! Evaluator: validation and eval runs for structural proposals, behind a trait so tests fake it.
use anyhow::{bail, ensure, Context, Result};
use cockpit_core::text_enum;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq)]
pub struct Validation {
    /// False when no validator is installed; `ok` is then true and `output` says so.
    pub ran: bool,
    pub ok: bool,
    pub output: String,
}

pub trait Evaluator {
    /// Validates a skill directory (one that holds `SKILL.md`).
    fn validate_skill(&self, skill_dir: &Path) -> Result<Validation>;
    /// Runs the eval suite of the plugin at `plugin_dir`, writing the full result JSON to
    /// `json_out`. Returns the exit code (0: every case at or above threshold).
    fn eval(&self, plugin_dir: &Path, json_out: &Path) -> Result<i32>;
    /// The command line `eval` runs, for display.
    fn eval_command(&self, plugin_dir: &Path) -> String;
    /// Runs the rule registry's `prove <rule_id>` against the registry in `rules_dir`.
    fn prove(&self, rules_dir: &Path, rules_py: &Path, rule_id: &str) -> Result<Proof>;
}

text_enum!(
    /// What `rules.py prove` said (its exit codes): `Proved` (0) the rule blocks its violation fixture and passes
    /// its clean one; `Failed` (1) it does not; `Missing` (2) there is no such rule file, or it does not load.
    Proof { Proved, Failed, Missing }
);

/// The rule file and every fixture of `rule_id`, as one text: what a tightened check must have changed.
pub fn registry_snapshot(rules_dir: &Path, rule_id: &str) -> Result<String> {
    let mut files = vec![rules_dir.join(format!("{rule_id}.json"))];
    if let Ok(entries) = std::fs::read_dir(rules_dir.join("fixtures").join(rule_id)) {
        files.extend(entries.collect::<std::io::Result<Vec<_>>>()?.into_iter().map(|e| e.path()));
    }
    files.sort();
    let mut text = String::new();
    for file in files {
        text.push_str(&format!("== {}\n{}\n", file.display(), std::fs::read_to_string(&file).with_context(|| format!("read {}", file.display()))?));
    }
    Ok(text)
}

/// The command line `Evaluator::prove` runs.
pub fn prove_command(rules_py: &Path, rule_id: &str) -> String {
    format!("python3 {} prove {rule_id}", rules_py.display())
}

/// Real implementation: `skills-ref validate` (https://github.com/agentskills/agentskills, when on
/// PATH) and `claude plugin eval <dir> --json <file>` (flags checked against its `--help`).
pub struct CliEvaluator {
    pub claude_bin: String,
}

impl Evaluator for CliEvaluator {
    fn validate_skill(&self, skill_dir: &Path) -> Result<Validation> {
        let Some(bin) = cockpit_core::env::find_program(&["skills-ref"], &[]) else {
            return Ok(Validation { ran: false, ok: true, output: "skills-ref is not on PATH; SKILL.md was not validated".to_owned() });
        };
        let out = Command::new(bin).arg("validate").arg(skill_dir).output().context("run skills-ref validate")?;
        let output = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)).trim().to_owned();
        Ok(Validation { ran: true, ok: out.status.success(), output })
    }

    fn eval(&self, plugin_dir: &Path, json_out: &Path) -> Result<i32> {
        let status = Command::new(&self.claude_bin).args(["plugin", "eval"]).arg(plugin_dir).arg("--json").arg(json_out).status().with_context(|| format!("run {}", self.eval_command(plugin_dir)))?;
        status.code().context("claude plugin eval was killed by a signal")
    }

    fn eval_command(&self, plugin_dir: &Path) -> String {
        format!("{} plugin eval {} --json <file>", self.claude_bin, plugin_dir.display())
    }

    fn prove(&self, rules_dir: &Path, rules_py: &Path, rule_id: &str) -> Result<Proof> {
        // rules.py reads `<root>/rules`; cockpit's rules dir is that directory.
        // python exits 2 for a script it cannot open too, which is not the registry's "no such rule".
        ensure!(rules_py.is_file(), "{} does not exist, so no rule can be proved", rules_py.display());
        let root = rules_dir.parent().with_context(|| format!("{} has no parent: the registry root", rules_dir.display()))?;
        let status = Command::new("python3").arg(rules_py).args(["prove", rule_id]).env("AGENTMAXX_RULES_ROOT", root).status().with_context(|| format!("run {}", prove_command(rules_py, rule_id)))?;
        match status.code() {
            Some(0) => Ok(Proof::Proved),
            Some(1) => Ok(Proof::Failed),
            Some(2) => Ok(Proof::Missing),
            other => bail!("{} exited with {other:?}, which rules.py does not use", prove_command(rules_py, rule_id)),
        }
    }
}

/// Nearest ancestor of a skill file that holds an `evals/` suite (the default eval dir).
pub fn plugin_dir_with_evals(skill_file: &Path) -> Option<PathBuf> {
    skill_file.ancestors().skip(1).take(4).find(|dir| dir.join("evals").is_dir()).map(Path::to_path_buf)
}
