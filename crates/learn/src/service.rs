//! LearnService: capture → distill → route → apply → undo → prune. Entrypoints call this and print.
use crate::apply;
use crate::capture::{self, Gh, EVIDENCE_CHARS};
use crate::config::{Paths, PROFILE_BUDGET};
use crate::distill::{Distiller, CHILD_ENV};
use crate::evaluate::{registry_snapshot, Evaluator, Proof};
use crate::route::{self, Routed};
use crate::store::Store;
use crate::text::{conflicts, similar};
use crate::types::*;
use anyhow::{ensure, Context, Result};
use cockpit_core::automation::{Automations, SessionAutomation};
use cockpit_core::hook::HookEvent;
use cockpit_core::project::ProjectContext;
use cockpit_core::sessions::SessionService;
use cockpit_core::{new_id, now, Db};
use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

pub struct LearnService<'a> {
    pub(crate) db: &'a Db,
    pub(crate) store: Store<'a>,
    pub paths: Paths,
    /// Automations, as the app sees them through ops: which one started a session, and whether a changed
    /// workflow file still loads. Without it no rule goes to an automation, and one cannot be applied.
    automations: Option<&'a dyn Automations>,
    /// Projects, as the app sees them through ops: the repo a session's project works in. Without it a session
    /// in a scratch folder has no repo, and a project rule from it waits (`repo_of`).
    projects: Option<&'a dyn ProjectContext>,
    /// Runs the registry's `prove`; approving a registry rule needs it.
    evaluator: Option<&'a dyn Evaluator>,
}

#[derive(Debug, Default, PartialEq)]
pub struct ProcessReport {
    /// Every proposal made, applied or waiting (the proposal's state says which).
    pub proposed: Vec<String>,
    pub rejected: usize,
    pub duplicate: usize,
    /// Repeats of an existing rule, closed as escalated (the proposals they led to are in `proposed`).
    pub escalated: usize,
    /// Candidates that could not become a proposal (the reason is on each and in the errors log).
    pub errored: usize,
}

#[derive(Debug, Default, PartialEq)]
pub struct PruneReport {
    /// Every merge/delete proposed, applied or waiting.
    pub proposed: Vec<String>,
    /// Registry entries whose line was removed from the file by hand.
    pub stale: usize,
}

/// A candidate before it has an id.
pub struct NewCandidate<'c> {
    pub source: CandidateSource,
    pub quote: &'c str,
    pub evidence: &'c str,
    pub session_id: Option<&'c str>,
    pub cwd: Option<&'c str>,
    pub skill: Option<&'c str>,
    pub source_ref: Option<&'c str>,
}

pub(crate) fn blank_proposal(tier: Tier, op: Op, target_kind: TargetKind, target_path: &str) -> Proposal {
    Proposal {
        id: new_id(), tier, op, structural: None, state: ProposalState::Pending, candidate_id: None, rule_ids: vec![], target_kind,
        target_path: target_path.to_owned(), cwd: None, delta: Delta::default(), rule: None, quote: String::new(), diff: String::new(),
        rationale: None, evidence: vec![], eval: None, branch: None, commit: None, error: None, created_at: now(), decided_at: None, prose_rule_id: None, needs_repo: false, rule_scope: None, baseline: None, undo: None,
    }
}

fn file_backed(kind: TargetKind) -> bool {
    matches!(kind, TargetKind::Profile | TargetKind::AgentsMd | TargetKind::Skill | TargetKind::Automation)
}

/// A proposal as the Learnings page shows it: names, not paths.
fn change(p: &Proposal) -> Change {
    let path = Path::new(&p.target_path);
    let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let skill = || path.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let bare = |line: &String| line.trim_start_matches("- ").trim_matches('*').to_owned();
    let target = match p.target_kind {
        TargetKind::Lessons => "lessons".to_owned(),
        TargetKind::Skill | TargetKind::NewSkill => skill(),
        TargetKind::Hook | TargetKind::RepoLint => path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        TargetKind::Profile | TargetKind::AgentsMd => file.clone(),
        TargetKind::Automation => path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
    };
    let rule = p.rule.as_ref().map(|r| r.rule.clone());
    let title = match (p.structural, p.target_kind) {
        (Some(StructuralKind::RewriteSkill), _) => format!("Rewrite {target}"),
        (Some(StructuralKind::RetireSkill), _) => format!("Retire {target}"),
        (Some(StructuralKind::MergeSkills), _) => format!("Merge skills into {target}"),
        (Some(StructuralKind::SplitSkill), _) => format!("Split {target}"),
        (Some(StructuralKind::NewSkill), _) | (None, TargetKind::NewSkill) => format!("New skill {target}"),
        (Some(StructuralKind::TightenCheck), _) => format!("Tighten check {target}"),
        (Some(StructuralKind::RuleToHook), TargetKind::RepoLint) | (None, TargetKind::RepoLint) => format!("Lint: {}", rule.unwrap_or_else(|| target.clone())),
        (Some(StructuralKind::RuleToHook), _) | (None, TargetKind::Hook) => format!("Hook: {}", rule.unwrap_or_else(|| target.clone())),
        (None, _) => match (p.op, rule) {
            (Op::Add | Op::Edit | Op::Merge, Some(rule)) => rule,
            _ => format!("Remove: {}", p.delta.old.first().map(bare).unwrap_or_default()),
        },
    };
    let diff = if p.structural == Some(StructuralKind::RetireSkill) {
        format!("rename {file} -> {file}.retired\n")
    } else {
        p.diff.lines().skip_while(|l| l.starts_with("--- ") || l.starts_with("+++ ")).map(|l| format!("{l}\n")).collect()
    };
    let quote = if p.quote.is_empty() { p.evidence.last().map(|e| e.quote.clone()).unwrap_or_default() } else { p.quote.clone() };
    Change {
        id: p.id.clone(), title, quote, rationale: p.rationale.clone(), diff, target, target_path: p.target_path.clone(), tier: p.tier, error: p.error.clone(),
        branch: p.branch.clone(), at: p.decided_at.clone().unwrap_or_else(|| p.created_at.clone()),
    }
}

