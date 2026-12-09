//! Where each turn's time went: waiting on the model, running tool calls, and the rest (hooks, startup,
//! queueing). Recorded from the harness's turn result (`UsageEvent`), read by `cockpit sessions timings`.
pub mod attention;
pub mod service;
pub mod store;
pub mod types;

pub use attention::HeldCallSource;
pub use service::TurnTimingService;
