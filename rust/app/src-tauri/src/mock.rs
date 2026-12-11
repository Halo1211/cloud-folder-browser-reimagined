//! In-memory mock backend for the desktop shell.
//!
//! `cfb-core` is not wired yet, so every command answers from the shared
//! `mock-data.json` sample dataset. The dataset is also imported by the
//! TypeScript `MockApi`, which keeps the browser preview and the Tauri build in
//! sync. Mutations only touch this process: restarting restores the sample.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::model::{
    Account, AccountProvider, ComparisonRow, DownloadJobStatus, HistoryEntry, NetworkTestResult,
    RouteOption, Settings, Share, Snapshot, SyncPlanAction, ThemeMode, TransferJob,
};

/// Shared sample dataset. `include_str!` keeps one source of truth for the
/// frontend mock and the Rust stub.
pub const MOCK_JSON: &str = include_str!("../../mock-data.json");

/// Queue control requested by the sync results dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferAction {
    Pause,
    Resume,
    Cancel,
}

/// State holder managed by Tauri and used directly by unit tests.
pub struct AppState {
    data: Mutex<Snapshot>,
}

impl AppState {
    /// Load the bundled sample dataset.
    pub fn load() -> Result<Self, AppError> {
        Self::from_json(MOCK_JSON)
    }

    /// Load a dataset from JSON text (used by the tests).
    pub fn from_json(json: &str) -> Result<Self, AppError> {
        let data: Snapshot =
            serde_json::from_str(json).map_err(|error| AppError::Mock(error.to_string()))?;
        Ok(Self {
            data: Mutex::new(data),
        })
    }

    fn read<T>(&self, reader: impl FnOnce(&Snapshot) -> T) -> Result<T, AppError> {
        let guard = self.data.lock().map_err(|_| AppError::Poisoned)?;
        Ok(reader(&guard))
    }

    fn write<T>(
        &self,
        writer: impl FnOnce(&mut Snapshot) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        let mut guard = self.data.lock().map_err(|_| AppError::Poisoned)?;
        writer(&mut guard)
    }

    /// Full view model used to paint the first frame.
    pub fn snapshot(&self) -> Result<Snapshot, AppError> {
        self.read(|data| {
            let mut snapshot = data.clone();
            // Header version comes from the crate version (mirrors the
            // C# csproj <Version>), not the mock fixture's copy.
            snapshot.app_version = env!("CARGO_PKG_VERSION").to_string();
            snapshot
        })
    }

    pub fn theme_mode(&self) -> Result<ThemeMode, AppError> {
        self.read(|data| data.theme_mode)
    }

    pub fn set_theme_mode(&self, mode: ThemeMode) -> Result<ThemeMode, AppError> {
        self.write(|data| {
            data.theme_mode = mode;
            Ok(mode)
        })
    }

    pub fn shares(&self) -> Result<Vec<Share>, AppError> {
        self.read(|data| data.shares.clone())
    }

    /// Insert or update a saved share key. `Add`/`Edit` on the source bar.
    pub fn save_share(&self, share: Share) -> Result<Vec<Share>, AppError> {
        let name = share.name.trim();
        if name.is_empty() {
            return Err(AppError::Validation(
                "Enter a name for the saved share.".into(),
            ));
        }
        if share.key.trim().is_empty() {
            return Err(AppError::Validation("Enter the public folder key.".into()));
        }
        self.write(|data| {
            let mut saved = share.clone();
            saved.name = name.to_string();
            saved.key = share.key.trim().to_string();
            match data.shares.iter_mut().find(|item| item.id == saved.id) {
                Some(existing) => *existing = saved.clone(),
                None => {
                    if saved.id.trim().is_empty() {
                        return Err(AppError::Validation("The share needs an id.".into()));
                    }
                    data.shares.push(saved.clone());
                    data.active_share_id = saved.id.clone();
                }
            }
            Ok(data.shares.clone())
        })
    }

    /// Remove a saved share. The last share is kept, like the WinForms guard.
    pub fn delete_share(&self, id: &str) -> Result<Vec<Share>, AppError> {
        self.write(|data| {
            if data.shares.len() <= 1 {
                return Err(AppError::Validation(
                    "At least one saved share must remain.".into(),
                ));
            }
            let before = data.shares.len();
            data.shares.retain(|share| share.id != id);
            if data.shares.len() == before {
                return Err(AppError::NotFound(format!("share {id}")));
            }
            if data.active_share_id == id
                && let Some(first) = data.shares.first()
            {
                data.active_share_id = first.id.clone();
            }
            Ok(data.shares.clone())
        })
    }

