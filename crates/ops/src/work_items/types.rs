use cockpit_core::types::WorkItemSource;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

cockpit_core::text_enum!(WorkItemKind { Issue, Pr });
cockpit_core::text_enum!(WorkItemStatus { Open, Closed, Merged, Done });

/// One `work_items` row.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkItem {
    pub id: String,
    pub source: WorkItemSource,
    /// `None` for manual items.
    pub kind: Option<WorkItemKind>,
    pub title: String,
    pub url: Option<String>,
    /// `owner/name`.
    pub repo: Option<String>,
    pub number: Option<i64>,
    pub status: WorkItemStatus,
    pub created_at: String,
    pub updated_at: String,
}

/// The latest result of one CI check on a pull request, as GitHub events reported it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Check {
    pub name: String,
    /// GitHub's conclusion: `success`, `failure`, `cancelled`, `skipped`, ...
    pub conclusion: String,
    pub url: Option<String>,
    pub completed_at: String,
}
