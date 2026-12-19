//! Pipeline tests: fake distiller, fake evaluator, fake lessons CLI, temp dirs only.
use crate::config::{AutoApply, Paths};
use crate::distill::Distiller;
use crate::evaluate::{Evaluator, Proof, Validation};
use crate::service::{blank_proposal, LearnService, NewCandidate, ProcessReport};
use crate::types::*;
use anyhow::Result;
use cockpit_core::automation::{AutomationStep, Automations, SessionAutomation};
use cockpit_core::hook::HookEvent;
use cockpit_core::inbox::InboxService;
use cockpit_core::types::Harness;
use cockpit_core::Db;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

struct Env {
    tmp: TempDir,
    db: Db,
    paths: Paths,
}

fn git(dir: &Path, args: &[&str]) -> String {
    crate::apply::git(dir, args).unwrap()
}

const FAKE_LESSONS: &str = "import sys, json, os\nopen(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'calls.jsonl'), 'a').write(json.dumps(sys.argv[1:]) + '\\n')\nprint('added L7' if sys.argv[1] == 'add' else '')\n";

fn env() -> Env {
    env_with(AutoApply::Delta)
}

fn env_with(auto_apply: AutoApply) -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let db = Db::open(&root.join("cockpit.db")).unwrap();
    crate::init(&db).unwrap();
    for dir in ["repo", "claude/skills"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    git(&root.join("repo"), &["init", "-q", "-b", "main"]);
    git(&root.join("repo"), &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "root"]);
    std::fs::write(root.join("lessons.py"), FAKE_LESSONS).unwrap();
    let paths = Paths { profile_dir: root.join("profile"), lessons_py: root.join("lessons.py"), rules_dir: root.join("rules"), rules_py: root.join("rules.py"), claude_dir: root.join("claude"), claude_bin: "false".into(), model: "none".into(), auto_apply, owners: vec!["me".into()] };
    Env { tmp, db, paths }
}

impl Env {
    fn root(&self) -> PathBuf {
        self.tmp.path().canonicalize().unwrap()
    }
    fn svc(&self) -> LearnService<'_> {
        LearnService::new(&self.db, self.paths.clone())
    }
    fn repo(&self) -> String {
        self.root().join("repo").display().to_string()
    }
    fn note(&self, quote: &str, skill: Option<&str>, in_repo: bool) -> Candidate {
        let repo = self.repo();
        self.svc()
            .enqueue(NewCandidate { source: CandidateSource::Explicit, quote, evidence: "agent output", session_id: Some("s1"), cwd: in_repo.then_some(repo.as_str()), skill, source_ref: None })
            .unwrap()
    }
    fn skill(&self, name: &str, body: &str) -> PathBuf {
        let dir = self.paths.claude_dir.join("skills").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), body).unwrap();
        dir.join("SKILL.md")
    }
    fn event(&self, json: serde_json::Value) -> HookEvent {
        let event = HookEvent::parse(Harness::ClaudeCode, &json.to_string()).unwrap();
        event.store(&self.db).unwrap();
        event
    }
    fn profile(&self) -> String {
        std::fs::read_to_string(self.paths.profile_file()).unwrap()
    }
    fn lessons_calls(&self) -> Vec<Vec<String>> {
        let text = std::fs::read_to_string(self.root().join("calls.jsonl")).unwrap_or_default();
        text.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }
}

#[derive(Default)]
struct FakeDistiller {
    replies: RefCell<VecDeque<Distilled>>,
    calls: Cell<usize>,
    rewrite: String,
}

fn accept(rule: &str, kind: RuleKind, scope: Scope) -> Distilled {
    Distilled {
        verdict: Verdict::Accept, rule: Some(rule.into()), why: Some("because".into()), example: Some("like so".into()), kind: Some(kind), scope: Some(scope),
        confidence: Some(0.5), steps: vec![], level: Some(Level::Prose), covered_by: None, contradicts: None, reason: None,
    }
}

fn fake(replies: Vec<Distilled>) -> FakeDistiller {
    FakeDistiller { replies: RefCell::new(replies.into()), ..Default::default() }
}

impl Distiller for FakeDistiller {
    fn distill(&self, _: &Candidate, _: &[Rule]) -> Result<Distilled> {
        self.calls.set(self.calls.get() + 1);
        self.replies.borrow_mut().pop_front().ok_or_else(|| anyhow::anyhow!("fake distiller has no reply left"))
    }
    fn rewrite_skill(&self, _: &str, corrections: &[String]) -> Result<String> {
        assert!(corrections.len() >= 3);
        Ok(self.rewrite.clone())
    }
}

struct FakeEvaluator {
    valid: bool,
    /// What `prove` says.
    proof: Cell<Proof>,
    evals: Cell<usize>,
}

impl Evaluator for FakeEvaluator {
    fn validate_skill(&self, dir: &Path) -> Result<Validation> {
        assert!(dir.join("SKILL.md").is_file(), "validator is given a skill directory");
        Ok(Validation { ran: true, ok: self.valid, output: if self.valid { "valid".into() } else { "missing description".into() } })
    }
    fn eval(&self, _: &Path, json_out: &Path) -> Result<i32> {
        self.evals.set(self.evals.get() + 1);
        std::fs::write(json_out, "{}")?;
        Ok(0)
    }
    fn eval_command(&self, dir: &Path) -> String {
        format!("fake eval {}", dir.display())
    }
    fn prove(&self, _: &Path, _: &Path, _: &str) -> Result<Proof> {
        Ok(self.proof.get())
    }
}

fn evaluator(valid: bool) -> FakeEvaluator {
    FakeEvaluator { valid, proof: Cell::new(Proof::Proved), evals: Cell::new(0) }
}

#[test]
fn hook_queues_a_correction_with_quote_evidence_and_active_skill() {
    let e = env();
    let transcript = e.root().join("t.jsonl");
    let prompt = |text: &str| json!({"hook_event_name": "UserPromptSubmit", "session_id": "s1", "cwd": e.repo(), "transcript_path": transcript, "prompt": text});

    // First prompt of a session: nothing to correct yet.
    std::fs::write(&transcript, "").unwrap();
    assert_eq!(crate::on_hook(&e.db, &e.event(prompt("no, use pnpm not npm"))).unwrap(), None);
    assert!(e.svc().store().candidates(None).unwrap().is_empty());

    std::fs::write(&transcript, format!("{}\n", json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "I ran npm install."}]}}))).unwrap();
    e.event(json!({"hook_event_name": "PreToolUse", "session_id": "s1", "tool_name": "Skill", "tool_input": {"skill": "deploy"}}));
    crate::on_hook(&e.db, &e.event(prompt("add a login page"))).unwrap();
    assert!(e.svc().store().candidates(None).unwrap().is_empty(), "an ordinary task is not a correction");

    let started = std::time::Instant::now();
    assert_eq!(crate::on_hook(&e.db, &e.event(prompt("no, use pnpm not npm"))).unwrap(), None, "capture adds nothing to the context");
    assert!(started.elapsed().as_millis() < 500);
    let queue = e.svc().store().candidates(Some(CandidateState::Queued)).unwrap();
    assert_eq!(queue.len(), 1);
    let c = &queue[0];
    assert_eq!((c.source, c.quote.as_str(), c.evidence.as_str(), c.session_id.as_deref()), (CandidateSource::Hook, "no, use pnpm not npm", "I ran npm install.", Some("s1")));
    assert_eq!(c.skill.as_deref(), None, "the Skill use was two prompts ago, not in the corrected turn");

    e.event(json!({"hook_event_name": "PreToolUse", "session_id": "s1", "tool_name": "Skill", "tool_input": {"skill": "deploy"}}));
    crate::on_hook(&e.db, &e.event(prompt("you forgot the smoke test"))).unwrap();
    assert_eq!(e.svc().store().candidates(None).unwrap()[1].skill.as_deref(), Some("deploy"));

    // Other events and a missing transcript are not this crate's business / are reported as errors.
    assert_eq!(crate::on_hook(&e.db, &e.event(json!({"hook_event_name": "Stop", "session_id": "s1"}))).unwrap(), None);
    assert!(crate::on_hook(&e.db, &e.event(json!({"hook_event_name": "UserPromptSubmit", "session_id": "s1", "transcript_path": "/nonexistent/t.jsonl", "prompt": "no, wrong file"}))).is_err());
}

#[test]
fn foreground_commands_that_held_a_turn_become_one_measured_candidate_per_session_and_a_rule() {
    let e = env();
    let svc = e.svc();
    let calls = [
        HeldCall { tool: "Bash".into(), summary: "for i in $(seq 1 18); do gh run view 1; sleep 30; done".into(), ms: 540_000, finished: true },
        HeldCall { tool: "Bash".into(), summary: "bun run ui-check".into(), ms: 90_000, finished: false },
    ];
    assert_eq!(svc.capture_held_turns("s1", None, &[]).unwrap(), None, "nothing held, nothing to learn");
    let c = svc.capture_held_turns("s1", Some(&e.repo()), &calls).unwrap().unwrap();
    assert_eq!((c.source, c.session_id.as_deref(), c.source_ref.as_deref()), (CandidateSource::Measured, Some("s1"), Some("held-turn:s1")));
    assert!(c.quote.starts_with("Measured, not said by the user") && c.quote.contains("2 long command(s), 10.5 min in all"), "{}", c.quote);
    assert_eq!(c.evidence, "- Bash (9.0 min): for i in $(seq 1 18); do gh run view 1; sleep 30; done\n- Bash (1.5 min), still running when the turn ended: bun run ui-check");
    assert_eq!(svc.capture_held_turns("s1", None, &calls).unwrap(), None, "a session is queued once");

    // It goes through the same distill and route as a correction.
    let distiller = fake(vec![accept("Run CI watches and long tests in the background and wait for their notification", RuleKind::Workflow, Scope::Global)]);
    let report = svc.process(&distiller, 10).unwrap();
    assert_eq!(report.proposed.len(), 1);
    let p = svc.store().proposal(&report.proposed[0]).unwrap();
    assert!(p.quote.starts_with("Measured"), "{}", p.quote);
}

