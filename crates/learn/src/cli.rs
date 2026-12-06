//! This crate's top-level `cockpit` subcommands. Thin: parse, call a service, print.
use crate::capture::GhCli;
use crate::config::Paths;
use crate::distill::ClaudeDistiller;
use crate::evaluate::CliEvaluator;
use crate::service::{LearnService, NewCandidate};
use crate::types::{CandidateSource, CandidateState, ProposalState, RuleState};
use anyhow::{ensure, Result};
use clap::Subcommand;
use cockpit_core::Db;

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Learn from corrections: capture, distill, route, approve, prune.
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
        #[arg(long)]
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
    /// Distill queued corrections into proposals (calls the cheap model once per candidate).
    Process {
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Review pending proposals interactively: approve, reject or edit each.
    Review,
    /// List proposals (pending unless --all).
    Proposals {
        #[arg(long)]
        all: bool,
    },
    /// Show one proposal with its diff.
    Show { id: String },
    /// Approve and apply a proposal.
    Approve {
        id: String,
        /// Replace the proposed rule text.
        #[arg(long)]
        text: Option<String>,
    },
    /// Reject a proposal.
    Reject { id: String },
    /// Apply decisions made on Learning items in the app's inbox.
    ApplyAnswered,
    /// List the rules written so far.
    Rules,
    /// Propose merges/deletes for duplicate, conflicting, contradicted and over-budget rules.
    Prune,
    /// Structural tier: propose skill rewrites, rule→hook promotions and skill retirements.
    ReviewStructure,
    /// Run the eval suite for a structural proposal (before approval, and after).
    Eval { id: String },
    /// Print the settings.json hook entries and skill symlink /learn needs.
    Install {
        #[arg(long)]
        dry_run: bool,
    },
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
         3. Import the profile once it exists (first approved code/explanation rule creates {profile}):\n   add the line `@{profile}` to {claude_md}\n",
        settings = paths.claude_dir.join("settings.json").display(),
        hooks = serde_json::to_string_pretty(&hooks)?,
        link = link.display(),
        src = skill_src.display(),
        profile = paths.profile_file().display(),
        claude_md = paths.claude_dir.join("CLAUDE.md").display(),
    ))
}

pub fn run(db: &Db, cmd: Cmd) -> Result<()> {
    let Cmd::Learn { cmd } = cmd;
    let paths = Paths::from_env()?;
    let distiller = ClaudeDistiller { bin: paths.claude_bin.clone(), model: paths.model.clone() };
    let evaluator = CliEvaluator { claude_bin: paths.claude_bin.clone() };
    let svc = LearnService::new(db, paths);
    match cmd {
        LearnCmd::Add { note, evidence, skill, session } => {
            let c = svc.enqueue(NewCandidate {
                source: CandidateSource::Explicit, quote: &note, evidence: evidence.as_deref().unwrap_or_default(), session_id: session.as_deref(),
                cwd: cwd().as_deref(), skill: skill.as_deref(), source_ref: None,
            })?;
            println!("queued {} — run `cockpit learn process` to turn it into a proposal", &c.id[..8]);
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
            println!("{} proposed, {} rejected as one-off, {} already covered", report.proposed.len(), report.rejected, report.duplicate);
            for id in &report.proposed {
                println!("\n{}", svc.render(&svc.store().proposal(id)?));
            }
            if !report.proposed.is_empty() {
                println!("\nNothing is written yet: `cockpit learn review`, or `cockpit learn approve <id>`.");
            }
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
            println!("approved {}: wrote {}{commit}{branch}", &p.id[..8], p.target_path);
        }
        LearnCmd::Reject { id } => println!("rejected {}", &svc.reject(&id)?.id[..8]),
        LearnCmd::ApplyAnswered => {
            let (approved, rejected) = svc.apply_answered()?;
            println!("{approved} approved, {rejected} rejected");
        }
        LearnCmd::Rules => {
            for r in svc.store().rules(Some(RuleState::Active))? {
                println!("[{}] {} {} conf={:.2} seen={} → {}\n  {}", &r.id[..8], r.draft.kind, r.draft.scope, r.draft.confidence, r.evidence_count, r.target_path, r.draft.rule);
            }
        }
        LearnCmd::Prune => {
            let report = svc.prune()?;
            println!("{} prune proposal(s); {} registry entr(ies) dropped because the line was removed by hand", report.proposed.len(), report.stale);
            for id in &report.proposed {
                println!("\n{}", svc.render(&svc.store().proposal(id)?));
            }
        }
        LearnCmd::ReviewStructure => {
            let report = svc.review_structure(&distiller, &evaluator)?;
            for note in &report.notes {
                println!("note: {note}");
            }
            println!("{} structural proposal(s)", report.proposed.len());
            for id in &report.proposed {
                println!("\n{}", svc.render(&svc.store().proposal(id)?));
            }
        }
        LearnCmd::Eval { id } => println!("{}", svc.render(&svc.eval(&id, &evaluator)?)),
        LearnCmd::Install { dry_run } => {
            ensure!(dry_run, "only `install --dry-run` exists: it prints what to change and the lead applies it");
            print!("{}", install_text(&svc.paths)?);
        }
    }
    Ok(())
}
