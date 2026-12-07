//! Notes and documents: markdown files under the cockpit home with a row each in `artifacts`.
//! Agents publish them (the `publish_artifact` MCP tool), the user writes and edits them.
//!
//! Files live under the cockpit home, never inside a session's folder or a worktree: an untracked
//! `.cockpit/` there ends up in commits and blocks `git worktree remove`.
//!   `<home>/projects/<work item id>/artifacts/<slug>.md`   a project's
//!   `<home>/sessions/<session id>/artifacts/<slug>.md`     a chat's (session without a project)
//!   `<home>/notes/<slug>.md`                               neither
use crate::{text_enum, Db};
use anyhow::{Context, Result};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use strum::{Display, EnumString};

text_enum!(
    /// `Wiki`: a page of the project's generated wiki (`<project>/artifacts/wiki/<slug>.md`).
    ArtifactKind { Markdown, Mermaid, Wiki }
);
text_enum!(
    /// Who wrote it first.
    ArtifactOrigin { Agent, User }
);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Artifact {
    pub id: String,
    pub work_item_id: Option<String>,
    pub session_id: Option<String>,
    pub title: String,
    pub kind: ArtifactKind,
    pub path: String,
    pub origin: ArtifactOrigin,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArtifactContent {
    pub artifact: Artifact,
    pub content: String,
}

#[derive(Debug, Clone)]
pub struct NewArtifact<'a> {
    pub title: &'a str,
    pub markdown: &'a str,
    /// The project it belongs to. Absent: the project of `session_id`, if that has one.
    pub work_item_id: Option<&'a str>,
    /// The session that produced it (an agent's publish, or the answer the user kept).
    pub session_id: Option<&'a str>,
    pub origin: ArtifactOrigin,
}

const COLS: &str = "id, work_item_id, session_id, title, kind, path, origin, created_at, COALESCE(updated_at, created_at)";

fn from_row(r: &Row) -> rusqlite::Result<Artifact> {
    Ok(Artifact { id: r.get(0)?, work_item_id: r.get(1)?, session_id: r.get(2)?, title: r.get(3)?, kind: r.get(4)?, path: r.get(5)?, origin: r.get(6)?, created_at: r.get(7)?, updated_at: r.get(8)? })
}

/// File-name-safe form of a title: lowercase ASCII letters and digits, dash-separated, at most 80 chars.
pub fn slugify(title: &str) -> String {
    let mut slug = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.truncate(80);
    slug.trim_end_matches('-').to_owned()
}

pub struct ArtifactService<'a> {
    db: &'a Db,
    home: PathBuf,
}

impl<'a> ArtifactService<'a> {
    /// `home` is the cockpit home (`cockpit_core::paths::home()`); tests pass a temp dir.
    pub fn new(db: &'a Db, home: PathBuf) -> Self {
        Self { db, home }
    }

    pub fn open(db: &'a Db) -> Self {
        Self::new(db, crate::paths::home())
    }

    /// The folder a new artifact of this project / session is written to.
    pub fn dir_for(&self, work_item_id: Option<&str>, session_id: Option<&str>) -> PathBuf {
        match (work_item_id, session_id) {
            (Some(item), _) => self.home.join("projects").join(item).join("artifacts"),
            (None, Some(session)) => self.home.join("sessions").join(session).join("artifacts"),
            (None, None) => self.home.join("notes"),
        }
    }

    fn project_of(&self, session_id: &str) -> Result<Option<String>> {
        Ok(self.db.conn()?.query_row("SELECT work_item_id FROM sessions WHERE id = ?1", [session_id], |r| r.get(0)).optional()?.flatten())
    }

