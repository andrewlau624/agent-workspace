//! One search over everything the user made or was told: projects, sessions, notes and artifacts
//! (titles and bodies), canvas notes, and the folders and links attached to projects.
//!
//! No index: the rows are read and matched here, and artifact bodies are read from their files, so
//! a body an agent just rewrote is found at once. A personal database holds a few thousand short
//! rows and a few hundred small files; that is milliseconds, and nothing can go stale.
use crate::nav::NavTarget;
use crate::{text_enum, Db};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

text_enum!(SearchKind { Project, Session, Artifact, Note, Resource });

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SearchHit {
    pub kind: SearchKind,
    /// The id of the project, session, artifact, canvas node or resource.
    pub id: String,
    pub title: String,
    /// The text around the match, when it was not in the title.
    pub snippet: Option<String>,
    /// Which field matched: `title`, `description`, `body`, `first_prompt`, `folder`, ...
    pub field: String,
    /// In the archive (itself, or through its project): shown, but flagged.
    pub archived: bool,
    pub updated_at: Option<String>,
    pub target: NavTarget,
}

pub const DEFAULT_LIMIT: usize = 50;
/// Bodies larger than this are not read (an artifact is a page or two of markdown).
const MAX_BODY_BYTES: u64 = 2 * 1024 * 1024;
const SNIPPET_CHARS: usize = 140;

/// The words of a query, lowercased. Every word has to appear somewhere in a row for it to match.
fn terms(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

/// About `SNIPPET_CHARS` characters of `text` around the first occurrence of `term`, on one line.
fn snippet(text: &str, term: &str) -> String {
    let lower = text.to_lowercase();
    let at = lower.find(term).unwrap_or(0);
    // Lowercasing can change byte lengths; fall back to the start when the offset is not a boundary here.
    let at = if text.is_char_boundary(at) { at } else { 0 };
    let before: String = text[..at].chars().rev().take(SNIPPET_CHARS / 3).collect::<Vec<_>>().into_iter().rev().collect();
    let after: String = text[at..].chars().take(SNIPPET_CHARS - before.chars().count()).collect();
    let mut out = format!("{before}{after}").split_whitespace().collect::<Vec<_>>().join(" ");
    if at > before.len() {
        out.insert(0, '…');
    }
    if text.len() > at + after.len() {
        out.push('…');
    }
    out
}

/// One row offered to the matcher: its title and its other searchable fields, by name.
struct Candidate<'a> {
    title: &'a str,
    fields: Vec<(&'static str, &'a str)>,
}

/// `(rank, field, snippet)` when every term occurs in the row. Rank 0: the title alone matches.
fn matches(c: &Candidate, terms: &[String]) -> Option<(u8, String, Option<String>)> {
    let title = c.title.to_lowercase();
    if terms.iter().all(|t| title.contains(t)) {
        return Some((0, "title".to_owned(), None));
    }
    let lowered: Vec<(&str, String)> = c.fields.iter().map(|(name, text)| (*name, text.to_lowercase())).collect();
    if !terms.iter().all(|t| title.contains(t) || lowered.iter().any(|(_, text)| text.contains(t))) {
        return None;
    }
    // Show the field that holds the first word the title does not.
    let term = terms.iter().find(|t| !title.contains(*t)).expect("the title alone did not match");
    let (index, (name, _)) = lowered.iter().enumerate().find(|(_, (_, text))| text.contains(term)).expect("some field holds it");
    Some((1, (*name).to_owned(), Some(snippet(c.fields[index].1, term))))
}

pub struct SearchService<'a> {
    db: &'a Db,
}

