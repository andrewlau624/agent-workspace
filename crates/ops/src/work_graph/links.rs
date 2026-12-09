//! Changing the grouping by hand (`WorkGraphService::link` / `unlink`), one typed relation at a time, through the
//! service that owns it: a chat's project (`WorkItemService::promote`, `SessionService::set_work_item`), a project's
//! resources (`WorkItemService::add_resource` / `remove_resource`), a chat's pull request links (`SessionLinkService`,
//! source `User`, and `detach`). And the survey of every row (`row_list`).
use super::service::WorkGraphService;
use super::types::{Edge, EdgeSource, LinkPair, NodeKey, NodeKind, Relation, Row, RowKey, RowKind};
use crate::work_items::{ResourceKind, WorkItemKind, WorkItemService, WorkItemStatus};
use anyhow::{bail, ensure, Context, Result};
use cockpit_core::refs::{self, Ref};
use cockpit_core::session_links::{LinkSource, SessionLinkService};
use cockpit_core::sessions::SessionService;
use cockpit_core::types::{SessionOrigin, SessionState, WorkItemSource};
use std::collections::HashMap;

/// How many recent chats the survey reads.
const ROW_SESSIONS: u32 = 500;

/// The node a URL names, and the resource kind a project holds it as.
fn url_node(url: &str) -> Result<(NodeKey, ResourceKind)> {
    match refs::parse(url) {
        Some(Ref::GithubPr { repo, number }) => Ok((NodeKey::new(NodeKind::Pr, format!("{repo}#{number}")), ResourceKind::Github)),
        Some(Ref::GithubIssue { repo, number }) => Ok((NodeKey::new(NodeKind::Issue, format!("{repo}#{number}")), ResourceKind::Github)),
        Some(found @ Ref::Linear { .. }) => Ok((NodeKey::new(NodeKind::LinearIssue, found.url()), ResourceKind::Linear)),
        Some(Ref::Web { .. }) | None => bail!("`{}` is not a GitHub pull request or issue or a Linear ticket", url.trim()),
    }
}

fn user_edge(from: NodeKey, to: NodeKey, relation: Relation) -> Edge {
    Edge { from, to, relation, source: EdgeSource::User, at: None }
}

