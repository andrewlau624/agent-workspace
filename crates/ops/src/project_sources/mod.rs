//! A project's connected sources (GitHub, Linear, links) and its Generate actions.
pub mod linear;
pub mod service;
pub mod types;

pub use service::ProjectSources;
pub use types::*;
