//! How tickets, pull requests, chats and projects group: each pull request's and issue's one home row.
pub mod service;
pub mod types;

pub use service::WorkGraphService;
pub use types::{HomeRule, ItemHome, RowKey, RowKind, RowTicket, WorkRows};
