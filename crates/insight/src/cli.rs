//! This crate's top-level `cockpit` subcommands. Thin: parse, call a service, print.
use crate::brag::types::{BragEntry, BragSource, BragStatus, BragTag, Credited, ExportFormat, NewBragEntry, Period, ProcessOptions};
use crate::brag::BragService;
use crate::gh::GhCli;
use crate::model::ClaudeCli;
use crate::telemetry::service::{LexicalClassifier, MissClassifier, ModelClassifier};
use crate::telemetry::types::Rating;
use crate::telemetry::TelemetryService;
use anyhow::Result;
use chrono::{Duration, NaiveDate, Utc};
use clap::Subcommand;
use cockpit_core::Db;
use std::path::PathBuf;

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Skill telemetry: which skills run and whether they help.
    Skills {
        #[command(subcommand)]
        cmd: SkillsCmd,
    },
    /// Brag sheet: what you did, collected for you.
    Brag {
        #[command(subcommand)]
        cmd: BragCmd,
    },
}

#[derive(Subcommand, Debug)]
pub enum SkillsCmd {
    /// Backfill invocations, quality signals and tokens from Claude Code transcripts. Safe to re-run.
    Ingest {
        /// Only transcripts modified in the last DAYS days.
        #[arg(long, value_name = "DAYS")]
        since: Option<u32>,
        /// Transcripts directory (default: ~/.claude/projects).
        #[arg(long)]
        path: Option<PathBuf>,
    },
    /// List installed skills (user, project, synced, plugin) with their descriptions.
    Inventory {
        #[arg(long)]
        json: bool,
    },
    /// Per skill: uses/week, last used, correction and failure rates, trend since its last change; unused skills.
    Report {
        #[arg(long)]
        json: bool,
    },
    /// Recent invocations with their ids (for `rate`).
    Invocations {
        #[arg(long)]
        skill: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
    /// Join sessions to the outcome of their PR (merged, CI, reverted) through `gh`.
    Outcomes,
    /// Discovery misses: sessions whose prompts match a skill's description while the skill never ran.
    Misses {
        #[arg(long, value_name = "DAYS", default_value_t = 30)]
        since: u32,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Confirm each lexical match with the cheap model (one `claude -p` call per match).
        #[arg(long)]
        model: bool,
        #[arg(long)]
        json: bool,
    },
    /// Thumbs up or down on one invocation.
    Rate {
        /// Invocation id or unique prefix.
        invocation: String,
        rating: Rating,
    },
}

#[derive(Subcommand, Debug)]
pub enum BragCmd {
    /// Collect PRs, reviews, closed issues and releases from GitHub through `gh`. Safe to re-run.
    Collect {
        #[arg(long, value_name = "DAYS", default_value_t = 14)]
        since: u32,
    },
    /// Summarize queued sessions with the cheap model into candidate entries.
    Process {
        #[arg(long, default_value_t = 5)]
        limit: u32,
        /// Only this session.
        #[arg(long)]
        session: Option<String>,
        /// Queue this transcript file first and summarize it.
        #[arg(long, conflicts_with = "session")]
        transcript: Option<PathBuf>,
        /// Skip sessions that stopped less than this many minutes ago.
        #[arg(long, default_value_t = 10)]
        idle_minutes: i64,
        #[arg(long, default_value = "haiku")]
        model: String,
    },
    /// Add an entry by hand.
    Add {
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "")]
        problem: String,
        #[arg(long, default_value = "")]
        action: String,
        #[arg(long, default_value = "")]
        result: String,
        /// Evidence URL (repeatable).
        #[arg(long = "link")]
        links: Vec<String>,
        /// feature | reliability | perf | mentoring | review | infra | docs | learning (repeatable).
        #[arg(long = "tag")]
        tags: Vec<BragTag>,
        #[arg(long)]
        repo: Option<String>,
        /// YYYY-MM-DD (default: today).
        #[arg(long)]
        date: Option<NaiveDate>,
    },
    /// List entries.
    List {
        #[arg(long)]
        status: Option<BragStatus>,
        #[arg(long, value_name = "DAYS")]
        since: Option<u32>,
        #[arg(long)]
        json: bool,
    },
    /// Approve entries (ids or unique prefixes).
    Approve {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// Hide entries from digests and exports.
    Hide {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// Put this week's entries in the inbox as one digest to edit and approve.
    Digest {
        /// The current week, Monday to Sunday (the only period for digests).
        #[arg(long)]
        week: bool,
        /// Apply answered digests to the entries instead of creating one.
        #[arg(long)]
        apply: bool,
    },
    /// Export a brag document (approved entries; Julia Evans' sections).
    Export {
        #[arg(long, default_value = "week")]
        period: Period,
        #[arg(long, default_value = "md")]
        format: ExportFormat,
        /// Any day inside the period (default: today).
        #[arg(long)]
        date: Option<NaiveDate>,
        /// Include entries not approved yet, marked as unreviewed.
        #[arg(long)]
        include_candidates: bool,
        /// Write to this file instead of stdout.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Check what the brag sheet depends on (transcript retention, gh, claude, the queue).
    Doctor,
}

fn short(id: &str) -> &str {
    &id[..8.min(id.len())]
}

fn pct(rate: Option<f64>) -> String {
    rate.map_or("-".into(), |r| format!("{:.0}%", r * 100.0))
}

fn millions(n: u64) -> String {
    format!("{:.1}M", n as f64 / 1e6)
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

pub fn run(db: &Db, cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::Skills { cmd } => skills(db, cmd),
        Cmd::Brag { cmd } => brag(db, cmd),
    }
}

fn skills(db: &Db, cmd: SkillsCmd) -> Result<()> {
    let claude_home = crate::claude_home();
    let svc = TelemetryService::new(db, claude_home.clone());
    // Project skills are the ones that apply where the command is run.
    let here: Vec<PathBuf> = std::env::current_dir().into_iter().collect();
    match cmd {
        SkillsCmd::Ingest { since, path } => {
            let s = svc.ingest(&path.unwrap_or_else(|| claude_home.join("projects")), since)?;
            println!(
                "{} transcript files ({} parsed, {} unchanged, {} failed), {} sessions; {} new invocations, {} new signals; {} unreadable lines; {} skills installed",
                s.files_found, s.files_parsed, s.files_unchanged, s.files_failed, s.sessions, s.invocations_new, s.signals_new, s.bad_lines, s.skills_installed
            );
        }
        SkillsCmd::Inventory { json } => {
            let skills = svc.refresh_inventory(&here)?;
            if json {
                return print_json(&skills);
            }
            for s in &skills {
                println!("{:<8} {:<34} {:<15} {}", s.source.to_string(), s.name, s.version.as_deref().unwrap_or("-"), crate::model::clip(&s.description, 90));
            }
            println!("{} skills", skills.len());
        }
        SkillsCmd::Report { json } => {
            let r = svc.report()?;
            if json {
                return print_json(&r);
            }
            println!("{:<34} {:>5} {:>8} {:<10} {:>9} {:>9} {:>5}  TREND SINCE LAST CHANGE", "SKILL", "USES", "USES/WK", "LAST USED", "CORRECTED", "FAIL/INT", "+/-");
            for s in &r.skills {
                let trend = s.trend.as_ref().map_or("-".to_owned(), |t| {
                    format!("{} on {}: {:.1} -> {:.1}/wk, corrected {} -> {}", t.version, &t.changed_at[..10], t.uses_per_week_before, t.uses_per_week_after, pct(t.correction_rate_before), pct(t.correction_rate_after))
                });
                let last = s.last_used.as_deref().map_or("-", |t| &t[..10.min(t.len())]);
                println!("{:<34} {:>5} {:>8.1} {:<10} {:>9} {:>9} {:>5}  {}", s.skill, s.uses, s.uses_per_week, last, pct(s.correction_rate), pct(s.failure_rate), format!("{}/{}", s.thumbs_up, s.thumbs_down), trend);
            }
            if r.skills.is_empty() {
                println!("(no invocations recorded yet)");
            }
            println!("\nUnused for 30 days ({} of {} installed): {}", r.unused_30_days.len(), r.installed, if r.unused_30_days.is_empty() { "none".to_owned() } else { r.unused_30_days.join(", ") });
            let t = &r.tokens;
            println!("Tokens in {} ingested sessions: {} input, {} output, {} cache read, {} cache write ({} of the total in subagents).", t.sessions, millions(t.input), millions(t.output), millions(t.cache_read), millions(t.cache_write), millions(t.subagent));
            r.notes.iter().for_each(|n| println!("{n}"));
        }
        SkillsCmd::Invocations { skill, limit, json } => {
            let rows = svc.invocations(skill.as_deref(), limit)?;
            if json {
                return print_json(&rows);
            }
            for i in &rows {
                let signals: Vec<String> = i.signals.iter().map(ToString::to_string).collect();
                println!("{}  {}  {:<30} {:<6} {:<10} session {}  {}", short(&i.id), i.started_at, i.skill, i.trigger.to_string(), i.source.to_string(), short(&i.session_id), signals.join(","));
            }
        }
        SkillsCmd::Outcomes => {
            let s = svc.outcomes(&GhCli)?;
            println!("{} sessions with a PR, {} PRs checked, {} new signals", s.sessions_with_pr, s.prs_checked, s.signals_new);
            s.errors.iter().for_each(|e| eprintln!("error: {e}"));
        }
        SkillsCmd::Misses { since, limit, model, json } => {
            let installed = svc.refresh_inventory(&here)?;
            let lexical = LexicalClassifier::new(&installed);
            let cli = ClaudeCli::default();
            let confirmed = ModelClassifier { model: &cli, prefilter: LexicalClassifier::new(&installed) };
            let classifier: &dyn MissClassifier = if model { &confirmed } else { &lexical };
            let misses = svc.misses(classifier, &installed, since, limit)?;
            if json {
                return print_json(&misses);
            }
            for m in &misses {
                println!("{:<30} session {}  {:.2}  {}", m.skill, short(&m.session_id), m.score, m.matched.join(", "));
            }
            println!("{} possible misses in the last {since} days ({}). A skill that is missed often needs a better description.", misses.len(), if model { "confirmed by the model" } else { "lexical match; add --model to confirm" });
        }
        SkillsCmd::Rate { invocation, rating } => {
            let id = svc.rate(&invocation, rating)?;
            println!("rated {} {rating}", short(&id));
        }
    }
    Ok(())
}

fn print_entry(e: &BragEntry) {
    let n = &e.entry;
    let tags: Vec<String> = n.tags.iter().map(ToString::to_string).collect();
    println!("{}  {}  {:<9} {:<9} {:.2}  {}", short(&e.id), n.date, n.status.to_string(), n.credited.to_string(), n.confidence, n.title);
    let statement: Vec<&str> = [n.problem.as_str(), n.action.as_str(), n.result.as_str()].into_iter().filter(|s| !s.is_empty()).collect();
    let mut detail = statement.join(" -> ");
    if !tags.is_empty() {
        detail.push_str(&format!("  [{}]", tags.join(", ")));
    }
    println!("          {}{}", n.repo.as_deref().map(|r| format!("{r}: ")).unwrap_or_default(), detail);
    n.links.iter().for_each(|l| println!("          {l}"));
}

fn brag(db: &Db, cmd: BragCmd) -> Result<()> {
    let svc = BragService::new(db);
    let today = Utc::now().date_naive();
    match cmd {
        BragCmd::Collect { since } => {
            let s = svc.collect(&GhCli, since)?;
            println!("since {}: {} PRs, {} reviews, {} closed issues, {} releases -> {} new entries, {} refreshed", s.since, s.prs, s.reviews, s.issues, s.releases, s.new_entries, s.refreshed_entries);
            s.errors.iter().for_each(|e| eprintln!("error: {e}"));
        }
        BragCmd::Process { limit, session, transcript, idle_minutes, model } => {
            let session = match transcript {
                Some(path) => Some(svc.enqueue_transcript(&path)?),
                None => session,
            };
            let s = svc.process(&ClaudeCli { model, ..Default::default() }, &ProcessOptions { limit, session, idle_minutes })?;
            println!("{} entries written, {} sessions with nothing to record, {} failed", s.entries.len(), s.skipped.len(), s.failed.len());
            for e in svc.list(None, None, None)?.iter().filter(|e| s.entries.contains(&e.id)) {
                print_entry(e);
            }
            s.failed.iter().for_each(|(session, error)| eprintln!("error: session {session}: {error}"));
        }
        BragCmd::Add { title, problem, action, result, links, tags, repo, date } => {
            let entry = svc.add(NewBragEntry {
                source_ref: String::new(),
                source: BragSource::Manual,
                date: date.unwrap_or(today).to_string(),
                title,
                problem,
                action,
                result,
                links,
                tags,
                repo,
                confidence: 1.0,
                credited: Credited::Own,
                status: BragStatus::Approved,
                session_id: None,
            })?;
            print_entry(&entry);
        }
        BragCmd::List { status, since, json } => {
            let from = since.map(|d| (today - Duration::days(i64::from(d))).to_string());
            let entries = svc.list(status, from.as_deref(), None)?;
            if json {
                return print_json(&entries);
            }
            entries.iter().for_each(print_entry);
            println!("{} entries", entries.len());
        }
        BragCmd::Approve { ids } => svc.set_status(&ids, BragStatus::Approved)?.iter().for_each(|e| println!("approved {}  {}", short(&e.id), e.entry.title)),
        BragCmd::Hide { ids } => svc.set_status(&ids, BragStatus::Hidden)?.iter().for_each(|e| println!("hid {}  {}", short(&e.id), e.entry.title)),
        BragCmd::Digest { week, apply } => {
            if apply {
                println!("{} changes applied from answered digests", svc.apply_digests()?);
                return Ok(());
            }
            anyhow::ensure!(week, "say which digest: `cockpit brag digest --week`");
            match svc.digest_week(today)? {
                Some(id) => println!("weekly digest is in the inbox as {id}"),
                None => println!("no entries this week: nothing to digest"),
            }
        }
        BragCmd::Export { period, format, date, include_candidates, out } => {
            let doc = svc.export(period, format, date.unwrap_or(today), include_candidates, today)?;
            match out {
                Some(path) => {
                    std::fs::write(&path, doc)?;
                    println!("wrote {}", path.display());
                }
                None => print!("{doc}"),
            }
        }
        BragCmd::Doctor => {
            let r = svc.doctor(&crate::claude_home())?;
            println!("cleanupPeriodDays: {}{} ({})", r.cleanup_period_days, if r.cleanup_is_default { " (default, not set)" } else { "" }, r.settings_path);
            println!("queue: {} pending ({} without a transcript), {} failed; oldest pending {} days", r.pending_jobs, r.pending_missing_transcript, r.failed_jobs, r.oldest_pending_days.map_or("-".to_owned(), |d| d.to_string()));
            println!("gh: {}   claude: {}", if r.gh_ok { "ok" } else { "MISSING" }, if r.claude_ok { "ok" } else { "MISSING" });
            r.warnings.iter().for_each(|w| println!("- {w}"));
        }
    }
    Ok(())
}
