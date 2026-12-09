//! The work around one anchor (`WorkGraphService::graph`): the nodes within one or two typed relations of it, every
//! relation with where it comes from, the anchor's home row, and the hard cases the grouping rules decided. Only typed
//! relations are edges (a pr-link, a project's resource, a session's project or parent, a pull request's head and base,
//! a worktree's project, a run's project and session, the branch a folder has checked out); similar names never are.
use super::service::{WorkGraphService, OWN_PLACE_SESSIONS};
use super::types::{Ambiguity, AmbiguityKind, Anchor, Edge, EdgeSource, HomeRule, Node, NodeKey, NodeKind, Relation, RowKey, WorkGraph};
use crate::places::store::PlaceStore;
use crate::work_items::{ResourceKind, WorkItem, WorkItemKind};
use crate::workflows::store::RunStore;
use crate::workflows::WorkflowRun;
use crate::workspaces::store::WorkspaceStore;
use anyhow::{bail, ensure, Context, Result};
use cockpit_core::refs::{self, Ref};
use cockpit_core::session_links::SessionLinkService;
use cockpit_core::sessions::SessionService;
use cockpit_core::types::WorkItemSource;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// How many of a project's latest runs the graph lists.
const RUNS: u32 = 20;

impl NodeKey {
    pub fn new(kind: NodeKind, id: impl Into<String>) -> Self {
        NodeKey { kind, id: id.into() }
    }

    fn pull_request(repo: &str, number: i64) -> Self {
        NodeKey::new(NodeKind::Pr, format!("{repo}#{number}"))
    }

    fn branch(repo: &str, branch: &str) -> Self {
        NodeKey::new(NodeKind::Branch, format!("{repo}:{branch}"))
    }

    /// `owner/name#123` → (`owner/name`, 123).
    fn repo_number(&self) -> Result<(&str, i64)> {
        let (repo, number) = self.id.rsplit_once('#').with_context(|| format!("{} is not owner/name#number", self.id))?;
        Ok((repo, number.parse().with_context(|| format!("{} is not owner/name#number", self.id))?))
    }

    /// `owner/name:branch` → (`owner/name`, `branch`). Git allows no `:` in a branch name.
    fn repo_branch(&self) -> Result<(&str, &str)> {
        self.id.split_once(':').with_context(|| format!("{} is not owner/name:branch", self.id))
    }
}

/// The graph as it is built: nodes once each, in the order found, and edges once each.
#[derive(Default)]
struct Builder {
    nodes: Vec<Node>,
    index: HashMap<NodeKey, usize>,
    edges: Vec<Edge>,
    seen: HashSet<(NodeKey, NodeKey, Relation)>,
}

impl Builder {
    /// Adds the node; true when it was not there yet.
    fn node(&mut self, node: Node) -> bool {
        if self.index.contains_key(&node.key) {
            return false;
        }
        self.index.insert(node.key.clone(), self.nodes.len());
        self.nodes.push(node);
        true
    }

    fn edge(&mut self, edge: Edge) {
        if self.seen.insert((edge.from.clone(), edge.to.clone(), edge.relation)) {
            self.edges.push(edge);
        }
    }
}

fn edge(from: &NodeKey, to: &NodeKey, relation: Relation, source: EdgeSource) -> Edge {
    Edge { from: from.clone(), to: to.clone(), relation, source, at: None }
}