#[test]
fn a_correction_is_written_and_committed_without_approval_one_commit_per_rule() {
    let e = env();
    let svc = e.svc();
    e.note("no, use early returns instead of nested ifs", None, false);
    let distiller = fake(vec![accept("Use early returns instead of nesting conditionals", RuleKind::CodeStyle, Scope::Global), accept("Lead with the answer", RuleKind::ExplanationStyle, Scope::Global)]);
    let report = svc.process(&distiller, 10).unwrap();
    assert_eq!(report.proposed.len(), 1);

    let p = svc.store().proposal(&report.proposed[0]).unwrap();
    assert_eq!((p.tier, p.op, p.target_kind, p.state), (Tier::Delta, Op::Add, TargetKind::Profile, ProposalState::Approved));
    assert!(p.diff.contains("+- Use early returns instead of nesting conditionals (why: because; e.g. like so)"), "{}", p.diff);
    assert!(e.profile().contains("## Code\n\n- Use early returns instead of nesting conditionals (why: because; e.g. like so)\n\n## Explanations"), "{}", e.profile());
    assert_eq!(git(&e.paths.profile_dir, &["rev-list", "--count", "HEAD"]), "2", "template commit + one commit for the rule");
    assert_eq!(p.commit.as_deref(), Some(git(&e.paths.profile_dir, &["rev-parse", "--short", "HEAD"]).as_str()));
    assert!(git(&e.paths.profile_dir, &["log", "-1", "--format=%B"]).contains("Quote: no, use early returns instead of nested ifs"));
    assert!(InboxService::new(&e.db).list(None, None).unwrap().is_empty(), "a learning never goes through the inbox");
    assert!(svc.approve(&p.id, None).is_err(), "an applied proposal cannot be applied again");

    e.note("Explain the answer first", None, false);
    svc.process(&distiller, 10).unwrap();
    assert_eq!(git(&e.paths.profile_dir, &["rev-list", "--count", "HEAD"]), "3");
    assert!(e.profile().ends_with("## Explanations\n\n- Lead with the answer (why: because; e.g. like so)\n"));

    // The page: nothing waits, both are applied, newest first, each with its quote and a diff without paths.
    let page = svc.learnings().unwrap();
    assert!(page.waiting.is_empty());
    assert_eq!(page.applied.iter().map(|c| (c.title.as_str(), c.quote.as_str(), c.target.as_str())).collect::<Vec<_>>(), [
        ("Lead with the answer", "Explain the answer first", "profile.md"),
        ("Use early returns instead of nesting conditionals", "no, use early returns instead of nested ifs", "profile.md"),
    ]);
    assert!(page.applied[1].diff.starts_with("@@") && page.applied[1].diff.contains("+- Use early returns") && !page.applied[1].diff.contains(&e.root().display().to_string()), "{}", page.applied[1].diff);

    // The same correction again costs no model call, raises the rule's confidence and escalates it.
    e.note("use early returns instead of nesting conditionals!", None, false);
    let again = svc.process(&distiller, 10).unwrap();
    assert_eq!((again.duplicate, again.escalated, again.proposed.len(), distiller.calls.get()), (1, 0, 0, 2), "a prose (judgment) rule has nothing above it to escalate to");
    let rule = svc.store().rules(Some(RuleState::Active)).unwrap().into_iter().find(|r| r.draft.rule.starts_with("Use early returns")).unwrap();
    assert_eq!((rule.evidence_count, rule.draft.confidence), (2, 0.55));
    let repeat = svc.store().candidates(Some(CandidateState::Duplicate)).unwrap().remove(0);
    assert_eq!(repeat.rule_id.as_deref(), Some(rule.id.as_str()));
}

fn learn(e: &Env, quote: &str, rule: &str, kind: RuleKind) -> Proposal {
    e.note(quote, None, false);
    let id = e.svc().process(&fake(vec![accept(rule, kind, Scope::Global)]), 10).unwrap().proposed.remove(0);
    e.svc().store().proposal(&id).unwrap()
}

#[test]
fn undo_reverts_a_profile_rule_in_the_file_the_git_log_and_the_registry() {
    let e = env();
    let svc = e.svc();
    let dir = e.paths.profile_dir.clone();
    let log = || git(&dir, &["log", "--format=%s"]);
    let tabs = learn(&e, "tabs please", "Indent with tabs", RuleKind::CodeStyle);
    let after_tabs = e.profile();
    let consts = learn(&e, "prefer const", "Declare bindings const by default", RuleKind::CodeStyle);
    assert_eq!(svc.store().rules(Some(RuleState::Active)).unwrap().len(), 2);

    // The newest change: a plain git revert of its commit.
    let undone = svc.undo(&consts.id[..8]).unwrap();
    assert_eq!(e.profile(), after_tabs);
    assert_eq!(undone.state, ProposalState::Undone);
    assert!(log().starts_with("Revert \"learn: add Declare bindings const by default\"\nlearn: add Declare bindings"), "{}", log());
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
    assert_eq!(svc.store().rules(Some(RuleState::Active)).unwrap().iter().map(|r| r.draft.rule.as_str()).collect::<Vec<_>>(), ["Indent with tabs"]);
    assert_eq!(svc.learnings().unwrap().applied.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), [tabs.id.as_str()]);
    assert!(svc.undo(&consts.id).is_err(), "a change is undone once");

    // An older change with a later rule right below it (git cannot revert that hunk): only its own line goes.
    let names = learn(&e, "booleans start with is", "Name booleans with an is prefix", RuleKind::CodeStyle);
    svc.undo(&tabs.id).unwrap();
    assert!(e.profile().contains("## Code\n\n- Name booleans with an is prefix (why: because; e.g. like so)\n\n## Explanations"), "{}", e.profile());
    assert!(log().starts_with("learn: undo add Indent with tabs\n"), "{}", log());
    assert_eq!(git(&dir, &["status", "--porcelain"]), "", "no half-done revert is left behind");
    assert_eq!(svc.learnings().unwrap().applied.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), [names.id.as_str()]);

    // An undone correction is not learned a second time behind the user's back.
    e.note("tabs please", None, false);
    assert_eq!(svc.process(&fake(vec![]), 10).unwrap().duplicate, 1);
    assert!(!e.profile().contains("tabs"));
}

#[test]
fn undo_of_a_reversal_puts_the_old_rule_back() {
    let e = env();
    let svc = e.svc();
    let old = learn(&e, "tabs please", "Indent with tabs", RuleKind::CodeStyle);
    let before = e.profile();
    let old_rule = svc.store().rules(None).unwrap().remove(0);
    e.note("actually I want four spaces now", None, false);
    let mut reversal = accept("Indent with four spaces", RuleKind::CodeStyle, Scope::Global);
    reversal.contradicts = Some(old_rule.id.clone());
    let id = svc.process(&fake(vec![reversal]), 10).unwrap().proposed.remove(0);
    assert!(e.profile().contains("four spaces") && !e.profile().contains("tabs"));

    svc.undo(&id).unwrap();
    assert_eq!(e.profile(), before);
    let active = svc.store().rules(Some(RuleState::Active)).unwrap();
    assert_eq!(active.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), [old_rule.id.as_str()]);
    assert_eq!(svc.store().proposal(&old.id).unwrap().state, ProposalState::Approved);
}

#[test]
fn auto_apply_policy_decides_what_waits() {
    // none: nothing is written until the user applies it.
    let e = env_with(AutoApply::None);
    let waiting = learn(&e, "tabs please", "Indent with tabs", RuleKind::CodeStyle);
    assert_eq!(waiting.state, ProposalState::Pending);
    assert!(!e.paths.profile_dir.exists(), "a waiting proposal writes nothing");
    let page = e.svc().learnings().unwrap();
    assert_eq!((page.waiting.len(), page.applied.len(), page.waiting[0].title.as_str()), (1, 0, "Indent with tabs"));
    e.svc().reject(&waiting.id).unwrap();
    assert!(e.svc().learnings().unwrap().waiting.is_empty());
    assert!(InboxService::new(&e.db).list(None, None).unwrap().is_empty());

    // all: a new skill is written without asking, too.
    let e = env_with(AutoApply::All);
    let mut procedure = accept("Release with the tag script", RuleKind::Workflow, Scope::Global);
    procedure.steps = vec!["bump version".into(), "tag".into(), "push".into()];
    e.note("releases go: bump, tag, push", None, false);
    let id = e.svc().process(&fake(vec![procedure]), 10).unwrap().proposed.remove(0);
    assert_eq!(e.svc().store().proposal(&id).unwrap().state, ProposalState::Approved);
    assert!(e.paths.claude_dir.join("skills/release-with-the-tag-script/SKILL.md").is_file());

    // The setting: `[learn] auto_apply` in config.toml; missing means delta, a typo is an error.
    let config = e.root().join("config.toml");
    assert_eq!(AutoApply::load(&config).unwrap(), AutoApply::Delta);
    for (text, policy) in [("[github]\nrepos = []\n", AutoApply::Delta), ("[learn]\nauto_apply = \"all\"\n", AutoApply::All), ("[learn]\nauto_apply = \"none\"\n", AutoApply::None), ("[learn]\nauto_apply = \"delta\"\n", AutoApply::Delta)] {
        std::fs::write(&config, text).unwrap();
        assert_eq!(AutoApply::load(&config).unwrap(), policy, "{text}");
    }
    std::fs::write(&config, "[learn]\nauto_apply = \"sometimes\"\n").unwrap();
    assert!(AutoApply::load(&config).is_err());
}

#[test]
fn rejects_one_offs_and_dedupes_distilled_rules() {
    let e = env();
    let svc = e.svc();
    e.note("no, the other file", None, false);
    e.note("too long, shorten your summaries", None, false);
    e.note("keep summaries brief please", None, false);
    let one_off = Distilled { verdict: Verdict::OneOff, reason: Some("situational".into()), ..accept("", RuleKind::Workflow, Scope::Global) };
    let brief = accept("Keep summaries under five lines", RuleKind::ExplanationStyle, Scope::Global);
    let distiller = fake(vec![one_off, brief.clone(), brief]);
    let report = svc.process(&distiller, 10).unwrap();
    assert_eq!((report.proposed.len(), report.rejected, report.duplicate, report.escalated), (1, 1, 1, 0), "the third matches the rule the second wrote");
    assert_eq!(svc.store().candidates(Some(CandidateState::Rejected)).unwrap()[0].note.as_deref(), Some("situational"));

    // A distiller failure is loud and leaves the candidate queued.
    e.note("always run the linter", None, false);
    assert!(svc.process(&fake(vec![]), 10).is_err());
    assert_eq!(svc.store().candidates(Some(CandidateState::Queued)).unwrap().len(), 1);
}

