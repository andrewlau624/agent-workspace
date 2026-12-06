//! Skill telemetry (spec §8): which skills run, and whether they help.
pub mod inventory;
pub mod service;
pub mod store;
pub mod types;

pub use service::TelemetryService;