    /// Writes the file and its row. Publishing the same title into the same project (or chat) again
    /// replaces the body and keeps the artifact's id.
    pub fn publish(&self, new: &NewArtifact) -> Result<Artifact> {
        let title = new.title.trim();
        let slug = slugify(title);
        anyhow::ensure!(!slug.is_empty(), "title has no letters or digits to name the file with");
        anyhow::ensure!(!new.markdown.trim().is_empty(), "markdown is empty");
        let work_item_id = match (new.work_item_id, new.session_id) {
            (Some(item), _) => {
                let known: i64 = self.db.conn()?.query_row("SELECT COUNT(*) FROM work_items WHERE id = ?1", [item], |r| r.get(0))?;
                anyhow::ensure!(known == 1, "no work item {item}");
                Some(item.to_owned())
            }
            (None, Some(session)) => self.project_of(session)?,
            (None, None) => None,
        };
        let dir = self.dir_for(work_item_id.as_deref(), new.session_id);
        std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
        let path = dir.join(format!("{slug}.md"));
        std::fs::write(&path, new.markdown).with_context(|| format!("write {}", path.display()))?;
        let path_text = path.to_string_lossy();
        let now = crate::now();
        let conn = self.db.conn()?;
        let updated = conn.execute(
            "UPDATE artifacts SET title = ?2, session_id = COALESCE(?3, session_id), work_item_id = COALESCE(?4, work_item_id), updated_at = ?5 WHERE path = ?1",
            params![path_text, title, new.session_id, work_item_id, now],
        )?;
        if updated == 0 {
            conn.execute(
                "INSERT INTO artifacts (id, work_item_id, session_id, title, kind, path, origin, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
                params![crate::new_id(), work_item_id, new.session_id, title, ArtifactKind::Markdown, path_text, new.origin, now],
            )?;
        }
        // What an agent published is news on its session until the user opens it.
        if let (Some(session), ArtifactOrigin::Agent) = (new.session_id, new.origin) {
            conn.execute("UPDATE sessions SET changed_at = ?2, seen_at = NULL WHERE id = ?1", params![session, now])?;
        }
        Ok(conn.query_row(&format!("SELECT {COLS} FROM artifacts WHERE path = ?1"), [&path_text], from_row)?)
    }

    /// Writes one page of a project's generated wiki as an artifact of kind `wiki`, in the
    /// project's `artifacts/wiki/` folder so it never collides with a note of the same title.
    /// Writing the same slug again replaces the body and title and keeps the artifact's id.
    pub fn publish_wiki(&self, work_item_id: &str, slug: &str, title: &str, markdown: &str) -> Result<Artifact> {
        let slug = slugify(slug);
        anyhow::ensure!(!slug.is_empty(), "the wiki page has no slug");
        anyhow::ensure!(!markdown.trim().is_empty(), "markdown is empty");
        let dir = self.dir_for(Some(work_item_id), None).join("wiki");
        std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
        let path = dir.join(format!("{slug}.md"));
        std::fs::write(&path, markdown).with_context(|| format!("write {}", path.display()))?;
        let path_text = path.to_string_lossy();
        let now = crate::now();
        let conn = self.db.conn()?;
        if conn.execute("UPDATE artifacts SET title = ?2, updated_at = ?3 WHERE path = ?1", params![path_text, title.trim(), now])? == 0 {
            conn.execute(
                "INSERT INTO artifacts (id, work_item_id, session_id, title, kind, path, origin, created_at, updated_at) VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6, ?7, ?7)",
                params![crate::new_id(), work_item_id, title.trim(), ArtifactKind::Wiki, path_text, ArtifactOrigin::Agent, now],
            )?;
        }
        Ok(conn.query_row(&format!("SELECT {COLS} FROM artifacts WHERE path = ?1"), [&path_text], from_row)?)
    }

    pub fn get(&self, id: &str) -> Result<Option<Artifact>> {
        Ok(self.db.conn()?.query_row(&format!("SELECT {COLS} FROM artifacts WHERE id = ?1"), [id], from_row).optional()?)
    }

