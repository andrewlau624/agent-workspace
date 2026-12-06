//! Brag sheet (spec §9): records what was done, from GitHub and from session summaries.
pub mod export;
pub mod service;
pub mod store;
pub mod types;

pub use service::BragService;
