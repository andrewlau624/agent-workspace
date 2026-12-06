//! LearnService: capture → distill → route → approve → prune. Entrypoints call this and print.
use crate::apply;
use crate::capture::{self, Gh, EVIDENCE_CHARS};
use crate::config::{Paths, PROFILE_BUDGET};
use crate::distill::{Distiller, CHILD_ENV};
use crate::route::{self, Routed};
use crate::store::Store;
use crate::text::{conflicts, similar};
use crate::types::*;
use anyhow::{bail, ensure, Context, Result};
use cockpit_core::hook::HookEvent;
use cockpit_core::inbox::{InboxService, NewInboxItem};
use cockpit_core::types::{InboxKind, InboxState};
use cockpit_core::{new_id, now, Db};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::path::Path;

pub struct LearnService<'a> {
    pub(crate) db: &'a Db,
    pub(crate) store: Store<'a>,
    pub paths: Paths,
}

#[derive(Debug, Default, PartialEq)]
pub struct ProcessReport {
    pub proposed: Vec<String>,
    pub rejected: usize,
    pub duplicate: usize,
}

#[derive(Debug, Default, PartialEq)]
pub struct PruneReport {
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
        rationale: None, evidence: vec![], eval: None, inbox_item_id: None, branch: None, commit: None, error: None, created_at: now(), decided_at: None,
    }
}

fn file_backed(kind: TargetKind) -> bool {
    matches!(kind, TargetKind::Profile | TargetKind::AgentsMd | TargetKind::Skill)
}

impl<'a> LearnService<'a> {
    pub fn new(db: &'a Db, paths: Paths) -> Self {
        Self { db, store: Store::new(db), paths }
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
        if let (CandidateState::Duplicate, Some(id)) = (state, rule_id) {
            self.reinforce(id)?;
        }
        self.store.save_candidate(c)
    }

