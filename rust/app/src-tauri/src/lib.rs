//! Tauri v2 shell for Cloud Folder Browser Reimagined.
//!
//! The UI is a plain HTML/CSS/TypeScript application that replicates the
//! WinForms layout. `cfb-core` is not ready yet, so the commands in
//! [`commands`] answer from the bundled mock dataset in [`mock`].

pub mod commands;
pub mod error;
pub mod mock;
pub mod model;

#[cfg(test)]
#[path = "tests.rs"]
mod tests_file;

use mock::AppState;

/// Build and run the desktop application.
///
/// The mock state is loaded before the window is created. A load failure is
/// reported on stderr instead of panicking, because the shell must stay usable
/// (and testable) without the bundled dataset.
pub fn run() {
    let state = match AppState::load() {
        Ok(state) => state,
        Err(error) => {
            eprintln!("Unable to load the bundled mock dataset: {error}");
            return;
        }
    };

    let result = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state)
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
        ])
        .run(tauri::generate_context!());

    if let Err(error) = result {
        eprintln!("Cloud Folder Browser shell stopped: {error}");
    }
}
