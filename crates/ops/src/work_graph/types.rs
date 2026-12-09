use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

cockpit_core::text_enum!(
    /// What a row of Home is: a project (a manual one, or an issue or pull request that is its own) or a chat with no project.
    RowKind { Item, Session }
);

cockpit_core::text_enum!(
    /// Which rule gave a pull request or issue its home (`WorkGraphService::home`), first that applies:
    /// `Member`: attached to a project; `SessionLink`: the first chat that acted on it (its transcript's pr-link);
    /// `OwnPlace`: its head branch is checked out in a chat's own folder, off the default branch; `Stack`: it is stacked on
    /// a tracked pull request of the same repo, whose home it takes; `Itself`: none of those.
    HomeRule { Member, SessionLink, OwnPlace, Stack, Itself }
);

/// A row of Home, as the UI keys it (`item:<id>`, `session:<id>`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RowKey {
    pub kind: RowKind,
    pub id: String,
}

impl RowKey {
    pub fn item(id: &str) -> Self {
        RowKey { kind: RowKind::Item, id: id.to_owned() }
    }

    pub fn session(id: &str) -> Self {
        RowKey { kind: RowKind::Session, id: id.to_owned() }
    }
}

/// Where a tracked pull request or issue shows: its one home row, and the other chats that acted on it (shown there as
/// "also touched", never merged).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemHome {
    pub work_item_id: String,
    pub home: RowKey,
    pub rule: HomeRule,
    /// Chats with another home that acted on it (their pr-links), first to act first.
    pub also_touched: Vec<String>,
}

/// A Linear ticket shown on a row: one of the project's sources, or one found for a chat outside projects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RowTicket {
    pub row: RowKey,
    /// `ENG-123`, when the URL names one.
    pub identifier: Option<String>,
    pub url: String,
    pub title: String,
    pub state: Option<String>,
}

/// Everything Home groups by: each tracked pull request's and issue's home, and the tickets of the rows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkRows {
    pub homes: Vec<ItemHome>,
    pub tickets: Vec<RowTicket>,
}

cockpit_core::text_enum!(
    /// What a node of the work graph is. A project that is a pull request or issue of its own is that `Pr` or `Issue`.
    NodeKind { Project, Session, Pr, Issue, LinearIssue, Branch, Worktree, Repo, Run }
);

cockpit_core::text_enum!(
    /// How two nodes relate (`from` → `to`): a session `InProject` a project; a pull request, issue or ticket `MemberOf`
    /// a project; a session `ActedOn` a pull request (its transcript's pr-link, or the user's link); a branch `HeadOf` a
    /// pull request; a pull request `StackedOn` the one whose head is its base; `Closes` / `AttachedTo` (a pull request to
    /// an issue / a Linear ticket); a session `ChildOf` / `ForkOf` the one that started it; a run `RunFor` a project and
    /// `RanIn` its session; a worktree `WorktreeOf` a project; a session or worktree `At` the branch its own folder has
    /// checked out (or the worktree the session runs in).
    Relation { InProject, MemberOf, ActedOn, HeadOf, StackedOn, Closes, AttachedTo, ChildOf, ForkOf, RunFor, RanIn, WorktreeOf, At }
);

cockpit_core::text_enum!(
    /// Where an edge comes from: what the user (or an agent, `Agent`: a session it started, a run it made) linked, a
    /// chat's transcript, GitHub's or Linear's own data, or git.
    EdgeSource { User, Agent, Transcript, Github, Linear, Git }
);

impl From<cockpit_core::session_links::LinkSource> for EdgeSource {
    fn from(source: cockpit_core::session_links::LinkSource) -> Self {
        match source {
            cockpit_core::session_links::LinkSource::Transcript => EdgeSource::Transcript,
            cockpit_core::session_links::LinkSource::User => EdgeSource::User,
        }
    }
}

cockpit_core::text_enum!(
    /// A case the grouping rules decide that a reader could get wrong: one pull request several chats acted on, one chat
    /// with pull requests in several repos, a chat's pull request the app does not track, one branch name in two repos.
    AmbiguityKind { SeveralChats, ManyRepos, Untracked, SameBranchName }
);

/// A node: its kind and its id within the kind (a session's or project's id, `owner/name#123` for a pull request or
/// issue, a Linear ticket's URL, `owner/name:branch` for a branch, a worktree's folder, a run's id).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NodeKey {
    pub kind: NodeKind,
    pub id: String,
}

/// A node of the graph, as the reader needs it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub key: NodeKey,
    pub title: String,
    pub url: Option<String>,
    /// A pull request's or issue's status, a session's state, a ticket's state, a run's status.
    pub state: Option<String>,
    /// A pull request's or issue's author (GitHub login).
    pub author: Option<String>,
    /// How the user relates to a tracked pull request or issue (`author`, `review`, ...).
    pub role: Option<String>,
    /// The row of Home it shows on, when it has one.
    pub home: Option<RowKey>,
}

/// A typed relation between two nodes, where it comes from and since when.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Edge {
    pub from: NodeKey,
    pub to: NodeKey,
    pub relation: Relation,
    pub source: EdgeSource,
    /// When it was first seen (a pr-link's record time), when known.
    pub at: Option<String>,
}

/// A hard case in the graph and the rule that decided it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ambiguity {
    pub kind: AmbiguityKind,
    pub nodes: Vec<NodeKey>,
    /// The rule applied, said for the reader.
    pub rule: String,
}

/// What `WorkGraphService::graph` starts from: one of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Anchor {
    Session(String),
    /// A project, or a pull request or issue that is one, by work item id.
    Project(String),
    /// A GitHub pull request or issue, or a Linear ticket (`cockpit_core::refs::parse`).
    Url(String),
    Branch { repo: String, branch: String },
    /// A folder: a worktree, a clone, a session's own folder.
    Path(String),
}

/// The work around an anchor: what it is, its home row, the nodes within `depth` relations of it, the relations, and
/// the hard cases among them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkGraph {
    pub anchor: NodeKey,
    /// The anchor's row on Home; `None` when it has none (a ticket, an untracked pull request, a branch with none).
    pub home: Option<RowKey>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub ambiguities: Vec<Ambiguity>,
}

/// A row of Home as a survey lists it (`WorkGraphService::row_list`): what it is, its chats, the pull requests and issues
/// whose home it is (`owner/name#123`), its tickets, and whether anything in it is still going.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub key: RowKey,
    pub title: String,
    /// Session ids, the row's own first.
    pub sessions: Vec<String>,
    pub prs: Vec<NodeKey>,
    pub tickets: Vec<RowTicket>,
    /// An open project, pull request or issue, or a chat that has not ended.
    pub live: bool,
}

/// Two things to link or unlink (`WorkGraphService::link` / `unlink`), one of the pairs the user may change: a chat and
/// a project; a pull request, issue or Linear ticket and a project; a chat and a pull request it worked on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkPair {
    SessionProject { session: String, project: String },
    ItemProject { url: String, project: String },
    SessionPullRequest { session: String, url: String },
}

impl LinkPair {
    /// The pair named by exactly two of a session id, a project id and a URL.
    pub fn from_ends(session: Option<String>, project: Option<String>, url: Option<String>) -> anyhow::Result<Self> {
        match (session, project, url) {
            (Some(session), Some(project), None) => Ok(LinkPair::SessionProject { session, project }),
            (None, Some(project), Some(url)) => Ok(LinkPair::ItemProject { url, project }),
            (Some(session), None, Some(url)) => Ok(LinkPair::SessionPullRequest { session, url }),
            _ => anyhow::bail!("name exactly two of a session, a project and a URL"),
        }
    }
}
