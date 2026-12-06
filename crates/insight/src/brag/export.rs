//! Turns entries into markdown: the weekly digest body and the brag-document export.
//!
//! Sections follow Julia Evans' brag-document template (https://jvns.ca/blog/brag-documents/):
//! goals, projects, collaboration & mentorship, design & documentation, company building,
//! what you learned, outside of work. Wording rules: impact first, nothing the evidence does
//! not show, and every item links to its evidence (items without a link are left out and counted).
use super::types::*;
use chrono::{Datelike, Duration, NaiveDate};
use std::collections::BTreeMap;

/// First and last day of the week (Monday start), month or quarter containing `anchor`.
pub fn period_range(period: Period, anchor: NaiveDate) -> (NaiveDate, NaiveDate) {
    let month_end = |y: i32, m: u32| {
        let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
        NaiveDate::from_ymd_opt(ny, nm, 1).expect("valid month") - Duration::days(1)
    };
    match period {
        Period::Week => {
            let start = anchor - Duration::days(i64::from(anchor.weekday().num_days_from_monday()));
            (start, start + Duration::days(6))
        }
        Period::Month => (anchor.with_day(1).expect("day 1"), month_end(anchor.year(), anchor.month())),
        Period::Quarter => {
            let first = (anchor.month0() / 3) * 3 + 1;
            (NaiveDate::from_ymd_opt(anchor.year(), first, 1).expect("valid quarter"), month_end(anchor.year(), first + 2))
        }
    }
}

fn link_label(url: &str) -> String {
    if let Some(rest) = url.strip_prefix("https://github.com/") {
        let parts: Vec<&str> = rest.split('/').collect();
        match parts.as_slice() {
            [owner, repo, "pull" | "issues", n, ..] => return format!("{owner}/{repo}#{n}"),
            [owner, repo, "releases", "tag", tag, ..] => return format!("{owner}/{repo} {tag}"),
            _ => {}
        }
    }
    if url.starts_with("file://") {
        return "session transcript".into();
    }
    url.trim_start_matches("https://").trim_start_matches("http://").chars().take(50).collect()
}

fn links(e: &NewBragEntry) -> String {
    e.links.iter().map(|u| format!("[{}]({})", link_label(u), u.replace(' ', "%20"))).collect::<Vec<_>>().join(", ")
}

fn sentence(s: &str) -> String {
    let s = s.trim();
    if s.is_empty() || s.ends_with(['.', '!', '?']) {
        s.to_owned()
    } else {
        format!("{s}.")
    }
}

