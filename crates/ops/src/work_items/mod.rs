//! Work items: the `work_items` rows GitHub sync fills, plus manual ones promoted from a session.
pub mod host;
pub mod notes;
pub mod service;
pub mod store;
pub mod types;

pub use host::ProjectHost;
pub use notes::ProjectNotes;
pub use service::{Cleanup, KeptWorktree, SessionMessenger, WorkItemService};
pub use types::{ActivityItem, Check, CheckOutcome, CheckSource, ChecksOutcome, ChecksSummary, MergeState, Mergeable, NewProject, ProjectPatch, ProjectResource, ResourceKind, StartedWork, WorkIntent, WorkItem, WorkItemKind, WorkItemStatus};