    /// Most recently changed first. A project's artifacts include the ones its sessions published;
    /// with neither id given, every artifact (the global notes list).
    pub fn list(&self, session_id: Option<&str>, work_item_id: Option<&str>) -> Result<Vec<Artifact>> {
        let conn = self.db.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM artifacts WHERE (?1 IS NULL AND ?2 IS NULL) OR session_id = ?1 OR work_item_id = ?2
               OR session_id IN (SELECT id FROM sessions WHERE work_item_id = ?2)
             ORDER BY COALESCE(updated_at, created_at) DESC, id"
        ))?;
        let rows = stmt.query_map(params![session_id, work_item_id], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn read(&self, id: &str) -> Result<ArtifactContent> {
        let artifact = self.get(id)?.with_context(|| format!("no artifact {id}"))?;
        let content = std::fs::read_to_string(&artifact.path).with_context(|| format!("read {}", artifact.path))?;
        Ok(ArtifactContent { artifact, content })
    }

    /// Changes the title and/or the body. The file keeps its name, so links to it stay valid.
    pub fn update(&self, id: &str, title: Option<&str>, markdown: Option<&str>) -> Result<Artifact> {
        let artifact = self.get(id)?.with_context(|| format!("no artifact {id}"))?;
        if let Some(title) = title {
            anyhow::ensure!(!title.trim().is_empty(), "an artifact needs a title");
        }
        if let Some(markdown) = markdown {
            if let Some(dir) = Path::new(&artifact.path).parent() {
                std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
            }
            std::fs::write(&artifact.path, markdown).with_context(|| format!("write {}", artifact.path))?;
        }
        self.db.conn()?.execute(
            "UPDATE artifacts SET title = COALESCE(?2, title), updated_at = ?3 WHERE id = ?1",
            params![id, title.map(str::trim), crate::now()],
        )?;
        self.get(id)?.with_context(|| format!("artifact {id} disappeared"))
    }

    /// Moves the artifact to another project, or to none. The file stays where it is.
    pub fn set_project(&self, id: &str, work_item_id: Option<&str>) -> Result<Artifact> {
        let n = self.db.conn()?.execute("UPDATE artifacts SET work_item_id = ?2, updated_at = ?3 WHERE id = ?1", params![id, work_item_id, crate::now()])?;
        anyhow::ensure!(n == 1, "no artifact {id}");
        self.get(id)?.with_context(|| format!("artifact {id} disappeared"))
    }

    /// Deletes the row, its file and its box on any canvas.
    pub fn delete(&self, id: &str) -> Result<()> {
        let artifact = self.get(id)?.with_context(|| format!("no artifact {id}"))?;
        match std::fs::remove_file(&artifact.path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("delete {}", artifact.path)),
        }
        let conn = self.db.conn()?;
        conn.execute("DELETE FROM canvas_nodes WHERE kind = 'artifact' AND ref_id = ?1", [id])?;
        conn.execute("DELETE FROM artifacts WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Moves artifacts written by older versions into `<cwd>/.cockpit/artifacts/` under the cockpit
    /// home and repoints their rows. Returns how many moved; a row whose file is gone is left alone.
    pub fn relocate_legacy(&self) -> Result<usize> {
        let legacy: Vec<Artifact> = {
            let conn = self.db.conn()?;
            let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM artifacts WHERE path LIKE '%/.cockpit/artifacts/%'"))?;
            let rows = stmt.query_map([], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        let mut moved = 0;
        for artifact in legacy {
            let old = PathBuf::from(&artifact.path);
            let Some(name) = old.file_name() else { continue };
            let project = match (&artifact.work_item_id, &artifact.session_id) {
                (Some(item), _) => Some(item.clone()),
                (None, Some(session)) => self.project_of(session)?,
                (None, None) => None,
            };
            let dir = self.dir_for(project.as_deref(), artifact.session_id.as_deref());
            if old.parent() == Some(dir.as_path()) || !old.is_file() {
                continue;
            }
            std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
            // Two folders of one project may each hold a file of this name: keep both.
            let mut target = dir.join(name);
            if target.exists() {
                target = dir.join(format!("{}-{}.md", old.file_stem().unwrap_or_default().to_string_lossy(), &artifact.id[..artifact.id.len().min(8)]));
            }
            std::fs::copy(&old, &target).with_context(|| format!("copy {} to {}", old.display(), target.display()))?;
            self.db.conn()?.execute("UPDATE artifacts SET path = ?2 WHERE id = ?1", params![artifact.id, target.to_string_lossy()])?;
            let _ = std::fs::remove_file(&old);
            // Leave no empty `.cockpit/artifacts` behind in the worktree; a folder with other files stays.
            if let Some(artifacts_dir) = old.parent() {
                if std::fs::remove_dir(artifacts_dir).is_ok() {
                    if let Some(cockpit_dir) = artifacts_dir.parent() {
                        let _ = std::fs::remove_dir(cockpit_dir);
                    }
                }
            }
            moved += 1;
        }
        Ok(moved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::{SessionSeen, SessionService};
    use crate::types::{Harness, SessionOrigin, SessionState};

    fn setup() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let now = crate::now();
        db.conn().unwrap().execute("INSERT INTO work_items (id, source, title, status, created_at, updated_at) VALUES ('w1', 'manual', 'CS 61B', 'open', ?1, ?1)", [&now]).unwrap();
        let sessions = SessionService::new(&db);
        for id in ["in-project", "chat"] {
            sessions.seen(&SessionSeen { id, harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: None, transcript_path: None }).unwrap();
        }
        sessions.set_field("in-project", "work_item_id", Some("w1")).unwrap();
        (dir, db)
    }

    #[test]
    fn notes_are_created_edited_listed_and_deleted_under_the_home() {
        let (dir, db) = setup();
        let home = dir.path().join("home");
        let svc = ArtifactService::new(&db, home.clone());
        let new = |title: &'static str, markdown: &'static str, item: Option<&'static str>, session: Option<&'static str>, origin| NewArtifact { title, markdown, work_item_id: item, session_id: session, origin };

        assert!(svc.publish(&new("???", "x", None, None, ArtifactOrigin::User)).is_err());
        assert!(svc.publish(&new("ok", "  ", None, None, ArtifactOrigin::User)).is_err());
        assert!(svc.publish(&new("ok", "x", Some("missing"), None, ArtifactOrigin::User)).is_err());

        // Straight into a project, by the user.
        let note = svc.publish(&new("Week 1 notes", "# Week 1\n", Some("w1"), None, ArtifactOrigin::User)).unwrap();
        assert_eq!((note.origin, note.work_item_id.as_deref(), note.session_id.as_deref()), (ArtifactOrigin::User, Some("w1"), None));
        assert_eq!(PathBuf::from(&note.path), home.join("projects/w1/artifacts/week-1-notes.md"));
        // From a session of the project (an agent's explainer): the project comes from the session.
        let explainer = svc.publish(&new("Fix: login (#42)", "# Problem\n", None, Some("in-project"), ArtifactOrigin::Agent)).unwrap();
        assert_eq!((explainer.origin, explainer.work_item_id.as_deref()), (ArtifactOrigin::Agent, Some("w1")));
        let unseen = |id: &str| SessionService::new(&db).get(id).unwrap().unwrap().changed_since_seen;
        assert!(unseen("in-project") && !unseen("chat"), "an agent's artifact is news on its session; a user's note is not");
        assert!(explainer.path.ends_with("projects/w1/artifacts/fix-login-42.md"));
        // An answer kept from a chat.
        let kept = svc.publish(&new("Amortized analysis", "It averages out.\n", None, Some("chat"), ArtifactOrigin::User)).unwrap();
        assert_eq!(PathBuf::from(&kept.path), home.join("sessions/chat/artifacts/amortized-analysis.md"));
        let loose = svc.publish(&new("Loose", "x\n", None, None, ArtifactOrigin::User)).unwrap();
        assert_eq!(PathBuf::from(&loose.path), home.join("notes/loose.md"));

        // The same title in the same project replaces the body and keeps the id and the origin.
        let again = svc.publish(&new("Week 1 notes", "# Week 1, revised\n", Some("w1"), None, ArtifactOrigin::Agent)).unwrap();
        assert_eq!((again.id.as_str(), again.origin), (note.id.as_str(), ArtifactOrigin::User));
        assert_eq!(svc.read(&note.id).unwrap().content, "# Week 1, revised\n");

        let ids = |list: Vec<Artifact>| { let mut v: Vec<String> = list.into_iter().map(|a| a.title).collect(); v.sort(); v };
        assert_eq!(ids(svc.list(None, Some("w1")).unwrap()), ["Fix: login (#42)", "Week 1 notes"]);
        assert_eq!(ids(svc.list(Some("chat"), None).unwrap()), ["Amortized analysis"]);
        assert_eq!(svc.list(None, None).unwrap().len(), 4);

        // Edit the body, rename, move, delete.
        let edited = svc.update(&note.id, None, Some("typo fixed\n")).unwrap();
        assert_eq!((edited.title.as_str(), edited.path.as_str()), ("Week 1 notes", note.path.as_str()));
        assert_eq!(std::fs::read_to_string(&note.path).unwrap(), "typo fixed\n");
        assert_eq!(svc.update(&note.id, Some(" Week one "), None).unwrap().title, "Week one");
        assert!(svc.update(&note.id, Some(" "), None).is_err() && svc.update("nope", None, None).is_err());
        assert_eq!(svc.set_project(&kept.id, Some("w1")).unwrap().work_item_id.as_deref(), Some("w1"));
        svc.delete(&note.id).unwrap();
        assert!(svc.get(&note.id).unwrap().is_none() && !Path::new(&note.path).exists() && svc.delete(&note.id).is_err());
    }

    #[test]
    fn a_wiki_page_is_a_project_artifact_of_its_own_kind_and_keeps_its_id() {
        let (dir, db) = setup();
        let svc = ArtifactService::new(&db, dir.path().join("home"));
        let note = svc.publish(&NewArtifact { title: "Overview", markdown: "my own note", work_item_id: Some("w1"), session_id: None, origin: ArtifactOrigin::User }).unwrap();
        let page = svc.publish_wiki("w1", "overview", "Overview", "# Overview\n\nGenerated.").unwrap();
        assert_eq!((page.kind, page.origin, page.work_item_id.as_deref(), page.session_id.clone()), (ArtifactKind::Wiki, ArtifactOrigin::Agent, Some("w1"), None));
        assert!(page.path.ends_with("projects/w1/artifacts/wiki/overview.md") && page.id != note.id);
        assert_eq!(svc.read(&note.id).unwrap().content, "my own note");
        let again = svc.publish_wiki("w1", "overview", "Overview of it", "# Overview\n\nRewritten.").unwrap();
        assert_eq!((again.id.as_str(), again.title.as_str(), svc.read(&page.id).unwrap().content.as_str()), (page.id.as_str(), "Overview of it", "# Overview\n\nRewritten."));
        assert_eq!(svc.list(None, Some("w1")).unwrap().iter().filter(|a| a.kind == ArtifactKind::Wiki).count(), 1);
        assert!(svc.publish_wiki("w1", "!!", "x", "y").is_err() && svc.publish_wiki("w1", "a", "x", " ").is_err());
    }

    #[test]
    fn artifacts_left_in_a_worktree_move_under_the_home() {
        let (dir, db) = setup();
        let home = dir.path().join("home");
        let worktree = dir.path().join("worktree");
        let old_dir = worktree.join(".cockpit").join("artifacts");
        std::fs::create_dir_all(&old_dir).unwrap();
        let now = crate::now();
        for (id, name, item, session) in [("a1", "flow.md", Some("w1"), None), ("a2", "chat.md", None, Some("chat")), ("a3", "gone.md", Some("w1"), None)] {
            if id != "a3" {
                std::fs::write(old_dir.join(name), id).unwrap();
            }
            db.conn().unwrap().execute("INSERT INTO artifacts (id, work_item_id, session_id, title, kind, path, created_at) VALUES (?1, ?2, ?3, ?1, 'markdown', ?4, ?5)", params![id, item, session, old_dir.join(name).to_string_lossy(), now]).unwrap();
        }
        let svc = ArtifactService::new(&db, home.clone());
        assert_eq!(svc.relocate_legacy().unwrap(), 2);
        let a1 = svc.read("a1").unwrap();
        assert_eq!((PathBuf::from(&a1.artifact.path), a1.content.as_str(), a1.artifact.origin), (home.join("projects/w1/artifacts/flow.md"), "a1", ArtifactOrigin::Agent));
        assert_eq!(PathBuf::from(svc.get("a2").unwrap().unwrap().path), home.join("sessions/chat/artifacts/chat.md"));
        assert!(svc.get("a3").unwrap().unwrap().path.contains(".cockpit/artifacts"), "a row without a file is left alone");
        assert!(!worktree.join(".cockpit").exists(), "nothing untracked is left in the worktree");
        assert_eq!(svc.relocate_legacy().unwrap(), 0);
    }
}
