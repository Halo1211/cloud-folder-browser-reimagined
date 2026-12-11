//! Thin `#[tauri::command]` wrappers around [`crate::mock::AppState`].
//!
//! Each command maps 1:1 to a method the future `cfb-core` adapter will provide,
//! so wiring the real backend later only means swapping the state type.

use tauri::State;

use crate::error::AppError;
use crate::mock::{AppState, TransferAction};
use crate::model::{
    Account, ComparisonRow, HistoryEntry, NetworkTestResult, RouteOption, Settings, Share,
    Snapshot, ThemeMode, TransferJob,
};

/// First-frame view model for the main window.
#[tauri::command]
pub fn get_snapshot(state: State<'_, AppState>) -> Result<Snapshot, AppError> {
    state.snapshot()
}

#[tauri::command]
pub fn get_theme_mode(state: State<'_, AppState>) -> Result<ThemeMode, AppError> {
    state.theme_mode()
}

#[tauri::command]
pub fn set_theme_mode(state: State<'_, AppState>, mode: ThemeMode) -> Result<ThemeMode, AppError> {
    state.set_theme_mode(mode)
}

#[tauri::command]
pub fn list_shares(state: State<'_, AppState>) -> Result<Vec<Share>, AppError> {
    state.shares()
}

#[tauri::command]
pub fn save_share(state: State<'_, AppState>, share: Share) -> Result<Vec<Share>, AppError> {
    state.save_share(share)
}

#[tauri::command]
pub fn delete_share(state: State<'_, AppState>, id: String) -> Result<Vec<Share>, AppError> {
    state.delete_share(&id)
}

#[tauri::command]
pub fn select_share(state: State<'_, AppState>, id: String) -> Result<Snapshot, AppError> {
    state.select_share(&id)
}

#[tauri::command]
pub fn select_local_folder(state: State<'_, AppState>, path: String) -> Result<Snapshot, AppError> {
    state.select_local_folder(&path)
}

#[tauri::command]
pub fn compare_folders(state: State<'_, AppState>) -> Result<Vec<ComparisonRow>, AppError> {
    state.compare_folders()
}

#[tauri::command]
pub fn save_comparison(
    state: State<'_, AppState>,
    rows: Vec<ComparisonRow>,
) -> Result<Vec<ComparisonRow>, AppError> {
    state.save_comparison(rows)
}

#[tauri::command]
pub fn start_transfers(state: State<'_, AppState>) -> Result<Vec<TransferJob>, AppError> {
    state.start_transfers()
}

#[tauri::command]
pub fn list_queue(state: State<'_, AppState>) -> Result<Vec<TransferJob>, AppError> {
    state.queue()
}

#[tauri::command]
pub fn control_transfer(
    state: State<'_, AppState>,
    id: String,
    action: TransferAction,
) -> Result<Vec<TransferJob>, AppError> {
    state.control_transfer(&id, action)
}

#[tauri::command]
pub fn list_history(state: State<'_, AppState>) -> Result<Vec<HistoryEntry>, AppError> {
    state.history()
}

#[tauri::command]
pub fn clear_completed_history(state: State<'_, AppState>) -> Result<Vec<HistoryEntry>, AppError> {
    state.clear_completed_history()
}

#[tauri::command]
pub fn retry_history(
    state: State<'_, AppState>,
    ids: Vec<String>,
) -> Result<Vec<TransferJob>, AppError> {
    state.retry_history(&ids)
}

#[tauri::command]
pub fn list_accounts(state: State<'_, AppState>) -> Result<Vec<Account>, AppError> {
    state.accounts()
}

#[tauri::command]
pub fn save_account(
    state: State<'_, AppState>,
    account: Account,
) -> Result<Vec<Account>, AppError> {
    state.save_account(account)
}

#[tauri::command]
pub fn activate_account(state: State<'_, AppState>, id: String) -> Result<Vec<Account>, AppError> {
    state.activate_account(&id)
}

#[tauri::command]
pub fn remove_account(state: State<'_, AppState>, id: String) -> Result<Vec<Account>, AppError> {
    state.remove_account(&id)
}

#[tauri::command]
pub fn list_routes(state: State<'_, AppState>) -> Result<Vec<RouteOption>, AppError> {
    state.routes()
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Result<Settings, AppError> {
    state.settings()
}

#[tauri::command]
pub fn save_settings(state: State<'_, AppState>, settings: Settings) -> Result<Settings, AppError> {
    state.save_settings(settings)
}

#[tauri::command]
pub fn run_network_test(state: State<'_, AppState>) -> Result<NetworkTestResult, AppError> {
    state.run_network_test()
}