#[test]
fn routes_each_kind_to_its_target() {
    let e = env();
    let ev = evaluator(true);
    let svc = e.svc().with_evaluator(&ev);
    let skill_file = e.skill("deploy", "---\nname: deploy\ndescription: d\n---\n\n# Deploy\n");
    let mut procedure = accept("Release with the tag script", RuleKind::Workflow, Scope::Global);
    procedure.steps = vec!["bump version".into(), "tag".into(), "push".into()];
    let mut forbidden = accept("Never run npm install in this repo", RuleKind::NeverDo, Scope::Project);
    forbidden.level = Some(Level::Check);
    e.note("we use pnpm in this repo", None, true);
    e.note("run the tests before you say done", None, true);
    e.note("you forgot the smoke test", Some("deploy"), true);
    e.note("releases go: bump, tag, push", None, true);
    e.note("never npm install here", None, true);
    let distiller = fake(vec![
        accept("Use pnpm for every package command", RuleKind::ProjectConvention, Scope::Project),
        accept("Run the tests before reporting done", RuleKind::Workflow, Scope::Global),
        accept("Run the smoke test after deploying", RuleKind::Workflow, Scope::Global),
        procedure,
        forbidden,
    ]);
    let ids = svc.process(&distiller, 10).unwrap().proposed;
    let made: Vec<(TargetKind, Tier, ProposalState)> = ids.iter().map(|id| svc.store().proposal(id).unwrap()).map(|p| (p.target_kind, p.tier, p.state)).collect();
    // One-rule changes are written at once; a new skill and a new hook wait to be applied.
    assert_eq!(made, [
        (TargetKind::AgentsMd, Tier::Delta, ProposalState::Approved),
        (TargetKind::Lessons, Tier::Delta, ProposalState::Approved),
        (TargetKind::Skill, Tier::Delta, ProposalState::Approved),
        (TargetKind::NewSkill, Tier::Structural, ProposalState::Pending),
        (TargetKind::Hook, Tier::Structural, ProposalState::Pending),
    ]);
    let repo = e.root().join("repo");
    let new_skill_file = e.paths.claude_dir.join("skills/release-with-the-tag-script/SKILL.md");
    let hook = svc.store().proposal(&ids[4]).unwrap();
    let hook_id = Path::new(&hook.target_path).file_stem().unwrap().to_str().unwrap().to_owned();
    assert!(hook.target_path.starts_with(&e.paths.rules_dir.display().to_string()) && hook_id.starts_with('L') && hook_id.ends_with("-never-run-npm-install-in"), "{}", hook.target_path);
    assert_eq!(hook.eval.as_ref().unwrap().command, format!("python3 {} prove {hook_id}", e.paths.rules_py.display()));
    let key = git(&repo, &["rev-list", "--max-parents=0", "HEAD"]);
    assert_eq!(hook.rule_scope.as_deref(), Some(format!("repo:{}", &key[..12]).as_str()), "a project rule carries lessons.py's repo key");
    assert!(!new_skill_file.exists() && !e.paths.rules_dir.exists(), "cockpit never writes a rule file");
    let page = svc.learnings().unwrap();
    assert_eq!(page.waiting.iter().map(|c| (c.title.as_str(), c.target.as_str())).collect::<Vec<_>>(), [("New skill release-with-the-tag-script", "release-with-the-tag-script"), ("Hook: Never run npm install in this repo", hook_id.as_str())]);
    assert_eq!(page.applied.iter().map(|c| c.target.as_str()).collect::<Vec<_>>(), ["deploy", "lessons", "AGENTS.md"]);
    assert!(InboxService::new(&e.db).list(None, None).unwrap().is_empty(), "a waiting proposal is not an inbox item");
    svc.approve(&ids[3], None).unwrap();
    ev.proof.set(Proof::Failed);
    assert!(svc.eval(&ids[4], &ev).unwrap().eval.unwrap().status == EvalStatus::Failed);
    let refused = format!("{:#}", svc.approve(&ids[4], None).unwrap_err());
    assert!(refused.contains("fails") && refused.contains("prove L"), "{refused}");
    ev.proof.set(Proof::Proved);
    svc.approve(&ids[4], None).unwrap();
    assert_eq!(std::fs::read_to_string(repo.join("AGENTS.md")).unwrap(), "## Conventions\n\n- Use pnpm for every package command (why: because; e.g. like so)\n");
    assert_eq!(e.lessons_calls(), [["add", "--evidence", "run the tests before you say done", "Run the tests before reporting done (why: because)", "--global"]]);
    assert!(std::fs::read_to_string(&skill_file).unwrap().ends_with("# Deploy\n\n## Learned corrections\n\n- Run the smoke test after deploying (why: because; e.g. like so)\n"));
    let new_skill = std::fs::read_to_string(&new_skill_file).unwrap();
    assert!(new_skill.starts_with("---\nname: release-with-the-tag-script\ndescription: ") && new_skill.contains("1. bump version\n2. tag\n3. push"), "{new_skill}");
    assert!(svc.store().rules(Some(RuleState::Active)).unwrap().iter().any(|r| r.target_kind == TargetKind::Hook && r.target_path == hook.target_path));
    let lesson = svc.store().rules(Some(RuleState::Active)).unwrap().into_iter().find(|r| r.target_kind == TargetKind::Lessons).unwrap();
    assert_eq!(lesson.target_ref.as_deref(), Some("L7"));

    // Undo, per target: the file the change created is removed, the skill gets its text back, the lesson is rm'd.
    for id in &ids {
        svc.undo(id).unwrap();
    }
    assert!(!repo.join("AGENTS.md").exists() && !new_skill_file.exists() && !new_skill_file.parent().unwrap().exists());
    assert_eq!(std::fs::read_to_string(&skill_file).unwrap(), "---\nname: deploy\ndescription: d\n---\n\n# Deploy\n");
    assert_eq!(e.lessons_calls()[1], ["rm", "L7", "--global"]);
    assert!(svc.store().rules(Some(RuleState::Active)).unwrap().is_empty());
    let page = svc.learnings().unwrap();
    assert!(page.applied.is_empty() && page.waiting.is_empty());
}

#[test]
fn a_convention_goes_to_agents_md_only_in_the_users_own_repo() {
    let e = env();
    let svc = e.svc();
    let repo = e.root().join("repo");
    let distill = || fake(vec![accept("Use pnpm for every package command", RuleKind::ProjectConvention, Scope::Project)]);
    // Someone else's repo (an org's): the shared AGENTS.md is left alone, the rule goes to this user's repo lessons.
    git(&repo, &["remote", "add", "origin", "git@github.com:some-org/shared.git"]);
    e.note("we use pnpm in this repo", None, true);
    let ids = svc.process(&distill(), 10).unwrap().proposed;
    let p = svc.store().proposal(&ids[0]).unwrap();
    assert_eq!((p.target_kind, p.target_path.as_str()), (TargetKind::Lessons, crate::route::LESSONS_REPO));
    assert!(!repo.join("AGENTS.md").exists());
    assert_eq!(e.lessons_calls(), [["add", "--evidence", "we use pnpm in this repo", "Use pnpm for every package command (why: because)"]]);
    // The user's own repo (owner listed in `owners`, case and URL form ignored): AGENTS.md gets the line.
    git(&repo, &["remote", "set-url", "origin", "https://github.com/Me/shared"]);
    e.note("migrations live in db/migrate", None, true);
    let ids = svc.process(&fake(vec![accept("Put migrations in db/migrate", RuleKind::ProjectConvention, Scope::Project)]), 10).unwrap().proposed;
    assert_eq!(svc.store().proposal(&ids[0]).unwrap().target_kind, TargetKind::AgentsMd);
    assert_eq!(std::fs::read_to_string(repo.join("AGENTS.md")).unwrap(), "## Conventions\n\n- Put migrations in db/migrate (why: because; e.g. like so)\n");
}

#[test]
fn undo_in_a_file_that_moved_on_takes_out_only_its_own_line() {
    let e = env();
    let svc = e.svc();
    e.note("we use pnpm in this repo", None, true);
    e.note("migrations live in db/migrate", None, true);
    let distiller = fake(vec![accept("Use pnpm for every package command", RuleKind::ProjectConvention, Scope::Project), accept("Put migrations in db/migrate", RuleKind::ProjectConvention, Scope::Project)]);
    let ids = svc.process(&distiller, 10).unwrap().proposed;
    svc.undo(&ids[0]).unwrap();
    assert_eq!(std::fs::read_to_string(e.root().join("repo/AGENTS.md")).unwrap(), "## Conventions\n\n- Put migrations in db/migrate (why: because; e.g. like so)\n");
}

#[test]
fn terminal_review_approves_edits_rejects_and_skips() {
    let e = env_with(AutoApply::None);
    let svc = e.svc();
    for quote in ["shorter answers", "stop using emojis", "tabs not spaces"] {
        e.note(quote, None, false);
    }
    let distiller = fake(vec![
        accept("Keep answers short", RuleKind::ExplanationStyle, Scope::Global),
        accept("Write without emojis", RuleKind::ExplanationStyle, Scope::Global),
        accept("Indent with tabs", RuleKind::CodeStyle, Scope::Global),
    ]);
    svc.process(&distiller, 10).unwrap();
    let mut out = Vec::new();
    svc.review(&mut "x\ne\nKeep answers under ten lines\nr\ns\n".as_bytes(), &mut out).unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("quote: \"shorter answers\"") && out.contains("+- Keep answers short") && out.contains("approved") && out.contains("rejected"), "{out}");
    let states: Vec<ProposalState> = svc.store().proposals(None).unwrap().iter().map(|p| p.state).collect();
    assert_eq!(states, [ProposalState::Approved, ProposalState::Rejected, ProposalState::Pending]);
    assert!(std::fs::read_to_string(e.paths.profile_file()).unwrap().contains("- Keep answers under ten lines\n"));
}

#[test]
fn a_reversing_correction_edits_the_old_line_and_budget_is_enforced() {
    let e = env();
    let svc = e.svc();
    e.note("tabs please", None, false);
    svc.process(&fake(vec![accept("Indent with tabs", RuleKind::CodeStyle, Scope::Global)]), 10).unwrap();
    let old = svc.store().rules(None).unwrap().remove(0);

    e.note("actually I want four spaces now", None, false);
    let mut reversal = accept("Indent with four spaces", RuleKind::CodeStyle, Scope::Global);
    reversal.contradicts = Some(old.id.clone());
    let id = svc.process(&fake(vec![reversal]), 10).unwrap().proposed.remove(0);
    let p = svc.store().proposal(&id).unwrap();
    assert_eq!((p.op, &p.rule_ids), (Op::Edit, &vec![old.id.clone()]));
    assert!(p.diff.contains("-- Indent with tabs") && p.diff.contains("+- Indent with four spaces"), "{}", p.diff);
    assert_eq!(p.state, ProposalState::Approved);
    let profile = std::fs::read_to_string(e.paths.profile_file()).unwrap();
    assert!(profile.contains("four spaces") && !profile.contains("tabs"));
    assert_eq!(svc.store().rule(&old.id).unwrap().state, RuleState::Deleted);

    // Hard budget: an add that would push the profile past 150 lines is not written; it waits with the reason.
    let padded = format!("{profile}{}", "filler\n".repeat(150 - profile.lines().count()));
    std::fs::write(e.paths.profile_file(), padded).unwrap();
    e.note("prefer const", None, false);
    let id = svc.process(&fake(vec![accept("Declare bindings const by default", RuleKind::CodeStyle, Scope::Global)]), 10).unwrap().proposed.remove(0);
    let stuck = svc.store().proposal(&id).unwrap();
    assert!(stuck.state == ProposalState::Pending && stuck.error.is_some_and(|e| e.contains("budget")));
    assert_eq!(svc.learnings().unwrap().waiting.iter().map(|c| (c.id.as_str(), c.error.is_some())).collect::<Vec<_>>(), [(id.as_str(), true)]);
    let error = svc.approve(&id, None).unwrap_err();
    assert!(format!("{error:#}").contains("over the 150-line budget"), "{error:#}");
    assert!(!std::fs::read_to_string(e.paths.profile_file()).unwrap().contains("const"));
}