impl WorkGraphService<'_> {
    /// The work around `anchor`, `depth` (1 or 2) relations out.
    pub fn graph(&self, anchor: &Anchor, depth: u8) -> Result<WorkGraph> {
        ensure!(matches!(depth, 1 | 2), "depth is 1 or 2, not {depth}");
        let start = self.anchor_node(anchor)?;
        let (key, home) = (start.key.clone(), start.home.clone());
        let mut graph = Builder::default();
        graph.node(start);
        let mut frontier = vec![key.clone()];
        for _ in 0..depth {
            let mut next = vec![];
            for at in &frontier {
                for (edge, node) in self.around(at)? {
                    let other = node.key.clone();
                    if graph.node(node) {
                        next.push(other);
                    }
                    graph.edge(edge);
                }
            }
            frontier = next;
        }
        let ambiguities = self.ambiguities(&graph)?;
        Ok(WorkGraph { anchor: key, home, nodes: graph.nodes, edges: graph.edges, ambiguities })
    }

    fn anchor_node(&self, anchor: &Anchor) -> Result<Node> {
        match anchor {
            Anchor::Session(id) => self.session_node(id),
            Anchor::Project(id) => {
                let item = self.store().get(id)?.with_context(|| format!("no project or work item {id}"))?;
                self.item_node(&item)
            }
            Anchor::Url(url) => match refs::parse(url) {
                Some(Ref::GithubPr { repo, number }) => self.pull_request_node(&repo, number),
                Some(Ref::GithubIssue { repo, number }) => {
                    let found = Ref::GithubIssue { repo: repo.clone(), number };
                    let item = self.store().by_url(&found.url())?.with_context(|| format!("{repo}#{number} is not an issue the app tracks"))?;
                    self.item_node(&item)
                }
                Some(Ref::Linear { workspace, identifier }) => Ok(linear_node(&Ref::Linear { workspace, identifier }.url())),
                Some(Ref::Web { .. }) | None => bail!("`{}` is not a GitHub pull request or issue or a Linear ticket", url.trim()),
            },
            Anchor::Branch { repo, branch } => self.branch_node(repo, branch),
            Anchor::Path(path) => {
                let path = std::fs::canonicalize(path).with_context(|| format!("no folder {path}"))?;
                self.worktree_node(&path.to_string_lossy())
            }
        }
    }

    /// The nodes one relation away from `key`, each with that relation.
    fn around(&self, key: &NodeKey) -> Result<Vec<(Edge, Node)>> {
        let mut out = vec![];
        match key.kind {
            NodeKind::Session => {
                let session = SessionService::new(self.db).get(&key.id)?.with_context(|| format!("no session {}", key.id))?;
                if let Some(item) = &session.work_item_id {
                    let project = self.store().get(&self.store().project_of(item)?)?.with_context(|| format!("no work item {item}"))?;
                    let node = self.item_node(&project)?;
                    out.push((edge(key, &node.key, Relation::InProject, EdgeSource::User), node));
                }
                if let Some(parent) = SessionService::new(self.db).parent_of(&key.id)? {
                    let node = self.session_node(&parent)?;
                    out.push((edge(key, &node.key, Relation::ChildOf, EdgeSource::Agent), node));
                }
                for child in (PlaceStore { db: self.db }).children(&key.id)? {
                    let node = self.session_node(&child.id)?;
                    out.push((edge(&node.key, key, Relation::ChildOf, EdgeSource::Agent), node));
                }
                // Its own links (`of_session` rolls up its children's, which are theirs).
                for link in SessionLinkService::new(self.db).of_session(&key.id)?.into_iter().filter(|l| l.session_id == key.id) {
                    let node = self.pull_request_node(&link.repo, link.number)?;
                    out.push((Edge { at: Some(link.first_seen_at), ..edge(key, &node.key, Relation::ActedOn, link.source.into()) }, node));
                }
                if let Some((repo, branch)) = session.cwd.as_deref().map(|cwd| self.places.own_feature_branch(cwd)).transpose()?.flatten() {
                    let node = self.branch_node(&repo, &branch)?;
                    out.push((edge(key, &node.key, Relation::At, EdgeSource::Git), node));
                }
                if let Some(path) = session.workspace_id.as_deref().map(|id| WorkspaceStore { db: self.db }.find(id)).transpose()?.flatten().and_then(|w| w.path) {
                    let node = self.worktree_node(&path)?;
                    out.push((edge(key, &node.key, Relation::At, EdgeSource::Git), node));
                }
            }
            NodeKind::Project | NodeKind::Pr | NodeKind::Issue => {
                let item = self.item_of(key)?;
                if let Some(item) = &item {
                    self.around_project(key, item, &mut out)?;
                    let project = self.store().project_of(&item.id)?;
                    if project != item.id {
                        let project = self.store().get(&project)?.with_context(|| format!("no project {project}"))?;
                        let node = self.item_node(&project)?;
                        out.push((edge(key, &node.key, Relation::MemberOf, EdgeSource::User), node));
                    }
                }
                if key.kind == NodeKind::Pr {
                    let (repo, number) = key.repo_number()?;
                    for link in SessionLinkService::new(self.db).of_pull_request(repo, number)? {
                        let node = self.session_node(&link.session_id)?;
                        out.push((Edge { at: Some(link.first_seen_at), ..edge(&node.key, key, Relation::ActedOn, link.source.into()) }, node));
                    }
                    if let Some(item) = &item {
                        self.around_pull_request(key, item, &mut out)?;
                    }
                }
            }
            NodeKind::LinearIssue => {
                let mut projects = vec![];
                for (project, value) in self.store().resources_of_kind(ResourceKind::Linear)? {
                    if refs::parse(&value).is_some_and(|r| r.url() == key.id) && !projects.contains(&project) {
                        projects.push(project);
                    }
                }
                for project in projects {
                    let project = self.store().get(&project)?.with_context(|| format!("no project {project}"))?;
                    let node = self.item_node(&project)?;
                    out.push((edge(key, &node.key, Relation::MemberOf, EdgeSource::User), node));
                }
            }
            NodeKind::Branch => {
                let (repo, branch) = key.repo_branch()?;
                for pr in self.store().pull_requests_from(repo, branch)? {
                    let node = self.item_node(&pr)?;
                    out.push((edge(key, &node.key, Relation::HeadOf, EdgeSource::Github), node));
                }
                for (session, _, _) in self.own_branches()?.iter().filter(|(_, r, b)| r.eq_ignore_ascii_case(repo) && b == branch) {
                    let node = self.session_node(session)?;
                    out.push((edge(&node.key, key, Relation::At, EdgeSource::Git), node));
                }
                for path in (WorkspaceStore { db: self.db }).list(None)?.into_iter().filter(|w| w.repo.as_deref().is_some_and(|r| r.eq_ignore_ascii_case(repo)) && w.branch.as_deref() == Some(branch)).filter_map(|w| w.path) {
                    let node = self.worktree_node(&path)?;
                    out.push((edge(&node.key, key, Relation::At, EdgeSource::Git), node));
                }
            }
            NodeKind::Worktree => {
                let workspace = WorkspaceStore { db: self.db }.find(&key.id)?;
                if let Some(item) = workspace.as_ref().and_then(|w| w.work_item_id.as_deref()) {
                    let project = self.store().get(&self.store().project_of(item)?)?.with_context(|| format!("no work item {item}"))?;
                    let node = self.item_node(&project)?;
                    out.push((edge(key, &node.key, Relation::WorktreeOf, EdgeSource::User), node));
                }
                if let Some((repo, branch)) = self.places.own_feature_branch(&key.id)? {
                    let node = self.branch_node(&repo, &branch)?;
                    out.push((edge(key, &node.key, Relation::At, EdgeSource::Git), node));
                }
                for session in SessionService::new(self.db).list(None, OWN_PLACE_SESSIONS)? {
                    let in_folder = session.cwd.as_deref().is_some_and(|cwd| std::fs::canonicalize(cwd).is_ok_and(|c| c == Path::new(&key.id)));
                    let in_workspace = workspace.as_ref().is_some_and(|w| session.workspace_id.as_deref() == Some(w.id.as_str()));
                    if in_folder || in_workspace {
                        let node = self.session_node(&session.id)?;
                        out.push((edge(&node.key, key, Relation::At, EdgeSource::Git), node));
                    }
                }
            }
            NodeKind::Run => {
                let run = RunStore { db: self.db }.get(&key.id)?.with_context(|| format!("no run {}", key.id))?;
                if let Some(item) = &run.work_item_id {
                    let project = self.store().get(&self.store().project_of(item)?)?.with_context(|| format!("no work item {item}"))?;
                    let node = self.item_node(&project)?;
                    out.push((edge(key, &node.key, Relation::RunFor, EdgeSource::Agent), node));
                }
                if let Some(session) = &run.session_id {
                    let node = self.session_node(session)?;
                    out.push((edge(key, &node.key, Relation::RanIn, EdgeSource::Agent), node));
                }
            }
            NodeKind::Repo => bail!("the work graph makes no repo nodes, so it cannot walk from {}", key.id),
        }
        Ok(out)
    }

    /// What a work item holds as a project: its sessions, attached pull requests, issues and tickets, worktrees and runs.
    fn around_project(&self, key: &NodeKey, item: &WorkItem, out: &mut Vec<(Edge, Node)>) -> Result<()> {
        let store = self.store();
        for session in SessionService::new(self.db).of_work_item(&item.id)? {
            let node = self.session_node(&session.id)?;
            out.push((edge(&node.key, key, Relation::InProject, EdgeSource::User), node));
        }
        for member in store.members(&item.id)?.into_iter().filter(|m| m.id != item.id) {
            let node = self.item_node(&member)?;
            out.push((edge(&node.key, key, Relation::MemberOf, EdgeSource::User), node));
        }
        for resource in store.resources(&item.id)?.into_iter().filter(|r| r.kind == ResourceKind::Linear) {
            let Some(ticket @ Ref::Linear { .. }) = refs::parse(&resource.value) else { continue };
            let base = linear_node(&ticket.url());
            let node = Node { title: resource.label.clone().unwrap_or_else(|| base.title.clone()), state: resource.state.clone(), ..base };
            out.push((edge(&node.key, key, Relation::MemberOf, EdgeSource::User), node));
        }
        for path in (WorkspaceStore { db: self.db }).list(Some(&item.id))?.into_iter().filter_map(|w| w.path) {
            let node = self.worktree_node(&path)?;
            out.push((edge(&node.key, key, Relation::WorktreeOf, EdgeSource::User), node));
        }
        for run in (RunStore { db: self.db }).of_work_item(&item.id, RUNS)? {
            let node = self.run_node(&run)?;
            out.push((edge(&node.key, key, Relation::RunFor, EdgeSource::Agent), node));
        }
        Ok(())
    }

    /// A tracked pull request's head branch and its stack: the one it is stacked on and the ones stacked on it.
    fn around_pull_request(&self, key: &NodeKey, pr: &WorkItem, out: &mut Vec<(Edge, Node)>) -> Result<()> {
        let store = self.store();
        let (Some(own_repo), Some(head)) = (pr.repo.as_deref(), pr.head_ref.as_deref().filter(|h| !h.is_empty())) else { return Ok(()) };
        let node = self.branch_node(own_repo, head)?;
        out.push((edge(&node.key, key, Relation::HeadOf, EdgeSource::Github), node));
        if let Some(base) = pr.base_ref.as_deref().filter(|b| !b.is_empty()) {
            for under in store.pull_requests_from(own_repo, base)?.into_iter().filter(|p| p.repo.as_deref().is_some_and(|r| r.eq_ignore_ascii_case(own_repo)) && p.id != pr.id) {
                let node = self.item_node(&under)?;
                out.push((edge(key, &node.key, Relation::StackedOn, EdgeSource::Github), node));
            }
        }
        for over in store.pull_requests_onto(own_repo, head)?.into_iter().filter(|p| p.id != pr.id) {
            let node = self.item_node(&over)?;
            out.push((edge(&node.key, key, Relation::StackedOn, EdgeSource::Github), node));
        }
        Ok(())
    }

    /// The tracked work item a project, pull request or issue node is; `None` for a pull request the app does not track.
    fn item_of(&self, key: &NodeKey) -> Result<Option<WorkItem>> {
        match key.kind {
            NodeKind::Project => Ok(Some(self.store().get(&key.id)?.with_context(|| format!("no project {}", key.id))?)),
            NodeKind::Pr => {
                let (repo, number) = key.repo_number()?;
                self.store().by_url(&Ref::GithubPr { repo: repo.to_owned(), number }.url())
            }
            NodeKind::Issue => {
                let (repo, number) = key.repo_number()?;
                self.store().by_url(&Ref::GithubIssue { repo: repo.to_owned(), number }.url())
            }
            kind => bail!("a {kind} node is not a work item"),
        }
    }

    fn session_node(&self, id: &str) -> Result<Node> {
        let session = SessionService::new(self.db).get(id)?.with_context(|| format!("no session {id}"))?;
        Ok(Node {
            key: NodeKey::new(NodeKind::Session, id),
            title: session.title.clone().unwrap_or_else(|| format!("chat {}", id.chars().take(8).collect::<String>())),
            url: None,
            state: Some(session.state.to_string()),
            author: None,
            role: None,
            home: self.session_home(id)?,
        })
    }

    /// A manual project is a `Project`; a GitHub pull request or issue is itself (a project of its own or not).
    fn item_node(&self, item: &WorkItem) -> Result<Node> {
        let key = match (item.source, item.kind, item.repo.as_deref(), item.number) {
            (WorkItemSource::Github, Some(WorkItemKind::Pr), Some(repo), Some(number)) => NodeKey::pull_request(repo, number),
            (WorkItemSource::Github, Some(WorkItemKind::Issue), Some(repo), Some(number)) => NodeKey::new(NodeKind::Issue, format!("{repo}#{number}")),
            (WorkItemSource::Github, ..) => bail!("work item {} is a GitHub item without a kind, repo and number", item.id),
            _ => NodeKey::new(NodeKind::Project, &item.id),
        };
        let home = match key.kind {
            NodeKind::Project => RowKey::item(&self.store().project_of(&item.id)?),
            _ => self.home_of(item, 0)?.0,
        };
        Ok(Node { key, title: item.title.clone(), url: item.url.clone(), state: Some(item.status.to_string()), author: item.author.clone(), role: item.role.map(|r| r.to_string()), home: Some(home) })
    }

    /// A pull request, tracked or not: an untracked one a chat acted on is a node with no row.
    fn pull_request_node(&self, repo: &str, number: i64) -> Result<Node> {
        let url = Ref::GithubPr { repo: repo.to_owned(), number }.url();
        match self.store().by_url(&url)? {
            Some(item) => self.item_node(&item),
            None => Ok(Node { key: NodeKey::pull_request(repo, number), title: format!("{repo}#{number}"), url: Some(url), state: None, author: None, role: None, home: None }),
        }
    }

    /// A branch; its home is the home of the first tracked pull request whose head it is.
    fn branch_node(&self, repo: &str, branch: &str) -> Result<Node> {
        let home = match self.store().pull_requests_from(repo, branch)?.first() {
            Some(pr) => Some(self.home_of(pr, 0)?.0),
            None => None,
        };
        Ok(Node { key: NodeKey::branch(repo, branch), title: format!("{repo}:{branch}"), url: None, state: None, author: None, role: None, home })
    }

    /// A folder (`path` canonical): a worktree the app made, or a session's own folder. Its home is its project's row,
    /// else the home of the pull request on its branch.
    fn worktree_node(&self, path: &str) -> Result<Node> {
        let workspace = WorkspaceStore { db: self.db }.find(path)?;
        let home = match workspace.as_ref().and_then(|w| w.work_item_id.as_deref()) {
            Some(item) => Some(RowKey::item(&self.store().project_of(item)?)),
            None => match self.places.own_feature_branch(path)? {
                Some((repo, branch)) => self.branch_node(&repo, &branch)?.home,
                None => None,
            },
        };
        let branch = workspace.as_ref().and_then(|w| w.branch.clone());
        Ok(Node { key: NodeKey::new(NodeKind::Worktree, path), title: path.to_owned(), url: None, state: branch, author: None, role: None, home })
    }

    fn run_node(&self, run: &WorkflowRun) -> Result<Node> {
        let home = match &run.work_item_id {
            Some(item) => Some(RowKey::item(&self.store().project_of(item)?)),
            None => None,
        };
        Ok(Node { key: NodeKey::new(NodeKind::Run, &run.id), title: format!("{} run", run.workflow), url: None, state: Some(run.status.to_string()), author: None, role: None, home })
    }

    /// The hard cases among the graph's nodes and the rule that decided each.
    fn ambiguities(&self, graph: &Builder) -> Result<Vec<Ambiguity>> {
        let mut out = vec![];
        let links = SessionLinkService::new(self.db);
        for node in &graph.nodes {
            match node.key.kind {
                NodeKind::Pr => {
                    let (repo, number) = node.key.repo_number()?;
                    let mut chats: Vec<String> = vec![];
                    for link in links.of_pull_request(repo, number)? {
                        if !chats.contains(&link.session_id) {
                            chats.push(link.session_id);
                        }
                    }
                    let Some(item) = self.item_of(&node.key)? else {
                        if !chats.is_empty() {
                            let nodes = std::iter::once(node.key.clone()).chain(chats.iter().map(|c| NodeKey::new(NodeKind::Session, c))).collect();
                            out.push(Ambiguity { kind: AmbiguityKind::Untracked, nodes, rule: format!("{repo}#{number} is not tracked by the app: it stays a relation of the chat, with no row, until the user links it") });
                        }
                        continue;
                    };
                    if chats.len() > 1 {
                        let (_, rule) = self.home_of(&item, 0)?;
                        let rule = match rule {
                            HomeRule::SessionLink => format!("the first chat to act on it ({}) is its home; the others show it as also touched", chats[0]),
                            HomeRule::Member => "it is attached to a project, which is its home; the chats that acted on it are references".to_owned(),
                            other => format!("its home is decided by the {other} rule; the chats that acted on it are references"),
                        };
                        let nodes = std::iter::once(node.key.clone()).chain(chats.iter().map(|c| NodeKey::new(NodeKind::Session, c))).collect();
                        out.push(Ambiguity { kind: AmbiguityKind::SeveralChats, nodes, rule });
                    }
                }
                NodeKind::Session => {
                    let own: Vec<_> = links.of_session(&node.key.id)?.into_iter().filter(|l| l.session_id == node.key.id).collect();
                    let repos: HashSet<String> = own.iter().map(|l| l.repo.to_lowercase()).collect();
                    if repos.len() > 1 {
                        let nodes = std::iter::once(node.key.clone()).chain(own.iter().map(|l| NodeKey::pull_request(&l.repo, l.number))).collect();
                        out.push(Ambiguity { kind: AmbiguityKind::ManyRepos, nodes, rule: "its pull requests in every repo home to it (or its project or parent chat); make it a project only if the user wants one".to_owned() });
                    }
                }
                NodeKind::Branch => {
                    let (repo, branch) = node.key.repo_branch()?;
                    let twins: Vec<NodeKey> = graph.nodes.iter().filter(|n| n.key.kind == NodeKind::Branch && n.key.repo_branch().is_ok_and(|(r, b)| b == branch && !r.eq_ignore_ascii_case(repo))).map(|n| n.key.clone()).collect();
                    // Said once, by the first of them.
                    if !twins.is_empty() && twins.iter().all(|t| graph.index[t] > graph.index[&node.key]) {
                        let nodes = std::iter::once(node.key.clone()).chain(twins).collect();
                        out.push(Ambiguity { kind: AmbiguityKind::SameBranchName, nodes, rule: format!("`{branch}` in two repos is not a relation: neither is stacked on or grouped with the other") });
                    }
                }
                _ => {}
            }
        }
        Ok(out)
    }
}