impl<'a> LearnService<'a> {
    pub fn new(db: &'a Db, paths: Paths) -> Self {
        Self { db, store: Store::new(db), paths, automations: None, projects: None, evaluator: None }
    }

    pub fn with_automations(mut self, automations: &'a dyn Automations) -> Self {
        self.automations = Some(automations);
        self
    }

    pub fn with_evaluator(mut self, evaluator: &'a dyn Evaluator) -> Self {
        self.evaluator = Some(evaluator);
        self
    }

    pub fn with_projects(mut self, projects: &'a dyn ProjectContext) -> Self {
        self.projects = Some(projects);
        self
    }

    /// The repo a correction belongs to: the git repo of the directory it was made in, else the repo of the
    /// project its session is linked to (a cockpit session often runs in a scratch folder outside git). `None`
    /// when neither exists; a lookup that fails is logged and counts as none.
    fn repo_of(&self, c: &Candidate) -> Option<PathBuf> {
        if let Some(repo) = c.cwd.as_deref().and_then(|dir| apply::git_toplevel(Path::new(dir))) {
            return Some(repo);
        }
        let linked = || -> Result<Option<PathBuf>> {
            let (Some(projects), Some(session)) = (self.projects, c.session_id.as_deref()) else { return Ok(None) };
            let Some(project) = SessionService::new(self.db).get(session)?.and_then(|s| s.work_item_id) else { return Ok(None) };
            Ok(projects.place(&project, false)?.cwd.and_then(|dir| apply::git_toplevel(Path::new(&dir))))
        };
        linked().unwrap_or_else(|e| {
            self.db.log_error("learn", &format!("candidate {}: which repo its project works in: {e:#}", c.id));
            None
        })
    }

    /// The automation that started the candidate's session. Fails open: a lookup that fails (the workflow file
    /// no longer loads) is logged, and the rule is routed as if no automation ran.
    fn automation_of(&self, c: &Candidate) -> Option<SessionAutomation> {
        let (automations, session) = (self.automations?, c.session_id.as_deref()?);
        automations.of_session(session).unwrap_or_else(|e| {
            self.db.log_error("learn", &format!("candidate {}: which automation started session {session}: {e:#}; routed without it", c.id));
            None
        })
    }