/// One line per entry. With a full impact statement the result leads; otherwise the title
/// and the plain fact (merged, closed) stand alone rather than a made-up impact.
pub fn bullet(e: &BragEntry, mark_unreviewed: bool) -> String {
    let n = &e.entry;
    let mut line = if !n.result.trim().is_empty() && !n.problem.trim().is_empty() {
        format!("- **{}** {} Problem: {}", sentence(&n.result), sentence(&n.action), sentence(&n.problem))
    } else {
        let facts: Vec<String> = [&n.result, &n.action, &n.problem].iter().map(|s| sentence(s)).filter(|s| !s.is_empty()).collect();
        format!("- **{}** {}", sentence(&n.title), facts.join(" "))
    };
    line = line.trim_end().to_owned();
    line.push_str(&format!(" Evidence: {}. ({})", links(n), n.date));
    if mark_unreviewed && n.status == BragStatus::Candidate {
        line.push_str(" _unreviewed_");
    }
    line
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Section {
    Projects,
    Collaboration,
    Design,
    Learned,
    Delegated,
}

fn section_of(e: &NewBragEntry) -> Section {
    let has = |t: BragTag| e.tags.contains(&t);
    if e.credited == Credited::Delegated {
        Section::Delegated
    } else if has(BragTag::Review) || has(BragTag::Mentoring) || e.source == BragSource::GithubReview {
        Section::Collaboration
    } else if has(BragTag::Docs) {
        Section::Design
    } else if has(BragTag::Learning) {
        Section::Learned
    } else {
        Section::Projects
    }
}

const NOTHING: &str = "_Nothing recorded. Add one with `cockpit brag add`._";
const YOURS: &str = "_Yours to write; nothing here is generated._";

/// The export document. `entries` are the period's entries, already filtered by status.
pub fn render_md(period: Period, from: NaiveDate, to: NaiveDate, entries: &[BragEntry], today: NaiveDate) -> String {
    let (linked, unlinked): (Vec<&BragEntry>, Vec<&BragEntry>) = entries.iter().partition(|e| !e.entry.links.is_empty());
    let approved = linked.iter().filter(|e| e.entry.status == BragStatus::Approved).count();
    let mut by_section: BTreeMap<Section, Vec<&BragEntry>> = BTreeMap::new();
    for e in &linked {
        by_section.entry(section_of(&e.entry)).or_default().push(e);
    }
    let mut out = format!("# Brag document: {period} of {from} to {to}\n\n");
    out.push_str(&format!(
        "_Generated {today} by `cockpit brag export`. {} items, {approved} approved. Every item links to its evidence; items marked \"unreviewed\" have not been approved yet._\n",
        linked.len()
    ));
    let plain = |out: &mut String, title: &str, section: Section| {
        out.push_str(&format!("\n## {title}\n\n"));
        match by_section.get(&section) {
            Some(items) => items.iter().for_each(|e| out.push_str(&format!("{}\n", bullet(e, true)))),
            None => out.push_str(&format!("{NOTHING}\n")),
        }
    };

    out.push_str(&format!("\n## Goals for this {period}\n\n{YOURS}\n"));
    out.push_str("\n## Projects\n");
    match by_section.get(&Section::Projects) {
        Some(items) => {
            let mut by_repo: BTreeMap<&str, Vec<&BragEntry>> = BTreeMap::new();
            for e in items {
                by_repo.entry(e.entry.repo.as_deref().unwrap_or("Other")).or_default().push(e);
            }
            for (repo, items) in by_repo {
                out.push_str(&format!("\n### {repo}\n\n"));
                items.iter().for_each(|e| out.push_str(&format!("{}\n", bullet(e, true))));
            }
        }
        None => out.push_str(&format!("\n{NOTHING}\n")),
    }
    plain(&mut out, "Collaboration & mentorship", Section::Collaboration);
    plain(&mut out, "Design & documentation", Section::Design);
    out.push_str(&format!("\n## Company building\n\n{YOURS}\n"));
    plain(&mut out, "What you learned", Section::Learned);
    out.push_str(&format!("\n## Outside of work\n\n{YOURS}\n"));
    if by_section.contains_key(&Section::Delegated) {
        out.push_str("\n## Delegated to agents\n\nAutonomous workflow runs you set up and reviewed. Credited separately from your own work.\n\n");
        by_section[&Section::Delegated].iter().for_each(|e| out.push_str(&format!("{}\n", bullet(e, true))));
    }
    out.push_str(&format!("\n## Goals for next {period}\n\n{YOURS}\n"));
    if !unlinked.is_empty() {
        let ids: Vec<&str> = unlinked.iter().map(|e| &e.id[..8.min(e.id.len())]).collect();
        out.push_str(&format!("\n---\n{} entries left out because they have no evidence link: {}.\n", unlinked.len(), ids.join(", ")));
    }
    out
}

/// The body of the weekly digest inbox item: every entry of the week with its short id.
pub fn digest_body(from: NaiveDate, to: NaiveDate, entries: &[BragEntry]) -> String {
    let mut out = format!("Week of {from} to {to}: {} entries. Approve, edit or hide each one.\n", entries.len());
    for (credited, heading) in [(Credited::Own, "Your work"), (Credited::Delegated, "Delegated to agents")] {
        let items: Vec<&BragEntry> = entries.iter().filter(|e| e.entry.credited == credited).collect();
        if items.is_empty() {
            continue;
        }
        out.push_str(&format!("\n## {heading}\n\n"));
        for e in items {
            let line = bullet(e, false);
            out.push_str(&format!("- `{}` [{}] {}\n", &e.id[..8.min(e.id.len())], e.entry.status, line.trim_start_matches("- ")));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    #[test]
    fn period_ranges() {
        // 2026-12-06 is a Sunday.
        assert_eq!(period_range(Period::Week, d("2026-12-06")), (d("2026-11-30"), d("2026-12-06")));
        assert_eq!(period_range(Period::Month, d("2026-12-06")), (d("2026-12-01"), d("2026-12-31")));
        assert_eq!(period_range(Period::Month, d("2028-02-10")), (d("2028-02-01"), d("2028-02-29")));
        assert_eq!(period_range(Period::Quarter, d("2026-12-06")), (d("2026-10-01"), d("2026-12-31")));
        assert_eq!(period_range(Period::Quarter, d("2026-05-06")), (d("2026-04-01"), d("2026-06-30")));
    }

    #[test]
    fn labels_links() {
        assert_eq!(link_label("https://github.com/o/r/pull/7"), "o/r#7");
        assert_eq!(link_label("https://github.com/o/r/releases/tag/v1"), "o/r v1");
        assert_eq!(link_label("file:///tmp/x.jsonl"), "session transcript");
    }
}
