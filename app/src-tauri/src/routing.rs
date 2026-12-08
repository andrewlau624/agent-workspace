//! Model routing (cockpit-agents `routing`): measured model facts, the plan's usage windows, and the
//! setting that moves child sessions to cheaper models near the limit. Parse → service → shape.
use crate::commands::{shape, CmdResult};
use cockpit_agents::routing::service::harness_installed;
use cockpit_agents::routing::types::{ModelFacts, RoutingSettings, RoutingState};
use cockpit_agents::routing::{ModelFactsService, RoutingService};
use cockpit_core::Db;
use tauri::State;

/// Where routing stands now: usage windows, threshold, fallbacks with their facts, the agent's guidance.
#[tauri::command]
pub async fn routing_state(db: State<'_, Db>) -> CmdResult<RoutingState> {
    shape(RoutingService::new(&db).state(chrono::Utc::now(), &harness_installed, None))
}

#[tauri::command]
pub async fn routing_settings(db: State<'_, Db>) -> CmdResult<RoutingSettings> {
    shape(RoutingService::new(&db).settings())
}

#[tauri::command]
pub async fn routing_set_settings(db: State<'_, Db>, settings: RoutingSettings) -> CmdResult<RoutingSettings> {
    shape(RoutingService::new(&db).set_settings(&settings))
}

/// Every model used or priced, cheapest measured first.
#[tauri::command]
pub async fn model_facts(db: State<'_, Db>) -> CmdResult<Vec<ModelFacts>> {
    shape(ModelFactsService::new(&db).all())
}
