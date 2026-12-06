//! Agent Cockpit desktop shell. Thin by rule (docs/ARCHITECTURE.md): every command
//! parses its arguments, calls a `cockpit_core` service, and shapes the result.
//! Phase 1 depends on `cockpit-core` only; see app/WIRING.md for what phase 2 adds.
mod commands;
mod types;
mod watch;

use cockpit_core::Db;

pub fn run() {
    let db = Db::open_default().expect("open cockpit database");
    tauri::Builder::default()
        .manage(db.clone())
        .setup(move |app| {
            watch::spawn(app.handle().clone(), db);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::sessions_list,
            commands::sessions_get,
            commands::inbox_list,
            commands::inbox_answer,
            commands::inbox_dismiss,
            commands::notify,
        ])
        .run(tauri::generate_context!())
        .expect("run Agent Cockpit");
}