fn rule(e: &Env, text: &str, confidence: f64, created_at: &str) -> Rule {
    let draft = RuleDraft { rule: text.into(), why: String::new(), example: String::new(), kind: RuleKind::CodeStyle, scope: Scope::Global, confidence, level: Level::Prose };
    let rule = Rule {
        id: cockpit_core::new_id(), state: RuleState::Active, target_kind: TargetKind::Profile, target_path: e.paths.profile_file().display().to_string(), target_ref: None,
        cwd: None, line: draft.line(), draft, evidence_count: 1, created_at: created_at.into(), updated_at: created_at.into(),
    };
    e.svc().store().save_rule(&rule).unwrap();
    rule
}

#[test]
fn prune_proposes_merges_and_deletes_without_touching_files_when_nothing_is_auto_applied() {
    let e = env_with(AutoApply::None);
    let svc = e.svc();
    let a = rule(&e, "Use early returns instead of nested conditionals", 0.5, "2026-01-01T00:00:00Z");
    let b = rule(&e, "Use early returns instead of nested conditionals always", 0.7, "2026-01-02T00:00:00Z");
    let c = rule(&e, "Always use tabs for indentation", 0.5, "2026-01-03T00:00:00Z");
    let d = rule(&e, "Never use tabs for indentation", 0.5, "2026-01-04T00:00:00Z");
    let f = rule(&e, "Name booleans with an is prefix", 0.5, "2026-01-05T00:00:00Z");
    let gone = rule(&e, "A line the user deleted by hand", 0.5, "2026-01-06T00:00:00Z");
    let weak = rule(&e, "Sort imports alphabetically", 0.3, "2026-01-07T00:00:00Z");
    let lines: Vec<String> = [&a, &b, &c, &d, &f, &weak].iter().map(|r| r.line.clone()).collect();
    let before = format!("# Agent profile\n\n## Code\n\n{}\n{}", lines.join("\n"), "pad\n".repeat(144));
    std::fs::create_dir_all(&e.paths.profile_dir).unwrap();
    std::fs::write(e.paths.profile_file(), &before).unwrap();
    assert_eq!(before.lines().count(), 154, "four over budget; the merge and two deletes free three");
    let mut contra = e.note("actually booleans need no prefix", None, false);
    contra.contradicts_rule_id = Some(f.id.clone());
    svc.store().save_candidate(&contra).unwrap();

    let report = svc.prune().unwrap();
    assert_eq!(report.stale, 1);
    assert_eq!(svc.store().rule(&gone.id).unwrap().state, RuleState::Deleted);
    let proposals: Vec<Proposal> = report.proposed.iter().map(|id| svc.store().proposal(id).unwrap()).collect();
    let summary: Vec<(Op, Vec<String>)> = proposals.iter().map(|p| (p.op, p.rule_ids.clone())).collect();
    assert_eq!(summary, [
        (Op::Merge, vec![a.id.clone(), b.id.clone()]),
        (Op::Delete, vec![c.id.clone()]),
        (Op::Delete, vec![f.id.clone()]),
        (Op::Delete, vec![weak.id.clone()]),
    ]);
    assert_eq!(proposals[0].delta.new, std::slice::from_ref(&b.line), "the higher-confidence duplicate survives");
    assert!(proposals[1].rationale.as_deref().unwrap().contains("conflicts with the later rule"));
    assert_eq!(proposals[2].quote, "actually booleans need no prefix");
    assert!(proposals[3].rationale.as_deref().unwrap().contains("154 lines"));
    assert_eq!(std::fs::read_to_string(e.paths.profile_file()).unwrap(), before, "prune only proposes");
    assert!(svc.prune().unwrap().proposed.is_empty(), "rules with a pending proposal are not flagged twice");

    svc.approve(&proposals[0].id, None).unwrap();
    let after = std::fs::read_to_string(e.paths.profile_file()).unwrap();
    assert!(!after.lines().any(|l| l == a.line) && after.lines().filter(|l| *l == b.line).count() == 1);
    assert_eq!(svc.store().rules(Some(RuleState::Active)).unwrap().iter().filter(|r| r.line == b.line).count(), 1);
}

fn skill_use(e: &Env, skill: &str, ts: &str) {
    e.db.conn().unwrap().execute(
        "INSERT INTO events (ts, harness, session_id, name, payload) VALUES (?1, 'claude_code', 's', 'PreToolUse', ?2)",
        rusqlite::params![ts, json!({"tool_name": "Skill", "tool_input": {"skill": skill}}).to_string()],
    ).unwrap();
}

#[test]
fn prune_applies_its_merges_and_undo_puts_both_lines_back() {
    let e = env();
    let svc = e.svc();
    let a = rule(&e, "Use early returns instead of nested conditionals", 0.5, "2026-01-01T00:00:00Z");
    let b = rule(&e, "Use early returns instead of nested conditionals always", 0.7, "2026-01-02T00:00:00Z");
    let before = format!("# Agent profile\n\n## Code\n\n{}\n{}\n", a.line, b.line);
    std::fs::create_dir_all(&e.paths.profile_dir).unwrap();
    std::fs::write(e.paths.profile_file(), &before).unwrap();

    let id = svc.prune().unwrap().proposed.remove(0);
    let merge = svc.store().proposal(&id).unwrap();
    assert_eq!((merge.op, merge.state), (Op::Merge, ProposalState::Approved));
    assert_eq!(e.profile(), format!("# Agent profile\n\n## Code\n\n{}\n", b.line));
    assert_eq!(git(&e.paths.profile_dir, &["log", "--format=%s"]), "learn: merge Use early returns instead of nested conditionals always\nlearn: record edits made by hand");

    svc.undo(&id).unwrap();
    assert_eq!(e.profile(), before, "the revert removes the merge, not the file it found");
    let active: Vec<String> = svc.store().rules(Some(RuleState::Active)).unwrap().into_iter().map(|r| r.id).collect();
    assert_eq!(active, [a.id, b.id]);
}

#[test]
fn structural_review_rewrites_and_retires_on_branches() {
    let e = env();
    let svc = e.svc();
    let claude = e.paths.claude_dir.clone();
    let deploy = e.skill("deploy", "---\nname: deploy\ndescription: d\n---\n\nRun ./deploy.sh\n");
    e.skill("dusty", "---\nname: dusty\ndescription: d\n---\n");
    std::fs::create_dir_all(claude.join("skills/deploy/evals")).unwrap();
    git(&claude, &["init", "-q", "-b", "main"]);
    git(&claude, &["add", "-A"]);
    git(&claude, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "init"]);
    let now = cockpit_core::now();
    skill_use(&e, "dusty", "2026-01-01T00:00:00Z");
    for _ in 0..5 {
        skill_use(&e, "deploy", &now);
    }
    for (i, quote) in ["you forgot the smoke test", "no smoke test again", "still not running the smoke test"].iter().enumerate() {
        let mut c = e.note(quote, Some("deploy"), false);
        c.session_id = Some(format!("s{i}"));
        c.state = CandidateState::Rejected;
        svc.store().save_candidate(&c).unwrap();
    }
    let distiller = FakeDistiller { rewrite: "---\nname: deploy\ndescription: d\n---\n\nRun ./deploy.sh, then ./smoke.sh\n".into(), ..Default::default() };

    // A rewrite that fails validation is never shown.
    let rejected = svc.review_structure(&distiller, &evaluator(false)).unwrap();
    assert!(rejected.notes.iter().any(|n| n.contains("failed validation") && n.contains("missing description")), "{:?}", rejected.notes);
    for id in &rejected.proposed {
        svc.reject(id).unwrap();
    }
    assert!(svc.store().proposals(None).unwrap().iter().all(|p| p.structural != Some(StructuralKind::RewriteSkill)));

    let ev = evaluator(true);
    let report = svc.review_structure(&distiller, &ev).unwrap();
    assert!(report.notes[0].contains("events (skill_invocations does not exist yet)"), "{:?}", report.notes);
    let rewrite = svc.store().proposal(&report.proposed[0]).unwrap();
    assert_eq!((rewrite.tier, rewrite.structural, rewrite.evidence.len()), (Tier::Structural, Some(StructuralKind::RewriteSkill), 3));
    assert!(rewrite.rationale.as_deref().unwrap().contains("3 corrections in 3 sessions over 5 invocations (rate 60%"), "{:?}", rewrite.rationale);
    let eval = rewrite.eval.clone().unwrap();
    assert_eq!((eval.status, eval.validation.as_str()), (EvalStatus::NotRun, "valid"));
    assert!(rewrite.diff.contains("+Run ./deploy.sh, then ./smoke.sh"));
    assert_eq!(rewrite.state, ProposalState::Pending, "a structural proposal waits");
    assert!(InboxService::new(&e.db).list(None, None).unwrap().is_empty());
    let row = svc.learnings().unwrap().waiting.into_iter().find(|c| c.id == rewrite.id).unwrap();
    assert_eq!((row.title.as_str(), row.quote.as_str(), row.target.as_str()), ("Rewrite deploy", "still not running the smoke test", "deploy"));

    // Eval before, approve onto a branch, eval after.
    std::env::set_var("COCKPIT_HOME", e.root());
    assert!(svc.eval(&rewrite.id, &ev).unwrap().eval.unwrap().before.is_some());
    let applied = svc.approve(&rewrite.id, None).unwrap();
    let branch = applied.branch.clone().unwrap();
    assert!(branch.starts_with("learn/rewrite-skill-"));
    assert_eq!(git(&claude, &["branch", "--show-current"]), branch);
    assert!(std::fs::read_to_string(&deploy).unwrap().contains("smoke.sh"));
    assert!(git(&claude, &["show", "main:skills/deploy/SKILL.md"]).ends_with("Run ./deploy.sh"), "main is untouched");
    let after = svc.eval(&rewrite.id, &ev).unwrap().eval.unwrap();
    assert_eq!((after.status, after.after.is_some(), ev.evals.get()), (EvalStatus::Passed, true, 2));

    // Undo: back on main with the old text, the branch gone.
    svc.undo(&rewrite.id).unwrap();
    assert_eq!(git(&claude, &["branch", "--show-current"]), "main");
    assert!(std::fs::read_to_string(&deploy).unwrap().ends_with("Run ./deploy.sh\n"));
    assert_eq!(git(&claude, &["branch", "--list", "learn/*"]), "");

    // The first run (failed validation) already proposed the retirement; it was rejected above and is not
    // proposed again inside the window.
    assert_eq!(report.proposed.len(), 1);
    let earlier: Vec<Proposal> = rejected.proposed.iter().map(|id| svc.store().proposal(id).unwrap()).collect();
    assert_eq!(earlier.iter().map(|p| p.structural.unwrap()).collect::<Vec<_>>(), [StructuralKind::RetireSkill]);
    assert!(earlier[0].target_path.ends_with("skills/dusty/SKILL.md") && earlier[0].rationale.as_deref().unwrap().contains("last use: 2026-01-01"));
}

