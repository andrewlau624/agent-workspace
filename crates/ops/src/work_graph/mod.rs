//! How tickets, pull requests, chats and projects group: each pull request's and issue's one home row.
mod graph;
mod links;
pub mod service;
pub mod types;

pub use service::WorkGraphService;
pub use types::{Ambiguity, AmbiguityKind, Anchor, Edge, EdgeSource, HomeRule, ItemHome, LinkPair, Node, NodeKey, NodeKind, Relation, Row, RowKey, RowKind, RowTicket, WorkGraph, WorkRows};