impl<'a> SearchService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Hits for `query`, best first: title matches, then live before archived, then projects before sessions before notes, then newest.
    /// An empty query finds nothing.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        let terms = terms(query);
        if terms.is_empty() {
            return Ok(vec![]);
        }
        let mut hits: Vec<(u8, SearchHit)> = vec![];
        let mut add = |kind: SearchKind, id: String, title: String, c: Candidate, archived: bool, updated_at: Option<String>, target: NavTarget| {
            if let Some((rank, field, snippet)) = matches(&c, &terms) {
                hits.push((rank, SearchHit { kind, id, title, snippet, field, archived, updated_at, target }));
            }
        };
        let conn = self.db.conn()?;
        let opt = |v: &Option<String>| v.clone().unwrap_or_default();

        // Projects. A linked issue or pull request is found under the project that holds it.
        {
            let mut stmt = conn.prepare(
                "SELECT w.*, (SELECT r.work_item_id FROM project_resources r WHERE r.kind = 'github' AND r.ref_id = w.id LIMIT 1) AS parent_id,
                        (SELECT p.archived_at FROM work_items p JOIN project_resources r ON r.work_item_id = p.id WHERE r.kind = 'github' AND r.ref_id = w.id LIMIT 1) AS parent_archived
                 FROM work_items w",
            )?;
            // `body` (the ticket text) is added by the ops crate; search it when it is there.
            let body_col = stmt.column_index("body").ok();
            let rows = stmt.query_map([], |r| {
                let body: Option<String> = match body_col {
                    Some(i) => r.get(i)?,
                    None => None,
                };
                Ok((r.get::<_, String>("id")?, r.get::<_, String>("title")?, r.get::<_, String>("description")?, r.get::<_, Option<String>>("repo")?, r.get::<_, Option<String>>("url")?,
                    r.get::<_, Option<i64>>("number")?, r.get::<_, Option<String>>("archived_at")?, r.get::<_, String>("updated_at")?, body, r.get::<_, Option<String>>("parent_id")?, r.get::<_, Option<String>>("parent_archived")?))
            })?;
            for row in rows {
                let (id, title, description, repo, url, number, archived_at, updated_at, body, parent, parent_archived) = row?;
                let reference = match (&repo, number) {
                    (Some(repo), Some(n)) => format!("{repo}#{n} #{n}"),
                    (Some(repo), None) => repo.clone(),
                    _ => String::new(),
                };
                let (url, body) = (opt(&url), opt(&body));
                let c = Candidate { title: &title, fields: vec![("description", &description), ("repo", &reference), ("url", &url), ("body", &body)] };
                let target = NavTarget::Project { work_item_id: parent.unwrap_or_else(|| id.clone()) };
                add(SearchKind::Project, id, title.clone(), c, archived_at.is_some() || parent_archived.is_some(), Some(updated_at), target);
            }
        }

        // Sessions, the ones inside projects included.
        {
            let mut stmt = conn.prepare(
                "SELECT s.id, s.title, s.harness_title, s.first_prompt, s.cwd, s.repo, s.branch, s.work_item_id, s.updated_at,
                        s.archived_at IS NOT NULL OR COALESCE((SELECT w.archived_at IS NOT NULL FROM work_items w WHERE w.id = s.work_item_id), 0)
                 FROM sessions s",
            )?;
            type Row = (String, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, String, bool);
            let rows = stmt.query_map([], |r| -> rusqlite::Result<Row> { Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?)) })?;
            for row in rows {
                let (id, title, harness_title, first_prompt, cwd, repo, branch, work_item_id, updated_at, archived) = row?;
                // The same name the lists show: the user's, else the harness's, else the first prompt.
                let name = title.clone().or_else(|| harness_title.clone()).or_else(|| first_prompt.clone()).unwrap_or_else(|| "New session".to_owned());
                let (harness_title, first_prompt, cwd, repo, branch) = (opt(&harness_title), opt(&first_prompt), opt(&cwd), opt(&repo), opt(&branch));
                let c = Candidate { title: &name, fields: vec![("harness_title", &harness_title), ("first_prompt", &first_prompt), ("folder", &cwd), ("repo", &repo), ("branch", &branch)] };
                add(SearchKind::Session, id.clone(), name.clone(), c, archived, Some(updated_at), NavTarget::Session { session_id: id, work_item_id });
            }
        }

        // Notes and artifacts: title and body.
        {
            let mut stmt = conn.prepare(
                "SELECT a.id, a.title, a.path, a.work_item_id, a.session_id, COALESCE(a.updated_at, a.created_at),
                        COALESCE((SELECT w.archived_at IS NOT NULL FROM work_items w WHERE w.id = a.work_item_id), 0)
                          OR COALESCE((SELECT s.archived_at IS NOT NULL FROM sessions s WHERE s.id = a.session_id), 0)
                 FROM artifacts a",
            )?;
            type Row = (String, String, String, Option<String>, Option<String>, String, bool);
            let rows = stmt.query_map([], |r| -> rusqlite::Result<Row> { Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)) })?;
            for row in rows {
                let (id, title, path, work_item_id, session_id, updated_at, archived) = row?;
                let small = std::fs::metadata(&path).is_ok_and(|m| m.len() <= MAX_BODY_BYTES);
                let body = if small { std::fs::read_to_string(&path).unwrap_or_default() } else { String::new() };
                let c = Candidate { title: &title, fields: vec![("body", &body)] };
                add(SearchKind::Artifact, id.clone(), title.clone(), c, archived, Some(updated_at), NavTarget::Artifact { artifact_id: id, work_item_id, session_id });
            }
        }

        // Canvas notes and links.
        {
            let mut stmt = conn.prepare(
                "SELECT n.id, n.work_item_id, n.text, n.updated_at, w.title, w.archived_at IS NOT NULL FROM canvas_nodes n JOIN work_items w ON w.id = n.work_item_id WHERE n.kind IN ('note', 'link')",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, bool>(5)?)))?;
            for row in rows {
                let (id, work_item_id, text, updated_at, project, archived) = row?;
                // A note has no title of its own: it is listed under its project's name.
                let c = Candidate { title: "", fields: vec![("note", &text)] };
                add(SearchKind::Note, id.clone(), project, c, archived, Some(updated_at), NavTarget::Canvas { work_item_id, node_id: id });
            }
        }

        // Folders, files and links attached to projects.
        {
            let mut stmt = conn.prepare(
                "SELECT r.id, r.work_item_id, r.kind, r.value, r.label, r.created_at, w.archived_at IS NOT NULL FROM project_resources r JOIN work_items w ON w.id = r.work_item_id",
            )?;
            type Row = (String, String, String, String, Option<String>, String, bool);
            let rows = stmt.query_map([], |r| -> rusqlite::Result<Row> { Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)) })?;
            for row in rows {
                let (id, work_item_id, kind, value, label, created_at, archived) = row?;
                let name = label.clone().filter(|l| !l.trim().is_empty()).unwrap_or_else(|| value.rsplit('/').find(|p| !p.is_empty()).unwrap_or(&value).to_owned());
                let field = match kind.as_str() {
                    "folder" | "repo" => "folder",
                    "file" => "file",
                    _ => "url",
                };
                let c = Candidate { title: &name, fields: vec![(field, &value)] };
                add(SearchKind::Resource, id, name.clone(), c, archived, Some(created_at), NavTarget::Project { work_item_id });
            }
        }

        // Within a rank: live before archived, then the thing itself before what is attached to it, then newest.
        let order = |k: SearchKind| [SearchKind::Project, SearchKind::Session, SearchKind::Artifact, SearchKind::Note, SearchKind::Resource].iter().position(|x| *x == k);
        hits.sort_by(|(rank_a, a), (rank_b, b)| rank_a.cmp(rank_b).then(a.archived.cmp(&b.archived)).then(order(a.kind).cmp(&order(b.kind))).then(b.updated_at.cmp(&a.updated_at)).then(a.id.cmp(&b.id)));
        Ok(hits.into_iter().take(limit).map(|(_, hit)| hit).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{Archivable, ArchiveService};
    use crate::artifacts::{ArtifactOrigin, ArtifactService, NewArtifact};
    use crate::canvas::{CanvasNodeKind, CanvasService};
    use crate::sessions::{Derived, SessionSeen, SessionService};
    use crate::types::{Harness, SessionOrigin, SessionState};

    #[test]
    fn finds_projects_sessions_notes_bodies_canvas_notes_folders_and_archived_things() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let conn = db.conn().unwrap();
        let now = crate::now();
        conn.execute("INSERT INTO work_items (id, source, title, description, status, created_at, updated_at) VALUES ('w1', 'manual', 'CS 61B', 'Data structures, spring term', 'open', ?1, ?1)", [&now]).unwrap();
        conn.execute("INSERT INTO work_items (id, source, kind, title, repo, number, url, status, created_at, updated_at) VALUES ('w2', 'github', 'issue', 'Keyset pagination', 'acme/ledger-api', 37, 'https://github.com/acme/ledger-api/issues/37', 'open', ?1, ?1)", [&now]).unwrap();
        conn.execute("INSERT INTO work_items (id, source, kind, title, repo, number, status, created_at, updated_at) VALUES ('pr', 'github', 'pr', 'Add cursor encoding', 'acme/ledger-api', 41, 'open', ?1, ?1)", [&now]).unwrap();
        conn.execute("INSERT INTO project_resources (id, work_item_id, kind, value, ref_id, created_at) VALUES ('r-pr', 'w2', 'github', 'https://github.com/acme/ledger-api/pull/41', 'pr', ?1)", [&now]).unwrap();
        conn.execute("INSERT INTO project_resources (id, work_item_id, kind, value, label, is_primary, created_at) VALUES ('r-dir', 'w1', 'folder', '/Users/me/school/cs61b-homework', NULL, 1, ?1)", [&now]).unwrap();
        let sessions = SessionService::new(&db);
        for (id, cwd) in [("s-in", Some("/Users/me/school/cs61b-homework")), ("s-loose", None), ("s-old", None)] {
            sessions.seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Idle, cwd, transcript_path: None }).unwrap();
        }
        sessions.set_work_item("s-in", Some("w1")).unwrap();
        sessions.rename("s-in", Some("Offset fallback")).unwrap();
        sessions.set_derived("s-loose", &Derived { first_prompt: Some("explain this lookbehind regex".into()), harness_title: Some("Regex lookbehind".into()), summary: None }).unwrap();
        sessions.set_derived("s-old", &Derived { first_prompt: Some("why is my heap sort slow".into()), ..Default::default() }).unwrap();
        ArchiveService::new(&db).archive(Archivable::Session, "s-old").unwrap();
        let artifacts = ArtifactService::new(&db, dir.path().join("home"));
        let note = artifacts.publish(&NewArtifact { title: "Week 3 notes", markdown: "# Heaps\n\nInsertion is O(log n), but building a heap is **amortized** O(n) overall.\n", work_item_id: Some("w1"), session_id: None, origin: ArtifactOrigin::User }).unwrap();
        let node = CanvasService::new(&db).add("w1", CanvasNodeKind::Note, "ask the TA about the midterm curve", 0.0, 0.0).unwrap();

        let svc = SearchService::new(&db);
        let find = |q: &str| svc.search(q, DEFAULT_LIMIT).unwrap();
        let ids = |q: &str| find(q).into_iter().map(|h| (h.kind, h.id)).collect::<Vec<_>>();
        assert!(find("  ").is_empty() && find("zebra").is_empty());

        // Project title and description; a linked PR leads to the project that holds it.
        assert_eq!(ids("61b")[0], (SearchKind::Project, "w1".to_owned()));
        let by_description = &find("spring term")[0];
        assert_eq!((by_description.id.as_str(), by_description.field.as_str(), by_description.snippet.as_deref()), ("w1", "description", Some("Data structures, spring term")));
        assert_eq!(find("cursor encoding")[0].target, NavTarget::Project { work_item_id: "w2".into() });
        assert_eq!(ids("ledger-api#37"), [(SearchKind::Project, "w2".to_owned())]);

        // A session inside a project by its title; a loose one by its first prompt even though the title differs.
        assert_eq!(find("offset fallback")[0].target, NavTarget::Session { session_id: "s-in".into(), work_item_id: Some("w1".into()) });
        let by_prompt = &find("LOOKBEHIND explain")[0];
        assert_eq!((by_prompt.id.as_str(), by_prompt.title.as_str(), by_prompt.field.as_str()), ("s-loose", "Regex lookbehind", "first_prompt"));

        // A note's body, with the text around the match.
        let body = &find("amortized")[0];
        assert_eq!((body.kind, body.id.as_str(), body.field.as_str()), (SearchKind::Artifact, note.id.as_str(), "body"));
        assert!(body.snippet.as_deref().unwrap().contains("**amortized** O(n)"));
        assert_eq!(body.target, NavTarget::Artifact { artifact_id: note.id.clone(), work_item_id: Some("w1".into()), session_id: None });
        // A body edited on disk is found without any reindexing.
        std::fs::write(&note.path, "now about tries\n").unwrap();
        assert!(find("amortized").is_empty() && find("tries").len() == 1);

        // Canvas notes, folder names.
        assert_eq!(find("midterm curve")[0].target, NavTarget::Canvas { work_item_id: "w1".into(), node_id: node });
        let folder = ids("cs61b-homework");
        assert!(folder.contains(&(SearchKind::Resource, "r-dir".to_owned())) && folder.contains(&(SearchKind::Session, "s-in".to_owned())));

        // Archived things are found and flagged, after the live ones.
        let heap = find("heap");
        assert_eq!(heap.last().map(|h| (h.id.as_str(), h.archived)), Some(("s-old", true)));
        ArchiveService::new(&db).archive(Archivable::WorkItem, "w1").unwrap();
        assert!(find("61b")[0].archived && find("tries")[0].archived && find("offset fallback")[0].archived);
        assert_eq!(svc.search("e", 2).unwrap().len(), 2);
    }
}
