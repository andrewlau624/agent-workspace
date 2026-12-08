//! Model routing: measured model facts (`facts.rs`), the plan's usage windows (`windows.rs`), and the
//! routing setting and state that move child sessions to cheaper models near the limit (`service.rs`).
pub mod facts;
pub mod service;
pub mod store;
pub mod types;
pub mod windows;

pub use facts::ModelFactsService;
pub use service::RoutingService;
pub use windows::UsageWindowService;
