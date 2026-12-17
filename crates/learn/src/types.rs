//! Typed records for /learn. Everything stored in SQLite or handed to the app is one of these.
use cockpit_core::text_enum;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

text_enum!(
    /// Where a candidate came from: the user's words (a prompt the hook caught, `/learn <note>`, a PR review
    /// comment) or `Measured`: behaviour the app measured that no one corrected (`capture_held_turns`).
    CandidateSource { Hook, Explicit, PrReview, Measured }
);

/// A foreground command that held a hosted session's turn (the agents crate's `timing::HeldCalls`, as the
/// app hands it over: crates share no types).
#[derive(Debug, Clone, PartialEq)]
pub struct HeldCall {
    pub tool: String,
    /// One line of its input: the command.
    pub summary: String,
    pub ms: u64,
    /// `false`: still running when the turn ended.
    pub finished: bool,
}
text_enum!(
    /// `Errored`: it could not be turned into a proposal (the reason is its note and in the errors log); it is not retried.
    /// `Escalated`: it repeats a rule that already exists, so prose did not hold it; `LearnService::escalate`
    /// answered with an enforcement proposal (or found one already made).
    CandidateState { Queued, Proposed, Rejected, Duplicate, Escalated, Errored }
);
text_enum!(
    /// Lauren Tan's enforcement ladder, strongest first: the highest step that can hold a rule. Only `Prose`
    /// is written down for the agent to read; every other step is enforced by a rule in the agentmaxx registry.
    Level { Architecture, Types, Check, Test, Prose }
);
text_enum!(RuleKind { CodeStyle, ExplanationStyle, ProjectConvention, Workflow, NeverDo });
text_enum!(
    /// Project/global scope, ported from the "instinct" model of affaan-m/everything-claude-code
    /// continuous-learning-v2 (MIT, https://github.com/affaan-m/everything-claude-code).
    Scope { Project, Global }
);
text_enum!(
    /// Delta: one rule added, edited, merged or deleted in a file that exists. Structural: a skill
    /// rewritten, merged, split or retired, a new skill, a new hook.
    Tier { Delta, Structural }
);
text_enum!(
    /// Curator delta operations, ported from kayba-ai/agentic-context-engine (Apache-2.0,
    /// https://github.com/kayba-ai/agentic-context-engine): a target is only ever changed by
    /// small add/edit/merge/delete steps, never rewritten whole (that causes "context collapse").
    Op { Add, Edit, Merge, Delete }
);
text_enum!(
    /// `Hook` and `RepoLint`: a rule in the agentmaxx rule registry (`<rules dir>/<id>.json`, with its fixtures),
    /// for the agent's behaviour and for a code convention in a repo. Cockpit does not write or match it; it
    /// gates approval on the registry's `prove` command.
    /// `Automation`: the `prompt` of a workflow file (`<cockpit home>/workflows/<name>.yaml`) whose run started the
    /// session the correction came from; its rules live in the prompt's own `Learned corrections` section.
    TargetKind { Lessons, Profile, AgentsMd, Skill, NewSkill, Hook, RepoLint, Automation }
);

impl TargetKind {
    /// The target is a registry rule file that cockpit never writes (`apply` is a no-op for it).
    pub fn is_rule_file(self) -> bool {
        matches!(self, TargetKind::Hook | TargetKind::RepoLint)
    }
}

text_enum!(ProposalState { Pending, Approved, Rejected, Failed, Undone });
text_enum!(StructuralKind { RewriteSkill, MergeSkills, SplitSkill, RetireSkill, NewSkill, RuleToHook, TightenCheck });
text_enum!(RuleState { Active, Deleted });
text_enum!(Verdict { Accept, OneOff, AlreadyCovered });
text_enum!(EvalStatus { NotRun, Passed, Failed, Unavailable });

impl Default for Level {
    /// Rules stored before the ladder existed were all written as prose.
    fn default() -> Self {
        Level::Prose
    }
}

/// Instinct confidence band (ECC continuous-learning-v2): 0.3 tentative … 0.9 near certain.
pub const CONFIDENCE_MIN: f64 = 0.3;
pub const CONFIDENCE_MAX: f64 = 0.9;
/// Added to a rule's confidence each time a later correction repeats it.
pub const CONFIDENCE_STEP: f64 = 0.05;

/// One captured correction waiting to be distilled.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Candidate {
    pub id: String,
    pub source: CandidateSource,
    pub state: CandidateState,
    pub session_id: Option<String>,
    pub cwd: Option<String>,
    /// The user's words (or the reviewer's comment).
    pub quote: String,
    /// What was being corrected: tail of the last assistant message, or the diff hunk.
    pub evidence: String,
    /// Skill that was active in the session when the correction was made.
    pub skill: Option<String>,
    pub source_ref: Option<String>,
    /// Existing rule this correction repeats.
    pub rule_id: Option<String>,
    /// Existing rule this correction reverses.
    pub contradicts_rule_id: Option<String>,
    /// Why it was rejected or marked duplicate.
    pub note: Option<String>,
    pub created_at: String,
    pub processed_at: Option<String>,
}

/// What the distiller returns for one candidate.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Distilled {
    pub verdict: Verdict,
    #[serde(default)]
    pub rule: Option<String>,
    #[serde(default)]
    pub why: Option<String>,
    #[serde(default)]
    pub example: Option<String>,
    #[serde(default)]
    pub kind: Option<RuleKind>,
    #[serde(default)]
    pub scope: Option<Scope>,
    #[serde(default)]
    pub confidence: Option<f64>,
    /// Set when the correction describes a multi-step procedure to repeat (→ new skill).
    #[serde(default)]
    pub steps: Vec<String>,
    /// The highest ladder step that holds the rule (required when the verdict is accept).
    #[serde(default)]
    pub level: Option<Level>,
    #[serde(default)]
    pub covered_by: Option<String>,
    #[serde(default)]
    pub contradicts: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