#[test]
fn structural_apply_retires_a_skill_on_a_branch() {
    let e = env();
    let svc = e.svc();
    let claude = e.paths.claude_dir.clone();
    let dusty = e.skill("dusty", "---\nname: dusty\ndescription: d\n---\n");
    git(&claude, &["init", "-q", "-b", "main"]);
    git(&claude, &["add", "-A"]);
    git(&claude, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "init"]);
    skill_use(&e, "other", "2026-01-01T00:00:00Z");
    let ids = svc.review_structure(&FakeDistiller::default(), &evaluator(true)).unwrap().proposed;
    assert_eq!(ids.len(), 1);

    let retire = svc.approve(&ids[0], None).unwrap();
    assert!(!dusty.exists() && dusty.with_extension("md.retired").exists());
    assert!(retire.branch.unwrap().starts_with("learn/retire-skill-"));
    assert_eq!(git(&claude, &["status", "--porcelain"]), "", "the rename is committed");
    assert!(git(&claude, &["show", "main:skills/dusty/SKILL.md"]).contains("name: dusty"));
    let page = svc.learnings().unwrap();
    assert_eq!(page.applied.iter().map(|c| (c.title.as_str(), c.diff.as_str())).collect::<Vec<_>>(), [("Retire dusty", "rename SKILL.md -> SKILL.md.retired\n")]);

    svc.undo(&ids[0]).unwrap();
    assert!(dusty.exists() && !dusty.with_extension("md.retired").exists());
    assert_eq!((git(&claude, &["branch", "--show-current"]).as_str(), git(&claude, &["status", "--porcelain"]).as_str()), ("main", ""));
}

#[test]
fn undoing_a_structural_change_never_deletes_commits_made_on_its_branch_since() {
    let e = env();
    let svc = e.svc();
    let claude = e.paths.claude_dir.clone();
    e.skill("dusty", "---\nname: dusty\ndescription: d\n---\n");
    git(&claude, &["init", "-q", "-b", "main"]);
    git(&claude, &["add", "-A"]);
    git(&claude, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "init"]);
    skill_use(&e, "other", "2026-01-01T00:00:00Z");
    let ids = svc.review_structure(&FakeDistiller::default(), &evaluator(true)).unwrap().proposed;
    let retire = svc.approve(&ids[0], None).unwrap();
    let branch = retire.branch.unwrap();

    // The user keeps working on the learn branch.
    std::fs::write(claude.join("notes.md"), "mine").unwrap();
    git(&claude, &["add", "-A"]);
    git(&claude, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "my work"]);
    let err = format!("{:#}", svc.undo(&ids[0]).unwrap_err());
    assert!(err.contains("has commits since") && err.contains(&branch), "{err}");
    assert_eq!(git(&claude, &["branch", "--list", "learn/*"]).trim_start_matches("* ").trim(), branch);
    assert_eq!(svc.store().proposal(&ids[0]).unwrap().state, ProposalState::Approved);
    assert!(git(&claude, &["log", "--format=%s", "-1"]).contains("my work"));
}

#[test]
fn telemetry_prefers_the_insight_tables_when_they_exist() {
    let e = env();
    let conn = e.db.conn().unwrap();
    skill_use(&e, "from-events", "2026-01-01T00:00:00Z");
    assert_eq!(crate::structure::telemetry(&conn).unwrap().skills.keys().collect::<Vec<_>>(), ["from-events"]);
    conn.execute_batch(
        "CREATE TABLE skill_invocations (id INTEGER PRIMARY KEY, skill TEXT, started_at TEXT);
         INSERT INTO skill_invocations (skill, started_at) VALUES ('deploy', '2026-02-01T00:00:00Z'), ('deploy', '2026-03-01T00:00:00Z');
         CREATE TABLE quality_signals (id INTEGER PRIMARY KEY, skill TEXT, kind TEXT);
         INSERT INTO quality_signals (skill, kind) VALUES ('deploy', 'correction');",
    ).unwrap();
    let t = crate::structure::telemetry(&conn).unwrap();
    assert_eq!((t.source.as_str(), t.earliest.as_deref()), ("skill_invocations", Some("2026-02-01T00:00:00Z")));
    assert_eq!(t.skills["deploy"], crate::structure::Usage { uses: 2, last_used: Some("2026-03-01T00:00:00Z".into()) });
    assert_eq!(t.signals["deploy"], 1);
    conn.execute_batch("DROP TABLE skill_invocations; CREATE TABLE skill_invocations (id INTEGER PRIMARY KEY, name TEXT);").unwrap();
    assert!(crate::structure::telemetry(&conn).unwrap().source.starts_with("events (skill_invocations has no"));
}

#[test]
fn pull_reviews_queues_each_comment_once() {
    struct Gh;
    impl crate::capture::Gh for Gh {
        fn graphql(&self, _: &str, _: &[(&str, String)]) -> Result<serde_json::Value> {
            Ok(json!({"data": {"viewer": {"login": "me"}, "search": {"nodes": [{"reviewThreads": {"nodes": [{"isResolved": true, "comments": {"nodes": [
                {"author": {"login": "rev"}, "body": "Return the error instead of unwrapping", "path": "a.rs", "diffHunk": "+x.unwrap()", "url": "https://github.com/o/n/pull/1#r1"}]}}]}}]}}}))
        }
    }
    let e = env();
    let svc = e.svc();
    assert_eq!(svc.pull_reviews(&Gh, "o/n", false, None).unwrap(), 1);
    assert_eq!(svc.pull_reviews(&Gh, "o/n", false, None).unwrap(), 0);
    let c = svc.store().candidates(None).unwrap().remove(0);
    assert_eq!((c.source, c.quote.as_str(), c.source_ref.as_deref()), (CandidateSource::PrReview, "Return the error instead of unwrapping", Some("https://github.com/o/n/pull/1#r1")));
}

/// Automations as ops would hand them over: session `s1` was started by `automation`; `check` records each text
/// it is shown and refuses one when `refuse` is set.
struct FakeAutomations {
    automation: SessionAutomation,
    refuse: Option<&'static str>,
    checked: RefCell<Vec<String>>,
}

impl Automations for FakeAutomations {
    fn of_session(&self, session_id: &str) -> Result<Option<SessionAutomation>> {
        Ok((session_id == "s1").then(|| self.automation.clone()))
    }
    fn check(&self, file: &Path, text: &str) -> Result<()> {
        assert_eq!(file, self.automation.file);
        self.checked.borrow_mut().push(text.to_owned());
        match self.refuse {
            Some(why) => anyhow::bail!("{why}"),
            None => Ok(()),
        }
    }
}

const CI_FIX: &str = "name: ci-fix\ndescription: Fix failing checks\ntrigger:\n  github: ci_failed\n# the user's comment stays\nprompt: |\n  Fix the failing check on {{ pr.url }}.\n\n  Keep the diff small.\n\nmax_cost: 2\n";

fn automation(e: &Env, name: &str, text: &str, step: AutomationStep) -> FakeAutomations {
    let file = e.root().join("workflows").join(format!("{name}.yaml"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, text).unwrap();
    FakeAutomations { automation: SessionAutomation { name: name.into(), file, step }, refuse: None, checked: RefCell::new(vec![]) }
}

#[test]
fn in_an_automations_session_how_it_works_goes_to_its_prompt_and_taste_keeps_its_target() {
    let e = env();
    let ops = automation(&e, "ci-fix", CI_FIX, AutomationStep::Prompt);
    let svc = e.svc().with_automations(&ops);
    e.skill("deploy", "---\nname: deploy\ndescription: d\n---\n\n# Deploy\n");
    e.note("rerun only the failing job", None, true);
    e.note("we use pnpm here", None, true);
    e.note("never force-push", None, true);
    e.note("early returns please", None, true);
    e.note("explain the answer first", None, false);
    e.note("you forgot the smoke test", Some("deploy"), true);
    let distiller = fake(vec![
        accept("Rerun only the failing job before changing code", RuleKind::Workflow, Scope::Global),
        accept("Use pnpm for every package command", RuleKind::ProjectConvention, Scope::Project),
        accept("Never force-push a branch", RuleKind::NeverDo, Scope::Global),
        accept("Use early returns instead of nesting", RuleKind::CodeStyle, Scope::Global),
        accept("Lead with the answer", RuleKind::ExplanationStyle, Scope::Global),
        accept("Run the smoke test after deploying", RuleKind::Workflow, Scope::Global),
    ]);
    let ids = svc.process(&distiller, 10).unwrap().proposed;
    let made: Vec<(TargetKind, ProposalState)> = ids.iter().map(|id| svc.store().proposal(id).unwrap()).map(|p| (p.target_kind, p.state)).collect();
    assert_eq!(made, [
        (TargetKind::Automation, ProposalState::Approved),
        (TargetKind::Automation, ProposalState::Approved),
        (TargetKind::Automation, ProposalState::Approved),
        (TargetKind::Profile, ProposalState::Approved),
        (TargetKind::Profile, ProposalState::Approved),
        (TargetKind::Skill, ProposalState::Approved),
    ], "the user's taste keeps its own target; an active skill still wins");
    assert!(e.profile().contains("- Use early returns instead of nesting") && e.profile().contains("- Lead with the answer"));
}

#[test]
fn a_run_automation_or_a_session_the_user_started_is_not_targeted() {
    let e = env();
    let ops = automation(&e, "nightly", "name: nightly\ntrigger:\n  schedule: daily 09:00\nrun: make nightly\n", AutomationStep::Run);
    let svc = e.svc().with_automations(&ops);
    e.note("rerun only the failing job", None, false);
    let ids = svc.process(&fake(vec![accept("Rerun only the failing job before changing code", RuleKind::Workflow, Scope::Global)]), 10).unwrap().proposed;
    assert_eq!(svc.store().proposal(&ids[0]).unwrap().target_kind, TargetKind::Lessons);
    assert_eq!(std::fs::read_to_string(&ops.automation.file).unwrap(), "name: nightly\ntrigger:\n  schedule: daily 09:00\nrun: make nightly\n");
    assert!(ops.checked.borrow().is_empty());

    // A session no automation started (only `s1` has one).
    let prompt = automation(&e, "ci-fix", CI_FIX, AutomationStep::Prompt);
    let svc = e.svc().with_automations(&prompt);
    svc.enqueue(NewCandidate { source: CandidateSource::Explicit, quote: "keep diffs small", evidence: "", session_id: Some("typed-by-me"), cwd: None, skill: None, source_ref: None }).unwrap();
    let ids = svc.process(&fake(vec![accept("Keep each diff under 200 lines", RuleKind::Workflow, Scope::Global)]), 10).unwrap().proposed;
    assert_eq!(svc.store().proposal(&ids[0]).unwrap().target_kind, TargetKind::Lessons);
    assert_eq!(std::fs::read_to_string(&prompt.automation.file).unwrap(), CI_FIX);
}

#[test]
fn an_automation_rule_is_checked_lands_in_its_section_shows_its_diff_and_undo_restores_the_file() {
    let e = env();
    let ops = automation(&e, "ci-fix", CI_FIX, AutomationStep::Prompt);
    let file = ops.automation.file.clone();
    let svc = e.svc().with_automations(&ops);
    e.note("rerun only the failing job", None, true);
    e.note("also say which job you reran", None, true);
    let distiller = fake(vec![
        accept("Rerun only the failing job before changing code", RuleKind::Workflow, Scope::Global),
        accept("Name the job you reran in the summary", RuleKind::Workflow, Scope::Global),
    ]);
    let ids = svc.process(&distiller, 10).unwrap().proposed;
    let first = svc.store().proposal(&ids[0]).unwrap();
    assert_eq!((first.target_kind, first.tier, first.state, first.target_path.as_str()), (TargetKind::Automation, Tier::Delta, ProposalState::Approved, file.to_str().unwrap()));
    let after_both = std::fs::read_to_string(&file).unwrap();
    assert_eq!(after_both, CI_FIX.replace(
        "  Keep the diff small.\n\n",
        "  Keep the diff small.\n\n  ## Learned corrections\n\n  - Rerun only the failing job before changing code (why: because; e.g. like so)\n  - Name the job you reran in the summary (why: because; e.g. like so)\n\n",
    ));
    // Each write was shown to ops' check first, as the whole file.
    assert_eq!(ops.checked.borrow().len(), 2);
    assert_eq!(ops.checked.borrow()[1], after_both);

    let page = svc.learnings().unwrap();
    assert_eq!(page.applied.iter().map(|c| (c.title.as_str(), c.target.as_str())).collect::<Vec<_>>(), [
        ("Name the job you reran in the summary", "ci-fix"),
        ("Rerun only the failing job before changing code", "ci-fix"),
    ]);
    assert!(page.applied[1].diff.contains("+  ## Learned corrections") && page.applied[1].diff.contains("+  - Rerun only the failing job"), "{}", page.applied[1].diff);

    // A later correction reversing the first rule edits that line in the prompt.
    e.note("no, rebuild from scratch when the job is flaky", None, true);
    let mut reverse = accept("Rebuild from scratch when the failing job is flaky", RuleKind::Workflow, Scope::Global);
    reverse.contradicts = Some(svc.store().rules(Some(RuleState::Active)).unwrap()[0].id.clone());
    let edit = svc.store().proposal(&svc.process(&fake(vec![reverse]), 10).unwrap().proposed[0]).unwrap();
    assert_eq!((edit.op, edit.target_kind), (Op::Edit, TargetKind::Automation));
    assert!(std::fs::read_to_string(&file).unwrap().contains("  - Rebuild from scratch when the failing job is flaky (why: because; e.g. like so)\n  - Name the job"));

    // Undo, newest first: each restores the file byte for byte.
    svc.undo(&edit.id).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), after_both);
    svc.undo(&ids[1]).unwrap();
    svc.undo(&ids[0]).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), CI_FIX);
    assert!(svc.store().rules(Some(RuleState::Active)).unwrap().is_empty());
}

