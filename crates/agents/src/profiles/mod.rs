//! Agent profiles (named session presets). See `service.rs`.
pub mod service;
pub mod store;
pub mod types;

pub use service::{start, ProfileService};
