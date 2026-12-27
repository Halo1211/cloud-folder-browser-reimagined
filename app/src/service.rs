//! UI-facing facade over the backend.
//!
//! These are the former Tauri command wrappers, now plain methods: the UI
//! calls them directly and long-running work keeps using the backend's own
//! async plumbing.

use std::{future::Future, path::PathBuf, sync::Arc};

use cfb_providers::Credentials;
use tokio::runtime::Runtime;

use crate::{
    backend::AppState,
    credential_broker::EguiCredentialBroker,
    error::AppError,
    events::EventSink,
    model::{
        Account, CloudImportPreview, CloudImportResult, ComparisonRow, FlareSolverrTestResult,
        HistoryEntry, NetworkDiagnosticsView, NetworkTestResult, ProviderHealthResultView,
        ProviderProxyRuleInput, ProviderProxyRuleView, ProviderRouteOption, RouteOption, Settings,
        Share, Snapshot, ThemeMode, TransferAction, TransferJob,
    },
    paths,
};

pub struct AppService {
    state: Arc<AppState>,
    runtime: Runtime,
    sink: EventSink,
    broker: Arc<EguiCredentialBroker>,
}

/// Monotonic id shared by every background request so a late result can
/// never be mistaken for the result of a newer dialog.
static REQUEST_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_request_id() -> u64 {
    REQUEST_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl AppService {
    /// Opens the application with its normal runtime data directory.
    pub fn new(sink: EventSink) -> anyhow::Result<Self> {
        let paths = paths::resolve_runtime_paths().map_err(anyhow::Error::msg)?;
        Self::open_in(paths.data_directory, sink)
    }

    /// Opens the application in an explicit data directory.
    pub fn open_in(data_directory: PathBuf, sink: EventSink) -> anyhow::Result<Self> {
        Self::from_state(AppState::open_in(data_directory)?, sink)
    }

    fn from_state(state: AppState, sink: EventSink) -> anyhow::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .thread_name("cfb-worker")
            .enable_all()
            .build()?;
        let broker = Arc::new(EguiCredentialBroker::new(sink.clone()));
        Ok(Self {
            state: Arc::new(state),
            runtime,
            sink,
            broker,
        })
    }

    #[cfg(test)]
    pub fn for_test(data_directory: &std::path::Path, sink: EventSink) -> anyhow::Result<Self> {
        Self::from_state(AppState::for_test(data_directory)?, sink)
    }

    fn block_on<F: Future>(&self, future: F) -> F::Output {
        self.runtime.block_on(future)
    }

    /// Loads a share in the background; the result arrives as
    /// [`AppEvent::ShareConnected`].
    pub fn spawn_connect_share(&self, id: String, request_id: u64) {
        let state = Arc::clone(&self.state);
        let broker = Arc::clone(&self.broker);
        let sink = self.sink.clone();
        self.runtime.spawn(async move {
            let result = state
                .select_share(&id, broker)
                .await
                .map(Box::new)
                .map_err(|error| error.to_string());
            sink.send(crate::events::AppEvent::ShareConnected {
                request_id,
                share_id: id,
                result,
            });
        });
    }

    /// Compares the selected cloud paths in the background; the result
    /// arrives as [`AppEvent::ComparisonReady`].
    pub fn spawn_compare_folders(&self, paths: Vec<String>, only_changed: bool, request_id: u64) {
        let state = Arc::clone(&self.state);
        let sink = self.sink.clone();
        self.runtime.spawn(async move {
            let result = state
                .compare_folders_with_matches(&paths, only_changed)
                .await
                .map_err(|error| error.to_string());
            sink.send(crate::events::AppEvent::ComparisonReady { request_id, result });
        });
    }

    pub fn spawn_network_diagnostics(&self, settings: Settings) -> u64 {
        let request_id = next_request_id();
        let state = Arc::clone(&self.state);
        let sink = self.sink.clone();
        self.runtime.spawn(async move {
            let result = state
                .run_network_diagnostics(settings)
                .await
                .map_err(|error| error.to_string());
            sink.send(crate::events::AppEvent::NetworkDiagnosticsReady { request_id, result });
        });
        request_id
    }

    pub fn spawn_provider_health(&self) -> u64 {
        let request_id = next_request_id();
        let state = Arc::clone(&self.state);
        let sink = self.sink.clone();
        self.runtime.spawn(async move {
            let result = state
                .check_provider_health()
                .await
                .map_err(|error| error.to_string());
            sink.send(crate::events::AppEvent::ProviderHealthReady { request_id, result });
        });
        request_id
    }

    pub fn spawn_flare_solverr(&self, url: String, timeout_seconds: u32) -> u64 {
        let request_id = next_request_id();
        let state = Arc::clone(&self.state);
        let sink = self.sink.clone();
        self.runtime.spawn(async move {
            let result = state
                .test_flare_solverr(&url, timeout_seconds)
                .await
                .map_err(|error| error.to_string());
            sink.send(crate::events::AppEvent::FlareSolverrReady { request_id, result });
        });
        request_id
    }

    pub fn spawn_fog_link_encrypt(&self, server: String, source: String) -> u64 {
        let request_id = next_request_id();
        let state = Arc::clone(&self.state);
        let sink = self.sink.clone();
        self.runtime.spawn(async move {
            let result = state
                .export_foglink(&server, &source)
                .await
                .map_err(|error| error.to_string());
            sink.send(crate::events::AppEvent::FogLinkEncrypted { request_id, result });
        });
        request_id
    }

    pub fn spawn_select_local_folder(&self, path: String) -> u64 {
        let request_id = next_request_id();
        let state = Arc::clone(&self.state);
        let sink = self.sink.clone();
        self.runtime.spawn(async move {
            let result = state
                .select_local_folder(&path)
                .await
                .map(Box::new)
                .map_err(|error| error.to_string());
            sink.send(crate::events::AppEvent::LocalFolderChanged { request_id, result });
        });
        request_id
    }

    pub fn spawn_refresh_local_folder(&self) -> u64 {
        let request_id = next_request_id();
        let state = Arc::clone(&self.state);
        let sink = self.sink.clone();
        self.runtime.spawn(async move {
            let result = state
                .refresh_local_folder()
                .await
                .map(Box::new)
                .map_err(|error| error.to_string());
            sink.send(crate::events::AppEvent::LocalFolderChanged { request_id, result });
        });
        request_id
    }

    /// Saves and validates an account in the background (this can hit the
    /// provider's API), reporting through [`AppEvent::AccountSaved`].
    pub fn spawn_save_account(
        &self,
        account: crate::model::Account,
        secret: Option<String>,
    ) -> u64 {
        let request_id = next_request_id();
        let state = Arc::clone(&self.state);
        let sink = self.sink.clone();
        self.runtime.spawn(async move {
            let result = state
                .save_account(account, secret)
                .await
                .map_err(|error| error.to_string());
            sink.send(crate::events::AppEvent::AccountSaved { request_id, result });
        });
        request_id
    }

    // ---- Snapshot and theme ----

    pub fn get_snapshot(&self) -> Result<Snapshot, AppError> {
        self.block_on(self.state.snapshot())
    }

    pub fn get_theme_mode(&self) -> Result<ThemeMode, AppError> {
        Ok(self.block_on(self.state.theme_mode()))
    }

    pub fn set_theme_mode(&self, mode: ThemeMode) -> Result<ThemeMode, AppError> {
        self.block_on(self.state.set_theme_mode(mode))
    }

    // ---- Shares ----

    pub fn list_shares(&self) -> Result<Vec<Share>, AppError> {
        Ok(self.block_on(self.state.shares()))
    }

    pub fn save_share(&self, share: Share) -> Result<Vec<Share>, AppError> {
        self.block_on(self.state.save_share(share))
    }

    pub fn delete_share(&self, id: &str) -> Result<Vec<Share>, AppError> {
        self.block_on(self.state.delete_share(id))
    }

    pub fn select_share(&self, id: &str) -> Result<Snapshot, AppError> {
        self.block_on(self.state.select_share(id, self.broker.clone()))
    }

    pub fn answer_credential_request(&self, id: &str, credentials: Option<Credentials>) -> bool {
        self.broker.answer(id, credentials)
    }

    // ---- Local folder ----

    pub fn select_local_folder(&self, path: &str) -> Result<Snapshot, AppError> {
        self.block_on(self.state.select_local_folder(path))
    }

    pub fn refresh_local_folder(&self) -> Result<Snapshot, AppError> {
        self.block_on(self.state.refresh_local_folder())
    }

    // ---- Comparison and transfers ----

    pub fn compare_folders(
        &self,
        selected_paths: &[String],
        only_changed: bool,
    ) -> Result<Vec<ComparisonRow>, AppError> {
        self.block_on(self.state.compare_folders(selected_paths, only_changed))
    }

    pub fn save_comparison(
        &self,
        rows: Vec<ComparisonRow>,
    ) -> Result<Vec<ComparisonRow>, AppError> {
        self.block_on(self.state.save_comparison(rows))
    }

    /// Builds the transfer queue in the background: resolving MEGA links is a
    /// network round-trip per file and must not run inside the frame. The
    /// result arrives as [`crate::events::AppEvent::TransfersStarted`].
    pub fn spawn_start_transfers(&self, selected_paths: Vec<String>, request_id: u64) {
        let state = Arc::clone(&self.state);
        let sink = self.sink.clone();
        self.runtime.spawn(async move {
            let result = state
                .start_transfer_batch(selected_paths, sink.clone())
                .await
                .map_err(|error| error.to_string());
            sink.send(crate::events::AppEvent::TransfersStarted { request_id, result });
        });
    }

    pub fn list_queue(&self) -> Result<Vec<TransferJob>, AppError> {
        Ok(self.block_on(self.state.queue()))
    }

    pub fn control_transfer(
        &self,
        id: &str,
        action: TransferAction,
    ) -> Result<Vec<TransferJob>, AppError> {
        self.block_on(self.state.control_transfer(id, action, self.sink.clone()))
    }

    pub fn list_history(&self) -> Result<Vec<HistoryEntry>, AppError> {
        self.block_on(self.state.history_entries())
    }

    pub fn clear_completed_history(&self) -> Result<Vec<HistoryEntry>, AppError> {
        self.block_on(self.state.clear_completed_history())
    }

    pub fn retry_history(&self, ids: &[String]) -> Result<Vec<TransferJob>, AppError> {
        self.block_on(self.state.retry_history(ids, self.sink.clone()))
    }

    // ---- Accounts and routes ----

    pub fn list_accounts(&self) -> Result<Vec<Account>, AppError> {
        self.state.accounts()
    }

    pub fn save_account(
        &self,
        account: Account,
        secret: Option<String>,
    ) -> Result<Vec<Account>, AppError> {
        self.block_on(self.state.save_account(account, secret))
    }

    pub fn spawn_activate_account(&self, id: String) -> u64 {
        let request_id = next_request_id();
        let state = Arc::clone(&self.state);
        let sink = self.sink.clone();
        self.runtime.spawn(async move {
            let result = state
                .activate_account(&id)
                .await
                .map_err(|error| error.to_string());
            sink.send(crate::events::AppEvent::AccountSaved { request_id, result });
        });
        request_id
    }

    pub fn activate_account(&self, id: &str) -> Result<Vec<Account>, AppError> {
        self.block_on(self.state.activate_account(id))
    }

    pub fn remove_account(&self, id: &str) -> Result<Vec<Account>, AppError> {
        self.state.remove_account(id)
    }

    pub fn list_routes(&self) -> Result<Vec<RouteOption>, AppError> {
        self.state.routes()
    }

    // ---- Settings and network ----

    pub fn get_settings(&self) -> Result<Settings, AppError> {
        Ok(self.block_on(self.state.get_settings()))
    }

    pub fn save_settings(&self, settings: Settings) -> Result<Settings, AppError> {
        self.block_on(self.state.save_settings(settings))
    }

    pub fn run_network_test(&self) -> Result<NetworkTestResult, AppError> {
        self.block_on(self.state.run_network_test())
    }

    /// Encrypts a settings backup in the background: the password key
    /// derivation is deliberately slow and must not freeze the frame. The
    /// bytes arrive as [`crate::events::AppEvent::SettingsBackupExported`].
    pub fn spawn_export_settings_backup(&self, password: String, request_id: u64) {
        let state = Arc::clone(&self.state);
        let sink = self.sink.clone();
        self.runtime.spawn(async move {
            let result = state
                .export_settings_backup(&password)
                .await
                .map_err(|error| error.to_string());
            sink.send(crate::events::AppEvent::SettingsBackupExported { request_id, result });
        });
    }

    /// Decrypts and applies a settings backup in the background; the result
    /// arrives as [`crate::events::AppEvent::SettingsBackupImported`].
    pub fn spawn_import_settings_backup(&self, data: Vec<u8>, password: String, request_id: u64) {
        let state = Arc::clone(&self.state);
        let sink = self.sink.clone();
        self.runtime.spawn(async move {
            let result = state
                .import_settings_backup(&data, &password)
                .await
                .map(Box::new)
                .map_err(|error| error.to_string());
            sink.send(crate::events::AppEvent::SettingsBackupImported { request_id, result });
        });
    }

    /// Checks a backup's password in the background; the result arrives as
    /// [`crate::events::AppEvent::SettingsBackupPreviewed`].
    pub fn spawn_preview_settings_backup(&self, data: Vec<u8>, password: String, request_id: u64) {
        let state = Arc::clone(&self.state);
        let sink = self.sink.clone();
        self.runtime.spawn(async move {
            let result = state
                .preview_settings_backup(&data, &password)
                .await
                .map_err(|error| error.to_string());
            sink.send(crate::events::AppEvent::SettingsBackupPreviewed { request_id, result });
        });
    }

    pub fn list_provider_proxy_rules(&self) -> Result<Vec<ProviderProxyRuleView>, AppError> {
        Ok(self.block_on(self.state.provider_proxy_rules()))
    }

    pub fn list_provider_route_options(&self) -> Result<Vec<ProviderRouteOption>, AppError> {
        Ok(self.state.provider_route_options())
    }

    pub fn save_provider_proxy_rules(
        &self,
        rules: Vec<ProviderProxyRuleInput>,
    ) -> Result<Vec<ProviderProxyRuleView>, AppError> {
        self.block_on(self.state.save_provider_proxy_rules(rules))
    }

    pub fn check_provider_health(&self) -> Result<Vec<ProviderHealthResultView>, AppError> {
        self.block_on(self.state.check_provider_health())
    }

    pub fn test_flare_solverr(
        &self,
        url: &str,
        timeout_seconds: u32,
    ) -> Result<FlareSolverrTestResult, AppError> {
        self.block_on(self.state.test_flare_solverr(url, timeout_seconds))
    }

    pub fn run_network_diagnostics(
        &self,
        settings: Settings,
    ) -> Result<NetworkDiagnosticsView, AppError> {
        self.block_on(self.state.run_network_diagnostics(settings))
    }

    pub fn clear_dns_cache(&self) -> Result<(), AppError> {
        self.state.clear_dns_cache()
    }

    // ---- Import and export ----

    pub fn cloud_import_preview(
        &self,
        selected_paths: &[String],
    ) -> Result<CloudImportPreview, AppError> {
        self.block_on(self.state.cloud_import_preview(selected_paths))
    }

    pub fn import_to_cloud_storage(
        &self,
        selected_paths: &[String],
    ) -> Result<CloudImportResult, AppError> {
        self.block_on(self.state.import_to_cloud_storage(selected_paths))
    }

    /// Imports the selected files into cloud storage in the background; the
    /// result arrives as [`AppEvent::CloudImportReady`].
    pub fn spawn_import_to_cloud_storage(
        &self,
        selected_paths: Vec<String>,
        source_revision: u64,
        request_id: u64,
    ) {
        let state = Arc::clone(&self.state);
        let sink = self.sink.clone();
        self.runtime.spawn(async move {
            let result = state
                .import_confirmed_to_cloud(&selected_paths, Some(source_revision))
                .await
                .map_err(|error| error.to_string());
            sink.send(crate::events::AppEvent::CloudImportReady { request_id, result });
        });
    }

    pub fn export_jdownloader(&self) -> Result<String, AppError> {
        self.block_on(self.state.export_jdownloader())
    }

    pub fn export_foglink(
        &self,
        server_address: &str,
        source_url: &str,
    ) -> Result<String, AppError> {
        self.block_on(self.state.export_foglink(server_address, source_url))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::AppService;
    use crate::{events::EventSink, model::Share};

    fn temporary_directory(label: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!(
            "cfb-service-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        std::fs::create_dir_all(&path)?;
        Ok(path)
    }

    fn service(directory: &std::path::Path) -> Result<AppService, Box<dyn std::error::Error>> {
        let (sink, _events) = EventSink::new(egui::Context::default());
        Ok(AppService::for_test(directory, sink)?)
    }

    #[test]
    fn snapshot_is_available_without_a_webview() -> Result<(), Box<dyn std::error::Error>> {
        let directory = temporary_directory("snapshot")?;
        let service = service(&directory)?;
        let snapshot = service.get_snapshot()?;
        assert!(snapshot.shares.len() <= 1);
        std::fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn saved_share_appears_in_the_snapshot() -> Result<(), Box<dyn std::error::Error>> {
        let directory = temporary_directory("share")?;
        let service = service(&directory)?;
        let share = Share {
            id: "share-1".into(),
            name: "Test share".into(),
            provider: String::new(),
            key: "https://mega.nz/folder/abc#def".into(),
            created_utc: "2026-01-01T00:00:00Z".into(),
        };
        service.save_share(share)?;
        let snapshot = service.get_snapshot()?;
        assert!(snapshot.shares.iter().any(|item| item.id == "share-1"));
        std::fs::remove_dir_all(directory)?;
        Ok(())
    }
}