#[test]
fn an_automation_change_its_check_refuses_waits_with_the_reason_and_writes_nothing() {
    let e = env();
    let mut ops = automation(&e, "ci-fix", CI_FIX, AutomationStep::Prompt);
    ops.refuse = Some("prompt uses unknown variable {{nope}}");
    let svc = e.svc().with_automations(&ops);
    e.note("rerun only the failing job", None, true);
    let ids = svc.process(&fake(vec![accept("Rerun only the failing job before changing code", RuleKind::Workflow, Scope::Global)]), 10).unwrap().proposed;
    let p = svc.store().proposal(&ids[0]).unwrap();
    assert_eq!((p.target_kind, p.state), (TargetKind::Automation, ProposalState::Pending));
    assert!(p.error.as_deref().is_some_and(|e| e.contains("would no longer be a valid automation") && e.contains("unknown variable")), "{:?}", p.error);
    assert_eq!(std::fs::read_to_string(&ops.automation.file).unwrap(), CI_FIX);
    let page = svc.learnings().unwrap();
    assert_eq!(page.waiting.len(), 1);
    assert!(page.waiting[0].error.is_some() && page.waiting[0].diff.contains("+  - Rerun only the failing job"), "{:?}", page.waiting[0]);
    // Without ops' check (a service built without automations) it cannot be applied either.
    assert!(format!("{:#}", e.svc().approve(&p.id, None).unwrap_err()).contains("needs its workflow check"));
}

#[test]
fn a_skill_linked_from_another_checkout_takes_one_rule_changes_but_no_branch() {
    let e = env();
    let app = e.root().join("app");
    std::fs::create_dir_all(app.join("skills/learn")).unwrap();
    git(&app, &["init", "-q", "-b", "main"]);
    let body = "---\nname: learn\ndescription: d\n---\n\n# Learn\n";
    std::fs::write(app.join("skills/learn/SKILL.md"), body).unwrap();
    git(&app, &["add", "-A"]);
    git(&app, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "init"]);
    std::os::unix::fs::symlink(app.join("skills/learn"), e.paths.claude_dir.join("skills/learn")).unwrap();
    let svc = e.svc();

    // A one-rule change writes through the link, and undo puts the text back.
    e.note("you forgot to run process", Some("learn"), false);
    let id = svc.process(&fake(vec![accept("Run process after add", RuleKind::Workflow, Scope::Global)]), 10).unwrap().proposed.remove(0);
    assert_eq!(svc.store().proposal(&id).unwrap().target_kind, TargetKind::Skill);
    assert!(std::fs::read_to_string(app.join("skills/learn/SKILL.md")).unwrap().ends_with("- Run process after add (why: because; e.g. like so)\n"));
    svc.undo(&id).unwrap();
    assert_eq!(std::fs::read_to_string(app.join("skills/learn/SKILL.md")).unwrap(), body);

    // A structural change is refused with the reason, and the other checkout stays on its branch.
    let linked = e.paths.claude_dir.join("skills/learn/SKILL.md");
    let mut p = crate::service::blank_proposal(Tier::Structural, Op::Edit, TargetKind::Skill, linked.to_str().unwrap());
    p.structural = Some(StructuralKind::RewriteSkill);
    p.delta.new = vec!["---".into(), "name: learn".into(), "---".into()];
    let p = svc.propose(p).unwrap();
    let err = format!("{:#}", svc.approve(&p.id, None).unwrap_err());
    assert!(err.contains("is a link to") && err.contains("would branch the repo behind the link"), "{err}");
    assert_eq!(svc.learnings().unwrap().waiting[0].error.as_deref().map(|e| e.contains("is a link to")), Some(true));
    assert_eq!(git(&app, &["branch", "--show-current"]), "main");
    assert_eq!(git(&app, &["branch", "--list"]).lines().count(), 1);
    assert_eq!(std::fs::read_to_string(app.join("skills/learn/SKILL.md")).unwrap(), body);
}

/// The distiller's reply to a repeat: it is already covered by `rule_id`.
fn covered_by(rule_id: &str) -> Distilled {
    Distilled { verdict: Verdict::AlreadyCovered, covered_by: Some(rule_id.into()), reason: Some("said before".into()), ..accept("", RuleKind::Workflow, Scope::Global) }
}

/// A repeat of the correction in session `session`, which the distiller says rule `rule_id` already covers.
fn repeat(e: &Env, svc: &LearnService, quote: &str, session: &str, rule_id: &str) -> ProcessReport {
    let mut c = e.note(quote, None, false);
    c.session_id = Some(session.to_owned());
    svc.store().save_candidate(&c).unwrap();
    svc.process(&fake(vec![covered_by(rule_id)]), 10).unwrap()
}

/// A rule the distiller put above prose but that is written as a lesson (the case escalation is for).
fn prose_lesson_above_prose(e: &Env) -> Rule {
    learn(e, "no, use pnpm not npm", "Use pnpm not npm for installs", RuleKind::Workflow);
    let mut rule = e.svc().store().rules(Some(RuleState::Active)).unwrap().remove(0);
    rule.draft.level = Level::Check;
    e.svc().store().save_rule(&rule).unwrap();
    rule
}

/// Escalates `rule`, proves the proposal and approves it; returns the approved proposal.
fn enforced(e: &Env, svc: &LearnService, rule: &Rule) -> Proposal {
    let id = repeat(e, svc, "use pnpm not npm for installs again!", "s2", &rule.id).proposed.remove(0);
    svc.approve(&id, None).unwrap()
}

#[test]
fn a_repeat_the_distiller_confirms_escalates_a_prose_rule_to_a_registry_rule_proved_at_approval() {
    let e = env();
    let ev = evaluator(true);
    let svc = e.svc().with_evaluator(&ev);
    let rule = prose_lesson_above_prose(&e);
    assert_eq!(e.lessons_calls().len(), 1, "written as a prose lesson first");

    let report = repeat(&e, &svc, "pnpm not npm, again", "s2", &rule.id);
    assert_eq!((report.escalated, report.duplicate, report.proposed.len()), (1, 0, 1));
    let hook = svc.store().proposal(&report.proposed[0]).unwrap();
    let id = format!("L{}-use-pnpm-not-npm-for", &rule.id[..8]);
    assert_eq!((hook.structural, hook.tier, hook.target_kind, hook.state, hook.rule_scope.as_deref()), (Some(StructuralKind::RuleToHook), Tier::Structural, TargetKind::Hook, ProposalState::Pending, Some("global")));
    assert_eq!(hook.target_path, e.paths.rules_dir.join(format!("{id}.json")).display().to_string());
    assert_eq!(hook.eval.as_ref().unwrap().command, format!("python3 {} prove {id}", e.paths.rules_py.display()));
    assert_eq!(repeat(&e, &svc, "pnpm not npm, third time", "s3", &rule.id).proposed.len(), 0, "one proposal per target while it waits");
    assert_eq!(svc.store().candidates(Some(CandidateState::Escalated)).unwrap().len(), 2);

    // Approval re-runs `prove` itself: a stored pass is not trusted, a missing rule file is told apart.
    svc.eval(&hook.id, &ev).unwrap();
    assert_eq!(svc.store().proposal(&hook.id).unwrap().eval.unwrap().status, EvalStatus::Passed);
    ev.proof.set(Proof::Failed);
    let refused = format!("{:#}", svc.approve(&hook.id, None).unwrap_err());
    assert!(refused.contains("fails") && refused.contains(&format!("prove {id}")), "{refused}");
    ev.proof.set(Proof::Missing);
    let refused = format!("{:#}", svc.approve(&hook.id, None).unwrap_err());
    assert!(refused.contains("no rule file"), "{refused}");
    assert_eq!(svc.store().proposal(&hook.id).unwrap().state, ProposalState::Pending);
    assert_eq!(e.lessons_calls().len(), 1, "the prose rule stays while the check is unproved");

    ev.proof.set(Proof::Proved);
    svc.approve(&hook.id, None).unwrap();
    assert_eq!(e.lessons_calls()[1], ["rm", "L7", "--global"]);
    let active = svc.store().rules(Some(RuleState::Active)).unwrap();
    assert_eq!(active.iter().map(|r| (r.target_kind, r.target_path.as_str(), r.draft.level)).collect::<Vec<_>>(), [(TargetKind::Hook, hook.target_path.as_str(), Level::Check)]);
}

