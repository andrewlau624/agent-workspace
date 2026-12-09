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