    /// Select a saved share and refresh its folder tree.
    pub fn select_share(&self, id: &str) -> Result<Snapshot, AppError> {
        self.write(|data| {
            if !data.shares.iter().any(|share| share.id == id) {
                return Err(AppError::NotFound(format!("share {id}")));
            }
            data.active_share_id = id.to_string();
            Ok(data.clone())
        })
    }

    /// Set the local sync folder and rescan it.
    pub fn select_local_folder(&self, path: &str) -> Result<Snapshot, AppError> {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return Err(AppError::Validation("Choose a local folder first.".into()));
        }
        self.write(|data| {
            data.local_folder_path = trimmed.to_string();
            Ok(data.clone())
        })
    }

    /// Run the folder comparison. The stub re-emits the sample plan.
    pub fn compare_folders(&self) -> Result<Vec<ComparisonRow>, AppError> {
        self.read(|data| data.comparison.clone())
    }

    /// Replace the plan after the preview dialog edited the actions.
    pub fn save_comparison(
        &self,
        rows: Vec<ComparisonRow>,
    ) -> Result<Vec<ComparisonRow>, AppError> {
        if rows.is_empty() {
            return Err(AppError::Validation("The comparison plan is empty.".into()));
        }
        self.write(|data| {
            data.comparison = rows.clone();
            Ok(data.comparison.clone())
        })
    }

    pub fn queue(&self) -> Result<Vec<TransferJob>, AppError> {
        self.read(|data| data.queue.clone())
    }

    /// Queue the non-skipped comparison rows as transfers.
    pub fn start_transfers(&self) -> Result<Vec<TransferJob>, AppError> {
        self.write(|data| {
            let mut added = Vec::new();
            let folder = data.local_folder_path.trim_end_matches('\\').to_string();
            let route_id = data.settings.preferred_debrid_route_id.clone();
            let route_name = route_label(data, &route_id);
            let segments = if data.settings.segmented_downloads_enabled {
                data.settings.maximum_segments_per_file.clamp(1, 8)
            } else {
                1
            };
            for row in &data.comparison {
                if row.action == SyncPlanAction::Skip {
                    continue;
                }
                let id = format!("job-{}", row.id);
                if data.queue.iter().any(|job| job.id == id) {
                    continue;
                }
                let target = if row.target_name.trim().is_empty() {
                    row.file_name.clone()
                } else {
                    row.target_name.clone()
                };
                let save_path = if folder.is_empty() {
                    target.clone()
                } else {
                    format!("{folder}\\{target}")
                };
                added.push(TransferJob {
                    id,
                    file_name: target,
                    cloud_path: row.cloud_path.clone(),
                    save_path,
                    status: DownloadJobStatus::Queued,
                    bytes_downloaded: 0,
                    total_bytes: row.size_bytes,
                    bytes_per_second: 0,
                    eta_seconds: 0,
                    route_id: route_id.clone(),
                    route_name: route_name.clone(),
                    segments,
                    error: String::new(),
                });
            }
            data.queue.extend(added);
            Ok(data.queue.clone())
        })
    }

    /// Pause, resume, or cancel a transfer queue row.
    pub fn control_transfer(
        &self,
        id: &str,
        action: TransferAction,
    ) -> Result<Vec<TransferJob>, AppError> {
        self.write(|data| match action {
            TransferAction::Cancel => {
                let before = data.queue.len();
                data.queue.retain(|job| job.id != id);
                if data.queue.len() == before {
                    return Err(AppError::NotFound(format!("transfer {id}")));
                }
                Ok(data.queue.clone())
            }
            TransferAction::Pause => {
                let job = data
                    .queue
                    .iter_mut()
                    .find(|job| job.id == id)
                    .ok_or_else(|| AppError::NotFound(format!("transfer {id}")))?;
                if !matches!(
                    job.status,
                    DownloadJobStatus::Queued | DownloadJobStatus::Downloading
                ) {
                    return Err(AppError::Validation(
                        "Only active transfers can be paused.".into(),
                    ));
                }
                job.status = DownloadJobStatus::Paused;
                job.bytes_per_second = 0;
                job.eta_seconds = 0;
                Ok(data.queue.clone())
            }
            TransferAction::Resume => {
                let job = data
                    .queue
                    .iter_mut()
                    .find(|job| job.id == id)
                    .ok_or_else(|| AppError::NotFound(format!("transfer {id}")))?;
                if !job.status.is_resumable() {
                    return Err(AppError::Validation(
                        "That transfer already finished.".into(),
                    ));
                }
                let speed = if job.bytes_per_second == 0 {
                    1_048_576
                } else {
                    job.bytes_per_second
                };
                job.status = DownloadJobStatus::Downloading;
                job.bytes_per_second = speed;
                let remaining = job.total_bytes.saturating_sub(job.bytes_downloaded);
                job.eta_seconds = remaining.div_ceil(speed).max(1);
                Ok(data.queue.clone())
            }
        })
    }

    pub fn history(&self) -> Result<Vec<HistoryEntry>, AppError> {
        self.read(|data| data.history.clone())
    }

    /// "Clear completed" on the download manager footer.
    pub fn clear_completed_history(&self) -> Result<Vec<HistoryEntry>, AppError> {
        self.write(|data| {
            data.history
                .retain(|entry| entry.status != DownloadJobStatus::Completed);
            Ok(data.history.clone())
        })
    }

    /// "Resume / retry" on the download manager footer.
    pub fn retry_history(&self, ids: &[String]) -> Result<Vec<TransferJob>, AppError> {
        if ids.is_empty() {
            return Err(AppError::Validation(
                "Select one or more paused, failed, or queued downloads.".into(),
            ));
        }
        self.write(|data| {
            let mut retried = Vec::new();
            for id in ids {
                let Some(entry) = data.history.iter().find(|entry| &entry.id == id) else {
                    return Err(AppError::NotFound(format!("history entry {id}")));
                };
                if !entry.status.is_resumable() {
                    return Err(AppError::Validation(format!(
                        "{} is not resumable.",
                        entry.file_name
                    )));
                }
                if data.queue.iter().any(|job| job.id == entry.id) {
                    continue;
                }
                retried.push(TransferJob {
                    id: entry.id.clone(),
                    file_name: entry.file_name.clone(),
                    cloud_path: entry.save_path.clone(),
                    save_path: entry.save_path.clone(),
                    status: DownloadJobStatus::Queued,
                    bytes_downloaded: entry.bytes_on_disk,
                    total_bytes: entry.bytes_on_disk,
                    bytes_per_second: 0,
                    eta_seconds: 0,
                    route_id: "auto".to_string(),
                    route_name: entry.route_name.clone(),
                    segments: 1,
                    error: String::new(),
                });
            }
            data.queue.append(&mut retried);
            Ok(data.queue.clone())
        })
    }

    pub fn accounts(&self) -> Result<Vec<Account>, AppError> {
        self.read(|data| data.accounts.clone())
    }

    /// Insert or update an account (the "Save & connect" button).
    pub fn save_account(&self, account: Account) -> Result<Vec<Account>, AppError> {
        if account.display_name.trim().is_empty() {
            return Err(AppError::Validation("Enter an account name.".into()));
        }
        self.write(|data| {
            let mut saved = account;
            saved.display_name = saved.display_name.trim().to_string();
            saved.user_name = saved.user_name.trim().to_string();
            saved.server_url = saved.server_url.trim().to_string();
            if saved.provider_name.trim().is_empty() {
                saved.provider_name = provider_display_name(saved.provider).to_string();
            }
            let provider = saved.provider;
            let activate = saved.is_active;
            match data.accounts.iter_mut().find(|item| item.id == saved.id) {
                Some(existing) => *existing = saved.clone(),
                None => {
                    if saved.id.trim().is_empty() {
                        return Err(AppError::Validation("The account needs an id.".into()));
                    }
                    data.accounts.push(saved.clone());
                }
            }
            if activate {
                activate_single(data, provider, &saved.id);
            }
            Ok(data.accounts.clone())
        })
    }

    /// "Activate" on the account manager: one active account per provider.
    pub fn activate_account(&self, id: &str) -> Result<Vec<Account>, AppError> {
        self.write(|data| {
            let provider = data
                .accounts
                .iter()
                .find(|account| account.id == id)
                .map(|account| account.provider)
                .ok_or_else(|| AppError::NotFound(format!("account {id}")))?;
            activate_single(data, provider, id);
            Ok(data.accounts.clone())
        })
    }

    /// "Remove" on the account manager; promotes a sibling when needed.
    pub fn remove_account(&self, id: &str) -> Result<Vec<Account>, AppError> {
        self.write(|data| {
            let Some(removed) = data
                .accounts
                .iter()
                .find(|account| account.id == id)
                .cloned()
            else {
                return Err(AppError::NotFound(format!("account {id}")));
            };
            data.accounts.retain(|account| account.id != id);
            if removed.is_active {
                let replacement = data
                    .accounts
                    .iter()
                    .find(|account| account.provider == removed.provider)
                    .map(|account| account.id.clone());
                if let Some(next) = replacement {
                    activate_single(data, removed.provider, &next);
                }
            }
            Ok(data.accounts.clone())
        })
    }

    pub fn routes(&self) -> Result<Vec<RouteOption>, AppError> {
        self.read(|data| data.routes.clone())
    }

    pub fn settings(&self) -> Result<Settings, AppError> {
        self.read(|data| data.settings.clone())
    }

    /// "Done" on the settings dialog. Ranges mirror the WinForms numeric boxes.
    pub fn save_settings(&self, settings: Settings) -> Result<Settings, AppError> {
        validate_settings(&settings)?;
        self.write(|data| {
            data.settings = settings;
            Ok(data.settings.clone())
        })
    }

    /// "Run test" on the DNS and proxy tab.
    pub fn run_network_test(&self) -> Result<NetworkTestResult, AppError> {
        self.read(|data| {
            let mut result = data.network_test.clone();
            if data.settings.proxy_mode == 2 && data.settings.proxy_url.trim().is_empty() {
                result.ok = false;
                result.message = "Custom proxy selected without a proxy URL".to_string();
                result.resolved_addresses.clear();
                result.latency_ms = 0;
                return result;
            }
            result.ok = true;
            result.message = format!(
                "DNS and HTTPS reachable via {} ({})",
                data.settings.dns_transport_label(),
                data.settings.dns_provider_label()
            );
            result
        })
    }
}

