//! Thin Tauri command wrappers around the service-crate adapter.

use std::sync::Arc;

use cfb_providers::Credentials;
use tauri::{AppHandle, State};

use crate::{
    backend::AppState,
    credential_broker::TauriCredentialBroker,
    error::AppError,
    model::{
        Account, BackupPreview, CloudImportPreview, CloudImportResult, ComparisonRow,
        FlareSolverrTestResult, HistoryEntry, NetworkDiagnosticsView, NetworkTestResult,
        ProviderHealthResultView, ProviderProxyRuleInput, ProviderProxyRuleView,
        ProviderRouteOption, RouteOption, Settings, Share, Snapshot, ThemeMode, TransferAction,
        TransferJob,
    },
};

#[tauri::command]
pub async fn get_snapshot(state: State<'_, Arc<AppState>>) -> Result<Snapshot, AppError> {
    state.snapshot().await
}

#[tauri::command]
pub async fn get_theme_mode(state: State<'_, Arc<AppState>>) -> Result<ThemeMode, AppError> {
    Ok(state.theme_mode().await)
}

#[tauri::command]
pub async fn set_theme_mode(
    state: State<'_, Arc<AppState>>,
    mode: ThemeMode,
) -> Result<ThemeMode, AppError> {
    state.set_theme_mode(mode).await
}

#[tauri::command]
pub async fn list_shares(state: State<'_, Arc<AppState>>) -> Result<Vec<Share>, AppError> {
    Ok(state.shares().await)
}

#[tauri::command]
pub async fn save_share(
    state: State<'_, Arc<AppState>>,
    share: Share,
) -> Result<Vec<Share>, AppError> {
    state.save_share(share).await
}

#[tauri::command]
pub async fn delete_share(
    state: State<'_, Arc<AppState>>,
    id: String,
) -> Result<Vec<Share>, AppError> {
    state.delete_share(&id).await
}

#[tauri::command]
pub async fn select_share(
    state: State<'_, Arc<AppState>>,
    broker: State<'_, Arc<TauriCredentialBroker>>,
    id: String,
) -> Result<Snapshot, AppError> {
    state.select_share(&id, broker.inner().clone()).await
}

#[tauri::command]
pub fn answer_credential_request(
    broker: State<'_, Arc<TauriCredentialBroker>>,
    id: String,
    credentials: Option<Credentials>,
) -> bool {
    broker.answer(&id, credentials)
}

#[tauri::command]
pub async fn select_local_folder(
    state: State<'_, Arc<AppState>>,
    path: String,
) -> Result<Snapshot, AppError> {
    state.select_local_folder(&path).await
}

#[tauri::command]
pub async fn refresh_local_folder(state: State<'_, Arc<AppState>>) -> Result<Snapshot, AppError> {
    state.refresh_local_folder().await
}

#[tauri::command]
pub async fn compare_folders(
    state: State<'_, Arc<AppState>>,
    selected_paths: Vec<String>,
) -> Result<Vec<ComparisonRow>, AppError> {
    state.compare_folders(&selected_paths).await
}

#[tauri::command]
pub async fn save_comparison(
    state: State<'_, Arc<AppState>>,
    rows: Vec<ComparisonRow>,
) -> Result<Vec<ComparisonRow>, AppError> {
    state.save_comparison(rows).await
}

#[tauri::command]
pub async fn start_transfers(
    state: State<'_, Arc<AppState>>,
    app: AppHandle,
) -> Result<Vec<TransferJob>, AppError> {
    state.inner().start_transfers(app).await
}

#[tauri::command]
pub async fn list_queue(state: State<'_, Arc<AppState>>) -> Result<Vec<TransferJob>, AppError> {
    Ok(state.queue().await)
}

#[tauri::command]
pub async fn control_transfer(
    state: State<'_, Arc<AppState>>,
    app: AppHandle,
    id: String,
    action: TransferAction,
) -> Result<Vec<TransferJob>, AppError> {
    state.inner().control_transfer(&id, action, app).await
}

#[tauri::command]
pub async fn list_history(state: State<'_, Arc<AppState>>) -> Result<Vec<HistoryEntry>, AppError> {
    state.history_entries().await
}

