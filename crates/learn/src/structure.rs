//! Structural tier: proposals that come from patterns across sessions (the correction queue plus
//! skill telemetry), not from one critique. Each carries rationale, evidence and an eval field,
//! and is applied onto a git branch of its target.
use crate::distill::Distiller;
use crate::evaluate::{plugin_dir_with_evals, registry_snapshot, Evaluator, Proof};
use crate::route;
use crate::service::{blank_proposal, LearnService};
use crate::types::*;
use anyhow::{ensure, Context, Result};
use cockpit_core::now;
use rusqlite::Connection;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// A skill is rewritten when it drew at least this many corrections …
pub const CORRECTIONS_MIN: usize = 3;
/// … and they are at least this share of its invocations.
pub const CORRECTION_RATE: f64 = 0.3;
pub const UNUSED_DAYS: i64 = 30;
/// The same enforcement proposal for a rule is not made again within this many days.
pub const ESCALATION_DAYS: i64 = 30;
/// Retire proposals per run, so one review does not flood the Learnings page.
pub const RETIRE_MAX: usize = 5;

#[derive(Debug, Default, PartialEq)]
pub struct StructureReport {
    pub proposed: Vec<String>,
    /// What was skipped and why (missing telemetry, failed validation, …).
    pub notes: Vec<String>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Usage {
    pub uses: u32,
    pub last_used: Option<String>,
}

/// Skill usage, from the insight crate's tables when they exist, else from raw hook events.
#[derive(Debug, Default, PartialEq)]
pub struct Telemetry {
    pub source: String,
    /// Oldest record: "unused for 30 days" is only claimed when telemetry goes back that far.
    pub earliest: Option<String>,
    pub skills: HashMap<String, Usage>,
    /// Rows per skill in `quality_signals`, when that table exists and has a skill column.
    pub signals: HashMap<String, u32>,
}

fn columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT name FROM pragma_table_info(?1)")?;
    let names = stmt.query_map([table], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(names)
}

fn usage_rows(conn: &Connection, sql: &str) -> Result<HashMap<String, Usage>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, Usage { uses: r.get(1)?, last_used: r.get(2)? })))?;
    Ok(rows.collect::<rusqlite::Result<HashMap<_, _>>>()?)
}

/// Reads telemetry without assuming the insight crate's tables exist yet (it owns them; an empty
/// `pragma_table_info` means the table is not there).
pub fn telemetry(conn: &Connection) -> Result<Telemetry> {
    let mut t = Telemetry::default();
    let pick = |cols: &[String], names: &[&str]| names.iter().find(|n| cols.iter().any(|c| c == *n)).map(|n| n.to_string());
    let invocations = columns(conn, "skill_invocations")?;
    match (pick(&invocations, &["skill", "skill_name"]), pick(&invocations, &["ts", "started_at", "created_at", "invoked_at"])) {
        (Some(skill), Some(ts)) => {
            t.source = "skill_invocations".to_owned();
            t.skills = usage_rows(conn, &format!("SELECT {skill}, COUNT(*), MAX({ts}) FROM skill_invocations WHERE {skill} IS NOT NULL GROUP BY {skill}"))?;
            t.earliest = conn.query_row(&format!("SELECT MIN({ts}) FROM skill_invocations"), [], |r| r.get(0))?;
        }
        _ => {
            t.source = if invocations.is_empty() { "events (skill_invocations does not exist yet)" } else { "events (skill_invocations has no skill/time column this crate knows)" }.to_owned();
            t.skills = usage_rows(
                conn,
                "SELECT json_extract(payload, '$.tool_input.skill') AS skill, COUNT(*), MAX(ts) FROM events
                 WHERE name = 'PreToolUse' AND json_extract(payload, '$.tool_name') = 'Skill' AND skill IS NOT NULL GROUP BY skill",
            )?;
            t.earliest = conn.query_row("SELECT MIN(ts) FROM events", [], |r| r.get(0))?;
        }
    }
    if let Some(skill) = pick(&columns(conn, "quality_signals")?, &["skill", "skill_name"]) {
        let mut stmt = conn.prepare(&format!("SELECT {skill}, COUNT(*) FROM quality_signals WHERE {skill} IS NOT NULL GROUP BY {skill}"))?;
        t.signals = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    }
    Ok(t)
}

