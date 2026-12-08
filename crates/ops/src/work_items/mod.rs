//! Work items: the `work_items` rows GitHub sync fills, plus manual ones promoted from a session.
pub mod notes;
pub mod service;
pub mod store;
pub mod types;

pub use notes::ProjectNotes;
pub use service::{Cleanup, KeptWorktree, SessionMessenger, SessionStarter, StartRequest, WorkItemService};
pub use types::{ActivityItem, Check, NewProject, ProjectPatch, ProjectResource, ResourceKind, SessionBrief, SessionPlace, StartedWork, WorkIntent, WorkItem, WorkItemKind, WorkItemStatus};