#[test]
fn undoing_an_enforcement_brings_the_prose_line_back() {
    let e = env();
    let ev = evaluator(true);
    let svc = e.svc().with_evaluator(&ev);
    let rule = prose_lesson_above_prose(&e);
    let hook = enforced(&e, &svc, &rule);
    assert_eq!(e.lessons_calls()[1][0], "rm");

    let undone = svc.undo(&hook.id).unwrap();
    assert_eq!(undone.state, ProposalState::Undone);
    let notice = LearnService::undo_notice(&undone).expect("the registry rule file stays, and the user is told");
    assert!(notice.contains(&hook.target_path) && notice.contains("keeps blocking"), "{notice}");
    assert_eq!(LearnService::undo_notice(&svc.store().proposals(None).unwrap()[0]), None, "a lesson leaves nothing behind");
    assert_eq!(e.lessons_calls()[2][0], "add", "the lesson is written again");
    let active = svc.store().rules(Some(RuleState::Active)).unwrap();
    assert_eq!(active.iter().map(|r| (r.target_kind, r.id.as_str())).collect::<Vec<_>>(), [(TargetKind::Lessons, rule.id.as_str())]);
    assert!(!std::path::Path::new(&hook.target_path).exists(), "cockpit never wrote the registry file, and does not delete one");
}

#[test]
fn undoing_an_enforcement_whose_prose_removal_was_already_undone_still_completes() {
    let e = env();
    let ev = evaluator(true);
    let svc = e.svc().with_evaluator(&ev);
    let rule = prose_lesson_above_prose(&e);
    let hook = enforced(&e, &svc, &rule);
    let removal = hook.undo.clone().unwrap().retired.unwrap();

    // The user undid the prose removal on its own first; undoing the enforcement must not trip over it.
    svc.undo(&removal).unwrap();
    let undone = svc.undo(&hook.id).unwrap();
    assert_eq!(undone.state, ProposalState::Undone);
    let active = svc.store().rules(Some(RuleState::Active)).unwrap();
    assert_eq!(active.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), [rule.id.as_str()]);
}

#[test]
fn an_undo_that_fails_after_the_prose_line_came_back_takes_the_line_out_again() {
    let e = env();
    let ev = evaluator(true);
    let svc = e.svc().with_evaluator(&ev);
    let rule = prose_lesson_above_prose(&e);
    let hook = enforced(&e, &svc, &rule);
    let first_removal = hook.undo.clone().unwrap().retired.unwrap();
    // The registry row the enforcement wrote is gone, so its undo cannot complete.
    let written = hook.undo.clone().unwrap().rule_id.unwrap();
    e.db.conn().unwrap().execute("DELETE FROM learn_rules WHERE id = ?1", [&written]).unwrap();

    assert!(svc.undo(&hook.id).is_err());
    let calls: Vec<String> = e.lessons_calls().iter().map(|c| c[0].clone()).collect();
    assert_eq!(calls, ["add", "rm", "add", "rm"], "written, removed by the enforcement, back by the undo, removed again by the rollback");
    let after = svc.store().proposal(&hook.id).unwrap();
    assert_eq!(after.state, ProposalState::Approved, "still enforced, and the prose line is out: they agree");
    let retired = after.undo.unwrap().retired.unwrap();
    assert_ne!(retired, first_removal);
    assert_eq!(svc.store().proposal(&retired).unwrap().state, ProposalState::Approved);
    assert_eq!(svc.store().proposal(&first_removal).unwrap().state, ProposalState::Undone);
}

#[test]
fn a_failed_prose_removal_leaves_no_pending_delete_behind() {
    let e = env();
    let ev = evaluator(true);
    let svc = e.svc().with_evaluator(&ev);
    let rule = prose_lesson_above_prose(&e);
    let hook = repeat(&e, &svc, "use pnpm not npm for installs again!", "s2", &rule.id).proposed.remove(0);
    // The lessons tool now refuses, so the prose line cannot be taken out.
    std::fs::write(&e.paths.lessons_py, "import sys\nsys.exit(1)\n").unwrap();
    assert!(svc.approve(&hook, None).is_err());
    let pending_deletes = svc.store().proposals(Some(ProposalState::Pending)).unwrap().into_iter().filter(|p| p.op == Op::Delete).count();
    assert_eq!(pending_deletes, 0);
}

#[test]
fn proving_with_no_rules_script_is_an_error_not_a_missing_rule() {
    let e = env();
    let err = crate::evaluate::CliEvaluator { claude_bin: "false".into() }.prove(&e.paths.rules_dir, &e.root().join("absent.py"), "L1-x").unwrap_err();
    assert!(err.to_string().contains("absent.py does not exist"), "{err}");
}

#[test]
fn a_tightened_check_needs_the_rule_or_its_fixtures_to_have_changed() {
    let e = env();
    let ev = evaluator(true);
    let svc = e.svc().with_evaluator(&ev);
    let rule = prose_lesson_above_prose(&e);
    let hook = enforced(&e, &svc, &rule);
    let registry_rule = svc.store().rules(Some(RuleState::Active)).unwrap().remove(0);

    // The enforced rule's file is gone: escalating cannot snapshot it, so the repeat stays queued, with the reason logged.
    let mut c = e.note("the lockfile says pnpm yet you ran npm i", None, false);
    c.session_id = Some("s4".into());
    svc.store().save_candidate(&c).unwrap();
    let held = svc.process(&fake(vec![covered_by(&registry_rule.id)]), 10).unwrap();
    assert_eq!((held.escalated, held.proposed.len(), svc.store().candidates(Some(CandidateState::Queued)).unwrap().len()), (0, 0, 1));
    let logged: i64 = e.db.conn().unwrap().query_row("SELECT COUNT(*) FROM errors WHERE origin = 'learn' AND message LIKE '%stays queued%'", [], |r| r.get(0)).unwrap();
    assert_eq!(logged, 1);

    // With the file there, the retry proposes a tighter check with the new session as evidence.
    std::fs::create_dir_all(&e.paths.rules_dir).unwrap();
    std::fs::write(&hook.target_path, "{}").unwrap();
    let report = svc.process(&fake(vec![covered_by(&registry_rule.id)]), 10).unwrap();
    let tighten = svc.store().proposal(&report.proposed[0]).unwrap();
    assert_eq!((tighten.structural, tighten.target_kind, tighten.target_path.as_str()), (Some(StructuralKind::TightenCheck), TargetKind::Hook, hook.target_path.as_str()));
    assert_eq!(tighten.evidence[0].session_id.as_deref(), Some("s4"));

    // The rule already passes, but nothing changed since: refused. A new fixture lets it through.
    let refused = format!("{:#}", svc.approve(&tighten.id, None).unwrap_err());
    assert!(refused.contains("not tightened"), "{refused}");
    let id = Path::new(&hook.target_path).file_stem().unwrap().to_str().unwrap();
    let fixtures = e.paths.rules_dir.join("fixtures").join(id);
    std::fs::create_dir_all(&fixtures).unwrap();
    std::fs::write(fixtures.join("violation.event.json"), "{\"session\": \"s4\"}").unwrap();
    assert_eq!(svc.approve(&tighten.id, None).unwrap().state, ProposalState::Approved);
}

#[test]
fn a_near_verbatim_repeat_of_an_accepted_correction_reaches_the_rule_it_became() {
    let e = env();
    let ev = evaluator(true);
    let svc = e.svc().with_evaluator(&ev);
    // The accepted correction is closed as `Proposed` with no rule id; the rule is found through its proposal.
    let rule = prose_lesson_above_prose(&e);
    e.note("no, use pnpm not npm!", None, false);
    let distiller = fake(vec![covered_by(&rule.id)]);
    let report = svc.process(&distiller, 10).unwrap();
    assert_eq!((distiller.calls.get(), report.escalated, report.duplicate, report.proposed.len()), (1, 1, 0, 1), "asked, then escalated, not closed as a plain duplicate");

    // Once the check is enforced the prose rule is Deleted; a lookalike of the original quote still reaches the check.
    let hook = svc.approve(&report.proposed[0], None).unwrap();
    std::fs::create_dir_all(&e.paths.rules_dir).unwrap();
    std::fs::write(&hook.target_path, "{}").unwrap();
    let registry_rule = svc.store().rules(Some(RuleState::Active)).unwrap().remove(0);
    e.note("no, use pnpm not npm!!", None, false);
    let distiller = fake(vec![covered_by(&registry_rule.id)]);
    let report = svc.process(&distiller, 10).unwrap();
    assert_eq!((distiller.calls.get(), report.escalated), (1, 1));
    let tighten = svc.store().proposal(&report.proposed[0]).unwrap();
    assert_eq!(tighten.structural, Some(StructuralKind::TightenCheck));
}

#[test]
fn a_judgment_rule_and_a_lookalike_never_escalate_without_the_distiller() {
    let e = env();
    let ev = evaluator(true);
    let svc = e.svc().with_evaluator(&ev);
    // Prose is a judgment rule's highest level: the repeat is a duplicate, never a registry proposal.
    let judgment = learn(&e, "keep summaries brief please", "Keep summaries under five lines", RuleKind::ExplanationStyle);
    let rule = svc.store().rules(Some(RuleState::Active)).unwrap().remove(0);
    let report = repeat(&e, &svc, "keep summaries under five lines!", "s2", &rule.id);
    assert_eq!((report.duplicate, report.escalated, report.proposed.len()), (1, 0, 0), "{judgment:?}");
    assert!(svc.store().candidates(Some(CandidateState::Duplicate)).unwrap()[0].note.as_deref().unwrap().contains("judgment rule"));

    // A rule above prose is not escalated by a lookalike quote alone: the distiller is asked, and says one-off.
    let mut stronger = svc.store().rule(&rule.id).unwrap();
    stronger.draft.level = Level::Check;
    svc.store().save_rule(&stronger).unwrap();
    e.note("keep summaries under five lines!!", None, false);
    let one_off = Distilled { verdict: Verdict::OneOff, reason: Some("situational".into()), ..accept("", RuleKind::Workflow, Scope::Global) };
    let distiller = fake(vec![one_off]);
    let report = svc.process(&distiller, 10).unwrap();
    assert_eq!((distiller.calls.get(), report.escalated, report.rejected), (1, 0, 1));
}

#[test]
fn rules_that_share_their_first_words_get_their_own_registry_files() {
    let e = env();
    for (note, rule) in [("first", "Never run npm install in docker images without a lockfile present"), ("second", "Never run npm install in the monorepo root because workspaces break")] {
        e.note(note, None, false);
        let mut d = accept(rule, RuleKind::NeverDo, Scope::Global);
        d.level = Some(Level::Check);
        e.svc().process(&fake(vec![d]), 1).unwrap();
    }
    let targets: Vec<String> = e.svc().store().proposals(None).unwrap().into_iter().map(|p| p.target_path).collect();
    assert_eq!(targets.len(), 2);
    assert_ne!(targets[0], targets[1]);
    // And a file that already belongs to a rule is never given to another.
    let owned = e.svc().store().proposals(None).unwrap().remove(0);
    let mut other = blank_proposal(Tier::Structural, Op::Add, TargetKind::Hook, &owned.target_path);
    other.eval = None;
    assert!(e.svc().ensure_unclaimed(&owned.target_path, &other.id).unwrap_err().to_string().contains("already the target"));
}

