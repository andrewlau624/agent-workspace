//! `cockpit review|verify|wiki`: the same services the app calls, for the terminal and for the
//! MCP server (`wiki_search` runs `cockpit wiki search`).
use crate::config::Config;
use crate::recordings::{ClaudePlaywright, RecordingService, VerifyRequest, VerifySettings};
use crate::reviews::{Gh, ReviewFilter, ReviewRequest, ReviewService};
use crate::wiki::{WikiRequest, WikiService};
use crate::workflows::CliAgentRunner;
use anyhow::{Context, Result};
use clap::Subcommand;
use cockpit_core::Db;
use std::path::PathBuf;

fn here(dir: Option<PathBuf>) -> Result<String> {
    let dir = match dir {
        Some(dir) => dir,
        None => std::env::current_dir().context("current directory")?,
    };
    Ok(dir.to_string_lossy().into_owned())
}

fn print<T: serde::Serialize>(value: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

#[derive(Subcommand, Debug)]
pub enum ReviewCmd {
    /// Review a pull request (`--repo owner/name --pr 12`) or the branch checked out in --dir (default: here). Never posts.
    Run {
        #[arg(long)]
        repo: Option<String>,
        #[arg(long)]
        pr: Option<i64>,
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Review everything again, not only what changed since the last review.
        #[arg(long)]
        full: bool,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        validator: Option<String>,
        #[arg(long)]
        max_cost: Option<f64>,
    },
    /// Reviews, newest first.
    List,
    /// The findings of one review.
    Findings { review_id: String },
    /// Pull request details with its analysis (generated when missing).
    Pr { repo: String, number: i64 },
    /// Posts the given findings to their pull request as one review. The only command that writes to GitHub.
    Post { finding_ids: Vec<String> },
}

#[derive(Subcommand, Debug)]
pub enum VerifyCmd {
    /// Test the app in --dir (default: here) in a headless browser and keep a step recording.
    Run {
        #[arg(long)]
        dir: Option<PathBuf>,
        /// The project whose run command, URL and artifact folder to use.
        #[arg(long)]
        item: Option<String>,
        /// Shell command that starts the app.
        #[arg(long)]
        run: Option<String>,
        #[arg(long)]
        url: Option<String>,
        /// A step of the test plan; repeat for more. Without any, the plan comes from the diff.
        #[arg(long = "step")]
        steps: Vec<String>,
        #[arg(long)]
        focus: Option<String>,
        #[arg(long)]
        max_steps: Option<u32>,
        #[arg(long)]
        max_cost: Option<f64>,
        #[arg(long)]
        model: Option<String>,
    },
    /// Recordings, newest first.
    List {
        #[arg(long)]
        item: Option<String>,
    },
    Show { id: String },
    /// Set how a project is started for verify runs.
    Set {
        item: String,
        #[arg(long)]
        run: Option<String>,
        #[arg(long)]
        url: Option<String>,
    },
}

/// Which project a wiki command is about: `--item`, else the project of `--session`, else the
/// project whose folder, repo or worktree `--dir` (default: here) is in.
#[derive(clap::Args, Debug)]
pub struct WikiScope {
    #[arg(long)]
    item: Option<String>,
    #[arg(long)]
    session: Option<String>,
    #[arg(long)]
    dir: Option<PathBuf>,
}

#[derive(Subcommand, Debug)]
pub enum WikiCmd {
    /// Generate the project's wiki, or rewrite the pages whose sources changed.
    Generate {
        #[command(flatten)]
        scope: WikiScope,
        #[arg(long)]
        full: bool,
        #[arg(long)]
        max_pages: Option<u32>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        max_cost: Option<f64>,
    },
    Status {
        #[command(flatten)]
        scope: WikiScope,
    },
    Tree {
        #[command(flatten)]
        scope: WikiScope,
    },
    /// Print one page's Markdown.
    Page {
        slug: String,
        #[command(flatten)]
        scope: WikiScope,
    },
    /// Pages matching the words, with the matching passage. No model call.
    Search {
        query: String,
        #[command(flatten)]
        scope: WikiScope,
        #[arg(long, default_value_t = 5)]
        limit: usize,
    },
    /// Ask a question; the answer cites pages and files.
    Ask {
        question: String,
        #[command(flatten)]
        scope: WikiScope,
    },
    /// Remove the project's wiki (pages, files, canvas boxes).
    Delete {
        #[command(flatten)]
        scope: WikiScope,
    },
}

pub fn review(db: &Db, cmd: ReviewCmd) -> Result<()> {
    let runner = CliAgentRunner;
    let svc = ReviewService::new(db, &runner, Gh::default(), Config::load()?);
    match cmd {
        ReviewCmd::Run { repo, pr, dir, full, model, validator, max_cost } => {
            let folder = if repo.is_some() && pr.is_some() { None } else { Some(here(dir)?) };
            let review = svc.run(&ReviewRequest { repo, pr_number: pr, folder, full, model, validator, max_cost, ..Default::default() })?;
            print(&serde_json::json!({ "review": review, "findings": svc.findings(&review.id, false)? }))
        }
        ReviewCmd::List => print(&svc.list(&ReviewFilter::default())?),
        ReviewCmd::Findings { review_id } => print(&svc.findings(&review_id, false)?),
        ReviewCmd::Pr { repo, number } => print(&svc.pr_details(&repo, number, true)?),
        ReviewCmd::Post { finding_ids } => print(&svc.post(&finding_ids)?),
    }
}

pub fn verify(db: &Db, cmd: VerifyCmd) -> Result<()> {
    let (runner, launcher) = (CliAgentRunner, ClaudePlaywright);
    let svc = RecordingService::new(db, &runner, &launcher, Config::load()?);
    match cmd {
        VerifyCmd::Run { dir, item, run, url, steps, focus, max_steps, max_cost, model } => {
            let folder = if item.is_some() && dir.is_none() { None } else { Some(here(dir)?) };
            let request = VerifyRequest { work_item_id: item, folder, run_command: run, url, plan: steps, focus, max_steps, max_cost, model, ..Default::default() };
            let recording = svc.run(&request, &|p| eprintln!("{}{}", p.label, p.step.map(|s| format!("  [{} {}] {}", s.index, s.status, s.title)).unwrap_or_default()))?;
            print(&recording)
        }
        VerifyCmd::List { item } => print(&svc.list(item.as_deref(), None, None)?),
        VerifyCmd::Show { id } => print(&svc.get(&id)?),
        VerifyCmd::Set { item, run, url } => print(&svc.set_verify_settings(&VerifySettings { work_item_id: item, run_command: run, url })?),
    }
}

pub fn wiki(db: &Db, cmd: WikiCmd) -> Result<()> {
    let runner = CliAgentRunner;
    let svc = WikiService::new(db, &runner);
    let project = |scope: WikiScope| -> Result<String> {
        if let Some(item) = scope.item {
            return Ok(item);
        }
        let dir = PathBuf::from(here(scope.dir)?);
        svc.project_for(scope.session.as_deref(), Some(&dir))?.with_context(|| format!("{} does not belong to a project; pass --item", dir.display()))
    };
    match cmd {
        WikiCmd::Generate { scope, full, max_pages, model, max_cost } => print(&svc.generate(&WikiRequest { work_item_id: project(scope)?, full, max_pages, model, max_cost }, &|p| eprintln!("{}{}", p.label, p.slug.map(|s| format!("  {s}")).unwrap_or_default()))?),
        WikiCmd::Status { scope } => print(&svc.status(&project(scope)?)?),
        WikiCmd::Tree { scope } => print(&svc.tree(&project(scope)?)?),
        WikiCmd::Page { slug, scope } => {
            println!("{}", svc.page(&project(scope)?, &slug)?.markdown);
            Ok(())
        }
        WikiCmd::Search { query, scope, limit } => {
            let project = project(scope)?;
            let hits = svc.search(&project, &query, limit)?;
            if hits.is_empty() {
                println!("{}", if svc.status(&project)?.page_count == 0 { "This project has no wiki yet." } else { "No wiki page matches those words." });
            }
            for hit in hits {
                println!("## {} (page `{}`)\n{}\n", hit.title, hit.slug, hit.excerpt);
            }
            Ok(())
        }
        WikiCmd::Ask { question, scope } => print(&svc.ask(&project(scope)?, &question, None)?),
        WikiCmd::Delete { scope } => svc.delete(&project(scope)?),
    }
}
