//! This crate's top-level `cockpit` subcommands. Thin: parse, call a service, print.
use crate::capture::GhCli;
use crate::config::Paths;
use crate::distill::ClaudeDistiller;
use crate::evaluate::CliEvaluator;
use crate::service::{LearnService, NewCandidate};
use crate::types::{CandidateSource, CandidateState, ProposalState, RuleState};
use anyhow::{ensure, Result};
use clap::Subcommand;
use cockpit_core::automation::Automations;
use cockpit_core::project::ProjectContext;
use cockpit_core::Db;

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Learn from corrections: capture, distill, route, apply, undo, prune.
    Learn {
        #[command(subcommand)]
        cmd: LearnCmd,
    },
}

#[derive(Subcommand, Debug)]
pub enum LearnCmd {
    /// Queue a correction or note explicitly.
    Add {
        note: String,
        /// What was being corrected (the agent's words or code).
        #[arg(long)]
        evidence: Option<String>,
        /// Skill that was in use when the correction was made.
        #[arg(long)]
        skill: Option<String>,
        /// The session the correction is about; defaults to the Claude Code session running the command
        /// (`CLAUDE_CODE_SESSION_ID`), so a note from an automation's session can improve that automation.
        #[arg(long, env = "CLAUDE_CODE_SESSION_ID")]
        session: Option<String>,
    },
    /// Show the correction queue.
    Queue {
        /// Include processed candidates.
        #[arg(long)]
        all: bool,
    },
    /// Queue reviewer comments from your pull requests in a repo (via `gh`).
    PullReviews {
        /// owner/name
        #[arg(long)]
        repo: String,
        /// Include unresolved threads (default: resolved only).
        #[arg(long)]
        all: bool,
    },
    /// Distill queued corrections (one cheap model call each) and apply what the `auto_apply`
    /// policy covers: one-rule changes by default. Bigger changes wait for `review` or `approve`.
    Process {
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Review the proposals that wait, interactively: approve, reject or edit each.
    Review,
    /// List the proposals that wait (every proposal with --all).
    Proposals {
        #[arg(long)]
        all: bool,
    },
    /// Show one proposal with its diff.
    Show { id: String },
    /// Apply a proposal that waits.
    Approve {
        id: String,
        /// Replace the proposed rule text.
        #[arg(long)]
        text: Option<String>,
    },
    /// Reject a proposal that waits.
    Reject { id: String },
    /// List applied changes, newest first, with the words that triggered each.
    Applied,
    /// Take an applied change back: git revert in the profile repo, `rm` in the lessons store,
    /// the previous text for other files, the branch for a structural change.
    Undo { id: String },
    /// List the rules written so far.
    Rules,
    /// Merge or delete duplicate, conflicting, contradicted and over-budget rules (applied or left
    /// waiting by the same `auto_apply` policy as `process`).
    Prune,
    /// Structural tier: propose skill rewrites and skill retirements.
    ReviewStructure,
    /// Run the eval suite for a structural proposal (before it is applied, and after); for an enforcement
    /// proposal, the rule registry's `prove` (it must pass before the proposal can be approved).
    Eval { id: String },
    /// Print the settings.json hook entries and skill symlink /learn needs.
    Install {
        #[arg(long)]
        dry_run: bool,
    },
}

/// Each proposal a command made: applied (with its commit) or waiting.
fn outcome(svc: &LearnService, ids: &[String]) -> Result<()> {
    let (mut applied, mut waiting) = (false, false);
    for id in ids {
        let p = svc.store().proposal(id)?;
        let done = p.state == ProposalState::Approved;
        println!("\n{} {}", if done { "applied" } else { "waiting" }, svc.render(&p));
        applied |= done;
        waiting |= !done;
    }
    if waiting {
        println!("\nWaiting proposals are not written: `cockpit learn review`, or `cockpit learn approve <id>`.");
    }
    if applied {
        println!("\nTake an applied change back with `cockpit learn undo <id>`.");
    }
    Ok(())
}

fn cwd() -> Option<String> {
    std::env::current_dir().ok().map(|p| p.display().to_string())
}

fn install_text(paths: &Paths) -> Result<String> {
    let bin = std::env::current_exe()?.display().to_string();
    let hook = serde_json::json!({"type": "command", "command": format!("{bin} hook"), "timeout": 5});
    let hooks = serde_json::json!({"hooks": {
        "UserPromptSubmit": [{"hooks": [hook]}],
        "PreToolUse": [{"matcher": "Skill", "hooks": [hook]}],
    }});
    let skill_src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills/learn");
    let skill_src = skill_src.canonicalize().unwrap_or(skill_src);
    let link = paths.claude_dir.join("skills/learn");
    let current = match std::fs::read_link(&link) {
        Ok(target) => format!("a symlink to {} (this replaces it)", target.display()),
        Err(_) if link.exists() => "a real directory: move it away first".to_owned(),
        Err(_) => "missing".to_owned(),
    };
    Ok(format!(
        "DRY RUN: nothing was changed. Apply these by hand.\n\n\
         1. Merge into {settings} (append to the existing arrays; keep the entries already there):\n{hooks}\n\
         \x20  UserPromptSubmit queues corrections; PreToolUse on Skill lets /learn tell which skill was being corrected.\n\n\
         2. Skill symlink ({link} is now {current}):\n   ln -sfn {src} {link}\n\n\
         3. Import the profile once it exists (the first code/explanation rule creates {profile}):\n   add the line `@{profile}` to {claude_md}\n",
        settings = paths.claude_dir.join("settings.json").display(),
        hooks = serde_json::to_string_pretty(&hooks)?,
        link = link.display(),
        src = skill_src.display(),
        profile = paths.profile_file().display(),
        claude_md = paths.claude_dir.join("CLAUDE.md").display(),
    ))
}

/// `automations` is ops' `WorkflowHost`: which automation started a session, and the check a changed workflow file must pass.
/// `projects` is ops' `ProjectHost`: the repo of the project a session is linked to.
pub fn run(db: &Db, cmd: Cmd, automations: &dyn Automations, projects: &dyn ProjectContext) -> Result<()> {
    let Cmd::Learn { cmd } = cmd;
    let paths = Paths::from_env()?;
    let distiller = ClaudeDistiller { bin: paths.claude_bin.clone(), model: paths.model.clone() };
    let evaluator = CliEvaluator { claude_bin: paths.claude_bin.clone() };
    let svc = LearnService::new(db, paths).with_automations(automations).with_projects(projects).with_evaluator(&evaluator);
    match cmd {
        LearnCmd::Add { note, evidence, skill, session } => {
            let c = svc.enqueue(NewCandidate {
                source: CandidateSource::Explicit, quote: &note, evidence: evidence.as_deref().unwrap_or_default(), session_id: session.as_deref(),
                cwd: cwd().as_deref(), skill: skill.as_deref(), source_ref: None,
            })?;
            println!("queued {} — run `cockpit learn process` to turn it into a rule", &c.id[..8]);
        }
        LearnCmd::Queue { all } => {
            let list = svc.store().candidates((!all).then_some(CandidateState::Queued))?;
            for c in &list {
                let skill = c.skill.as_deref().map(|s| format!(" skill={s}")).unwrap_or_default();
                let note = c.note.as_deref().map(|n| format!(" ({n})")).unwrap_or_default();
                println!("[{}] {} {} {}{skill}{note}\n  quote: {}\n  evidence: {}", &c.id[..8], c.created_at, c.source, c.state, c.quote, c.evidence);
            }
            println!("{} candidate(s)", list.len());
        }
        LearnCmd::PullReviews { repo, all } => println!("queued {} new review comment(s) from {repo}", svc.pull_reviews(&GhCli, &repo, all, cwd().as_deref())?),
        LearnCmd::Process { limit } => {
            let report = svc.process(&distiller, limit)?;
            println!("{} proposed, {} rejected as one-off, {} already covered, {} repeats escalated, {} errored (see the errors log)", report.proposed.len(), report.rejected, report.duplicate, report.escalated, report.errored);
            outcome(&svc, &report.proposed)?;
        }
        LearnCmd::Review => svc.review(&mut std::io::stdin().lock(), &mut std::io::stdout())?,
        LearnCmd::Proposals { all } => {
            let list = svc.store().proposals((!all).then_some(ProposalState::Pending))?;
            for p in &list {
                let what = p.structural.map(|s| s.to_string()).unwrap_or_else(|| p.op.to_string());
                let text = p.rule.as_ref().map(|r| r.rule.clone()).or_else(|| p.rationale.clone()).unwrap_or_default();
                println!("[{}] {} {} {what} → {}: {text}", &p.id[..8], p.state, p.tier, p.target_path);
            }
            println!("{} proposal(s)", list.len());
        }
        LearnCmd::Show { id } => println!("{}", svc.render(&svc.store().proposal(&id)?)),
        LearnCmd::Approve { id, text } => {
            let p = svc.approve(&id, text.as_deref())?;
            let commit = p.commit.as_deref().map(|c| format!(", commit {c}")).unwrap_or_default();
            let branch = p.branch.as_deref().map(|b| format!(" on branch {b} (merge it to keep, delete it to revert)")).unwrap_or_default();
            println!("applied {}: wrote {}{commit}{branch}", &p.id[..8], p.target_path);
        }
        LearnCmd::Reject { id } => println!("rejected {}", &svc.reject(&id)?.id[..8]),
        LearnCmd::Applied => {
            let applied = svc.learnings()?.applied;
            for c in &applied {
                let from = if c.quote.is_empty() { c.rationale.clone().unwrap_or_default() } else { format!("\"{}\"", c.quote) };
                println!("[{}] {} {} → {}\n  {from}", &c.id[..8], c.at, c.title, c.target_path);
            }
            println!("{} applied change(s)", applied.len());
        }
        LearnCmd::Undo { id } => {
            let p = svc.undo(&id)?;
            let commit = p.commit.as_deref().map(|c| format!(", commit {c}")).unwrap_or_default();
            println!("undone {}: restored {}{commit}", &p.id[..8], p.target_path);
            if p.target_kind.is_rule_file() && p.branch.is_none() {
                println!("cockpit does not delete registry rules: remove {} and rules/fixtures/{} yourself, or the rule keeps blocking", p.target_path, std::path::Path::new(&p.target_path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
            }
        }
        LearnCmd::Rules => {
            for r in svc.store().rules(Some(RuleState::Active))? {
                println!("[{}] {} {} conf={:.2} seen={} → {}\n  {}", &r.id[..8], r.draft.kind, r.draft.scope, r.draft.confidence, r.evidence_count, r.target_path, r.draft.rule);
            }
        }
        LearnCmd::Prune => {
            let report = svc.prune()?;
            println!("{} prune proposal(s); {} registry entr(ies) dropped because the line was removed by hand", report.proposed.len(), report.stale);
            outcome(&svc, &report.proposed)?;
        }
        LearnCmd::ReviewStructure => {
            let report = svc.review_structure(&distiller, &evaluator)?;
            for note in &report.notes {
                println!("note: {note}");
            }
            println!("{} structural proposal(s)", report.proposed.len());
            outcome(&svc, &report.proposed)?;
        }
        LearnCmd::Eval { id } => println!("{}", svc.render(&svc.eval(&id, &evaluator)?)),
        LearnCmd::Install { dry_run } => {
            ensure!(dry_run, "only `install --dry-run` exists: it prints what to change and the lead applies it");
            print!("{}", install_text(&svc.paths)?);
        }
    }
    Ok(())
}