fn linear_node(url: &str) -> Node {
    let title = match refs::parse(url) {
        Some(Ref::Linear { identifier, .. }) => identifier,
        _ => url.to_owned(),
    };
    Node { key: NodeKey::new(NodeKind::LinearIssue, url), title, url: Some(url.to_owned()), state: None, author: None, role: None, home: None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_db;
    use crate::work_graph::service::tests::{git, link, pr, session};
    use crate::work_items::store::WorkItemStore;
    use crate::work_items::WorkItemService;
    use crate::workspaces::service::tests::temp_repo;
    use cockpit_core::types::SessionOrigin;
    use cockpit_core::Db;

    fn key(kind: NodeKind, id: &str) -> NodeKey {
        NodeKey::new(kind, id)
    }

    fn has_edge(graph: &WorkGraph, from: &NodeKey, to: &NodeKey, relation: Relation, source: EdgeSource) -> bool {
        graph.edges.iter().any(|e| &e.from == from && &e.to == to && e.relation == relation && e.source == source)
    }

    fn kinds(graph: &WorkGraph) -> Vec<AmbiguityKind> {
        graph.ambiguities.iter().map(|a| a.kind).collect()
    }

    /// The spec's real cases: "Agent Speed Up" (one chat, server#7164 and site#1091 on the same branch name), server#7169
    /// (two chats, the opener is home), a project holding a pull request and a Linear ticket, a stack, an untracked PR.
    fn real_cases(db: &Db, scratch: &Path) -> String {
        for (id, origin) in [("chat", SessionOrigin::Terminal), ("other", SessionOrigin::Terminal), ("in-project", SessionOrigin::App)] {
            session(db, id, &scratch.join(id), origin);
        }
        pr(db, "server7164", "acme/server", 7164, "andrew/speed", "main");
        pr(db, "site1091", "acme/site", 1091, "andrew/speed", "main");
        pr(db, "server7169", "acme/server", 7169, "fix/x", "main");
        pr(db, "stacked", "acme/server", 4, "andrew/speed-2", "andrew/speed");
        link(db, "chat", "acme/server", 7164, "2026-03-01T10:00:00Z");
        link(db, "chat", "acme/site", 1091, "2026-03-01T11:00:00Z");
        link(db, "other", "acme/server", 7169, "2026-03-02T09:00:00Z");
        link(db, "chat", "acme/server", 7169, "2026-03-02T10:00:00Z");
        link(db, "chat", "acme/server", 9999, "2026-03-02T11:00:00Z");
        let project = WorkItemService::new(db).create("Login").unwrap();
        SessionService::new(db).set_work_item("in-project", Some(&project.id)).unwrap();
        pr(db, "proj3", "acme/server", 3, "login", "main");
        link(db, "in-project", "acme/server", 3, "2026-03-03T10:00:00Z");
        pr(db, "member", "acme/server", 8, "login-2", "main");
        WorkItemStore { db }.attach(&project.id, "member", "https://github.com/acme/server/pull/8").unwrap();
        WorkItemStore { db }.add_resource(&project.id, ResourceKind::Linear, "https://linear.app/acme/issue/ENG-12/login-speed", Some("Login speed"), false, None).unwrap();
        project.id
    }

    #[test]
    fn a_chat_with_pull_requests_in_two_repos_is_their_home_and_says_so() {
        let (dir, db) = test_db();
        let scratch = dir.path().join("scratch");
        real_cases(&db, &scratch);
        let graph = WorkGraphService::new(&db, scratch.clone()).graph(&Anchor::Session("chat".into()), 1).unwrap();
        let chat = key(NodeKind::Session, "chat");
        assert_eq!(graph.anchor, chat);
        assert_eq!(graph.home, Some(RowKey::session("chat")));
        for pr in ["acme/server#7164", "acme/site#1091", "acme/server#7169", "acme/server#9999"] {
            assert!(has_edge(&graph, &chat, &key(NodeKind::Pr, pr), Relation::ActedOn, EdgeSource::Transcript), "{pr}");
        }
        let at = graph.edges.iter().find(|e| e.to.id == "acme/server#7164").unwrap().at.clone();
        assert_eq!(at.as_deref(), Some("2026-03-01T10:00:00Z"));
        let node = |id: &str| graph.nodes.iter().find(|n| n.key.id == id).unwrap().clone();
        assert_eq!(node("acme/site#1091").home, Some(RowKey::session("chat")));
        assert_eq!(node("acme/server#7169").home, Some(RowKey::session("other")), "the opener is its home");
        assert_eq!(node("acme/server#9999").home, None, "an untracked pull request has no row");
        assert_eq!(kinds(&graph), [AmbiguityKind::ManyRepos, AmbiguityKind::SeveralChats, AmbiguityKind::Untracked]);

        // Two relations out: the branches, and `andrew/speed` in two repos is said to be no relation.
        let deeper = WorkGraphService::new(&db, scratch).graph(&Anchor::Session("chat".into()), 2).unwrap();
        assert!(has_edge(&deeper, &key(NodeKind::Branch, "acme/site:andrew/speed"), &key(NodeKind::Pr, "acme/site#1091"), Relation::HeadOf, EdgeSource::Github));
        assert!(has_edge(&deeper, &key(NodeKind::Pr, "acme/server#4"), &key(NodeKind::Pr, "acme/server#7164"), Relation::StackedOn, EdgeSource::Github));
        assert!(has_edge(&deeper, &key(NodeKind::Session, "other"), &key(NodeKind::Pr, "acme/server#7169"), Relation::ActedOn, EdgeSource::Transcript));
        assert!(kinds(&deeper).contains(&AmbiguityKind::SameBranchName));
    }

    #[test]
    fn a_pull_request_two_chats_touched_homes_to_the_opener() {
        let (dir, db) = test_db();
        let scratch = dir.path().join("scratch");
        real_cases(&db, &scratch);
        let graph = WorkGraphService::new(&db, scratch).graph(&Anchor::Url("https://github.com/acme/server/pull/7169/files".into()), 1).unwrap();
        let pr = key(NodeKind::Pr, "acme/server#7169");
        assert_eq!((graph.anchor.clone(), graph.home.clone()), (pr.clone(), Some(RowKey::session("other"))));
        assert!(has_edge(&graph, &key(NodeKind::Session, "other"), &pr, Relation::ActedOn, EdgeSource::Transcript));
        assert!(has_edge(&graph, &key(NodeKind::Session, "chat"), &pr, Relation::ActedOn, EdgeSource::Transcript));
        assert!(has_edge(&graph, &key(NodeKind::Branch, "acme/server:fix/x"), &pr, Relation::HeadOf, EdgeSource::Github));
        let several = graph.ambiguities.iter().find(|a| a.kind == AmbiguityKind::SeveralChats).unwrap();
        assert!(several.rule.contains("(other) is its home"), "{}", several.rule);
    }

    #[test]
    fn a_project_holds_its_chats_pull_requests_and_tickets() {
        let (dir, db) = test_db();
        let scratch = dir.path().join("scratch");
        let project = real_cases(&db, &scratch);
        let p = key(NodeKind::Project, &project);
        let graph = WorkGraphService::new(&db, scratch.clone()).graph(&Anchor::Project(project.clone()), 2).unwrap();
        assert_eq!((graph.anchor.clone(), graph.home.clone()), (p.clone(), Some(RowKey::item(&project))));
        assert!(has_edge(&graph, &key(NodeKind::Session, "in-project"), &p, Relation::InProject, EdgeSource::User));
        assert!(has_edge(&graph, &key(NodeKind::Pr, "acme/server#8"), &p, Relation::MemberOf, EdgeSource::User));
        let ticket = key(NodeKind::LinearIssue, "https://linear.app/acme/issue/ENG-12");
        assert!(has_edge(&graph, &ticket, &p, Relation::MemberOf, EdgeSource::User));
        assert_eq!(graph.nodes.iter().find(|n| n.key == ticket).unwrap().title, "Login speed");
        // Its chat's pull request, two relations out, homes here.
        assert!(has_edge(&graph, &key(NodeKind::Session, "in-project"), &key(NodeKind::Pr, "acme/server#3"), Relation::ActedOn, EdgeSource::Transcript));
        assert_eq!(graph.nodes.iter().find(|n| n.key.id == "acme/server#3").unwrap().home, Some(RowKey::item(&project)));

        // From the ticket: the project that holds it; a ticket is no row.
        let from_ticket = WorkGraphService::new(&db, scratch.clone()).graph(&Anchor::Url("https://linear.app/acme/issue/ENG-12".into()), 1).unwrap();
        assert_eq!((from_ticket.anchor.clone(), from_ticket.home.clone()), (ticket.clone(), None));
        assert!(has_edge(&from_ticket, &ticket, &p, Relation::MemberOf, EdgeSource::User));

        // From a pull request attached to it: member of the project, which is its home.
        let from_pr = WorkGraphService::new(&db, scratch.clone()).graph(&Anchor::Url("https://github.com/acme/server/pull/8".into()), 1).unwrap();
        assert_eq!(from_pr.home, Some(RowKey::item(&project)));
        assert!(has_edge(&from_pr, &key(NodeKind::Pr, "acme/server#8"), &p, Relation::MemberOf, EdgeSource::User));

        assert!(WorkGraphService::new(&db, scratch.clone()).graph(&Anchor::Project(project.clone()), 3).is_err(), "depth is 1 or 2");
        assert!(WorkGraphService::new(&db, scratch).graph(&Anchor::Url("https://example.com/x".into()), 1).is_err(), "a web page is no anchor");
    }

    #[test]
    fn a_branch_leads_to_its_pull_request_and_the_stack_on_it() {
        let (dir, db) = test_db();
        let scratch = dir.path().join("scratch");
        real_cases(&db, &scratch);
        let branch = key(NodeKind::Branch, "acme/server:andrew/speed");
        let graph = WorkGraphService::new(&db, scratch).graph(&Anchor::Branch { repo: "acme/server".into(), branch: "andrew/speed".into() }, 2).unwrap();
        assert_eq!((graph.anchor.clone(), graph.home.clone()), (branch.clone(), Some(RowKey::session("chat"))));
        assert!(has_edge(&graph, &branch, &key(NodeKind::Pr, "acme/server#7164"), Relation::HeadOf, EdgeSource::Github));
        assert!(has_edge(&graph, &key(NodeKind::Pr, "acme/server#4"), &key(NodeKind::Pr, "acme/server#7164"), Relation::StackedOn, EdgeSource::Github));
        assert!(!graph.nodes.iter().any(|n| n.key.id == "acme/site#1091"), "the same branch name in another repo is not this branch");
    }

    #[test]
    fn a_folder_leads_to_the_chat_in_it_and_the_pull_request_on_its_branch() {
        let (dir, db) = test_db();
        let repo = temp_repo(dir.path());
        git(&repo, &["remote", "add", "origin", "https://github.com/o/app.git"]);
        git(&repo, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/trunk"]);
        let a = dir.path().join("a");
        git(&repo, &["worktree", "add", "-q", "-b", "feat/a", a.to_str().unwrap()]);
        session(&db, "in-a", &a, SessionOrigin::Terminal);
        pr(&db, "pa", "o/app", 1, "feat/a", "trunk");
        let graph = WorkGraphService::new(&db, dir.path().join("scratch")).graph(&Anchor::Path(a.to_str().unwrap().into()), 2).unwrap();
        let folder = key(NodeKind::Worktree, &std::fs::canonicalize(&a).unwrap().to_string_lossy());
        let branch = key(NodeKind::Branch, "o/app:feat/a");
        assert_eq!((graph.anchor.clone(), graph.home.clone()), (folder.clone(), Some(RowKey::session("in-a"))));
        assert!(has_edge(&graph, &folder, &branch, Relation::At, EdgeSource::Git));
        assert!(has_edge(&graph, &key(NodeKind::Session, "in-a"), &folder, Relation::At, EdgeSource::Git));
        assert!(has_edge(&graph, &branch, &key(NodeKind::Pr, "o/app#1"), Relation::HeadOf, EdgeSource::Github));
        assert!(has_edge(&graph, &key(NodeKind::Session, "in-a"), &branch, Relation::At, EdgeSource::Git));
    }
}