impl WorkGraphService<'_> {
    /// Makes the relation the pair names; returns it.
    pub fn link(&self, pair: &LinkPair) -> Result<Edge> {
        match pair {
            LinkPair::SessionProject { session, project } => {
                let project = WorkItemService::new(self.db).promote(session, "", Some(project))?;
                Ok(user_edge(NodeKey::new(NodeKind::Session, session), self.project_key(&project.id)?, Relation::InProject))
            }
            LinkPair::ItemProject { url, project } => {
                let (node, kind) = url_node(url)?;
                let project_id = self.store().project_of(project)?;
                WorkItemService::new(self.db).add_resource(&project_id, kind, url, None, false)?;
                Ok(user_edge(node, self.project_key(&project_id)?, Relation::MemberOf))
            }
            LinkPair::SessionPullRequest { session, url } => {
                SessionService::new(self.db).get(session)?.with_context(|| format!("no session {session}"))?;
                let (node, _) = url_node(url)?;
                ensure!(node.kind == NodeKind::Pr, "a chat is linked to a pull request, and `{}` is not one", url.trim());
                let link = SessionLinkService::new(self.db).record(session, url, LinkSource::User, None)?;
                Ok(Edge { at: Some(link.first_seen_at), ..user_edge(NodeKey::new(NodeKind::Session, session), node, Relation::ActedOn) })
            }
        }
    }

    /// Takes off the relation the pair names; returns the one taken off. Fails when there is no such relation.
    pub fn unlink(&self, pair: &LinkPair) -> Result<Edge> {
        match pair {
            LinkPair::SessionProject { session, project } => {
                let sessions = SessionService::new(self.db);
                let row = sessions.get(session)?.with_context(|| format!("no session {session}"))?;
                let project_id = self.store().project_of(project)?;
                let current = row.work_item_id.as_deref().map(|item| self.store().project_of(item)).transpose()?;
                ensure!(current.as_deref() == Some(project_id.as_str()), "session {session} is not in project {project_id}");
                sessions.set_work_item(session, None)?;
                Ok(user_edge(NodeKey::new(NodeKind::Session, session), self.project_key(&project_id)?, Relation::InProject))
            }
            LinkPair::ItemProject { url, project } => {
                let (node, kind) = url_node(url)?;
                let project_id = self.store().project_of(project)?;
                let canonical = refs::parse(url).map(|r| r.url());
                let resource = self.store().resources(&project_id)?.into_iter().find(|r| r.kind == kind && refs::parse(&r.value).map(|v| v.url()) == canonical);
                let resource = resource.with_context(|| format!("project {project_id} does not hold {}", url.trim()))?;
                WorkItemService::new(self.db).remove_resource(&resource.id)?;
                Ok(user_edge(node, self.project_key(&project_id)?, Relation::MemberOf))
            }
            LinkPair::SessionPullRequest { session, url } => {
                let Some(Ref::GithubPr { repo, number }) = refs::parse(url) else { bail!("`{}` is not a GitHub pull request link", url.trim()) };
                SessionLinkService::new(self.db).detach(session, &repo, number)?;
                Ok(user_edge(NodeKey::new(NodeKind::Session, session), NodeKey::new(NodeKind::Pr, format!("{repo}#{number}")), Relation::ActedOn))
            }
        }
    }

    /// A project's node key: a manual project, or the pull request or issue that is one.
    fn project_key(&self, id: &str) -> Result<NodeKey> {
        let item = self.store().get(id)?.with_context(|| format!("no project {id}"))?;
        Ok(match (item.source, item.kind, item.repo.as_deref(), item.number) {
            (WorkItemSource::Github, Some(WorkItemKind::Pr), Some(repo), Some(number)) => NodeKey::new(NodeKind::Pr, format!("{repo}#{number}")),
            (WorkItemSource::Github, Some(WorkItemKind::Issue), Some(repo), Some(number)) => NodeKey::new(NodeKind::Issue, format!("{repo}#{number}")),
            (WorkItemSource::Github, ..) => bail!("work item {id} is a GitHub item without a kind, repo and number"),
            _ => NodeKey::new(NodeKind::Project, id),
        })
    }

    /// Every row of Home: each project (manual, or a pull request or issue of its own) and each chat with no project
    /// (`session_home`), with its chats, the pull requests and issues whose home it is, and its tickets; only the live
    /// ones unless `include_done`. Rows by their most recently started chat, then projects with no chat, then pull
    /// requests and issues that are their own row.
    pub fn row_list(&self, include_done: bool) -> Result<Vec<Row>> {
        let store = self.store();
        let work = self.rows()?;
        let mut rows: Vec<Row> = vec![];
        let mut at: HashMap<RowKey, usize> = HashMap::new();
        let mut row = |key: &RowKey, rows: &mut Vec<Row>| -> Result<usize> {
            if let Some(i) = at.get(key) {
                return Ok(*i);
            }
            let (title, live) = match key.kind {
                RowKind::Item => {
                    let item = store.get(&key.id)?.with_context(|| format!("no work item {}", key.id))?;
                    (item.title, item.status == WorkItemStatus::Open)
                }
                RowKind::Session => {
                    let session = SessionService::new(self.db).get(&key.id)?.with_context(|| format!("no session {}", key.id))?;
                    (session.title.unwrap_or_else(|| format!("chat {}", key.id.chars().take(8).collect::<String>())), false)
                }
            };
            rows.push(Row { key: key.clone(), title, sessions: vec![], prs: vec![], tickets: vec![], live });
            at.insert(key.clone(), rows.len() - 1);
            Ok(rows.len() - 1)
        };
        let mut sessions = SessionService::new(self.db).list(None, ROW_SESSIONS)?;
        sessions.sort_by(|a, b| b.started_at.cmp(&a.started_at).then_with(|| a.id.cmp(&b.id)));
        for session in sessions.iter().filter(|s| s.origin != SessionOrigin::Workflow || s.work_item_id.is_some()) {
            let Some(home) = self.session_home(&session.id)? else { continue };
            let i = row(&home, &mut rows)?;
            rows[i].sessions.push(session.id.clone());
            rows[i].live |= !matches!(session.state, SessionState::Done | SessionState::Failed);
        }
        for item in store.list(false)?.into_iter().filter(|i| i.source == WorkItemSource::Manual && i.parent_id.is_none()) {
            row(&RowKey::item(&item.id), &mut rows)?;
        }
        for home in &work.homes {
            let item = store.get(&home.work_item_id)?.with_context(|| format!("no work item {}", home.work_item_id))?;
            let (Some(kind), Some(repo), Some(number)) = (item.kind, item.repo.as_deref(), item.number) else { continue };
            let i = row(&home.home, &mut rows)?;
            let node = if kind == WorkItemKind::Pr { NodeKind::Pr } else { NodeKind::Issue };
            rows[i].prs.push(NodeKey::new(node, format!("{repo}#{number}")));
            rows[i].live |= item.status == WorkItemStatus::Open;
        }
        for ticket in work.tickets {
            if let Some(i) = at.get(&ticket.row) {
                rows[*i].tickets.push(ticket);
            }
        }
        rows.retain(|r| include_done || r.live);
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_db;
    use crate::work_graph::service::tests::{link, pr, session};

    #[test]
    fn each_allowed_pair_links_and_unlinks_through_its_owner() {
        let (dir, db) = test_db();
        let scratch = dir.path().join("scratch");
        let graph = || WorkGraphService::new(&db, scratch.clone());
        session(&db, "chat", &scratch.join("chat"), SessionOrigin::Terminal);
        session(&db, "other", &scratch.join("other"), SessionOrigin::Terminal);
        pr(&db, "server7169", "acme/server", 7169, "fix/x", "main");
        link(&db, "other", "acme/server", 7169, "2026-03-02T09:00:00Z");
        let project = WorkItemService::new(&db).create("Login").unwrap();
        let pair = |s: Option<&str>, p: Option<&str>, u: Option<&str>| LinkPair::from_ends(s.map(Into::into), p.map(Into::into), u.map(Into::into)).unwrap();
        let url = "https://github.com/acme/server/pull/7169";

        // A chat touched a PR whose home is another chat: the user links it here instead, then takes the other's off.
        let edge = graph().link(&pair(Some("chat"), None, Some(url))).unwrap();
        assert_eq!((edge.relation, edge.source, edge.to.id.as_str()), (Relation::ActedOn, EdgeSource::User, "acme/server#7169"));
        graph().unlink(&pair(Some("other"), None, Some(url))).unwrap();
        assert_eq!(graph().home("server7169").unwrap().0, RowKey::session("chat"));
        assert!(graph().unlink(&pair(Some("other"), None, Some(url))).is_err(), "already off");

        // The chat into the project: its PR follows. Out again.
        graph().link(&pair(Some("chat"), Some(&project.id), None)).unwrap();
        assert_eq!(graph().home("server7169").unwrap().0, RowKey::item(&project.id));
        assert_eq!(graph().row_list(false).unwrap().iter().find(|r| r.key == RowKey::item(&project.id)).unwrap().sessions, ["chat"]);
        graph().unlink(&pair(Some("chat"), Some(&project.id), None)).unwrap();
        assert!(graph().unlink(&pair(Some("chat"), Some(&project.id), None)).is_err(), "not in it any more");

        // The PR and a ticket onto the project, and off.
        let edge = graph().link(&pair(None, Some(&project.id), Some(url))).unwrap();
        assert_eq!((edge.relation, edge.to), (Relation::MemberOf, NodeKey::new(NodeKind::Project, &project.id)));
        assert_eq!(graph().home("server7169").unwrap().0, RowKey::item(&project.id));
        graph().link(&pair(None, Some(&project.id), Some("https://linear.app/acme/issue/ENG-12/login"))).unwrap();
        let rows = graph().row_list(false).unwrap();
        let row = rows.iter().find(|r| r.key == RowKey::item(&project.id)).unwrap();
        assert_eq!((row.prs.clone(), row.tickets.iter().map(|t| t.identifier.clone()).collect::<Vec<_>>()), (vec![NodeKey::new(NodeKind::Pr, "acme/server#7169")], vec![Some("ENG-12".to_owned())]));
        graph().unlink(&pair(None, Some(&project.id), Some("https://linear.app/acme/issue/ENG-12"))).unwrap();
        graph().unlink(&pair(None, Some(&project.id), Some(url))).unwrap();
        assert_eq!(graph().home("server7169").unwrap().0, RowKey::session("chat"));

        // Pairs outside the three are refused.
        assert!(LinkPair::from_ends(Some("chat".into()), Some(project.id.clone()), Some(url.into())).is_err());
        assert!(graph().link(&pair(Some("chat"), None, Some("https://linear.app/acme/issue/ENG-12"))).is_err(), "a chat links to pull requests only");
    }
}