/// The distilled rule carried by a proposal and, once approved, by the registry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RuleDraft {
    pub rule: String,
    pub why: String,
    pub example: String,
    pub kind: RuleKind,
    pub scope: Scope,
    pub confidence: f64,
    /// The ladder step the distiller chose. A rule above prose is enforced by a registry rule; a prose (judgment)
    /// rule is never turned into one.
    #[serde(default)]
    pub level: Level,
}

impl RuleDraft {
    /// The one line written to profile.md / AGENTS.md / SKILL.md.
    pub fn line(&self) -> String {
        let mut extra = Vec::new();
        if !self.why.is_empty() {
            extra.push(format!("why: {}", self.why));
        }
        if !self.example.is_empty() {
            extra.push(format!("e.g. {}", self.example));
        }
        let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        if extra.is_empty() {
            format!("- {}", one_line(&self.rule))
        } else {
            format!("- {} ({})", one_line(&self.rule), one_line(&extra.join("; ")))
        }
    }
}

/// A rule that an approved proposal wrote somewhere.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Rule {
    pub id: String,
    pub state: RuleState,
    pub target_kind: TargetKind,
    pub target_path: String,
    /// Id inside the target store (lessons.py `L<n>`).
    pub target_ref: Option<String>,
    pub cwd: Option<String>,
    /// The exact line in the target file ("" when the rule is a whole file: new skill, hook).
    pub line: String,
    pub draft: RuleDraft,
    /// Corrections that led to or repeated this rule.
    pub evidence_count: u32,
    pub created_at: String,
    pub updated_at: String,
}

/// One delta step against a text file. `old` lines must each occur exactly once; `new` lines are
/// inserted where the first `old` line was (edit/merge) or at the end of `section` (add).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Delta {
    pub section: Option<String>,
    pub old: Vec<String>,
    pub new: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EvidenceRef {
    pub session_id: Option<String>,
    pub quote: String,
    pub at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EvalRun {
    pub exit_code: i32,
    pub json_path: String,
    pub at: String,
}

/// Evaluation state of a structural proposal: validation before it is shown, eval runs before/after.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EvalInfo {
    pub status: EvalStatus,
    /// Command that produces the before/after numbers.
    pub command: String,
    /// `skills-ref validate` output, or why it did not run.
    pub validation: String,
    pub before: Option<EvalRun>,
    pub after: Option<EvalRun>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Proposal {
    pub id: String,
    pub tier: Tier,
    pub op: Op,
    pub structural: Option<StructuralKind>,
    pub state: ProposalState,
    pub candidate_id: Option<String>,
    /// Registry rules this proposal replaces or removes.
    pub rule_ids: Vec<String>,
    pub target_kind: TargetKind,
    /// File path, or `lessons:global` / `lessons:repo` for the lessons store.
    pub target_path: String,
    /// Directory the correction was made in (lessons.py resolves the repo from it).
    pub cwd: Option<String>,
    pub delta: Delta,
    pub rule: Option<RuleDraft>,
    /// The words that triggered it.
    pub quote: String,
    pub diff: String,
    pub rationale: Option<String>,
    pub evidence: Vec<EvidenceRef>,
    pub eval: Option<EvalInfo>,
    pub branch: Option<String>,
    pub commit: Option<String>,
    pub error: Option<String>,
    pub created_at: String,
    pub decided_at: Option<String>,
    /// The prose rule an enforcement proposal replaces: approving it removes that rule's line.
    #[serde(default)]
    pub prose_rule_id: Option<String>,
    /// A project-scoped rule whose repo is unknown: it waits, and `process` routes it again once its session
    /// or project has a repo.
    #[serde(default)]
    pub needs_repo: bool,
    /// The scope the registry rule must carry: `global`, or `repo:<12-hex root commit>` (lessons.py's repo key).
    #[serde(default)]
    pub rule_scope: Option<String>,
    /// A tightened check's rule file and fixtures as they were when it was proposed: approval needs them changed.
    #[serde(default)]
    pub baseline: Option<String>,
    /// Recorded when the proposal is applied.
    #[serde(default)]
    pub undo: Option<UndoInfo>,
}

/// What `LearnService::undo` needs to take an applied proposal back.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UndoInfo {
    /// The target file's text before the change; `None` when the file did not exist.
    pub before: Option<String>,
    /// Branch (or commit) the target's repo was on before a structural change switched to its own branch.
    pub base: Option<String>,
    /// Registry rule the change created.
    pub rule_id: Option<String>,
    /// The removal of the prose line that enforcing a rule applied; undoing the enforcement undoes it too.
    #[serde(default)]
    pub retired: Option<String>,
}

/// One row of the Learnings page: a proposal without paths in its text or file snapshots.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Change {
    pub id: String,
    /// What changed, in plain words.
    pub title: String,
    /// The words that triggered it ("" when it came from a pattern, not from one correction).
    pub quote: String,
    pub rationale: Option<String>,
    /// Unified diff without its file header.
    pub diff: String,
    /// File or skill name; the full path is `target_path`.
    pub target: String,
    pub target_path: String,
    pub tier: Tier,
    /// Why the last attempt to apply it failed.
    pub error: Option<String>,
    /// Applied on this branch of the target's repo (structural changes).
    pub branch: Option<String>,
    /// When it was applied, or proposed while it waits.
    pub at: String,
}

/// What the Learnings page shows.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Learnings {
    /// Proposals waiting to be applied or dismissed, oldest first.
    pub waiting: Vec<Change>,
    /// Applied changes, newest first.
    pub applied: Vec<Change>,
}
