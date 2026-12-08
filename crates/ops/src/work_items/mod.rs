//! Work items: the `work_items` rows GitHub sync fills, plus manual ones promoted from a session.
pub mod host;
pub mod service;
pub mod store;
pub mod types;

pub use host::ProjectHost;
pub use service::{Cleanup, WorkItemService};
pub use types::{ActivityItem, Check, NewProject, ProjectPatch, ProjectResource, ResourceKind, StartedWork, WorkItem, WorkItemKind, WorkItemStatus};