    pub fn store(&self) -> &Store<'a> {
        &self.store
    }

    // ---- 1. capture ----------------------------------------------------------------------

    pub fn enqueue(&self, new: NewCandidate) -> Result<Candidate> {
        let quote = new.quote.trim();
        ensure!(!quote.is_empty(), "nothing to learn from an empty note");
        let c = Candidate {
            id: new_id(), source: new.source, state: CandidateState::Queued, session_id: new.session_id.map(str::to_owned), cwd: new.cwd.map(str::to_owned),
            quote: quote.to_owned(), evidence: new.evidence.trim().to_owned(), skill: new.skill.map(str::to_owned), source_ref: new.source_ref.map(str::to_owned),
            rule_id: None, contradicts_rule_id: None, note: None, created_at: now(), processed_at: None,
        };
        self.store.save_candidate(&c)?;
        Ok(c)
    }

    /// Hook capture: regex prefilter, transcript tail, one INSERT. No model, no network.
    pub fn capture_hook(&self, event: &HookEvent) -> Result<Option<Candidate>> {
        if event.name != "UserPromptSubmit" || std::env::var_os(CHILD_ENV).is_some() {
            return Ok(None);
        }
        let Some(prompt) = event.str_field("prompt").map(str::trim) else { return Ok(None) };
        if !capture::looks_like_correction(prompt) {
            return Ok(None);
        }
        let evidence = match event.transcript_path.as_deref() {
            // The first prompt of a session corrects nothing.
            Some(path) => match capture::last_assistant_text(path, EVIDENCE_CHARS)? {
                Some(text) => text,
                None => return Ok(None),
            },
            None => String::new(),
        };
        let skill = capture::active_skill(self.db, &event.session_id)?;
        let c = self.enqueue(NewCandidate {
            source: CandidateSource::Hook, quote: prompt, evidence: &evidence, session_id: Some(&event.session_id), cwd: event.cwd.as_deref(),
            skill: skill.as_deref(), source_ref: None,
        })?;
        Ok(Some(c))
    }

    /// Measured capture: a session held its turn on foreground commands that could have run in the background.
    /// One candidate per session (`held-turn:<session>`), however many calls: the distiller sees all of them at
    /// once, and a session already queued is not queued again. No model, no network.
    pub fn capture_held_turns(&self, session_id: &str, cwd: Option<&str>, calls: &[HeldCall]) -> Result<Option<Candidate>> {
        let source_ref = format!("held-turn:{session_id}");
        if calls.is_empty() || self.store.has_source_ref(&source_ref)? {
            return Ok(None);
        }
        let minutes = |ms: u64| format!("{:.1} min", ms as f64 / 60_000.0);
        let quote = format!(
            "Measured, not said by the user: the agent held its turn in the foreground on {} long command(s), {} in all, \
             instead of running them in the background and waiting for their completion notification. The user waited on each.",
            calls.len(),
            minutes(calls.iter().map(|c| c.ms).sum())
        );
        let evidence: String = calls
            .iter()
            .map(|c| format!("- {} ({}){}: {}\n", c.tool, minutes(c.ms), if c.finished { "" } else { ", still running when the turn ended" }, c.summary))
            .collect();
        let c = self.enqueue(NewCandidate { source: CandidateSource::Measured, quote: &quote, evidence: &evidence, session_id: Some(session_id), cwd, skill: None, source_ref: Some(&source_ref) })?;
        Ok(Some(c))
    }

    /// Queues reviewer comments on the user's PRs. Returns how many were new.
    pub fn pull_reviews(&self, gh: &dyn Gh, repo: &str, include_unresolved: bool, cwd: Option<&str>) -> Result<usize> {
        let mut added = 0;
        for comment in capture::review_comments(gh, repo, include_unresolved)? {
            if self.store.has_source_ref(&comment.url)? {
                continue;
            }
            self.enqueue(NewCandidate { source: CandidateSource::PrReview, quote: &comment.body, evidence: &comment.evidence, session_id: None, cwd, skill: None, source_ref: Some(&comment.url) })?;
            added += 1;
        }
        Ok(added)
    }

    // ---- 2 + 3. distill and route ---------------------------------------------------------

    /// Raises a rule's confidence when a later correction repeats it (ECC instinct confidence).
    fn reinforce(&self, rule_id: &str) -> Result<()> {
        let mut rule = self.store.rule(rule_id)?;
        rule.draft.confidence = (rule.draft.confidence + CONFIDENCE_STEP).min(CONFIDENCE_MAX);
        rule.evidence_count += 1;
        rule.updated_at = now();
        self.store.save_rule(&rule)
    }

    fn close_candidate(&self, c: &mut Candidate, state: CandidateState, rule_id: Option<&str>, note: &str) -> Result<()> {
        c.state = state;
        c.rule_id = rule_id.map(str::to_owned);
        c.note = (!note.is_empty()).then(|| note.to_owned());
        c.processed_at = Some(now());
        if let (CandidateState::Duplicate | CandidateState::Escalated, Some(id)) = (state, rule_id) {
            self.reinforce(id)?;
        }
        self.store.save_candidate(c)
    }

    /// The active rule an earlier correction turned into. A closed candidate names its rule only when it was a repeat
    /// (`rule_id`); an accepted one is closed as `Proposed` and reaches its rule through its approved proposal. A rule
    /// since replaced (prose taken out when a check enforces it, a line edited in place) is followed to the one that
    /// replaced it. `None` when the correction never became a rule or the rule is gone.
    fn rule_behind(&self, prior: &Candidate, active: &[Rule]) -> Result<Option<Rule>> {
        let approved = self.store.proposals(Some(ProposalState::Approved))?;
        let written = |p: &Proposal| p.undo.as_ref().and_then(|u| u.rule_id.clone());
        let mut id = match &prior.rule_id {
            Some(id) => id.clone(),
            None => match approved.iter().find(|p| p.candidate_id.as_deref() == Some(prior.id.as_str())).and_then(written) {
                Some(id) => id,
                None => return Ok(None),
            },
        };
        for _ in 0..=approved.len() {
            if let Some(rule) = active.iter().find(|r| r.id == id) {
                return Ok(Some(rule.clone()));
            }
            let replaced_by = approved.iter().filter(|p| p.prose_rule_id.as_deref() == Some(id.as_str()) || p.rule_ids.contains(&id)).find_map(written);
            match replaced_by {
                Some(next) => id = next,
                None => return Ok(None),
            }
        }
        anyhow::bail!("rules replace each other in a loop from candidate {}", prior.id)
    }

    /// A correction the distiller confirmed repeats `rule`. A rule above prose that is still in force was not held by
    /// what is written, so the repeat is answered with an enforcement proposal and closed as escalated (after the
    /// proposal exists, so a failure leaves the candidate queued to retry). A prose (judgment) rule has nothing
    /// higher to go to: the repeat is a duplicate that says so.
    fn confirmed_repeat(&self, c: &mut Candidate, rule: Option<&Rule>, note: &str, report: &mut ProcessReport) -> Result<()> {
        match rule {
            Some(rule) if rule.draft.level != Level::Prose => {
                let proposed = match self.escalate(rule, c) {
                    Ok(proposed) => proposed,
                    Err(e) => {
                        // Still queued, so the next run tries again; the rest of the queue is not held up.
                        self.db.log_error("learn", &format!("candidate {}: escalating rule {} failed: {e:#}; it stays queued", c.id, rule.id));
                        return Ok(());
                    }
                };
                self.close_candidate(c, CandidateState::Escalated, Some(&rule.id), note)?;
                report.escalated += 1;
                report.proposed.extend(proposed);
            }
            Some(rule) => {
                self.close_candidate(c, CandidateState::Duplicate, Some(&rule.id), &format!("{note}; a judgment rule keeps being corrected, and prose is its highest level"))?;
                report.duplicate += 1;
            }
            None => {
                self.close_candidate(c, CandidateState::Duplicate, None, note)?;
                report.duplicate += 1;
            }
        }
        Ok(())
    }

    /// A candidate that cannot become a proposal: logged, closed as errored, and the queue moves on.
    fn error_candidate(&self, c: &mut Candidate, why: &str, report: &mut ProcessReport) -> Result<()> {
        self.db.log_error("learn", &format!("candidate {}: {why}", c.id));
        self.close_candidate(c, CandidateState::Errored, None, why)?;
        report.errored += 1;
        Ok(())
    }

    /// The scope a registry rule carries: `global`, or `repo:` and lessons.py's repo key of `repo`.
    pub(crate) fn registry_scope(&self, scope: Scope, repo: Option<&Path>) -> Result<String> {
        match (scope, repo) {
            (Scope::Global, _) => Ok("global".to_owned()),
            (Scope::Project, Some(repo)) => Ok(format!("repo:{}", apply::repo_key(repo).with_context(|| format!("{} has no commit to key a repo scope on", repo.display()))?)),
            (Scope::Project, None) => anyhow::bail!("a project rule needs a repo for its scope"),
        }
    }

    /// Fills `p` with where `routed` says it goes: its target, tier, and for a registry rule its proof command, its
    /// scope and a check that no other rule owns the file. `needs_repo` is why it must wait for a repo, if it must.
    fn place(&self, p: &mut Proposal, routed: Routed, needs_repo: Option<String>, repo: Option<&Path>, cwd: Option<&str>, draft: &RuleDraft) -> Result<()> {
        p.target_kind = routed.target_kind;
        p.target_path = routed.target_path;
        p.delta = routed.delta;
        // A whole new file (skill) or a registry rule is not a one-rule change.
        p.tier = if p.target_kind == TargetKind::NewSkill || p.target_kind.is_rule_file() { Tier::Structural } else { Tier::Delta };
        p.cwd = repo.map(|r| r.display().to_string()).or_else(|| cwd.map(str::to_owned));
        p.needs_repo = needs_repo.is_some();
        p.error = needs_repo;
        (p.eval, p.rule_scope) = (None, None);
        if p.target_kind.is_rule_file() {
            self.ensure_unclaimed(&p.target_path, &p.id)?;
            p.eval = Some(route::prove_eval(&self.paths, &p.target_path)?);
            if !p.needs_repo {
                p.rule_scope = Some(self.registry_scope(draft.scope, repo)?);
            }
        }
        Ok(())
    }

    /// Two rules never share a registry file: no active rule and no other waiting proposal may own `target`.
    pub(crate) fn ensure_unclaimed(&self, target: &str, proposal: &str) -> Result<()> {
        if let Some(rule) = self.store.rules(Some(RuleState::Active))?.iter().find(|r| r.target_path == target) {
            anyhow::bail!("{target} already belongs to rule {}", rule.id);
        }
        if let Some(other) = self.store.proposals(Some(ProposalState::Pending))?.iter().find(|o| o.target_path == target && o.id != proposal) {
            anyhow::bail!("{target} is already the target of proposal {}", other.id);
        }
        Ok(())
    }

    /// Routes one waiting proposal again; `None` while its session still has no repo.
    fn reroute(&self, mut p: Proposal, candidates: &[Candidate]) -> Result<Option<String>> {
        let c = candidates.iter().find(|c| Some(&c.id) == p.candidate_id.as_ref()).with_context(|| format!("proposal {} waits for a repo but has no candidate", p.id))?;
        let Some(repo) = self.repo_of(c) else { return Ok(None) };
        let draft = p.rule.clone().with_context(|| format!("proposal {} waits for a repo but has no rule", p.id))?;
        let routed = route::route(&self.paths, c, Some(&repo), &draft, &[], &p.id, self.automation_of(c).as_ref()).map_err(|n| anyhow::anyhow!(n.why))?;
        self.place(&mut p, routed, None, Some(&repo), c.cwd.as_deref(), &draft)?;
        Ok(Some(self.propose(p)?.id))
    }

    /// Routes again the proposals that wait for a repo, now that a session may be linked to a project (or the
    /// folder may have become a repo). Returns the ids of the ones that moved on.
    fn reroute_waiting(&self) -> Result<Vec<String>> {
        let mut moved = Vec::new();
        let candidates = self.store.candidates(None)?;
        for p in self.store.proposals(Some(ProposalState::Pending))?.into_iter().filter(|p| p.needs_repo) {
            let id = p.id.clone();
            // One that cannot be placed (a repo with no commit to key a scope on) keeps waiting, with the reason
            // logged; it does not hold up the rest of the queue.
            match self.reroute(p, &candidates) {
                Ok(Some(proposal)) => moved.push(proposal),
                Ok(None) => {}
                Err(e) => self.db.log_error("learn", &format!("proposal {id}: still waiting for a repo: {e:#}")),
            }
        }
        Ok(moved)
    }

    /// Drains the queue: dedupe without a model first, then one distiller call per candidate. Each
    /// accepted correction becomes a proposal, applied at once when the `auto_apply` policy covers it.
    /// A distiller failure stops the run and leaves the candidate queued.
    pub fn process(&self, distiller: &dyn Distiller, limit: usize) -> Result<ProcessReport> {
        let mut report = ProcessReport::default();
        report.proposed.extend(self.reroute_waiting()?);
        for mut c in self.store.candidates(Some(CandidateState::Queued))?.into_iter().take(limit) {
            let rules = self.store.rules(Some(RuleState::Active))?;
            // A near-identical rule or correction is not taken as a repeat on its own: a rule above prose is asked
            // about, so only the distiller's own "already covered" escalates it.
            let judgment = |r: &&Rule| r.draft.level == Level::Prose;
            if let Some(rule) = rules.iter().filter(judgment).find(|r| similar(&c.quote, &r.draft.rule)) {
                self.confirmed_repeat(&mut c, Some(rule), "repeats an existing rule", &mut report)?;
                continue;
            }
            let seen = self.store.candidates(None)?;
            if let Some(prior) = seen.iter().find(|o| o.id != c.id && o.state != CandidateState::Queued && similar(&c.quote, &o.quote)) {
                let active_rule = self.rule_behind(prior, &rules)?;
                if active_rule.as_ref().is_none_or(|r| judgment(&r)) {
                    self.confirmed_repeat(&mut c, active_rule.as_ref(), &format!("same correction as candidate {}", &prior.id[..8]), &mut report)?;
                    continue;
                }
            }
            let d = distiller.distill(&c, &rules).with_context(|| format!("distill candidate {}", c.id))?;
            let known = |id: &Option<String>| id.as_deref().and_then(|id| rules.iter().find(|r| r.id == id));
            match d.verdict {
                Verdict::OneOff => {
                    self.close_candidate(&mut c, CandidateState::Rejected, None, d.reason.as_deref().unwrap_or("one-off"))?;
                    report.rejected += 1;
                    continue;
                }
                Verdict::AlreadyCovered => {
                    self.confirmed_repeat(&mut c, known(&d.covered_by), d.reason.as_deref().unwrap_or("already covered"), &mut report)?;
                    continue;
                }
                Verdict::Accept => {}
            }
            let Some(level) = d.level else {
                self.error_candidate(&mut c, "the distiller accepted without a level", &mut report)?;
                continue;
            };
            let draft = RuleDraft {
                rule: d.rule.clone().filter(|r| !r.trim().is_empty()).context("distiller accepted without a rule")?.trim().to_owned(),
                why: d.why.clone().unwrap_or_default().trim().to_owned(),
                example: d.example.clone().unwrap_or_default().trim().to_owned(),
                kind: d.kind.context("distiller accepted without a kind")?,
                scope: d.scope.unwrap_or(Scope::Global),
                confidence: d.confidence.unwrap_or(0.5).min(CONFIDENCE_MAX),
                level,
            };
            if draft.confidence < CONFIDENCE_MIN {
                self.close_candidate(&mut c, CandidateState::Rejected, None, "confidence below 0.3")?;
                report.rejected += 1;
                continue;
            }
            let repo = self.repo_of(&c);
            let contradicted = known(&d.contradicts);
            if let Some(rule) = rules.iter().find(|r| similar(&draft.rule, &r.draft.rule) && Some(&r.id) != contradicted.map(|c| &c.id)) {
                self.close_candidate(&mut c, CandidateState::Duplicate, Some(&rule.id), "distilled rule matches an existing rule")?;
                report.duplicate += 1;
                continue;
            }
            let pending = self.store.proposals(Some(ProposalState::Pending))?;
            if let Some(p) = pending.iter().find(|p| p.rule.as_ref().is_some_and(|r| similar(&draft.rule, &r.rule))) {
                self.close_candidate(&mut c, CandidateState::Duplicate, None, &format!("same rule as pending proposal {}", &p.id[..8]))?;
                report.duplicate += 1;
                continue;
            }
            // A correction that reverses a rule in a file edits that line in place; otherwise it is routed fresh.
            let in_file = |r: &&Rule| file_backed(r.target_kind) && apply::target_lines(r.target_kind, &r.target_path).is_ok_and(|t| t.iter().filter(|l| **l == r.line).count() == 1);
            let mut p = blank_proposal(Tier::Delta, Op::Add, TargetKind::Lessons, "");
            let mut needs_repo = None;
            let (op, routed, rule_ids) = match contradicted.filter(in_file) {
                Some(old) => {
                    let delta = Delta { section: None, old: vec![old.line.clone()], new: vec![draft.line()] };
                    (Op::Edit, Routed { target_kind: old.target_kind, target_path: old.target_path.clone(), delta }, vec![old.id.clone()])
                }
                None => {
                    let routed = route::route(&self.paths, &c, repo.as_deref(), &draft, &d.steps, &p.id, self.automation_of(&c).as_ref()).unwrap_or_else(|n| {
                        // Kept, waiting with the reason, rather than written to the global lessons.
                        self.db.log_error("learn", &format!("candidate {}: {}", c.id, n.why));
                        needs_repo = Some(n.why);
                        n.waiting
                    });
                    (Op::Add, routed, vec![])
                }
            };
            p.op = op;
            p.candidate_id = Some(c.id.clone());
            p.rule_ids = rule_ids;
            if let Err(e) = self.place(&mut p, routed, needs_repo, repo.as_deref(), c.cwd.as_deref(), &draft) {
                self.error_candidate(&mut c, &format!("{e:#}"), &mut report)?;
                continue;
            }
            p.rule = Some(draft);
            p.quote = c.quote.clone();
            p.evidence = vec![EvidenceRef { session_id: c.session_id.clone(), quote: c.quote.clone(), at: c.created_at.clone() }];
            let p = self.propose(p)?;
            c.contradicts_rule_id = contradicted.map(|r| r.id.clone());
            self.close_candidate(&mut c, CandidateState::Proposed, None, "")?;
            report.proposed.push(p.id);
        }
        Ok(report)
    }

    // ---- 4. apply and undo ----------------------------------------------------------------

    /// Stores a proposal with its diff, and applies it right away when the `auto_apply` policy
    /// covers its tier. One that cannot be applied (profile over budget, file moved on) waits
    /// with the error recorded on it, like any proposal the policy leaves for the user.
    pub(crate) fn propose(&self, mut p: Proposal) -> Result<Proposal> {
        p.diff = apply::preview(&p)?;
        self.store.save_proposal(&p)?;
        // One that cannot be applied yet (it has the reason on it) waits for the user, like an over-budget one.
        if p.error.is_some() || !self.paths.auto_apply.covers(p.tier) {
            return Ok(p);
        }
        self.approve(&p.id, None).or_else(|e| {
            self.db.log_error("learn", &format!("proposal {} was not applied: {e:#}", p.id));
            self.store.proposal(&p.id)
        })
    }

    /// Applies a pending proposal. `text` replaces the proposed rule line (approve with edit).
    /// If applying fails the proposal stays pending with the error recorded.
    pub fn approve(&self, id: &str, text: Option<&str>) -> Result<Proposal> {
        let mut p = self.store.proposal(id)?;
        ensure!(p.state == ProposalState::Pending, "proposal {} is {}, not pending", p.id, p.state);
        ensure!(!p.needs_repo, "proposal {} waits for a repo: {}", p.id, p.error.as_deref().unwrap_or("its session has none"));
        if p.target_kind.is_rule_file() {
            if let Err(e) = self.prove_gate(&mut p) {
                p.error = Some(format!("{e:#}"));
                self.store.save_proposal(&p)?;
                return Err(e.context(format!("approve proposal {}", p.id)));
            }
        }
        if let Some(text) = text.map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty()) {
            ensure!(p.structural.is_none() && p.delta.new.len() == 1, "only a one-line rule can be edited at approval; approve, then edit the file");
            let bare = text.trim_start_matches("- ").to_owned();
            p.delta.new[0] = if p.delta.new[0].starts_with("- ") { format!("- {bare}") } else { bare.clone() };
            if let Some(rule) = &mut p.rule {
                rule.rule = bare;
            }
            p.diff = apply::preview(&p)?;
        }
        let old_rules = p.rule_ids.iter().map(|id| self.store.rule(id)).collect::<Result<Vec<_>>>()?;
        let lessons_ref = old_rules.first().and_then(|r| r.target_ref.as_deref());
        let applied = match apply::apply(&self.paths, &p, lessons_ref, self.automations) {
            Ok(applied) => applied,
            Err(e) => {
                p.error = Some(format!("{e:#}"));
                self.store.save_proposal(&p)?;
                return Err(e.context(format!("apply proposal {}", p.id)));
            }
        };
        let mut retired = None;
        // The rule is enforced now: its prose line goes, through the same removal as a prune.
        if let Some(prose) = &p.prose_rule_id {
            match self.retire_prose(prose, &p) {
                Ok(removal) => retired = removal,
                Err(e) => {
                    p.error = Some(format!("{e:#}"));
                    self.store.save_proposal(&p)?;
                    return Err(e.context(format!("remove the prose rule after enforcing it, proposal {}", p.id)));
                }
            }
        }
        for mut old in old_rules {
            old.state = RuleState::Deleted;
            old.updated_at = now();
            self.store.save_rule(&old)?;
        }
        let mut undo = UndoInfo { before: applied.before, base: applied.base, rule_id: None, retired };
        if let (Some(draft), true) = (&p.rule, p.op != Op::Delete) {
            let line = if file_backed(p.target_kind) || p.target_kind == TargetKind::Lessons { p.delta.new[0].clone() } else { String::new() };
            let id = new_id();
            undo.rule_id = Some(id.clone());
            self.store.save_rule(&Rule {
                id, state: RuleState::Active, target_kind: p.target_kind, target_path: p.target_path.clone(), target_ref: applied.target_ref.clone(),
                cwd: p.cwd.clone(), line, draft: draft.clone(), evidence_count: p.evidence.len().max(1) as u32, created_at: now(), updated_at: now(),
            })?;
        }
        p.state = ProposalState::Approved;
        p.error = None;
        p.commit = applied.commit;
        p.branch = applied.branch;
        p.undo = Some(undo);
        p.decided_at = Some(now());
        self.store.save_proposal(&p)?;
        Ok(p)
    }

    /// Re-proves a registry rule at the moment of approval (a stored pass is not trusted: the rule file or its
    /// fixtures may have changed since), and for a tightened check requires that it or its fixtures changed.
    fn prove_gate(&self, p: &mut Proposal) -> Result<()> {
        let evaluator = self.evaluator.context("approving a registry rule runs its `prove`, and no evaluator is configured")?;
        let id = Path::new(&p.target_path).file_stem().and_then(|s| s.to_str()).with_context(|| format!("{} has no rule id", p.target_path))?;
        let command = crate::evaluate::prove_command(&self.paths.rules_py, id);
        match evaluator.prove(&self.paths.rules_dir, &self.paths.rules_py, id)? {
            Proof::Proved => {}
            Proof::Failed => anyhow::bail!("`{command}` fails: the rule must block its violation fixture and pass its clean one"),
            Proof::Missing => anyhow::bail!("no rule file {} that loads: write it with its fixtures, then approve", p.target_path),
        }
        if let Some(baseline) = &p.baseline {
            ensure!(registry_snapshot(&self.paths.rules_dir, id)? != *baseline, "the check was not tightened: {} is as it was when this was proposed. Add the fixture from the repeating session (see the evidence) or change the rule, then approve", p.target_path);
        }
        if let Some(eval) = &mut p.eval {
            eval.status = EvalStatus::Passed;
        }
        Ok(())
    }

    /// Removes the prose line of a rule that `enforcement` now enforces: a delete applied at once, so it can be
    /// undone like any other.
    fn retire_prose(&self, rule_id: &str, enforcement: &Proposal) -> Result<Option<String>> {
        let rule = self.store.rule(rule_id)?;
        if rule.state != RuleState::Active {
            return Ok(None);
        }
        let mut p = blank_proposal(Tier::Delta, Op::Delete, rule.target_kind, &rule.target_path);
        p.rule_ids = vec![rule.id.clone()];
        p.cwd = rule.cwd.clone();
        p.delta = Delta { section: None, old: vec![rule.line.clone()], new: vec![] };
        p.rationale = Some(format!("enforced by {}", enforcement.target_path));
        p.quote = enforcement.quote.clone();
        p.diff = apply::preview(&p)?;
        self.store.save_proposal(&p)?;
        match self.approve(&p.id, None) {
            Ok(done) => Ok(Some(done.id)),
            Err(e) => {
                // Not left pending: each retry of the enforcement would add another delete nobody asked for.
                self.reject(&p.id)?;
                Err(e)
            }
        }
    }

    /// Takes an applied change back out of its target (`apply::undo`) and out of the registry: the
    /// rule it wrote is dropped, the rules it replaced or removed are in force again. The
    /// correction that led to it stays processed, so it is not proposed a second time.
    pub fn undo(&self, id: &str) -> Result<Proposal> {
        let mut p = self.store.proposal(id)?;
        ensure!(p.state == ProposalState::Approved, "proposal {} is {}; only an applied change can be undone", p.id, p.state);
        let info = p.undo.clone().unwrap_or_default();
        // The prose line that enforcing the rule removed comes back with it. First, so a failure to do that leaves
        // nothing half undone, and skipped when it was already undone on its own.
        let mut restored = None;
        if let Some(removal) = &info.retired {
            if self.store.proposal(removal)?.state == ProposalState::Approved {
                restored = Some(self.undo(removal)?);
            }
        }
        match self.take_out(&mut p, &info) {
            Ok(()) => Ok(p),
            // The prose line is back but the change is not undone: take the line out again, so the two agree.
            Err(e) => match restored {
                Some(removal) => match self.retire_again(&mut p, &removal) {
                    Ok(()) => Err(e),
                    Err(again) => Err(again.context(format!("{e:#}"))),
                },
                None => Err(e),
            },
        }
    }

    /// Takes `p` out of its target and the registry (the part of `undo` that follows the prose line's return).
    fn take_out(&self, p: &mut Proposal, info: &UndoInfo) -> Result<()> {
        let written = info.rule_id.as_deref().map(|id| self.store.rule(id)).transpose()?;
        let undone = apply::undo(&self.paths, p, info, written.as_ref().and_then(|r| r.target_ref.as_deref()), self.automations).with_context(|| format!("undo proposal {}", p.id))?;
        if let Some(mut rule) = written {
            rule.state = RuleState::Deleted;
            rule.updated_at = now();
            self.store.save_rule(&rule)?;
        }
        for id in &p.rule_ids {
            let mut old = self.store.rule(id)?;
            old.state = RuleState::Active;
            old.target_ref = undone.target_ref.clone().or(old.target_ref);
            old.updated_at = now();
            self.store.save_rule(&old)?;
        }
        p.state = ProposalState::Undone;
        p.commit = undone.commit.or(p.commit.take());
        p.decided_at = Some(now());
        self.store.save_proposal(p)
    }

    /// Removes the prose line again after an undo of `p` failed once the line was back, and points `p` at the new
    /// removal, so a later undo of `p` brings the line back again. `Err`: this failed too, and the two disagree.
    fn retire_again(&self, p: &mut Proposal, removal: &Proposal) -> Result<()> {
        let rule_id = removal.rule_ids.first().with_context(|| format!("removal {} names no rule", removal.id))?;
        let again = self.retire_prose(rule_id, p).context("the prose line is back but could not be taken out again; undo the change again, or remove the line by hand")?;
        if let Some(info) = p.undo.as_mut() {
            info.retired = again;
        }
        self.store.save_proposal(p)
    }

    /// What undoing `p` did not take back, for the one who undid it: cockpit never writes or deletes a registry rule
    /// file, so the rule keeps blocking until its file and fixtures are removed by hand.
    pub fn undo_notice(p: &Proposal) -> Option<String> {
        if !(p.target_kind.is_rule_file() && p.branch.is_none()) {
            return None;
        }
        let id = Path::new(&p.target_path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        Some(format!("cockpit does not delete registry rules: remove {} and rules/fixtures/{id} yourself, or the rule keeps blocking", p.target_path))
    }

    /// The Learnings page: what waits for a decision (oldest first) and what was applied (newest first).
    pub fn learnings(&self) -> Result<Learnings> {
        let waiting = self.store.proposals(Some(ProposalState::Pending))?.iter().map(change).collect();
        let mut applied = self.store.proposals(Some(ProposalState::Approved))?;
        // Timestamps have one-second resolution: within a second, the later row is the newer change.
        applied.reverse();
        applied.sort_by(|a, b| b.decided_at.cmp(&a.decided_at));
        Ok(Learnings { waiting, applied: applied.iter().map(change).collect() })
    }

    pub fn reject(&self, id: &str) -> Result<Proposal> {
        let mut p = self.store.proposal(id)?;
        ensure!(p.state == ProposalState::Pending, "proposal {} is {}, not pending", p.id, p.state);
        p.state = ProposalState::Rejected;
        p.decided_at = Some(now());
        self.store.save_proposal(&p)?;
        Ok(p)
    }

    pub fn render(&self, p: &Proposal) -> String {
        let what = p.structural.map(|s| s.to_string()).unwrap_or_else(|| p.op.to_string());
        let mut out = format!("[{}] {} {what} → {} ({})\n", &p.id[..8], p.tier, p.target_path, p.state);
        if let Some(r) = &p.rule {
            out.push_str(&format!("  rule: {}\n  kind: {}  scope: {}  confidence: {:.2}\n", r.rule, r.kind, r.scope, r.confidence));
        }
        if let Some(rationale) = &p.rationale {
            out.push_str(&format!("  rationale: {rationale}\n"));
        }
        if !p.quote.is_empty() {
            out.push_str(&format!("  quote: \"{}\"\n", p.quote));
        }
        for e in p.evidence.iter().skip(1) {
            out.push_str(&format!("  also: \"{}\" ({})\n", e.quote, e.at));
        }
        if let Some(eval) = &p.eval {
            out.push_str(&format!("  eval: {} — {} {}\n  validation: {}\n", eval.status, eval.command, eval.note, eval.validation));
        }
        if let Some(branch) = &p.branch {
            out.push_str(&format!("  branch: {branch}\n"));
        }
        if let Some(error) = &p.error {
            out.push_str(&format!("  last error: {error}\n"));
        }
        out.push_str(&p.diff);
        out
    }

    /// Terminal review of what waits: approve / reject / edit / skip each pending proposal.
    pub fn review(&self, input: &mut dyn BufRead, out: &mut dyn Write) -> Result<()> {
        let pending = self.store.proposals(Some(ProposalState::Pending))?;
        if pending.is_empty() {
            writeln!(out, "no pending proposals")?;
        }
        let mut ask = |out: &mut dyn Write, prompt: &str| -> Result<Option<String>> {
            write!(out, "{prompt}")?;
            out.flush()?;
            let mut line = String::new();
            Ok((input.read_line(&mut line)? > 0).then(|| line.trim().to_owned()))
        };
        'proposals: for p in pending {
            writeln!(out, "\n{}", self.render(&p))?;
            loop {
                let Some(choice) = ask(out, "[a]pprove  [r]eject  [e]dit  [s]kip  [q]uit > ")? else { break 'proposals };
                let result = match choice.as_str() {
                    "a" => self.approve(&p.id, None),
                    "r" => self.reject(&p.id),
                    "e" => match ask(out, "rule text > ")? {
                        Some(text) if !text.is_empty() => self.approve(&p.id, Some(&text)),
                        _ => continue,
                    },
                    "s" => break,
                    "q" => break 'proposals,
                    _ => continue,
                };
                match result {
                    Ok(done) => {
                        let commit = done.commit.map(|c| format!(" (commit {c})")).unwrap_or_default();
                        writeln!(out, "{} {}{commit}", done.state, &done.id[..8])?;
                        break;
                    }
                    Err(e) => writeln!(out, "failed: {e:#}")?,
                }
            }
        }
        Ok(())
    }

    // ---- 5. prune -------------------------------------------------------------------------

    /// Flags duplicates, conflicts, rules contradicted by later corrections and a profile over
    /// budget, as merge/delete proposals (applied at once when the `auto_apply` policy covers deltas).
    pub fn prune(&self) -> Result<PruneReport> {
        let mut report = PruneReport::default();
        let mut busy: HashSet<String> = self.store.proposals(Some(ProposalState::Pending))?.into_iter().flat_map(|p| p.rule_ids).collect();
        let mut rules = Vec::new();
        for mut rule in self.store.rules(Some(RuleState::Active))? {
            if file_backed(rule.target_kind) {
                let lines = apply::target_lines(rule.target_kind, &rule.target_path).unwrap_or_default();
                if !lines.contains(&rule.line) {
                    rule.state = RuleState::Deleted;
                    rule.updated_at = now();
                    self.store.save_rule(&rule)?;
                    report.stale += 1;
                    continue;
                }
                rules.push(rule);
            } else if rule.target_kind == TargetKind::Lessons && rule.target_ref.is_some() {
                rules.push(rule);
            }
        }
        let removal = |op: Op, gone: &[&Rule], keep: Option<&Rule>, rationale: String, quote: &str| -> Result<String> {
            let first = gone[0];
            let mut p = blank_proposal(Tier::Delta, op, first.target_kind, &first.target_path);
            p.rule_ids = gone.iter().map(|r| r.id.clone()).collect();
            p.cwd = first.cwd.clone();
            p.delta = Delta { section: None, old: gone.iter().map(|r| r.line.clone()).collect(), new: keep.map(|k| vec![k.line.clone()]).unwrap_or_default() };
            p.rule = keep.map(|k| k.draft.clone());
            p.rationale = Some(rationale);
            p.quote = quote.to_owned();
            Ok(self.propose(p)?.id)
        };
        for (i, a) in rules.iter().enumerate() {
            for b in &rules[i + 1..] {
                if busy.contains(&a.id) || busy.contains(&b.id) || (a.target_kind, &a.target_path, &a.cwd) != (b.target_kind, &b.target_path, &b.cwd) {
                    continue;
                }
                // Rules are in creation order, so `b` is the later one.
                let id = if similar(&a.draft.rule, &b.draft.rule) && file_backed(a.target_kind) {
                    let keep = if a.draft.confidence > b.draft.confidence { a } else { b };
                    removal(Op::Merge, &[a, b], Some(keep), format!("duplicate rules; keeping \"{}\"", keep.draft.rule), "")?
                } else if conflicts(&a.draft.rule, &b.draft.rule) {
                    removal(Op::Delete, &[a], None, format!("conflicts with the later rule \"{}\"", b.draft.rule), "")?
                } else {
                    continue;
                };
                busy.extend([a.id.clone(), b.id.clone()]);
                report.proposed.push(id);
            }
        }
        for c in self.store.candidates(None)? {
            let Some(rule) = c.contradicts_rule_id.as_deref().and_then(|id| rules.iter().find(|r| r.id == id)) else { continue };
            if busy.contains(&rule.id) || c.created_at < rule.created_at {
                continue;
            }
            report.proposed.push(removal(Op::Delete, &[rule], None, "contradicted by a later correction".to_owned(), &c.quote)?);
            busy.insert(rule.id.clone());
        }
        let profile = self.paths.profile_file();
        let lines = std::fs::read_to_string(&profile).map(|t| t.lines().count()).unwrap_or(0);
        // Lines that pending merges/deletes on the profile will already remove.
        let profile_path = profile.display().to_string();
        let freed: usize = self.store.proposals(Some(ProposalState::Pending))?.iter().filter(|p| p.target_path == profile_path).map(|p| p.delta.old.len().saturating_sub(p.delta.new.len())).sum();
        if lines > PROFILE_BUDGET + freed {
            let mut weakest: Vec<&Rule> = rules.iter().filter(|r| r.target_kind == TargetKind::Profile && !busy.contains(&r.id)).collect();
            weakest.sort_by(|a, b| a.draft.confidence.total_cmp(&b.draft.confidence).then(a.created_at.cmp(&b.created_at)));
            for rule in weakest.into_iter().take(lines - PROFILE_BUDGET - freed) {
                report.proposed.push(removal(Op::Delete, &[rule], None, format!("profile is {lines} lines, budget is {PROFILE_BUDGET}; this is the lowest-confidence rule"), "")?);
            }
        }
        Ok(report)
    }
}