    /// Drains the queue: dedupe without a model first, then one distiller call per candidate.
    /// A distiller failure stops the run and leaves the candidate queued.
    pub fn process(&self, distiller: &dyn Distiller, limit: usize) -> Result<ProcessReport> {
        let mut report = ProcessReport::default();
        for mut c in self.store.candidates(Some(CandidateState::Queued))?.into_iter().take(limit) {
            let rules = self.store.rules(Some(RuleState::Active))?;
            if let Some(rule) = rules.iter().find(|r| similar(&c.quote, &r.draft.rule)) {
                self.close_candidate(&mut c, CandidateState::Duplicate, Some(&rule.id), "repeats an existing rule")?;
                report.duplicate += 1;
                continue;
            }
            let seen = self.store.candidates(None)?;
            if let Some(prior) = seen.iter().find(|o| o.id != c.id && o.state != CandidateState::Queued && similar(&c.quote, &o.quote)) {
                let active_rule = prior.rule_id.as_deref().filter(|id| rules.iter().any(|r| r.id == *id));
                self.close_candidate(&mut c, CandidateState::Duplicate, active_rule, &format!("same correction as candidate {}", &prior.id[..8]))?;
                report.duplicate += 1;
                continue;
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
                    self.close_candidate(&mut c, CandidateState::Duplicate, known(&d.covered_by).map(|r| r.id.as_str()), d.reason.as_deref().unwrap_or("already covered"))?;
                    report.duplicate += 1;
                    continue;
                }
                Verdict::Accept => {}
            }
            let draft = RuleDraft {
                rule: d.rule.clone().filter(|r| !r.trim().is_empty()).context("distiller accepted without a rule")?.trim().to_owned(),
                why: d.why.clone().unwrap_or_default().trim().to_owned(),
                example: d.example.clone().unwrap_or_default().trim().to_owned(),
                kind: d.kind.context("distiller accepted without a kind")?,
                scope: d.scope.unwrap_or(Scope::Global),
                confidence: d.confidence.unwrap_or(0.5).min(CONFIDENCE_MAX),
            };
            if draft.confidence < CONFIDENCE_MIN {
                self.close_candidate(&mut c, CandidateState::Rejected, None, "confidence below 0.3")?;
                report.rejected += 1;
                continue;
            }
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
            let in_file = |r: &&Rule| file_backed(r.target_kind) && std::fs::read_to_string(&r.target_path).is_ok_and(|t| t.lines().filter(|l| *l == r.line).count() == 1);
            let (op, routed, rule_ids) = match contradicted.filter(in_file) {
                Some(old) => {
                    let delta = Delta { section: None, old: vec![old.line.clone()], new: vec![draft.line()] };
                    (Op::Edit, Routed { target_kind: old.target_kind, target_path: old.target_path.clone(), delta }, vec![old.id.clone()])
                }
                None => (Op::Add, route::route(&self.paths, &c, &draft, &d), vec![]),
            };
            let mut p = blank_proposal(Tier::Delta, op, routed.target_kind, &routed.target_path);
            p.candidate_id = Some(c.id.clone());
            p.rule_ids = rule_ids;
            p.cwd = c.cwd.clone();
            p.delta = routed.delta;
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

    // ---- 4. approve -----------------------------------------------------------------------

    /// Stores a proposal with its diff and mirrors it into the inbox. Writes nothing else.
    pub(crate) fn propose(&self, mut p: Proposal) -> Result<Proposal> {
        p.diff = apply::preview(&p)?;
        let what = p.structural.map(|s| s.to_string()).unwrap_or_else(|| p.op.to_string());
        let name = Path::new(&p.target_path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.target_path.clone());
        let summary = p.rule.as_ref().map(|r| r.rule.clone()).or_else(|| p.rationale.clone()).unwrap_or_default();
        let inbox_id = InboxService::new(self.db).create(NewInboxItem {
            kind: InboxKind::Learning,
            session_id: p.evidence.first().and_then(|e| e.session_id.clone()),
            work_item_id: None,
            title: format!("Learn: {what} → {name}"),
            body: format!("{summary}\n\nTriggered by: \"{}\"", p.quote),
            payload: json!({
                "proposal_id": p.id, "tier": p.tier, "op": p.op, "structural": p.structural, "target_kind": p.target_kind, "target_path": p.target_path,
                "diff": p.diff, "quote": p.quote, "rule": p.rule, "rationale": p.rationale, "evidence": p.evidence, "eval": p.eval,
                "answer": {"decision": "approve | reject", "text": "optional: edited rule text"},
            }),
        })?;
        p.inbox_item_id = Some(inbox_id);
        self.store.save_proposal(&p)?;
        Ok(p)
    }

    /// Answers the mirrored inbox item if the decision was made here and not in the app.
    fn close_inbox(&self, p: &Proposal, answer: &InboxAnswer) -> Result<()> {
        let inbox = InboxService::new(self.db);
        if let Some(id) = &p.inbox_item_id {
            if inbox.get(id)?.is_some_and(|item| item.state == InboxState::Open) {
                inbox.answer(id, &serde_json::to_value(answer)?)?;
            }
        }
        Ok(())
    }

    /// Approves and applies a pending proposal. `text` replaces the proposed rule line (approve
    /// with edit). If applying fails the proposal stays pending with the error recorded.
    pub fn approve(&self, id: &str, text: Option<&str>) -> Result<Proposal> {
        let mut p = self.store.proposal(id)?;
        ensure!(p.state == ProposalState::Pending, "proposal {} is {}, not pending", p.id, p.state);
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
        let applied = match apply::apply(&self.paths, &p, lessons_ref) {
            Ok(applied) => applied,
            Err(e) => {
                p.error = Some(format!("{e:#}"));
                self.store.save_proposal(&p)?;
                return Err(e.context(format!("apply proposal {}", p.id)));
            }
        };
        for mut old in old_rules {
            old.state = RuleState::Deleted;
            old.updated_at = now();
            self.store.save_rule(&old)?;
        }
        if let (Some(draft), true) = (&p.rule, p.op != Op::Delete && p.structural.is_none()) {
            let line = if file_backed(p.target_kind) || p.target_kind == TargetKind::Lessons { p.delta.new[0].clone() } else { String::new() };
            self.store.save_rule(&Rule {
                id: new_id(), state: RuleState::Active, target_kind: p.target_kind, target_path: p.target_path.clone(), target_ref: applied.target_ref.clone(),
                cwd: p.cwd.clone(), line, draft: draft.clone(), evidence_count: p.evidence.len().max(1) as u32, created_at: now(), updated_at: now(),
            })?;
        }
        p.state = ProposalState::Approved;
        p.error = None;
        p.commit = applied.commit;
        p.branch = applied.branch;
        p.decided_at = Some(now());
        self.store.save_proposal(&p)?;
        self.close_inbox(&p, &InboxAnswer { decision: Decision::Approve, text: text.map(str::to_owned) })?;
        Ok(p)
    }

    pub fn reject(&self, id: &str) -> Result<Proposal> {
        let mut p = self.store.proposal(id)?;
        ensure!(p.state == ProposalState::Pending, "proposal {} is {}, not pending", p.id, p.state);
        p.state = ProposalState::Rejected;
        p.decided_at = Some(now());
        self.store.save_proposal(&p)?;
        self.close_inbox(&p, &InboxAnswer { decision: Decision::Reject, text: None })?;
        Ok(p)
    }

    /// Applies decisions made in the app's inbox: an answered Learning item approves or rejects
    /// its proposal, a dismissed one rejects it. Returns (approved, rejected).
    pub fn apply_answered(&self) -> Result<(usize, usize)> {
        let inbox = InboxService::new(self.db);
        let (mut approved, mut rejected, mut errors) = (0, 0, Vec::new());
        let mut closed = inbox.list(Some(InboxState::Answered), Some(InboxKind::Learning))?;
        closed.extend(inbox.list(Some(InboxState::Dismissed), Some(InboxKind::Learning))?);
        for item in closed {
            let Some(proposal_id) = item.payload.get("proposal_id").and_then(Value::as_str) else { continue };
            let p = self.store.proposal(proposal_id)?;
            if p.state != ProposalState::Pending {
                continue;
            }
            let answer = match (&item.state, &item.answer) {
                (InboxState::Dismissed, _) => Ok(InboxAnswer { decision: Decision::Reject, text: None }),
                (_, Some(Value::String(word))) => word.parse::<Decision>().map(|decision| InboxAnswer { decision, text: None }).map_err(anyhow::Error::from),
                (_, Some(value)) => serde_json::from_value::<InboxAnswer>(value.clone()).map_err(anyhow::Error::from),
                (_, None) => Err(anyhow::anyhow!("answered without an answer")),
            };
            let outcome = answer.and_then(|a| match a.decision {
                Decision::Approve => self.approve(&p.id, a.text.as_deref()).map(|_| approved += 1),
                Decision::Reject => self.reject(&p.id).map(|_| rejected += 1),
            });
            if let Err(e) = outcome {
                errors.push(format!("inbox item {} (proposal {}): {e:#}", item.id, p.id));
            }
        }
        if !errors.is_empty() {
            bail!("{approved} approved, {rejected} rejected, {} failed:\n{}", errors.len(), errors.join("\n"));
        }
        Ok((approved, rejected))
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

    /// Terminal review: approve / reject / edit / skip each pending proposal.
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
    /// budget, as merge/delete proposals. Changes nothing itself.
    pub fn prune(&self) -> Result<PruneReport> {
        let mut report = PruneReport::default();
        let mut busy: HashSet<String> = self.store.proposals(Some(ProposalState::Pending))?.into_iter().flat_map(|p| p.rule_ids).collect();
        let mut rules = Vec::new();
        for mut rule in self.store.rules(Some(RuleState::Active))? {
            if file_backed(rule.target_kind) {
                let text = std::fs::read_to_string(&rule.target_path).unwrap_or_default();
                if !text.lines().any(|l| l == rule.line) {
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
