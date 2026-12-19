pub mod adapters;
pub mod atlas_protocol;
pub mod commands;
pub mod domain;
pub mod error;
pub mod events;
pub mod integration;
pub mod repositories;
pub mod security;
pub mod services;

#[cfg(not(feature = "atlas-candidate"))]
use integration::resolve_vibe_home;
use integration::AppState;
use std::io;
#[cfg(not(feature = "atlas-candidate"))]
use tauri::Emitter;
use tauri::Manager;

#[cfg(feature = "atlas-candidate")]
pub fn run() {
    let context = tauri::generate_context!();
    assert_eq!(
        context.config().identifier,
        "com.v-cli.vibehub.atlas",
        "Use scripts/atlas.sh to build the isolated Atlas candidate"
    );
    // The candidate uses its own application data directory, even when the
    // stable host's VIBE_HOME is set. No legacy commands or plugins are loaded.
    tauri::Builder::default()
        .setup(|app| {
            let data = app.path().app_data_dir()?;
            let state = AppState::open_atlas(data)
                .map_err(|_| io::Error::other("Atlas candidate state initialization failed"))?;
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            integration::atlas_read::atlas_read,
            integration::relay_handoff::atlas_handoff,
            integration::exclude::atlas_exclude,
            integration::atlas_registration::atlas_registration,
            integration::atlas_metadata::atlas_metadata,
            integration::atlas_hub_unlink::atlas_hub_unlink,
            integration::atlas_hub_create::atlas_hub_create,
            integration::atlas_hub_edit::atlas_hub_edit,
            integration::atlas_profile_create::atlas_profile_create
        ])
        .run(context)
        .expect("failed to run the VibeHub Atlas candidate");
}

#[cfg(not(feature = "atlas-candidate"))]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let default_data = app.path().app_data_dir()?;
            let vibe_home = resolve_vibe_home(&default_data);
            let data_dir = if std::env::var_os("VIBE_HOME").is_some() {
                vibe_home.join("gui")
            } else {
                default_data
            };
            let state = AppState::open(data_dir, vibe_home)
                .map_err(|_| io::Error::other("VibeHub state initialization failed"))?;

            // Legacy automation may write through the old sync engine. Keep it
            // stopped until its tasks can be expressed as VR plans.
            let receiver = state.events().subscribe();
            let app_handle = app.handle().clone();
            std::thread::Builder::new()
                .name("vibegui-task-events".to_owned())
                .spawn(move || {
                    while let Some(event) = receiver.recv() {
                        let _ = app_handle.emit("task-event", event);
                    }
                })?;
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_snapshots,
            commands::diagnose_vv_catalog,
            commands::preview_vv_save,
            commands::review_vv_save,
            commands::apply_vv_save,
            commands::discard_vv_save,
            commands::create_safety_snapshot,
            commands::verify_safety_snapshot,
            commands::list_safety_snapshots,
            commands::get_snapshot,
            commands::preview_snapshot_restore,
            commands::restore_snapshot,
            commands::cancel_snapshot_restore,
            commands::get_snapshot_hook_status,
            commands::preview_snapshot_hook_change,
            commands::apply_snapshot_hook_change,
            commands::get_bootstrap_info,
            commands::get_app_info,
            commands::list_tools,
            commands::refresh_tools,
            commands::get_tool_capabilities,
            commands::diagnose_local_git_identity,
            commands::vc_analyze_command,
            commands::acf_project_status,
            commands::acf_context_explanation,
            commands::draft_workbench_proposal,
            commands::local_tool_inventory,
            commands::enable_local_tool,
            commands::disable_local_tool,
            commands::pick_and_run_local_tool,
            commands::read_workbench_operation,
            commands::read_relay,
            commands::relay_handoff,
            commands::relay_author,
            commands::relay_route,
            commands::relay_account_removal,
            commands::relay_account_save,
            commands::prepare_vr_exclude,
            commands::prepare_relay_exclude,
            commands::discard_vr_exclude,
            commands::apply_vr_exclude,
            commands::vr_core,
            commands::get_vr_overview,
            commands::preview_vr_sync,
            commands::list_tasks,
            commands::get_task,
            commands::list_audit_entries,
            commands::cancel_task,
            commands::get_settings,
            commands::update_ui_settings,
            commands::list_workspace_roots,
            commands::preview_workspace_root,
            commands::create_workspace_root,
            commands::update_workspace_root,
            commands::delete_workspace_root,
            commands::scan_workspace_root,
            commands::cancel_workspace_scan,
            commands::list_projects,
            commands::get_project,
            commands::set_project_favorite,
            commands::update_project,
            commands::add_project,
            commands::initialize_project,
            commands::hide_project,
            commands::restore_hidden_project,
            commands::relocate_project,
            commands::scan_workspace_preview,
            commands::list_git_identities,
            commands::create_git_identity,
            commands::update_git_identity,
            commands::remove_git_identity,
            commands::authorize_github_account,
            commands::list_project_pairs,
            commands::list_sync_recovery,
            commands::review_sync_recovery,
            commands::cancel_sync_recovery_review,
            commands::preview_remove_project_pair,
            commands::list_sync_profiles,
            commands::create_pair_diff_plan,
            commands::list_workflow_commands,
            commands::create_pair_workflow_plan,
            commands::issue_workflow_confirmation,
            commands::create_bidirectional_plan,
            commands::resolve_bidirectional_plan,
            commands::issue_advanced_confirmation,
            commands::list_git_repository_names,
            commands::list_git_remotes,
            commands::preview_git_network,
            commands::git_working_tree_status,
            commands::preview_git_commit,
            commands::preview_git_publish,
            commands::list_automation_definitions,
            commands::list_automation_runs,
            commands::create_private_project_diff_plans,
            commands::create_diff_plan,
        ])
        .run(tauri::generate_context!())
        .expect("failed to run VibeHub");
}