#[test]
fn a_project_repo_lint_with_no_repo_waits_and_is_routed_again_once_its_session_has_one() {
    use cockpit_core::sessions::{LaunchedRow, SessionService};
    use cockpit_core::types::{SessionOrigin, SessionState, StartedBy};
    let e = env();
    let ev = evaluator(true);
    e.note("in this project name test files after the module", None, false);
    let mut d = accept("Name test files after the module", RuleKind::ProjectConvention, Scope::Project);
    d.level = Some(Level::Test);
    let id = e.svc().with_evaluator(&ev).process(&fake(vec![d]), 1).unwrap().proposed.remove(0);
    let waiting = e.svc().store().proposal(&id).unwrap();
    assert_eq!((waiting.target_kind, waiting.state, waiting.needs_repo, waiting.rule_scope.as_deref()), (TargetKind::RepoLint, ProposalState::Pending, true, None));
    assert!(waiting.error.as_deref().unwrap().contains("needs a repo"), "{:?}", waiting.error);
    let refused = format!("{:#}", e.svc().with_evaluator(&ev).approve(&id, None).unwrap_err());
    assert!(refused.contains("waits for a repo"), "{refused}");

    // The session is linked to a project that has a repo: the next run routes it again.
    let projects = FakeProjects { cwd: e.repo() };
    e.db.conn().unwrap().execute("INSERT INTO work_items (id, source, title, status, created_at, updated_at) VALUES ('wi-1', 'manual', 'proj', 'open', 'now', 'now')", []).unwrap();
    let scratch = e.root().join("scratch");
    std::fs::create_dir_all(&scratch).unwrap();
    SessionService::write_launched(&e.db.conn().unwrap(), &LaunchedRow {
        id: "s1", harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Working, cwd: &scratch.display().to_string(), model: None, title: None,
        work_item_id: Some("wi-1"), workspace_id: None, repo: None, branch: None, parent_session_id: None, started_by: StartedBy::User,
    }).unwrap();
    // A repo with no commit cannot key a scope: that proposal keeps waiting and says why; the run does not fail.
    let bare = e.root().join("bare");
    std::fs::create_dir_all(&bare).unwrap();
    git(&bare, &["init", "-q", "-b", "main"]);
    let unplaceable = FakeProjects { cwd: bare.display().to_string() };
    let report = e.svc().with_projects(&unplaceable).with_evaluator(&ev).process(&fake(vec![]), 10).unwrap();
    assert_eq!(report.proposed.len(), 0);
    assert!(e.svc().store().proposal(&id).unwrap().needs_repo);
    let logged: i64 = e.db.conn().unwrap().query_row("SELECT COUNT(*) FROM errors WHERE origin = 'learn' AND message LIKE '%proposal%'", [], |r| r.get(0)).unwrap();
    assert!(logged >= 1);

    let report = e.svc().with_projects(&projects).with_evaluator(&ev).process(&fake(vec![]), 10).unwrap();
    assert_eq!(report.proposed, [id.clone()]);
    let moved = e.svc().store().proposal(&id).unwrap();
    let key = git(Path::new(&e.repo()), &["rev-list", "--max-parents=0", "HEAD"]);
    assert_eq!((moved.needs_repo, moved.error, moved.rule_scope), (false, None, Some(format!("repo:{}", &key[..12]))));
}

#[test]
fn a_distiller_that_forgets_the_level_errors_one_candidate_and_the_queue_moves_on() {
    let e = env();
    e.note("first", None, false);
    e.note("then this one", None, false);
    let mut no_level = accept("Use the logger, not print", RuleKind::CodeStyle, Scope::Global);
    no_level.level = None;
    let report = e.svc().process(&fake(vec![no_level, accept("Lead with the answer", RuleKind::ExplanationStyle, Scope::Global)]), 10).unwrap();
    assert_eq!((report.errored, report.proposed.len()), (1, 1));
    let errored = e.svc().store().candidates(Some(CandidateState::Errored)).unwrap();
    assert!(errored[0].note.as_deref().unwrap().contains("without a level"));
    let logged: i64 = e.db.conn().unwrap().query_row("SELECT COUNT(*) FROM errors WHERE origin = 'learn' AND message LIKE '%without a level%'", [], |r| r.get(0)).unwrap();
    assert_eq!(logged, 1);
}

#[test]
fn auto_apply_all_leaves_an_unproved_registry_rule_waiting_and_logs_why() {
    let e = env_with(AutoApply::All);
    let ev = evaluator(true);
    ev.proof.set(Proof::Missing);
    e.note("never force push", None, false);
    let mut d = accept("Never force push to main", RuleKind::NeverDo, Scope::Global);
    d.level = Some(Level::Check);
    let id = e.svc().with_evaluator(&ev).process(&fake(vec![d]), 1).unwrap().proposed.remove(0);
    let p = e.svc().store().proposal(&id).unwrap();
    assert_eq!(p.state, ProposalState::Pending);
    assert!(p.error.as_deref().unwrap().contains("no rule file"), "{:?}", p.error);
    let logged: i64 = e.db.conn().unwrap().query_row("SELECT COUNT(*) FROM errors WHERE origin = 'learn' AND message LIKE '%was not applied%'", [], |r| r.get(0)).unwrap();
    assert_eq!(logged, 1);
}

#[test]
fn hookify_rows_from_before_the_registry_stop_counting_as_registry_rules() {
    let e = env();
    let svc = e.svc();
    let mut old = rule(&e, "Never run npm install", 0.7, "2026-01-01T00:00:00Z");
    old.id = cockpit_core::new_id();
    old.target_kind = TargetKind::Hook;
    old.target_path = "/repo/.claude/hookify.never-run-npm-install.local.md".into();
    svc.store().save_rule(&old).unwrap();
    let mut waiting = blank_proposal(Tier::Structural, Op::Add, TargetKind::Hook, &old.target_path);
    waiting.structural = Some(StructuralKind::RuleToHook);
    svc.store().save_proposal(&waiting).unwrap();
    e.db.conn().unwrap().execute_batch(include_str!("../migrations/003_legacy_hookify.sql")).unwrap();
    assert_eq!(svc.store().rule(&old.id).unwrap().state, RuleState::Deleted);
    let closed = svc.store().proposal(&waiting.id).unwrap();
    assert_eq!(closed.state, ProposalState::Rejected);
    assert!(closed.error.unwrap().contains("hookify"));
}

#[test]
fn the_level_picks_the_route() {
    let e = env();
    let svc = e.svc();
    for (note, rule, kind, level) in [
        ("lint it", "Name test files after the module", RuleKind::CodeStyle, Level::Test),
        ("stop that", "Never force push to main", RuleKind::NeverDo, Level::Types),
        ("keep it short", "Keep summaries brief", RuleKind::ExplanationStyle, Level::Prose),
    ] {
        e.note(note, None, true);
        let mut d = accept(rule, kind, Scope::Global);
        d.level = Some(level);
        let id = svc.process(&fake(vec![d]), 1).unwrap().proposed.remove(0);
        let p = svc.store().proposal(&id).unwrap();
        let (target, tier) = match level {
            Level::Prose => (TargetKind::Profile, Tier::Delta),
            _ if kind == RuleKind::CodeStyle => (TargetKind::RepoLint, Tier::Structural),
            _ => (TargetKind::Hook, Tier::Structural),
        };
        assert_eq!((p.target_kind, p.tier), (target, tier), "{rule}");
        assert_eq!(p.eval.is_some(), target.is_rule_file(), "{rule}");
    }
}

#[test]
fn a_project_rule_with_no_repo_waits_instead_of_going_global() {
    let e = env();
    let svc = e.svc();
    e.note("in this project we use bun", None, false);
    let id = svc.process(&fake(vec![accept("Use bun in this project", RuleKind::Workflow, Scope::Project)]), 1).unwrap().proposed.remove(0);
    let p = svc.store().proposal(&id).unwrap();
    assert_eq!((p.state, p.target_path.as_str()), (ProposalState::Pending, "lessons:repo"));
    assert!(p.error.as_deref().unwrap().contains("needs a repo"), "{:?}", p.error);
    assert!(e.lessons_calls().is_empty(), "nothing reached the lessons store");
    let logged: i64 = e.db.conn().unwrap().query_row("SELECT COUNT(*) FROM errors WHERE origin = 'learn' AND message LIKE '%needs a repo%'", [], |r| r.get(0)).unwrap();
    assert_eq!(logged, 1);

    // A global rule from the same kind of session is not affected.
    e.note("always run the linter", None, false);
    let id = svc.process(&fake(vec![accept("Run the linter before committing", RuleKind::Workflow, Scope::Global)]), 1).unwrap().proposed.remove(0);
    assert_eq!(svc.store().proposal(&id).unwrap().state, ProposalState::Approved);
}

struct FakeProjects {
    cwd: String,
}

impl cockpit_core::project::ProjectContext for FakeProjects {
    fn place(&self, _: &str, create: bool) -> Result<cockpit_core::project::SessionPlace> {
        assert!(!create, "a lookup never makes worktrees");
        Ok(cockpit_core::project::SessionPlace { cwd: Some(self.cwd.clone()), ..Default::default() })
    }
    fn workspace(&self, _: &str) -> Result<cockpit_core::project::SessionPlace> {
        unreachable!()
    }
    fn brief(&self, _: &str, _: &cockpit_core::project::SessionPlace) -> Result<cockpit_core::project::SessionBrief> {
        unreachable!()
    }
    fn repo_notes(&self, _: &Path, _: &cockpit_core::project::SessionPlace) -> Result<Option<String>> {
        unreachable!()
    }
}

#[test]
fn a_scratch_session_linked_to_a_project_uses_that_projects_repo() {
    use cockpit_core::sessions::{LaunchedRow, SessionService};
    use cockpit_core::types::{SessionOrigin, SessionState, StartedBy};
    let e = env();
    let projects = FakeProjects { cwd: e.repo() };
    let svc = e.svc().with_projects(&projects);
    let project = "wi-1".to_owned();
    // The project row is ops' to write; the session row only needs it to exist.
    e.db.conn().unwrap().execute("INSERT INTO work_items (id, source, title, status, created_at, updated_at) VALUES (?1, 'manual', 'proj', 'open', 'now', 'now')", [&project]).unwrap();
    let scratch = e.root().join("scratch");
    std::fs::create_dir_all(&scratch).unwrap();
    SessionService::write_launched(&e.db.conn().unwrap(), &LaunchedRow {
        id: "s1", harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Working, cwd: &scratch.display().to_string(), model: None, title: None,
        work_item_id: Some(&project), workspace_id: None, repo: None, branch: None, parent_session_id: None, started_by: StartedBy::User,
    }).unwrap();
    e.note("in this project we use bun", None, false);
    let id = svc.process(&fake(vec![accept("Use bun in this project", RuleKind::Workflow, Scope::Project)]), 1).unwrap().proposed.remove(0);
    let p = svc.store().proposal(&id).unwrap();
    assert_eq!((p.state, p.cwd.as_deref()), (ProposalState::Approved, Some(e.repo().as_str())));
    assert_eq!(e.lessons_calls()[0][0], "add");
}
