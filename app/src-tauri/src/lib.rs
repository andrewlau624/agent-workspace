//! Agent Cockpit desktop shell. Thin by rule (docs/ARCHITECTURE.md): every command
//! parses its arguments, calls a service of one of the cockpit crates, and shapes the result.
//! One module per backend crate; see app/WIRING.md.
mod agents;
mod attention;
mod background;
mod boot;
mod chat_links;
mod check_watches;
mod cli_sync;
mod commands;
mod external_links;
mod insight;
mod inspect;
mod learn;
mod maintenance;
mod memory;
mod menu;
mod ops;
mod rrw;
mod types;
mod updates;
mod watch;
mod work_graph;
// Profiles, connectors, children (app/WIRING.md).
mod children;
mod connector_controls;
mod connectors;
mod profiles;
mod routing;

use cockpit_core::Db;

pub fn run() {
    let env_failure = boot::prepare_env();
    // Before anything opens files: the Dock's 256 is too few for the database pool and the processes the app runs.
    let open_files = boot::raise_open_files();
    let db = Db::open_default().expect("open cockpit database");
    if let Some(failure) = env_failure {
        db.log_error("boot.login_env", &failure);
    }
    if let Err(failure) = open_files {
        db.log_error("boot.open_files", &failure);
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(external_links::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(db.clone())
        .manage(std::sync::Arc::new(cockpit_agents::connectors::signin::SignInService::default()))
        .setup(move |app| {
            menu::init(app)?;
            agents::init(app, &db)?;
            inspect::init(app);
            memory::init(app, &db)?;
            ops::init(app, &db)?;
            learn::init(app, &db)?;
            insight::init(app, &db)?;
            watch::spawn(app.handle().clone(), db.clone());
            children::init(app, &db);
            updates::init(app);
            cli_sync::spawn(db.clone());
            background::spawn(app.handle().clone(), db);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // core
            commands::app_info,
            updates::update_state,
            updates::update_check,
            updates::update_install,
            updates::update_restart_now,
            commands::sessions_list,
            commands::sessions_get,
            commands::archive_set,
            commands::archived_sessions,
            commands::recents_hidden,
            commands::recent_hide,
            commands::inbox_list,
            commands::inbox_answer,
            commands::inbox_dismiss,
            commands::session_rename,
            commands::session_mark_seen,
            attention::attention_list,
            attention::attention_mark_seen,
            attention::attention_dismiss,
            attention::notification_level,
            attention::notification_level_set,
            commands::session_set_project,
            commands::search,
            commands::artifacts_list,
            commands::artifact_read,
            commands::artifact_create,
            commands::artifact_update,
            commands::artifact_set_project,
            commands::artifact_delete,
            commands::dev_log,
            commands::dev_control,
            memory::memory_usage,
            memory::agent_limit_set,
            // agents
            agents::transcript_messages,
            agents::transcript_follow,
            agents::transcript_tail,
            agents::transcript_unfollow,
            agents::session_start,
            agents::session_send,
            agents::session_resume,
            agents::session_fork,
            agents::launch_defaults,
            agents::launch_defaults_set,
            agents::session_interrupt,
            agents::session_retry_now,
            agents::session_prompts,
            agents::session_owner,
            agents::session_live_follow,
            agents::session_live_unfollow,
            agents::session_live_state,
            agents::session_queue,
            agents::session_queue_remove,
            agents::session_queue_send_now,
            agents::session_commands,
            agents::session_account,
            agents::session_mcp_servers,
            agents::session_plan_usage,
            agents::session_stop_task,
            agents::session_task_output,
            agents::session_background_task,
            agents::session_compact,
            agents::session_checklist,
            agents::session_subagent_messages,
            agents::session_checkpoints,
            agents::session_changes,
            agents::session_rewind_preview,
            agents::session_rewind,
            agents::file_suggest,
            agents::prompt_history,
            inspect::session_inspect,
            inspect::session_inspect_follow,
            inspect::session_inspect_unfollow,
            inspect::models_list,
            inspect::opencode_models,
            inspect::codex_models,
            inspect::session_set_model,
            inspect::session_set_permission_mode,
            inspect::session_set_effort,
            // ops
            ops::terminal_open,
            ops::terminals_list,
            ops::terminal_run,
            ops::terminal_commands,
            ops::terminal_write,
            ops::terminal_resize,
            ops::terminal_close,
            ops::terminal_attach,
            ops::terminal_detach,
            ops::terminal_ack,
            ops::workflows_list,
            ops::workflows_validate,
            ops::workflow_run,
            ops::workflow_runs,
            ops::automations_list,
            ops::automation_enable,
            ops::automation_resume,
            ops::automation_events,
            ops::automation_propose,
            ops::github_sync,
            ops::workspaces_list,
            ops::workspace_create,
            ops::workspace_remove,
            ops::work_items_list,
            ops::archived_work_items,
            ops::work_item_pull_requests,
            ops::session_promote,
            ops::work_item_create_worktree,
            ops::work_item_checks,
            ops::project_create,
            ops::project_update,
            ops::project_delete,
            ops::project_resources,
            ops::project_resource_add,
            ops::project_resource_remove,
            ops::project_resource_set_primary,
            ops::project_add_repo,
            ops::source_candidates,
            ops::project_source_add,
            ops::project_source_resolve,
            ops::project_generate_identity,
            ops::project_generate_links,
            chat_links::sessions_tickets,
            work_graph::work_rows,
            ops::project_place,
            ops::project_places,
            ops::session_places,
            ops::session_terminal_places,
            ops::session_pull_requests,
            ops::sessions_pull_requests,
            ops::work_item_start,
            ops::work_item_activity,
            ops::work_item_mark_seen,
            ops::work_item_cleanup,
            ops::repo_add,
            ops::repo_setup_get,
            ops::repo_setup_set,
            ops::worktree_setups,
            ops::worktree_setup_retry,
            ops::repo_list,
            ops::repo_remove,
            ops::github_status,
            // learn
            learn::learn_list,
            learn::learn_apply,
            learn::learn_dismiss,
            learn::learn_undo,
            // insight
            insight::skills_report,
            insight::skills_invocations,
            insight::skills_rate,
            insight::brag_entries,
            insight::brag_set_status,
            insight::brag_edit,
            insight::brag_add,
            insight::brag_digest_week,
            insight::brag_export,
            // reviews, wiki
            rrw::review_run,
            rrw::reviews_list,
            rrw::review_findings,
            rrw::review_dismiss,
            rrw::review_reopen,
            rrw::review_send_to_agent,
            rrw::review_post,
            rrw::pr_details,
            rrw::pr_diff,
            rrw::pr_review,
            rrw::pr_rerun_failed,
            rrw::pr_merge,
            rrw::pr_change,
            rrw::wiki_generate,
            rrw::wiki_status,
            rrw::wiki_list,
            rrw::wiki_tree,
            rrw::wiki_page,
            rrw::wiki_search,
            rrw::wiki_ask,
            rrw::wiki_delete,
            // profiles, connectors, children
            profiles::profiles_list,
            profiles::profile_get,
            profiles::profile_create,
            profiles::profile_update,
            profiles::profile_duplicate,
            profiles::profile_delete,
            profiles::profiles_reorder,
            profiles::profiles_restore_defaults,
            profiles::session_profile,
            connectors::connectors_list,
            connectors::connectors_cached,
            connectors::connector_get,
            connectors::connectors_catalog,
            connectors::connector_add,
            connectors::connector_add_known,
            connectors::connector_remove,
            connectors::connector_github,
            connectors::connector_sign_in,
            connectors::connector_sign_in_status,
            connector_controls::connector_tools,
            connector_controls::connector_pause,
            connector_controls::connector_policy_get,
            connector_controls::connector_policy_set,
            connector_controls::connectors_resolve,
            connector_controls::session_connectors,
            connector_controls::session_connector_set,
            connector_controls::session_connector_reconnect,
            connector_controls::connector_usage,
            connector_controls::connector_users,
            connector_controls::session_source,
            connector_controls::session_sources,
            connector_controls::connectors_memory,
            connector_controls::connectors_preflight,
            connector_controls::trigger_sources,
            connector_controls::trigger_check,
            children::child_spawn,
            children::children_list,
            children::session_links,
            children::children_stop,
            children::child_remove_worktree,
            children::children_settings,
            children::children_set_settings,
            routing::routing_state,
            routing::routing_settings,
            routing::routing_set_settings,
            routing::model_facts,
        ])
        .build(tauri::generate_context!())
        .expect("build Agent Cockpit")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                agents::shutdown(app);
            }
        });
}
