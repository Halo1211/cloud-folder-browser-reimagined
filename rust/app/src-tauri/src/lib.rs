//! Tauri v2 shell for Cloud Folder Browser Reimagined.
//!
//! The UI is a plain HTML/CSS/TypeScript application that replicates the
//! WinForms layout. Commands adapt the Rust service crates to its view models.

pub mod backend;
pub mod commands;
pub mod error;
pub mod model;

#[cfg(test)]
#[path = "backend_tests.rs"]
mod backend_tests;

use std::sync::Arc;

/// Build and run the desktop application.
pub fn run() {
    let state = match backend::AppState::open_default() {
        Ok(state) => state,
        Err(error) => {
            eprintln!("Unable to initialize the application backend: {error}");
            return;
        }
    };

    let result = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(Arc::new(state))
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::get_theme_mode,
            commands::set_theme_mode,
            commands::list_shares,
            commands::save_share,
            commands::delete_share,
            commands::select_share,
            commands::select_local_folder,
            commands::compare_folders,
            commands::save_comparison,
            commands::start_transfers,
            commands::list_queue,
            commands::control_transfer,
            commands::list_history,
            commands::clear_completed_history,
            commands::retry_history,
            commands::list_accounts,
            commands::save_account,
            commands::activate_account,
            commands::remove_account,
            commands::list_routes,
            commands::get_settings,
            commands::save_settings,
            commands::run_network_test,
            commands::export_settings_backup,
            commands::import_settings_backup,
            commands::preview_settings_backup,
            commands::list_provider_proxy_rules,
            commands::list_provider_route_options,
            commands::save_provider_proxy_rules,
            commands::check_provider_health,
            commands::test_flare_solverr,
            commands::run_network_diagnostics,
            commands::clear_dns_cache,
            commands::cloud_import_preview,
            commands::import_to_cloud_storage,
            commands::export_jdownloader,
            commands::export_foglink,
        ])
        .run(tauri::generate_context!());

    if let Err(error) = result {
        eprintln!("Cloud Folder Browser shell stopped: {error}");
    }
}