#[tauri::command]
pub async fn clear_completed_history(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<HistoryEntry>, AppError> {
    state.clear_completed_history().await
}

#[tauri::command]
pub async fn retry_history(
    state: State<'_, Arc<AppState>>,
    app: AppHandle,
    ids: Vec<String>,
) -> Result<Vec<TransferJob>, AppError> {
    state.inner().retry_history(&ids, app).await
}

#[tauri::command]
pub fn list_accounts(state: State<'_, Arc<AppState>>) -> Result<Vec<Account>, AppError> {
    state.accounts()
}

#[tauri::command]
pub async fn save_account(
    state: State<'_, Arc<AppState>>,
    account: Account,
    secret: Option<String>,
) -> Result<Vec<Account>, AppError> {
    state.save_account(account, secret).await
}

#[tauri::command]
pub fn activate_account(
    state: State<'_, Arc<AppState>>,
    id: String,
) -> Result<Vec<Account>, AppError> {
    state.activate_account(&id)
}

#[tauri::command]
pub fn remove_account(
    state: State<'_, Arc<AppState>>,
    id: String,
) -> Result<Vec<Account>, AppError> {
    state.remove_account(&id)
}

#[tauri::command]
pub fn list_routes(state: State<'_, Arc<AppState>>) -> Result<Vec<RouteOption>, AppError> {
    state.routes()
}

#[tauri::command]
pub async fn get_settings(state: State<'_, Arc<AppState>>) -> Result<Settings, AppError> {
    Ok(state.get_settings().await)
}

#[tauri::command]
pub async fn save_settings(
    state: State<'_, Arc<AppState>>,
    settings: Settings,
) -> Result<Settings, AppError> {
    state.save_settings(settings).await
}

#[tauri::command]
pub async fn run_network_test(
    state: State<'_, Arc<AppState>>,
) -> Result<NetworkTestResult, AppError> {
    state.run_network_test().await
}

#[tauri::command]
pub async fn export_settings_backup(
    state: State<'_, Arc<AppState>>,
    password: String,
) -> Result<Vec<u8>, AppError> {
    state.export_settings_backup(&password).await
}

#[tauri::command]
pub async fn import_settings_backup(
    state: State<'_, Arc<AppState>>,
    data: Vec<u8>,
    password: String,
) -> Result<Snapshot, AppError> {
    state.import_settings_backup(&data, &password).await
}

#[tauri::command]
pub async fn preview_settings_backup(
    state: State<'_, Arc<AppState>>,
    data: Vec<u8>,
    password: String,
) -> Result<BackupPreview, AppError> {
    state.preview_settings_backup(&data, &password).await
}

#[tauri::command]
pub async fn list_provider_proxy_rules(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<ProviderProxyRuleView>, AppError> {
    Ok(state.provider_proxy_rules().await)
}

#[tauri::command]
pub async fn list_provider_route_options(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<ProviderRouteOption>, AppError> {
    Ok(state.provider_route_options())
}

#[tauri::command]
pub async fn save_provider_proxy_rules(
    state: State<'_, Arc<AppState>>,
    rules: Vec<ProviderProxyRuleInput>,
) -> Result<Vec<ProviderProxyRuleView>, AppError> {
    state.save_provider_proxy_rules(rules).await
}

#[tauri::command]
pub async fn check_provider_health(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<ProviderHealthResultView>, AppError> {
    state.check_provider_health().await
}

#[tauri::command]
pub async fn test_flare_solverr(
    state: State<'_, Arc<AppState>>,
    url: String,
    timeout_seconds: u32,
) -> Result<FlareSolverrTestResult, AppError> {
    state.test_flare_solverr(&url, timeout_seconds).await
}

#[tauri::command]
pub async fn run_network_diagnostics(
    state: State<'_, Arc<AppState>>,
    settings: Settings,
) -> Result<NetworkDiagnosticsView, AppError> {
    state.run_network_diagnostics(settings).await
}

#[tauri::command]
pub fn clear_dns_cache(state: State<'_, Arc<AppState>>) -> Result<(), AppError> {
    state.clear_dns_cache()
}

#[tauri::command]
pub async fn cloud_import_preview(
    state: State<'_, Arc<AppState>>,
    selected_paths: Vec<String>,
) -> Result<CloudImportPreview, AppError> {
    state.cloud_import_preview(&selected_paths).await
}

#[tauri::command]
pub async fn import_to_cloud_storage(
    state: State<'_, Arc<AppState>>,
    selected_paths: Vec<String>,
) -> Result<CloudImportResult, AppError> {
    state.import_to_cloud_storage(&selected_paths).await
}

#[tauri::command]
pub async fn export_jdownloader(state: State<'_, Arc<AppState>>) -> Result<String, AppError> {
    state.export_jdownloader().await
}

#[tauri::command]
pub async fn export_foglink(
    state: State<'_, Arc<AppState>>,
    server_address: String,
    source_url: String,
) -> Result<String, AppError> {
    state.export_foglink(&server_address, &source_url).await
}
