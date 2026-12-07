//! A work item's canvas: boxes for the item, its sessions, their artifacts and its connected
//! sources (GitHub, Linear, links), linked from real data, plus notes, links and hand-drawn
//! connections the user adds. Positions are saved.
use crate::{text_enum, Db};
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

text_enum!(CanvasNodeKind { Item, Session, Artifact, Note, Link, Source });
text_enum!(CanvasEdgeOrigin { Auto, User });

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanvasNode {
    pub id: String,
    pub kind: CanvasNodeKind,
    pub ref_id: Option<String>,
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanvasEdge {
    pub id: String,
    pub from_node: String,
    pub to_node: String,
    pub origin: CanvasEdgeOrigin,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Canvas {
    pub work_item_id: String,
    pub nodes: Vec<CanvasNode>,
    pub edges: Vec<CanvasEdge>,
}

/// First-placement grid: item on the left with its sources under it, sessions in the middle, artifacts on the right.
const COLUMN_X: [f64; 4] = [0.0, 420.0, 880.0, 0.0];
const COLUMN_TOP: [f64; 4] = [0.0, 0.0, 0.0, 180.0];
const ROW_GAP: f64 = 40.0;
const SIZE: [(f64, f64); 4] = [(300.0, 140.0), (340.0, 220.0), (340.0, 260.0), (300.0, 96.0)];
const SOURCE_COLUMN: usize = 3;

pub struct CanvasService<'a> {
    db: &'a Db,
}

impl<'a> CanvasService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Adds boxes and lines for sessions and artifacts that appeared since the last load
    /// (never moving or removing what is already placed), then returns the whole canvas.
    pub fn load(&self, work_item_id: &str) -> Result<Canvas> {
        let mut conn = self.db.conn()?;
        let tx = conn.transaction()?;
        let exists: Option<String> = tx.query_row("SELECT id FROM work_items WHERE id = ?1", [work_item_id], |r| r.get(0)).optional()?;
        anyhow::ensure!(exists.is_some(), "no work item {work_item_id}");

        let item = ensure_node(&tx, work_item_id, CanvasNodeKind::Item, work_item_id, 0)?;
        let sessions: Vec<(String, Option<String>)> = {
            let mut stmt = tx.prepare("SELECT id, parent_session_id FROM sessions WHERE work_item_id = ?1 ORDER BY started_at, id")?;
            let rows = stmt.query_map([work_item_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            rows
        };
        for (id, _) in &sessions {
            ensure_node(&tx, work_item_id, CanvasNodeKind::Session, id, 1)?;
        }
        for (id, parent) in &sessions {
            let node = node_id(&tx, work_item_id, CanvasNodeKind::Session, id)?;
            // A fork hangs off its parent session when that is on this canvas, else off the item.
            let from = match parent {
                Some(p) => node_id_opt(&tx, work_item_id, CanvasNodeKind::Session, p)?.unwrap_or_else(|| item.clone()),
                None => item.clone(),
            };
            ensure_edge(&tx, work_item_id, &from, &node)?;
        }
        let artifacts: Vec<(String, Option<String>)> = {
            let mut stmt = tx.prepare(
                // Wiki pages (up to thirty a project) get a box only when the user places one (`place_artifact`).
                "SELECT id, session_id FROM artifacts WHERE kind <> 'wiki' AND (work_item_id = ?1 OR session_id IN (SELECT id FROM sessions WHERE work_item_id = ?1)) ORDER BY created_at, id",
            )?;
            let rows = stmt.query_map([work_item_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            rows
        };
        for (id, session) in &artifacts {
            let node = ensure_node(&tx, work_item_id, CanvasNodeKind::Artifact, id, 2)?;
            let from = match session {
                Some(s) => node_id_opt(&tx, work_item_id, CanvasNodeKind::Session, s)?.unwrap_or_else(|| item.clone()),
                None => item.clone(),
            };
            ensure_edge(&tx, work_item_id, &from, &node)?;
        }

        // Connected sources: a box each, joined to the sessions it belongs to (a pull request to the
        // sessions on its branch, a Linear issue to the sessions whose branch or title names it), else to the item.
        tx.execute(
            "DELETE FROM canvas_edges WHERE work_item_id = ?1 AND (from_node IN (SELECT id FROM canvas_nodes WHERE work_item_id = ?1 AND kind = 'source' AND ref_id NOT IN (SELECT id FROM project_resources WHERE work_item_id = ?1))
                                                          OR to_node IN (SELECT id FROM canvas_nodes WHERE work_item_id = ?1 AND kind = 'source' AND ref_id NOT IN (SELECT id FROM project_resources WHERE work_item_id = ?1)))",
            [work_item_id],
        )?;
        tx.execute("DELETE FROM canvas_nodes WHERE work_item_id = ?1 AND kind = 'source' AND ref_id NOT IN (SELECT id FROM project_resources WHERE work_item_id = ?1)", [work_item_id])?;
        // `head_ref` comes with GitHub sync (the ops crate's tables); without it a pull request hangs off the item.
        let head_ref: bool = tx.query_row("SELECT COUNT(*) FROM pragma_table_info('work_items') WHERE name = 'head_ref'", [], |r| r.get::<_, i64>(0))? > 0;
        let sources: Vec<(String, String, String, Option<String>, Option<String>)> = {
            let mut stmt = tx.prepare(&format!(
                "SELECT r.id, r.kind, r.value, {}, w.repo FROM project_resources r LEFT JOIN work_items w ON w.id = r.ref_id
                 WHERE r.work_item_id = ?1 AND r.kind IN ('github', 'linear', 'url') ORDER BY r.created_at, r.rowid",
                if head_ref { "w.head_ref" } else { "NULL" }
            ))?;
            let rows = stmt.query_map([work_item_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect::<rusqlite::Result<_>>()?;
            rows
        };
        let session_rows: Vec<(String, Option<String>, Option<String>, Option<String>)> = {
            let mut stmt = tx.prepare("SELECT id, branch, repo, title FROM sessions WHERE work_item_id = ?1")?;
            let rows = stmt.query_map([work_item_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<rusqlite::Result<_>>()?;
            rows
        };
        for (id, kind, value, head_ref, repo) in &sources {
            let node = ensure_node(&tx, work_item_id, CanvasNodeKind::Source, id, SOURCE_COLUMN)?;
            let related: Vec<&String> = session_rows
                .iter()
                .filter(|(_, branch, session_repo, title)| match kind.as_str() {
                    "github" => head_ref.as_ref().is_some_and(|h| !h.is_empty() && branch.as_ref() == Some(h) && (session_repo.is_none() || repo.is_none() || session_repo == repo)),
                    "linear" => linear_identifier(value).is_some_and(|ident| {
                        let lower = ident.to_ascii_lowercase();
                        branch.as_ref().is_some_and(|b| b.to_ascii_lowercase().contains(&lower)) || title.as_ref().is_some_and(|t| t.contains(&ident))
                    }),
                    _ => false,
                })
                .map(|(sid, ..)| sid)
                .collect();
            if related.is_empty() {
                ensure_edge(&tx, work_item_id, &item, &node)?;
            }
            for sid in related {
                if let Some(session) = node_id_opt(&tx, work_item_id, CanvasNodeKind::Session, sid)? {
                    ensure_edge(&tx, work_item_id, &session, &node)?;
                }
            }
        }

        let nodes = {
            let mut stmt = tx.prepare("SELECT id, kind, ref_id, text, x, y, w, h FROM canvas_nodes WHERE work_item_id = ?1 ORDER BY created_at, id")?;
            let rows = stmt
                .query_map([work_item_id], |r| {
                    Ok(CanvasNode { id: r.get(0)?, kind: r.get(1)?, ref_id: r.get(2)?, text: r.get(3)?, x: r.get(4)?, y: r.get(5)?, w: r.get(6)?, h: r.get(7)? })
                })?
                .collect::<rusqlite::Result<_>>()?;
            rows
        };
        let edges = {
            let mut stmt = tx.prepare("SELECT id, from_node, to_node, origin FROM canvas_edges WHERE work_item_id = ?1 ORDER BY created_at, id")?;
            let rows = stmt
                .query_map([work_item_id], |r| Ok(CanvasEdge { id: r.get(0)?, from_node: r.get(1)?, to_node: r.get(2)?, origin: r.get(3)? }))?
                .collect::<rusqlite::Result<_>>()?;
            rows
        };
        tx.commit()?;
        Ok(Canvas { work_item_id: work_item_id.to_owned(), nodes, edges })
    }

    /// Moves and/or resizes a box.
    pub fn place(&self, node_id: &str, x: f64, y: f64, w: f64, h: f64) -> Result<()> {
        let n = self.db.conn()?.execute(
            "UPDATE canvas_nodes SET x = ?2, y = ?3, w = ?4, h = ?5, updated_at = ?6 WHERE id = ?1",
            params![node_id, x, y, w, h, crate::now()],
        )?;
        anyhow::ensure!(n == 1, "no canvas node {node_id}");
        Ok(())
    }

    /// Adds a note or a link. Data-backed kinds are created by `load`, not by hand.
    pub fn add(&self, work_item_id: &str, kind: CanvasNodeKind, text: &str, x: f64, y: f64) -> Result<String> {
        anyhow::ensure!(matches!(kind, CanvasNodeKind::Note | CanvasNodeKind::Link), "only notes and links can be added by hand");
        let id = crate::new_id();
        let now = crate::now();
        self.db.conn()?.execute(
            "INSERT INTO canvas_nodes (id, work_item_id, kind, text, x, y, w, h, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 260, 160, ?7, ?7)",
            params![id, work_item_id, kind, text, x, y, now],
        )?;
        Ok(id)
    }

    pub fn set_text(&self, node_id: &str, text: &str) -> Result<()> {
        let n = self.db.conn()?.execute(
            "UPDATE canvas_nodes SET text = ?2, updated_at = ?3 WHERE id = ?1 AND kind IN ('note', 'link')",
            params![node_id, text, crate::now()],
        )?;
        anyhow::ensure!(n == 1, "canvas node {node_id} is not a note or link");
        Ok(())
    }

    /// Puts an artifact of the project on its canvas at a place the user chose, linked from the
    /// project's own box. This is how wiki pages get a box. Placing one that is already there moves it.
    pub fn place_artifact(&self, work_item_id: &str, artifact_id: &str, x: f64, y: f64) -> Result<String> {
        let mut conn = self.db.conn()?;
        let tx = conn.transaction()?;
        let owner: Option<Option<String>> = tx.query_row("SELECT work_item_id FROM artifacts WHERE id = ?1", [artifact_id], |r| r.get(0)).optional()?;
        anyhow::ensure!(owner.flatten().as_deref() == Some(work_item_id), "artifact {artifact_id} does not belong to project {work_item_id}");
        let item = ensure_node(&tx, work_item_id, CanvasNodeKind::Item, work_item_id, 0)?;
        let node = ensure_node(&tx, work_item_id, CanvasNodeKind::Artifact, artifact_id, 2)?;
        tx.execute("UPDATE canvas_nodes SET x = ?2, y = ?3, updated_at = ?4 WHERE id = ?1", params![node, x, y, crate::now()])?;
        ensure_edge(&tx, work_item_id, &item, &node)?;
        tx.commit()?;
        Ok(node)
    }

    /// Removes a note or link, or the box of a wiki page (and its lines). Session boxes and the
    /// boxes of other artifacts come from data and cannot be removed here.
    pub fn remove(&self, node_id: &str) -> Result<()> {
        let n = self.db.conn()?.execute(
            "DELETE FROM canvas_nodes WHERE id = ?1 AND (kind IN ('note', 'link') OR (kind = 'artifact' AND ref_id IN (SELECT id FROM artifacts WHERE kind = 'wiki')))",
            [node_id],
        )?;
        anyhow::ensure!(n == 1, "canvas node {node_id} is not a note, a link or a wiki page");
        Ok(())
    }

    /// Draws a line by hand. Both boxes must be on the same canvas.
    pub fn connect(&self, from_node: &str, to_node: &str) -> Result<String> {
        anyhow::ensure!(from_node != to_node, "a box cannot connect to itself");
        let conn = self.db.conn()?;
        let item = |id: &str| -> Result<String> {
            conn.query_row("SELECT work_item_id FROM canvas_nodes WHERE id = ?1", [id], |r| r.get(0)).optional()?.ok_or_else(|| anyhow::anyhow!("no canvas node {id}"))
        };
        let (a, b) = (item(from_node)?, item(to_node)?);
        anyhow::ensure!(a == b, "boxes are on different canvases");
        let id = crate::new_id();
        conn.execute(
            "INSERT INTO canvas_edges (id, work_item_id, from_node, to_node, origin, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, a, from_node, to_node, CanvasEdgeOrigin::User, crate::now()],
        )?;
        Ok(id)
    }

    /// Removes a hand-drawn line. Lines that come from data are not removable.
    pub fn disconnect(&self, edge_id: &str) -> Result<()> {
        let n = self.db.conn()?.execute("DELETE FROM canvas_edges WHERE id = ?1 AND origin = ?2", params![edge_id, CanvasEdgeOrigin::User])?;
        anyhow::ensure!(n == 1, "canvas edge {edge_id} is not a hand-drawn line");
        Ok(())
    }
}

fn node_id_opt(conn: &Connection, item: &str, kind: CanvasNodeKind, ref_id: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row("SELECT id FROM canvas_nodes WHERE work_item_id = ?1 AND kind = ?2 AND ref_id = ?3", params![item, kind, ref_id], |r| r.get(0))
        .optional()?)
}

fn node_id(conn: &Connection, item: &str, kind: CanvasNodeKind, ref_id: &str) -> Result<String> {
    node_id_opt(conn, item, kind, ref_id)?.ok_or_else(|| anyhow::anyhow!("canvas node for {kind} {ref_id} is missing"))
}

/// Returns the node for a data row, placing a new one below the lowest box in its column.
fn ensure_node(conn: &Connection, item: &str, kind: CanvasNodeKind, ref_id: &str, column: usize) -> Result<String> {
    if let Some(id) = node_id_opt(conn, item, kind, ref_id)? {
        return Ok(id);
    }
    let (w, h) = SIZE[column];
    let bottom: Option<f64> = conn.query_row("SELECT MAX(y + h) FROM canvas_nodes WHERE work_item_id = ?1 AND kind = ?2", params![item, kind], |r| r.get(0))?;
    let y = bottom.map_or(COLUMN_TOP[column], |b| b + ROW_GAP);
    let id = crate::new_id();
    let now = crate::now();
    conn.execute(
        "INSERT INTO canvas_nodes (id, work_item_id, kind, ref_id, x, y, w, h, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
        params![id, item, kind, ref_id, COLUMN_X[column], y, w, h, now],
    )?;
    Ok(id)
}

/// `ENG-123` from `https://linear.app/<workspace>/issue/ENG-123`.
fn linear_identifier(url: &str) -> Option<String> {
    url.split("/issue/").nth(1)?.split(['/', '?', '#']).next().map(str::to_ascii_uppercase).filter(|s| s.contains('-'))
}

fn ensure_edge(conn: &Connection, item: &str, from: &str, to: &str) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO canvas_edges (id, work_item_id, from_node, to_node, origin, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![crate::new_id(), item, from, to, CanvasEdgeOrigin::Auto, crate::now()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed(db: &Db) {
        let now = crate::now();
        let c = db.conn().unwrap();
        c.execute("INSERT INTO work_items (id, source, title, status, created_at, updated_at) VALUES ('w', 'manual', 'T', 'open', ?1, ?1)", [&now]).unwrap();
        for (id, parent) in [("s1", None), ("s2", Some("s1"))] {
            c.execute(
                "INSERT INTO sessions (id, harness, origin, state, work_item_id, parent_session_id, started_at, updated_at) VALUES (?1, 'claude_code', 'app', 'idle', 'w', ?2, ?3, ?3)",
                params![id, parent, now],
            )
            .unwrap();
        }
        c.execute("INSERT INTO artifacts (id, session_id, title, kind, path, created_at) VALUES ('a1', 's2', 'Flow', 'markdown', '/x.md', ?1)", [&now]).unwrap();
    }

    #[test]
    fn wiki_pages_get_a_box_only_when_placed_and_that_box_can_be_removed() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        seed(&db);
        let now = crate::now();
        let c = db.conn().unwrap();
        c.execute("INSERT INTO artifacts (id, work_item_id, title, kind, path, created_at) VALUES ('wk', 'w', 'Overview', 'wiki', '/wiki/overview.md', ?1)", [&now]).unwrap();
        c.execute("INSERT INTO work_items (id, source, title, status, created_at, updated_at) VALUES ('other', 'manual', 'O', 'open', ?1, ?1)", [&now]).unwrap();
        let svc = CanvasService::new(&db);
        assert_eq!(svc.load("w").unwrap().nodes.len(), 4, "no box for the wiki page by itself");
        let node = svc.place_artifact("w", "wk", 900.0, 40.0).unwrap();
        assert!(svc.place_artifact("other", "wk", 0.0, 0.0).is_err() && svc.place_artifact("w", "nope", 0.0, 0.0).is_err());
        let canvas = svc.load("w").unwrap();
        let placed = canvas.nodes.iter().find(|n| n.id == node).unwrap();
        assert_eq!((placed.kind, placed.ref_id.as_deref(), placed.x, placed.y, canvas.nodes.len()), (CanvasNodeKind::Artifact, Some("wk"), 900.0, 40.0, 5));
        let item = canvas.nodes.iter().find(|n| n.kind == CanvasNodeKind::Item).unwrap();
        assert!(canvas.edges.iter().any(|e| e.from_node == item.id && e.to_node == node));
        // Placing again moves the same box; removing it works, removing a published artifact's box does not.
        assert_eq!(svc.place_artifact("w", "wk", 10.0, 20.0).unwrap(), node);
        let other = canvas.nodes.iter().find(|n| n.ref_id.as_deref() == Some("a1")).unwrap().id.clone();
        assert!(svc.remove(&other).is_err());
        svc.remove(&node).unwrap();
        assert_eq!(svc.load("w").unwrap().nodes.len(), 4);
    }

    #[test]
    fn sources_get_a_box_joined_to_their_sessions_and_go_when_unlinked() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        seed(&db);
        let now = crate::now();
        let c = db.conn().unwrap();
        c.execute("ALTER TABLE work_items ADD COLUMN head_ref TEXT", []).unwrap(); // added by the ops crate in the app
        c.execute("UPDATE sessions SET branch = 'andrew/eng-12-login', repo = 'acme/web' WHERE id = 's1'", []).unwrap();
        c.execute("UPDATE sessions SET branch = 'feature', repo = 'acme/web' WHERE id = 's2'", []).unwrap();
        c.execute("INSERT INTO work_items (id, source, kind, title, url, repo, number, status, head_ref, created_at, updated_at) VALUES ('pr', 'github', 'pr', 'Add b', 'https://github.com/acme/web/pull/7', 'acme/web', 7, 'open', 'feature', ?1, ?1)", [&now]).unwrap();
        for (id, kind, value, ref_id) in [("r-pr", "github", "https://github.com/acme/web/pull/7", Some("pr")), ("r-lin", "linear", "https://linear.app/acme/issue/ENG-12", None), ("r-doc", "url", "https://docs.example.com", None), ("r-dir", "folder", "/tmp", None)] {
            c.execute("INSERT INTO project_resources (id, work_item_id, kind, value, ref_id, created_at) VALUES (?1, 'w', ?2, ?3, ?4, ?5)", params![id, kind, value, ref_id, now]).unwrap();
        }
        drop(c);
        let svc = CanvasService::new(&db);
        let canvas = svc.load("w").unwrap();
        let id = |kind, r: &str| canvas.nodes.iter().find(|n| n.kind == kind && n.ref_id.as_deref() == Some(r)).map(|n| n.id.clone());
        let has = |f: &str, t: &str| canvas.edges.iter().any(|e| e.from_node == f && e.to_node == t);
        let (item, s1, s2) = (id(CanvasNodeKind::Item, "w").unwrap(), id(CanvasNodeKind::Session, "s1").unwrap(), id(CanvasNodeKind::Session, "s2").unwrap());
        let (pr, lin, doc) = (id(CanvasNodeKind::Source, "r-pr").unwrap(), id(CanvasNodeKind::Source, "r-lin").unwrap(), id(CanvasNodeKind::Source, "r-doc").unwrap());
        assert!(id(CanvasNodeKind::Source, "r-dir").is_none(), "a folder is not a source");
        assert!(has(&s2, &pr) && !has(&item, &pr), "a pull request hangs off the session on its branch");
        assert!(has(&s1, &lin) && !has(&item, &lin), "a Linear issue hangs off the session whose branch names it");
        assert!(has(&item, &doc), "a link with no session hangs off the item");
        let first = canvas.nodes.iter().find(|n| n.id == pr).unwrap();
        assert!(first.x == 0.0 && first.y >= 180.0, "sources stack under the item");

        db.conn().unwrap().execute("DELETE FROM project_resources WHERE id = 'r-doc'", []).unwrap();
        let again = svc.load("w").unwrap();
        assert!(again.nodes.iter().all(|n| n.id != doc) && again.edges.iter().all(|e| e.to_node != doc), "an unlinked source's box goes");
        assert_eq!(again.nodes.iter().filter(|n| n.kind == CanvasNodeKind::Source).count(), 2);
    }

    #[test]
    fn load_links_data_and_keeps_user_edits() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        seed(&db);
        let svc = CanvasService::new(&db);
        let canvas = svc.load("w").unwrap();
        assert_eq!(canvas.nodes.len(), 4); // item, two sessions, one artifact
        let id = |kind, r: &str| canvas.nodes.iter().find(|n| n.kind == kind && n.ref_id.as_deref() == Some(r)).unwrap().id.clone();
        let (item, s1, s2, a1) = (id(CanvasNodeKind::Item, "w"), id(CanvasNodeKind::Session, "s1"), id(CanvasNodeKind::Session, "s2"), id(CanvasNodeKind::Artifact, "a1"));
        let has = |c: &Canvas, f: &str, t: &str| c.edges.iter().any(|e| e.from_node == f && e.to_node == t);
        assert!(has(&canvas, &item, &s1) && has(&canvas, &s1, &s2) && has(&canvas, &s2, &a1));
        assert!(!has(&canvas, &item, &s2), "a fork hangs off its parent, not the item");

        svc.place(&s1, 5.0, 6.0, 300.0, 200.0).unwrap();
        let note = svc.add("w", CanvasNodeKind::Note, "why", 10.0, 10.0).unwrap();
        let line = svc.connect(&note, &a1).unwrap();
        assert!(svc.add("w", CanvasNodeKind::Session, "", 0.0, 0.0).is_err());
        assert!(svc.remove(&s1).is_err());
        let auto = canvas.edges[0].id.clone();
        assert!(svc.disconnect(&auto).is_err());

        let again = svc.load("w").unwrap(); // reload: nothing duplicated, the move is kept
        assert_eq!((again.nodes.len(), again.edges.len()), (5, 4));
        assert_eq!(again.nodes.iter().find(|n| n.id == s1).unwrap().x, 5.0);
        svc.disconnect(&line).unwrap();
        svc.remove(&note).unwrap();
        assert_eq!(svc.load("w").unwrap().nodes.len(), 4);
        assert!(svc.load("missing").is_err());
    }
}