fn activate_single(data: &mut Snapshot, provider: AccountProvider, id: &str) {
    for account in data
        .accounts
        .iter_mut()
        .filter(|item| item.provider == provider)
    {
        account.is_active = account.id == id;
    }
}

fn validate_settings(settings: &Settings) -> Result<(), AppError> {
    if !(1..=32).contains(&settings.maximum_downloads) {
        return Err(AppError::Validation(
            "Concurrent downloads must be between 1 and 32.".into(),
        ));
    }
    if !(1..=8).contains(&settings.maximum_segments_per_file) {
        return Err(AppError::Validation(
            "Segments per large file must be between 1 and 8.".into(),
        ));
    }
    if !(1..=32).contains(&settings.maximum_downloads_per_host) {
        return Err(AppError::Validation(
            "Downloads per host must be between 1 and 32.".into(),
        ));
    }
    if settings.overwrite_mode > 3 {
        return Err(AppError::Validation("Unknown overwrite mode.".into()));
    }
    if settings.dns_provider > 5 {
        return Err(AppError::Validation("Unknown DNS resolver.".into()));
    }
    if settings.dns_transport > 2 {
        return Err(AppError::Validation("Unknown DNS protocol.".into()));
    }
    if settings.dns_provider == 5 && settings.custom_dns_server.trim().is_empty() {
        return Err(AppError::Validation("Enter a custom DNS endpoint.".into()));
    }
    if settings.proxy_mode > 2 {
        return Err(AppError::Validation("Unknown proxy mode.".into()));
    }
    if !(5..=120).contains(&settings.connect_timeout_seconds) {
        return Err(AppError::Validation(
            "The connect timeout must be between 5 and 120 seconds.".into(),
        ));
    }
    if !(0.0..=1.0).contains(&settings.check_file_size_error) {
        return Err(AppError::Validation(
            "The accepted size ratio must be between 0 and 1.".into(),
        ));
    }
    if settings.retry_max > 100 {
        return Err(AppError::Validation(
            "Maximum retries must not exceed 100.".into(),
        ));
    }
    if settings.retry_delay > 600_000 {
        return Err(AppError::Validation(
            "The base retry delay must not exceed 600000 ms.".into(),
        ));
    }
    if !(5..=600).contains(&settings.flare_solverr_timeout_seconds) {
        return Err(AppError::Validation(
            "The FlareSolverr timeout must be between 5 and 600 seconds.".into(),
        ));
    }
    Ok(())
}

/// Provider labels used by the account grid, mirroring
/// `CloudAccountEditorForm.ProviderDisplayName`.
pub fn provider_display_name(provider: AccountProvider) -> &'static str {
    match provider {
        AccountProvider::Mega => "MEGA",
        AccountProvider::YandexDisk => "Yandex Disk",
        AccountProvider::WebDav => "WebDAV / Nextcloud / ownCloud",
        AccountProvider::Dropbox => "Dropbox",
        AccountProvider::GoogleDrive => "Google Drive",
        AccountProvider::AllDebrid => "AllDebrid",
        AccountProvider::RealDebrid => "Real-Debrid",
        AccountProvider::DebridLink => "Debrid-Link",
        AccountProvider::Premiumize => "Premiumize.me",
        AccountProvider::TorBox => "TorBox",
    }
}

fn route_label(data: &Snapshot, route_id: &str) -> String {
    data.routes
        .iter()
        .find(|route| route.id == route_id)
        .map(|route| route.name.clone())
        .unwrap_or_else(|| "Automatic".to_string())
}
