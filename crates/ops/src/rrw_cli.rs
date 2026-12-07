//! `cockpit review|verify|wiki`: the same services the app calls, for the terminal and for the
//! MCP server (`wiki_search` runs `cockpit wiki search`).
use crate::config::Config;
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
