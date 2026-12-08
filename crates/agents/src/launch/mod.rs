//! Starting sessions: one launcher for every caller, and one saved launch record per session that
//! a reopen and a fork start from. See `service.rs`.
pub mod service;
pub mod store;
#[doc(hidden)]
pub mod testing;
pub mod types;

pub use service::{reopen_params, session_dir, BlockingLauncher, SessionLauncher};
pub use types::{Handshake, LaunchDefaults, LaunchFolder, LaunchRecord, LaunchSpec, Launched, PlaceWarning};
