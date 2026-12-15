//! Tauri v2 shell for Cloud Folder Browser Reimagined.
//!
//! The UI is a plain HTML/CSS/TypeScript application that replicates the
//! WinForms layout. Commands adapt the Rust service crates to its view models.

pub mod backend;
pub mod commands;
pub mod credential_broker;
pub mod error;
pub mod model;
pub mod paths;

#[cfg(test)]
#[path = "backend_tests.rs"]
mod backend_tests;

use std::sync::Arc;

use tauri::{Manager, WebviewWindowBuilder};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

/// Build and run the desktop application.
pub fn run() {
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let paths = match paths::resolve_runtime_paths()
                .and_then(|paths| backend::AppState::open_in(paths.data_directory.clone())
                    .map(|state| (paths, state))
                    .map_err(|error| error.to_string()))
            {
                Ok(value) => value,
                Err(error) => {
                    app.dialog()
                        .message(format!(
                            "{error}

Extract the portable ZIP into a writable folder (not Program Files or the ZIP preview) and start it again."
                        ))
                        .title("Cloud Folder Browser")
                        .kind(MessageDialogKind::Error)
                        .blocking_show();
                    app.handle().exit(1);
                    return Ok(());
                }
            };
            let (paths, state) = paths;
            app.manage(Arc::new(state));
            app.manage(Arc::new(credential_broker::TauriCredentialBroker::new(app.handle().clone())));
            let config = app
                .config()
                .app
                .windows
                .first()
                .cloned()
                .ok_or("missing main window configuration")?;
            WebviewWindowBuilder::from_config(app.handle(), &config)?
                .data_directory(paths.webview2_directory)
                .build()?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::get_theme_mode,
            commands::set_theme_mode,
            commands::list_shares,
            commands::save_share,
            commands::delete_share,
            commands::select_share,
            commands::answer_credential_request,
            commands::select_local_folder,
            commands::refresh_local_folder,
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