fn days_ago(days: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::days(days)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn evidence(candidates: &[&Candidate]) -> Vec<EvidenceRef> {
    candidates.iter().map(|c| EvidenceRef { session_id: c.session_id.clone(), quote: c.quote.clone(), at: c.created_at.clone() }).collect()
}

fn sessions(candidates: &[&Candidate]) -> usize {
    candidates.iter().filter_map(|c| c.session_id.as_deref()).collect::<std::collections::HashSet<_>>().len()
}

impl LearnService<'_> {
    fn eval_info(&self, evaluator: &dyn Evaluator, skill_file: Option<&Path>, validation: String) -> EvalInfo {
        match skill_file.and_then(plugin_dir_with_evals) {
            Some(dir) => EvalInfo { status: EvalStatus::NotRun, command: evaluator.eval_command(&dir), validation, before: None, after: None, note: "run `cockpit learn eval <id>` before approving and again after".to_owned() },
            None => EvalInfo { status: EvalStatus::Unavailable, command: String::new(), validation, before: None, after: None, note: "no evals/ suite next to the target; create one with `claude plugin eval init`".to_owned() },
        }
    }

    /// True when the same structural change was already proposed recently (any outcome).
    pub(crate) fn recently_proposed(&self, kind: StructuralKind, target: &str, since: &str) -> Result<bool> {
        Ok(self.store.proposals(None)?.iter().any(|p| p.structural == Some(kind) && p.target_path == target && p.created_at.as_str() >= since))
    }

    /// A correction repeated a rule above prose that is already in force, so the rule is not holding. One written as
    /// prose gets a proposal to enforce it in the rule registry (the first repeat is enough); one that is already
    /// enforced gets a proposal to tighten its check, with the repeating session as the source of a new fixture.
    /// `None` when a proposal for the same target waits or was made in the last `ESCALATION_DAYS`.
    pub(crate) fn escalate(&self, rule: &Rule, c: &Candidate) -> Result<Option<String>> {
        let since = days_ago(ESCALATION_DAYS);
        let session = c.session_id.as_deref().unwrap_or("unknown");
        let mut p = if rule.target_kind.is_rule_file() {
            let target = rule.target_path.as_str();
            if self.is_waiting_or_recent(StructuralKind::TightenCheck, target, &since)? {
                return Ok(None);
            }
            let id = Path::new(target).file_stem().and_then(|s| s.to_str()).with_context(|| format!("{target} has no rule id"))?;
            let mut p = blank_proposal(Tier::Structural, Op::Edit, rule.target_kind, target);
            p.structural = Some(StructuralKind::TightenCheck);
            p.baseline = Some(registry_snapshot(&self.paths.rules_dir, id)?);
            p.rule_scope = Some(self.registry_scope_of(rule)?);
            p.rationale = Some(format!("the rule \"{}\" is enforced by {target} and was broken again; add the correction as a violation fixture (source: session {session}) and tighten the check. Approval needs the rule or its fixtures changed and `prove` passing", rule.draft.rule));
            p
        } else {
            let target = route::rule_file(&self.paths, &rule.id, &rule.draft.rule);
            if self.is_waiting_or_recent(StructuralKind::RuleToHook, &target, &since)? {
                return Ok(None);
            }
            let mut p = blank_proposal(Tier::Structural, Op::Add, route::enforcement_kind(rule.draft.kind), &target);
            self.ensure_unclaimed(&target, &p.id)?;
            p.structural = Some(StructuralKind::RuleToHook);
            p.rule = Some(rule.draft.clone());
            p.rule_scope = Some(self.registry_scope_of(rule)?);
            // Only a rule with a line of its own in its target can be taken out of it.
            p.prose_rule_id = (!rule.line.is_empty()).then(|| rule.id.clone());
            p.rationale = Some(format!("the rule \"{}\" (in {}) was corrected again; prose is not enforcing it", rule.draft.rule, rule.target_path));
            p
        };
        p.eval = Some(route::prove_eval(&self.paths, &p.target_path)?);
        p.cwd = c.cwd.clone();
        p.quote = c.quote.clone();
        p.evidence = vec![EvidenceRef { session_id: c.session_id.clone(), quote: c.quote.clone(), at: c.created_at.clone() }];
        Ok(Some(self.propose(p)?.id))
    }

    /// True when a proposal for `target` waits (whatever it is), or the same structural change was proposed since.
    fn is_waiting_or_recent(&self, kind: StructuralKind, target: &str, since: &str) -> Result<bool> {
        let waiting = self.store.proposals(Some(ProposalState::Pending))?.iter().any(|p| p.target_path == target);
        Ok(waiting || self.recently_proposed(kind, target, since)?)
    }

    /// The registry scope of an existing rule: global, or the repo it was made in.
    fn registry_scope_of(&self, rule: &Rule) -> Result<String> {
        let repo = rule.cwd.as_deref().and_then(|d| crate::apply::git_toplevel(Path::new(d)));
        self.registry_scope(rule.draft.scope, repo.as_deref())
    }

    /// Weekly review: proposes skill rewrites and skill retirements (a repeated rule is escalated as it repeats, in `process`).
    pub fn review_structure(&self, distiller: &dyn Distiller, evaluator: &dyn Evaluator) -> Result<StructureReport> {
        let mut report = StructureReport::default();
        let telemetry = telemetry(&*self.db.conn()?)?;
        report.notes.push(format!("skill usage read from {}", telemetry.source));
        let cutoff = days_ago(UNUSED_DAYS);
        let candidates = self.store.candidates(None)?;

        // 1. A skill with a high correction rate → rewrite it.
        let mut by_skill: BTreeMap<&str, Vec<&Candidate>> = BTreeMap::new();
        for c in &candidates {
            if let Some(skill) = c.skill.as_deref() {
                by_skill.entry(skill).or_default().push(c);
            }
        }
        for (skill, corrections) in by_skill {
            if corrections.len() < CORRECTIONS_MIN {
                continue;
            }
            let uses = telemetry.skills.get(skill).map_or(0, |u| u.uses) as usize;
            if uses == 0 {
                report.notes.push(format!("{skill}: {} corrections but no recorded invocations, rate unknown; skipped", corrections.len()));
                continue;
            }
            let rate = corrections.len() as f64 / uses.max(corrections.len()) as f64;
            let Some(file) = self.paths.skill_file(skill, corrections[0].cwd.as_deref()) else {
                report.notes.push(format!("{skill}: SKILL.md not found (plugin skill?); skipped"));
                continue;
            };
            let target = file.display().to_string();
            if rate < CORRECTION_RATE || self.recently_proposed(StructuralKind::RewriteSkill, &target, &cutoff)? {
                continue;
            }
            let current = std::fs::read_to_string(&file).with_context(|| format!("read {target}"))?;
            let quotes: Vec<String> = corrections.iter().map(|c| c.quote.clone()).collect();
            let rewritten = distiller.rewrite_skill(&current, &quotes).with_context(|| format!("rewrite skill {skill}"))?;
            ensure!(rewritten.trim() != current.trim(), "rewrite of {skill} came back unchanged");
            // Validate the proposed SKILL.md in a scratch copy before anyone is shown the proposal.
            let scratch = std::env::temp_dir().join(format!("cockpit-learn-{}", cockpit_core::new_id())).join(skill);
            std::fs::create_dir_all(&scratch)?;
            std::fs::write(scratch.join("SKILL.md"), &rewritten)?;
            let validation = evaluator.validate_skill(&scratch);
            cockpit_core::paths::remove_scratch(&self.db, scratch.parent().expect("scratch has a parent"));
            let validation = validation?;
            if !validation.ok {
                report.notes.push(format!("{skill}: rewritten SKILL.md failed validation, not proposed: {}", validation.output));
                continue;
            }
            let mut p = blank_proposal(Tier::Structural, Op::Edit, TargetKind::Skill, &target);
            p.structural = Some(StructuralKind::RewriteSkill);
            p.delta.new = rewritten.lines().map(str::to_owned).collect();
            p.rationale = Some(format!(
                "{skill} drew {} corrections in {} sessions over {uses} invocations (rate {:.0}%, threshold {:.0}%){}",
                corrections.len(), sessions(&corrections), rate * 100.0, CORRECTION_RATE * 100.0,
                telemetry.signals.get(skill).map(|n| format!("; {n} quality signals recorded")).unwrap_or_default()
            ));
            p.quote = quotes.last().cloned().unwrap_or_default();
            p.evidence = evidence(&corrections);
            p.eval = Some(self.eval_info(evaluator, Some(&file), validation.output));
            // Shown, with why it cannot be applied here: the rewrite is still worth reading.
            p.error = crate::apply::linked_skill(&file).map(|real| crate::apply::linked_skill_reason(&file, &real));
            report.proposed.push(self.propose(p)?.id);
        }

        // 2. A skill nobody used for 30 days → retire it.
        if telemetry.earliest.as_deref().is_none_or(|first| first > cutoff.as_str()) {
            report.notes.push(format!("telemetry does not go back {UNUSED_DAYS} days yet; no unused-skill check"));
            return Ok(report);
        }
        let mut unused: Vec<(String, PathBuf)> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(self.paths.claude_dir.join("skills")) {
            for entry in entries.flatten() {
                let (name, file) = (entry.file_name().to_string_lossy().into_owned(), entry.path().join("SKILL.md"));
                let recent = telemetry.skills.get(&name).and_then(|u| u.last_used.as_deref()).is_some_and(|last| last >= cutoff.as_str());
                if file.is_file() && !recent {
                    unused.push((name, file));
                }
            }
        }
        unused.sort();
        let total = unused.len();
        let mut retired = 0;
        for (name, file) in unused {
            if let Some(real) = crate::apply::linked_skill(&file) {
                report.notes.push(format!("{name}: unused, but not retired: {}", crate::apply::linked_skill_reason(&file, &real)));
                continue;
            }
            let target = file.canonicalize()?.display().to_string();
            if self.recently_proposed(StructuralKind::RetireSkill, &target, &cutoff)? {
                continue;
            }
            if retired == RETIRE_MAX {
                report.notes.push(format!("{total} skills are unused; proposing {RETIRE_MAX} per run"));
                break;
            }
            let last = telemetry.skills.get(&name).and_then(|u| u.last_used.clone());
            let mut p = blank_proposal(Tier::Structural, Op::Delete, TargetKind::Skill, &target);
            p.structural = Some(StructuralKind::RetireSkill);
            p.rationale = Some(format!("{name} was not invoked in the last {UNUSED_DAYS} days (last use: {}; telemetry since {})", last.as_deref().unwrap_or("never recorded"), telemetry.earliest.as_deref().unwrap_or("?")));
            let mut eval = self.eval_info(evaluator, Some(&file), "nothing to validate: the skill is renamed, not edited".to_owned());
            eval.note = format!("retiring renames SKILL.md to SKILL.md.retired on a branch. {}", eval.note);
            p.eval = Some(eval);
            report.proposed.push(self.propose(p)?.id);
            retired += 1;
        }
        Ok(report)
    }

    /// Runs the eval suite for a structural proposal: "before" while it is pending, "after" once
    /// it is applied on its branch. This spends model calls on the user's login; it is never automatic.
    pub fn eval(&self, id: &str, evaluator: &dyn Evaluator) -> Result<Proposal> {
        let mut p = self.store.proposal(id)?;
        ensure!(p.tier == Tier::Structural, "proposal {} is a delta; only structural proposals are evaluated", p.id);
        let after = match p.state {
            ProposalState::Pending => false,
            ProposalState::Approved => true,
            state => anyhow::bail!("proposal {} is {state}", p.id),
        };
        let mut info = p.eval.clone().context("structural proposal has no eval field")?;
        if p.target_kind.is_rule_file() {
            ensure!(!after, "proposal {} is applied; a registry rule is proved before it is approved", p.id);
            let id = Path::new(&p.target_path).file_stem().and_then(|s| s.to_str()).with_context(|| format!("{} has no rule id", p.target_path))?;
            let proof = evaluator.prove(&self.paths.rules_dir, &self.paths.rules_py, id)?;
            ensure!(proof != Proof::Missing, "no rule file {} that loads: write it with its fixtures first", p.target_path);
            info.before = Some(EvalRun { exit_code: i32::from(proof != Proof::Proved), json_path: p.target_path.clone(), at: now() });
            info.status = if proof == Proof::Proved { EvalStatus::Passed } else { EvalStatus::Failed };
            p.eval = Some(info);
            self.store.save_proposal(&p)?;
            return Ok(p);
        }
        let dir = plugin_dir_with_evals(Path::new(&p.target_path)).with_context(|| format!("no evals/ suite next to {}; create one with `claude plugin eval init`", p.target_path))?;
        let out_dir = cockpit_core::paths::home().join("learn-evals");
        std::fs::create_dir_all(&out_dir)?;
        let json_path = out_dir.join(format!("{}-{}.json", p.id, if after { "after" } else { "before" }));
        let exit_code = evaluator.eval(&dir, &json_path)?;
        let run = Some(EvalRun { exit_code, json_path: json_path.display().to_string(), at: now() });
        if after { info.after = run } else { info.before = run }
        info.status = if exit_code == 0 { EvalStatus::Passed } else { EvalStatus::Failed };
        info.command = evaluator.eval_command(&dir);
        p.eval = Some(info);
        self.store.save_proposal(&p)?;
        Ok(p)
    }
}
