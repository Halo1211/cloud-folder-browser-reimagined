//! Adapters from the UI's view models to the Rust service crates.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

#[cfg(test)]
use cfb_accounts::AesGcmSecretProtector;
use cfb_accounts::{
    AppSettings, CloudAccountProfile, CloudAccountProvider, CloudAccountStore,
    KeyringSecretProtector, SecretProtector, SettingsBackupService, SettingsBackupSnapshot,
    ShareCredentialCacheCodec,
};
use cfb_download::{
    DownloadConfig, DownloadControl, DownloadEvent, DownloadHistoryEntry, DownloadHistoryStore,
    DownloadJob, DownloadManager, DownloadStatus, MegaDownloadSource, OverwriteMode,
};
use cfb_export::{FogLinkServer, create_archive, create_jd_export_link};
use cfb_model::{
    ChecksumManifestStore, CloudFile, CloudFolder, LocalFolder, SyncDifference, SyncPlanAction,
    SyncPlanBuilder, SyncPlanItem, SyncPlanProgress, build_sync_plan,
};
use cfb_net::{
    DnsProviderMode, DnsTransport, DownloadLinkResolver, NetworkConfiguration,
    ProviderHealthCheckService, ProviderHealthState, ProxyMode, route_ids,
};
use cfb_providers::{
    CloudProviderLoadContext, CloudProviderRegistry, MegaPublicNode, MegaPublicNodeKind,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::{
    error::AppError,
    model::{
        Account, AccountProvider, CheckState, ComparisonRow, DownloadJobStatus, FileNode,
        HistoryEntry, NetworkTestResult, NodeKind, RouteKind, RouteOption, Settings, Share,
        Snapshot, SyncDifference as UiSyncDifference, SyncPlanAction as UiSyncPlanAction,
        ThemeMode, TransferAction, TransferJob,
    },
};

const PRODUCT_NAME: &str = "Cloud Folder Browser Reimagined";
const REPOSITORY_URL: &str = "https://github.com/Halo1211/cloud-folder-browser-reimagined";
const PROGRESS_EVENT: &str = "download-progress";
static MEGA_API_SEQUENCE: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct SavedShares {
    #[serde(default)]
    active_share_id: String,
    #[serde(default)]
    shares: Vec<Share>,
}

struct Backend {
    shares: SavedShares,
    remote_folder: Option<CloudFolder>,
    mega_nodes: Vec<MegaPublicNode>,
    local_folder: Option<PathBuf>,
    comparison: Vec<ComparisonRow>,
    plan: Vec<SyncPlanItem>,
    queue: HashMap<String, TransferJob>,
    controls: HashMap<String, DownloadControl>,
    settings: Settings,
    theme_mode: ThemeMode,
    network_test: NetworkTestResult,
}

/// Shared application state. All mutable UI/backend state is protected by a
/// Tokio mutex; file-backed crates retain their own synchronization.
pub struct AppState {
    data_directory: PathBuf,
    backend: Mutex<Backend>,
    accounts: CloudAccountStore,
    history: Arc<DownloadHistoryStore>,
    protector: Arc<dyn SecretProtector>,
    providers: CloudProviderRegistry,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgressEvent {
    pub job_id: String,
    pub status: String,
    pub bytes_transferred: u64,
    pub total_bytes: Option<u64>,
    pub percent: Option<u8>,
    pub bytes_per_second: u64,
    pub eta_seconds: Option<u64>,
    pub error: String,
}

impl AppState {
    pub fn open_default() -> Result<Self, AppError> {
        let protector = KeyringSecretProtector::load("CloudFolderBrowser", "Application")
            .map_err(backend_error)?;
        let protector: Arc<dyn SecretProtector> = Arc::new(protector);
        Self::new(
            application_data_directory()?.join("CloudFolderBrowser"),
            protector,
        )
    }

    fn new(data_directory: PathBuf, protector: Arc<dyn SecretProtector>) -> Result<Self, AppError> {
        fs::create_dir_all(&data_directory).map_err(backend_error)?;
        let accounts =
            CloudAccountStore::new(data_directory.join("accounts.json"), protector.clone())
                .map_err(backend_error)?;
        let history = Arc::new(DownloadHistoryStore::with_secret_protector(
            data_directory.join("download-history.json"),
            protector.clone(),
        ));
        let shares = read_json_or_default::<SavedShares>(&data_directory.join("shares.json"))?;
        let settings = read_json_or_default::<Settings>(&data_directory.join("settings.json"))?;
        Ok(Self {
            data_directory,
            backend: Mutex::new(Backend {
                shares,
                remote_folder: None,
                mega_nodes: Vec::new(),
                local_folder: None,
                comparison: Vec::new(),
                plan: Vec::new(),
                queue: HashMap::new(),
                controls: HashMap::new(),
                settings,
                theme_mode: ThemeMode::System,
                network_test: NetworkTestResult {
                    ok: false,
                    message: "Network diagnostics have not been run.".into(),
                    resolved_addresses: Vec::new(),
                    latency_ms: 0,
                },
            }),
            accounts,
            history,
            protector,
            providers: CloudProviderRegistry::create_default(),
        })
    }

    #[cfg(test)]
    pub(crate) fn for_test(data_directory: &Path) -> Result<Self, AppError> {
        fs::create_dir_all(data_directory).map_err(backend_error)?;
        let protector = AesGcmSecretProtector::new(&[41; 32]).map_err(backend_error)?;
        Self::new(data_directory.to_path_buf(), Arc::new(protector))
    }

    #[cfg(test)]
    pub(crate) async fn set_remote_folder_for_test(&self, folder: CloudFolder) {
        self.backend.lock().await.remote_folder = Some(folder);
    }

    pub async fn snapshot(&self) -> Result<Snapshot, AppError> {
        let state = self.backend.lock().await;
        let accounts = self.accounts()?;
        let history = self.history_entries().await?;
        let cloud_tree = state
            .remote_folder
            .as_ref()
            .map(|folder| vec![cloud_folder_node(folder)])
            .unwrap_or_default();
        let local_tree = state
            .local_folder
            .as_deref()
            .map(LocalFolder::scan)
            .map(|folder| vec![local_folder_node(&folder)])
            .unwrap_or_default();
        Ok(Snapshot {
            product_name: PRODUCT_NAME.into(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            repository_url: REPOSITORY_URL.into(),
            theme_mode: state.theme_mode,
            local_folder_path: state
                .local_folder
                .as_deref()
                .map_or_else(String::new, |path| path.to_string_lossy().into_owned()),
            active_share_id: state.shares.active_share_id.clone(),
            shares: state.shares.shares.clone(),
            cloud_tree,
            local_tree,
            comparison: state.comparison.clone(),
            queue: sorted_queue(&state.queue),
            history,
            accounts,
            routes: self.routes()?,
            settings: state.settings.clone(),
            network_test: state.network_test.clone(),
        })
    }

    pub async fn theme_mode(&self) -> ThemeMode {
        self.backend.lock().await.theme_mode
    }

    pub async fn set_theme_mode(&self, mode: ThemeMode) -> ThemeMode {
        self.backend.lock().await.theme_mode = mode;
        mode
    }

    pub async fn shares(&self) -> Vec<Share> {
        self.backend.lock().await.shares.shares.clone()
    }

    pub async fn save_share(&self, mut share: Share) -> Result<Vec<Share>, AppError> {
        share.name = share.name.trim().to_owned();
        share.key = share.key.trim().to_owned();
        if share.name.is_empty() {
            return Err(AppError::Validation(
                "Enter a name for the saved share.".into(),
            ));
        }
        if share.key.is_empty() {
            return Err(AppError::Validation("Enter the public folder key.".into()));
        }
        if share.id.trim().is_empty() {
            return Err(AppError::Validation("The share needs an id.".into()));
        }
        let mut state = self.backend.lock().await;
        match state
            .shares
            .shares
            .iter_mut()
            .find(|saved| saved.id == share.id)
        {
            Some(existing) => *existing = share,
            None => {
                state.shares.active_share_id.clone_from(&share.id);
                state.shares.shares.push(share);
            }
        }
        write_json(&self.data_directory.join("shares.json"), &state.shares)?;
        Ok(state.shares.shares.clone())
    }

    pub async fn delete_share(&self, id: &str) -> Result<Vec<Share>, AppError> {
        let mut state = self.backend.lock().await;
        if state.shares.shares.len() <= 1 {
            return Err(AppError::Validation(
                "At least one saved share must remain.".into(),
            ));
        }
        let before = state.shares.shares.len();
        state.shares.shares.retain(|share| share.id != id);
        if state.shares.shares.len() == before {
            return Err(AppError::NotFound(format!("share {id}")));
        }
        if state.shares.active_share_id == id {
            state.shares.active_share_id = state
                .shares
                .shares
                .first()
                .map_or_else(String::new, |share| share.id.clone());
        }
        state.remote_folder = None;
        state.mega_nodes.clear();
        state.comparison.clear();
        state.plan.clear();
        write_json(&self.data_directory.join("shares.json"), &state.shares)?;
        Ok(state.shares.shares.clone())
    }

    pub async fn select_share(&self, id: &str) -> Result<Snapshot, AppError> {
        let share = {
            let state = self.backend.lock().await;
            state
                .shares
                .shares
                .iter()
                .find(|share| share.id == id)
                .cloned()
                .ok_or_else(|| AppError::NotFound(format!("share {id}")))?
        };
        let context = CloudProviderLoadContext::default()
            .with_network(network_configuration(&self.get_settings().await));
        let loaded = self
            .providers
            .load_async(&share.key, &context, None, &CancellationToken::new())
            .await
            .map_err(backend_error)?;
        let mut folder = loaded.folder;
        let mega_nodes = loaded.mega_nodes;
        folder.calculate_folder_size();
        let mut state = self.backend.lock().await;
        state.shares.active_share_id = share.id;
        state.remote_folder = Some(folder);
        state.mega_nodes = mega_nodes;
        state.comparison.clear();
        state.plan.clear();
        write_json(&self.data_directory.join("shares.json"), &state.shares)?;
        drop(state);
        self.snapshot().await
    }

    pub async fn select_local_folder(&self, path: &str) -> Result<Snapshot, AppError> {
        let path = PathBuf::from(path.trim());
        if path.as_os_str().is_empty() || !path.is_dir() {
            return Err(AppError::Validation(
                "Choose an existing local folder first.".into(),
            ));
        }
        let mut state = self.backend.lock().await;
        state.local_folder = Some(path);
        state.comparison.clear();
        state.plan.clear();
        drop(state);
        self.snapshot().await
    }

    pub async fn compare_folders(
        &self,
        selected_paths: &[String],
    ) -> Result<Vec<ComparisonRow>, AppError> {
        if selected_paths.is_empty() {
            let mut state = self.backend.lock().await;
            state.comparison.clear();
            state.plan.clear();
            return Ok(Vec::new());
        }
        let (remote, local_path, settings) = {
            let state = self.backend.lock().await;
            (
                state.remote_folder.clone().ok_or_else(|| {
                    AppError::Validation("Connect to a cloud share first.".into())
                })?,
                state
                    .local_folder
                    .clone()
                    .ok_or_else(|| AppError::Validation("Choose a local folder first.".into()))?,
                state.settings.clone(),
            )
        };
        let selected: std::collections::HashSet<&str> =
            selected_paths.iter().map(String::as_str).collect();
        let selected_folder = CloudFolder {
            files: remote
                .get_flat_files_list()
                .into_iter()
                .filter(|file| selected.contains(file.path.as_str()))
                .collect(),
            ..CloudFolder::default()
        };
        let mut progress = |_progress: SyncPlanProgress| {};
        let checksum_store = ChecksumManifestStore::default_store();
        let plan = build_sync_plan(
            &[],
            &[selected_folder],
            &local_path,
            true,
            settings.verify_sha256,
            SyncPlanBuilder {
                checksum_store: settings.verify_sha256.then_some(&checksum_store),
                progress: Some(&mut progress),
                cancelled: None,
            },
        )
        .map_err(backend_error)?;
        let rows: Vec<ComparisonRow> = plan.iter().map(comparison_row).collect();
        let mut state = self.backend.lock().await;
        state.comparison.clone_from(&rows);
        state.plan = plan;
        Ok(rows)
    }

    pub async fn save_comparison(
        &self,
        rows: Vec<ComparisonRow>,
    ) -> Result<Vec<ComparisonRow>, AppError> {
        if rows.is_empty() {
            return Err(AppError::Validation("The comparison plan is empty.".into()));
        }
        let mut state = self.backend.lock().await;
        for row in &rows {
            let item = state
                .plan
                .iter_mut()
                .find(|item| item.file.path == row.cloud_path)
                .ok_or_else(|| AppError::NotFound(format!("comparison row {}", row.id)))?;
            item.action = from_ui_action(row.action);
            item.target_name.clone_from(&row.target_name);
            item.apply();
        }
        state.comparison.clone_from(&rows);
        Ok(state.comparison.clone())
    }

    pub async fn queue(&self) -> Vec<TransferJob> {
        sorted_queue(&self.backend.lock().await.queue)
    }

    pub async fn start_transfers(
        self: &Arc<Self>,
        app: tauri::AppHandle,
    ) -> Result<Vec<TransferJob>, AppError> {
        let (plan, settings, mega_nodes) = {
            let state = self.backend.lock().await;
            (
                state
                    .plan
                    .iter()
                    .filter(|item| item.action != SyncPlanAction::Skip)
                    .cloned()
                    .collect::<Vec<_>>(),
                state.settings.clone(),
                state.mega_nodes.clone(),
            )
        };
        let config = download_configuration(&settings);
        let client = configured_http_client(&settings)?;
        for item in plan {
            let file_name = if item.action == SyncPlanAction::Rename {
                cfb_model::paths::get_safe_path_name(&item.target_name)
            } else {
                item.file.name.clone()
            };
            let destination = item
                .get_target_local_path_for(item.action, &file_name)
                .map_err(backend_error)?;
            let mut file = item.file;
            file.local_name_override.clone_from(&file_name);
            let mut job = match mega_public_node(&file, &mega_nodes) {
                Some(node) => {
                    let source = mega_download_source(node, &settings).await?;
                    DownloadJob::mega(
                        file.download_history_id
                            .clone()
                            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
                        file_name.clone(),
                        source,
                        destination,
                        u64::try_from(file.size.max(0)).ok(),
                    )
                }
                None => DownloadJob::from_cloud_file(&file, destination)
                    .map_err(AppError::Validation)?,
            };
            job.file_name.clone_from(&file_name);
            job.cloud_path = file.path.clone();
            job.requested_route_id = settings.preferred_debrid_route_id.clone();
            job.overwrite_mode = match settings.overwrite_mode {
                0 => OverwriteMode::Never,
                2 => OverwriteMode::IfRemoteNewer,
                3 => OverwriteMode::Ask,
                _ => OverwriteMode::Always,
            };
            let id = job.id.clone();
            {
                let mut state = self.backend.lock().await;
                if state.queue.contains_key(&id) {
                    continue;
                }
                state.queue.insert(id.clone(), transfer_job(&job));
            }
            let manager = DownloadManager::new(config.clone(), None)
                .with_http_client(client.clone())
                .with_history_store(self.history.clone());
            let manager = if job.requires_link_resolver {
                match self.link_resolver(&settings.preferred_debrid_route_id) {
                    Some(resolver) => manager.with_link_resolver(resolver),
                    None => manager,
                }
            } else {
                manager
            };
            let manager = Arc::new(manager);
            let control = manager.control();
            self.backend
                .lock()
                .await
                .controls
                .insert(id.clone(), control);
            spawn_download(Arc::clone(self), app.clone(), manager, job);
        }
        Ok(self.queue().await)
    }

    pub async fn control_transfer(
        &self,
        id: &str,
        action: TransferAction,
    ) -> Result<Vec<TransferJob>, AppError> {
        let mut state = self.backend.lock().await;
        let control = state
            .controls
            .get(id)
            .cloned()
            .ok_or_else(|| AppError::NotFound(format!("transfer {id}")))?;
        let job = state
            .queue
            .get_mut(id)
            .ok_or_else(|| AppError::NotFound(format!("transfer {id}")))?;
        match action {
            TransferAction::Pause => {
                control.pause();
                job.status = DownloadJobStatus::Paused;
            }
            TransferAction::Resume => {
                control.resume();
                job.status = DownloadJobStatus::Downloading;
            }
            TransferAction::Cancel => {
                control.cancel();
                state.queue.remove(id);
                state.controls.remove(id);
            }
        }
        Ok(sorted_queue(&state.queue))
    }

    pub async fn history_entries(&self) -> Result<Vec<HistoryEntry>, AppError> {
        self.history
            .get_all()
            .await
            .map(|entries| entries.iter().map(history_entry).collect())
            .map_err(backend_error)
    }

    pub async fn clear_completed_history(&self) -> Result<Vec<HistoryEntry>, AppError> {
        self.history
            .remove_completed()
            .await
            .map_err(backend_error)?;
        self.history_entries().await
    }

    pub async fn retry_history(
        self: &Arc<Self>,
        ids: &[String],
        app: tauri::AppHandle,
    ) -> Result<Vec<TransferJob>, AppError> {
        let entries = self.history.get_all().await.map_err(backend_error)?;
        if ids.is_empty() {
            return Err(AppError::Validation(
                "Select one or more paused, failed, or queued downloads.".into(),
            ));
        }
        for id in ids {
            let entry = entries
                .iter()
                .find(|entry| &entry.id == id)
                .ok_or_else(|| AppError::NotFound(format!("history entry {id}")))?;
            let job = entry.to_retry_job().ok_or_else(|| {
                AppError::Validation(format!("{} cannot be resumed.", entry.file_name))
            })?;
            let settings = self.get_settings().await;
            let config = download_configuration(&settings);
            let client = configured_http_client(&settings)?;
            let manager = Arc::new(
                DownloadManager::new(config, None)
                    .with_http_client(client)
                    .with_history_store(self.history.clone()),
            );
            let control = manager.control();
            {
                let mut state = self.backend.lock().await;
                state.queue.insert(job.id.clone(), transfer_job(&job));
                state.controls.insert(job.id.clone(), control);
            }
            spawn_download(Arc::clone(self), app.clone(), manager, job);
        }
        Ok(self.queue().await)
    }

    pub fn accounts(&self) -> Result<Vec<Account>, AppError> {
        self.accounts
            .get_all()
            .map(|accounts| accounts.iter().map(account_view).collect())
            .map_err(backend_error)
    }

    pub fn routes(&self) -> Result<Vec<RouteOption>, AppError> {
        let mut routes = vec![
            RouteOption {
                id: route_ids::AUTOMATIC.into(),
                name: "Automatic".into(),
                kind: RouteKind::Automatic,
            },
            RouteOption {
                id: route_ids::DIRECT.into(),
                name: "Direct".into(),
                kind: RouteKind::Direct,
            },
            RouteOption {
                id: route_ids::MEGA_NATIVE.into(),
                name: "MEGA native".into(),
                kind: RouteKind::Native,
            },
        ];
        for profile in self.accounts.get_all().map_err(backend_error)? {
            if is_debrid_provider(profile.provider) {
                routes.push(RouteOption {
                    id: route_ids::for_account(&profile.id.to_string()),
                    name: format!(
                        "{} — {}",
                        profile.provider.provider_name(),
                        profile.display_name
                    ),
                    kind: RouteKind::Debrid,
                });
            }
        }
        Ok(routes)
    }

    pub fn save_account(
        &self,
        account: Account,
        secret: Option<String>,
    ) -> Result<Vec<Account>, AppError> {
        if account.display_name.trim().is_empty() {
            return Err(AppError::Validation("Enter an account name.".into()));
        }
        let id = uuid::Uuid::parse_str(&account.id)
            .map_err(|_| AppError::Validation("The account id is invalid.".into()))?;
        let provider = account_provider(account.provider);
        let existing = self
            .accounts
            .get_all()
            .map_err(backend_error)?
            .into_iter()
            .find(|profile| profile.id == id);
        let mut profile = existing.unwrap_or_else(|| CloudAccountProfile {
            id,
            provider,
            display_name: String::new(),
            user_name: String::new(),
            server_url: String::new(),
            secret: String::new(),
            secret_kind: "token".into(),
            is_active: false,
            updated_utc: chrono::Utc::now(),
            legacy_dpapi_secret: false,
        });
        profile.provider = provider;
        profile.display_name = account.display_name;
        profile.user_name = account.user_name;
        profile.server_url = account.server_url;
        profile.is_active = account.is_active;
        if let Some(secret) = secret.filter(|secret| !secret.is_empty()) {
            profile.secret = secret;
        }
        self.accounts
            .upsert(&mut profile, account.is_active)
            .map_err(backend_error)?;
        self.accounts()
    }

    pub fn activate_account(&self, id: &str) -> Result<Vec<Account>, AppError> {
        let id =
            uuid::Uuid::parse_str(id).map_err(|_| AppError::NotFound(format!("account {id}")))?;
        let profile = self
            .accounts
            .get_all()
            .map_err(backend_error)?
            .into_iter()
            .find(|profile| profile.id == id)
            .ok_or_else(|| AppError::NotFound(format!("account {id}")))?;
        self.accounts
            .set_active(profile.provider, id)
            .map_err(backend_error)?;
        self.accounts()
    }

    pub fn remove_account(&self, id: &str) -> Result<Vec<Account>, AppError> {
        let id =
            uuid::Uuid::parse_str(id).map_err(|_| AppError::NotFound(format!("account {id}")))?;
        if !self
            .accounts
            .get_all()
            .map_err(backend_error)?
            .iter()
            .any(|profile| profile.id == id)
        {
            return Err(AppError::NotFound(format!("account {id}")));
        }
        self.accounts.remove(id).map_err(backend_error)?;
        self.accounts()
    }

    fn link_resolver(&self, route_id: &str) -> Option<Arc<dyn DownloadLinkResolver>> {
        let profiles = self.accounts.get_all().ok()?;
        let requested_id = route_ids::account_id_from_route_id(route_id);
        let profile = profiles.iter().find(|profile| {
            is_debrid_provider(profile.provider)
                && requested_id.map_or(profile.is_active, |id| profile.id.to_string() == id)
        })?;
        self.providers.create_link_resolver(profile).map(Arc::from)
    }

    pub async fn get_settings(&self) -> Settings {
        self.backend.lock().await.settings.clone()
    }

    pub async fn save_settings(&self, settings: Settings) -> Result<Settings, AppError> {
        validate_settings(&settings)?;
        write_json(&self.data_directory.join("settings.json"), &settings)?;
        self.backend.lock().await.settings = settings.clone();
        Ok(settings)
    }

    pub async fn run_network_test(&self) -> Result<NetworkTestResult, AppError> {
        let settings = self.get_settings().await;
        let network = network_configuration(&settings);
        network.validate().map_err(backend_error)?;
        let Some(target) = ProviderHealthCheckService::create_safe_target(
            "Network",
            "Network connectivity",
            "https://example.com/",
        ) else {
            return Err(AppError::Backend(
                "Unable to initialize the network diagnostics endpoint.".into(),
            ));
        };
        let result = ProviderHealthCheckService::check(target, &network).await;
        let result = NetworkTestResult {
            ok: result.state != ProviderHealthState::Unreachable,
            message: format!(
                "{}: {} via {}",
                result.target.display_name, result.detail, result.route_description
            ),
            resolved_addresses: Vec::new(),
            latency_ms: u32::try_from(result.elapsed.as_millis()).unwrap_or(u32::MAX),
        };
        self.backend.lock().await.network_test = result.clone();
        Ok(result)
    }

    pub async fn export_settings_backup(&self, password: &str) -> Result<Vec<u8>, AppError> {
        let settings = self.get_settings().await;
        let mut values = backup_settings(&settings);
        values.public_folders_json =
            serde_json::to_string(&self.backend.lock().await.shares).map_err(backend_error)?;
        let app_settings = AppSettings {
            values,
            ..AppSettings::default()
        };
        let codec = ShareCredentialCacheCodec::new(self.protector.clone());
        let document = SettingsBackupService::capture(
            &app_settings,
            &self.accounts,
            &codec,
            self.protector.as_ref(),
        )
        .map_err(backend_error)?;
        SettingsBackupService::encrypt(&document, password).map_err(backend_error)
    }

    pub async fn import_settings_backup(
        &self,
        data: &[u8],
        password: &str,
    ) -> Result<Snapshot, AppError> {
        let codec = ShareCredentialCacheCodec::new(self.protector.clone());
        let document =
            SettingsBackupService::decrypt(data, password, &codec).map_err(backend_error)?;
        let mut app_settings = AppSettings::default();
        SettingsBackupService::apply(
            &document,
            &mut app_settings,
            &self.accounts,
            &codec,
            self.protector.as_ref(),
        )
        .map_err(backend_error)?;
        let settings = ui_settings(&app_settings.values);
        self.save_settings(settings).await?;
        self.backend.lock().await.theme_mode = match document.settings.theme_mode {
            1 => ThemeMode::Light,
            2 => ThemeMode::Dark,
            _ => ThemeMode::System,
        };
        if !document.settings.public_folders_json.trim().is_empty() {
            let shares =
                serde_json::from_str::<SavedShares>(&document.settings.public_folders_json)
                    .map_err(backend_error)?;
            write_json(&self.data_directory.join("shares.json"), &shares)?;
            self.backend.lock().await.shares = shares;
        }
        self.snapshot().await
    }

    pub async fn export_jdownloader(&self) -> Result<String, AppError> {
        let state = self.backend.lock().await;
        if state.remote_folder.is_none() {
            return Err(AppError::Validation(
                "Connect to a cloud share first.".into(),
            ));
        }
        let files: Vec<CloudFile> = state
            .plan
            .iter()
            .filter(|item| item.action != SyncPlanAction::Skip)
            .map(|item| item.file.clone())
            .collect();
        let folder_name = state
            .remote_folder
            .as_ref()
            .map_or_else(String::new, |folder| folder.name.clone());
        let path = create_archive(
            &files,
            &folder_name,
            &self.data_directory,
            create_jd_export_link,
        )
        .map_err(backend_error)?;
        Ok(path.to_string_lossy().into_owned())
    }

    pub async fn export_foglink(
        &self,
        server_address: &str,
        source_url: &str,
    ) -> Result<String, AppError> {
        let server = FogLinkServer::new(server_address).map_err(backend_error)?;
        let endpoint = server.encode_request_url(source_url);
        let client = configured_http_client(&self.get_settings().await)?;
        client
            .get(endpoint)
            .timeout(Duration::from_secs(45))
            .send()
            .await
            .map_err(|_| AppError::Backend("Unable to reach the FogLink server.".into()))?
            .text()
            .await
            .map_err(|_| AppError::Backend("FogLink returned an invalid response.".into()))
    }
}

fn spawn_download(
    state: Arc<AppState>,
    app: tauri::AppHandle,
    manager: Arc<DownloadManager>,
    job: DownloadJob,
) {
    tauri::async_runtime::spawn(async move {
        let id = job.id.clone();
        let (sender, mut receiver) = tokio::sync::mpsc::channel(128);
        let run_manager = Arc::clone(&manager);
        let run =
            tauri::async_runtime::spawn(async move { run_manager.run(vec![job], sender).await });
        while let Some(event) = receiver.recv().await {
            let progress = state.apply_download_event(&event).await;
            let _ = tauri::Emitter::emit(&app, PROGRESS_EVENT, progress);
        }
        if let Ok(Ok(report)) = run.await {
            let mut backend = state.backend.lock().await;
            if let Some(item) = backend.queue.get_mut(&id) {
                if report.completed > 0 {
                    item.status = DownloadJobStatus::Completed;
                } else if report.failed > 0 {
                    item.status = DownloadJobStatus::Failed;
                    if let Some(failure) = report.failures.first() {
                        item.error.clone_from(&failure.message);
                    }
                } else if report.skipped > 0 {
                    item.status = DownloadJobStatus::Skipped;
                } else if report.paused > 0 {
                    item.status = DownloadJobStatus::Paused;
                }
            }
            backend.controls.remove(&id);
            if let Some(item) = backend.queue.get(&id) {
                let progress = DownloadProgressEvent {
                    job_id: id,
                    status: format!("{:?}", item.status),
                    bytes_transferred: item.bytes_downloaded,
                    total_bytes: Some(item.total_bytes),
                    percent: None,
                    bytes_per_second: item.bytes_per_second,
                    eta_seconds: Some(item.eta_seconds),
                    error: item.error.clone(),
                };
                let _ = tauri::Emitter::emit(&app, PROGRESS_EVENT, progress);
            }
        }
    });
}

impl AppState {
    async fn apply_download_event(&self, event: &DownloadEvent) -> DownloadProgressEvent {
        let (id, status, bytes, total, percent, speed, eta, error) = match event {
            DownloadEvent::Queued { id } => {
                (id, "Queued", None, None, None, 0, None, String::new())
            }
            DownloadEvent::Started { id } => {
                (id, "Downloading", None, None, None, 0, None, String::new())
            }
            DownloadEvent::Progress {
                id,
                bytes_transferred,
                total_bytes,
                percent,
                bytes_per_second,
                eta,
            } => (
                id,
                "Downloading",
                Some(*bytes_transferred),
                *total_bytes,
                percent.and_then(percent_byte),
                *bytes_per_second as u64,
                eta.map(|eta| eta.as_secs()),
                String::new(),
            ),
            DownloadEvent::Retry { id, error, .. } => {
                (id, "Downloading", None, None, None, 0, None, error.clone())
            }
            DownloadEvent::StatusChanged { id, status } => (
                id,
                download_status_name(*status),
                None,
                None,
                None,
                0,
                None,
                String::new(),
            ),
        };
        let mut state = self.backend.lock().await;
        if let Some(job) = state.queue.get_mut(id) {
            job.status = parse_download_status(status);
            if let Some(bytes) = bytes {
                job.bytes_downloaded = bytes;
            }
            if let Some(total) = total {
                job.total_bytes = total;
            }
            if let Some(percent) = percent
                && job.total_bytes > 0
            {
                job.bytes_downloaded = u64::from(percent) * job.total_bytes / 100;
            }
            job.bytes_per_second = speed;
            job.eta_seconds = eta.unwrap_or_default();
            if !error.is_empty() {
                job.error = error.clone();
            }
            DownloadProgressEvent {
                job_id: id.clone(),
                status: status.into(),
                bytes_transferred: job.bytes_downloaded,
                total_bytes: (job.total_bytes > 0).then_some(job.total_bytes),
                percent,
                bytes_per_second: job.bytes_per_second,
                eta_seconds: eta,
                error,
            }
        } else {
            DownloadProgressEvent {
                job_id: id.clone(),
                status: status.into(),
                bytes_transferred: bytes.unwrap_or_default(),
                total_bytes: total,
                percent,
                bytes_per_second: speed,
                eta_seconds: eta,
                error,
            }
        }
    }
}

fn application_data_directory() -> Result<PathBuf, AppError> {
    if let Some(path) = std::env::var_os("LOCALAPPDATA") {
        return Ok(PathBuf::from(path));
    }
    if let Some(path) = std::env::var_os("XDG_DATA_HOME") {
        return Ok(PathBuf::from(path));
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|home| home.join(".local").join("share"))
        .ok_or_else(|| {
            AppError::Backend("Unable to determine the application data directory.".into())
        })
}

fn read_json_or_default<T>(path: &Path) -> Result<T, AppError>
where
    T: for<'de> Deserialize<'de> + Default,
{
    match fs::read_to_string(path) {
        Ok(json) => serde_json::from_str(&json).map_err(backend_error),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(backend_error(error)),
    }
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<(), AppError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(backend_error)?;
    }
    let json = serde_json::to_vec_pretty(value).map_err(backend_error)?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, json).map_err(backend_error)?;
    if path.exists() {
        let backup = path.with_extension("json.bak");
        if backup.exists() {
            fs::remove_file(&backup).map_err(backend_error)?;
        }
        fs::rename(path, &backup).map_err(backend_error)?;
        match fs::rename(&temporary, path) {
            Ok(()) => {
                let _ = fs::remove_file(backup);
                Ok(())
            }
            Err(error) => {
                let _ = fs::rename(&backup, path);
                Err(backend_error(error))
            }
        }
    } else {
        fs::rename(&temporary, path).map_err(backend_error)
    }
}

fn backend_error(error: impl std::fmt::Display) -> AppError {
    AppError::Backend(error.to_string())
}

fn mega_public_node<'a>(
    file: &CloudFile,
    nodes: &'a [MegaPublicNode],
) -> Option<&'a MegaPublicNode> {
    let url = file.public_url.as_deref()?;
    let parsed = reqwest::Url::parse(url).ok()?;
    let node_id = parsed
        .fragment()
        .and_then(|fragment| {
            fragment
                .split('/')
                .skip_while(|component| *component != "file")
                .nth(1)
        })
        .or_else(|| {
            parsed
                .path()
                .contains("/file/")
                .then(|| parsed.path_segments()?.next_back())
                .flatten()
        })?;
    nodes.iter().find(|node| {
        node.id == node_id && node.kind == MegaPublicNodeKind::File && node.mega_node.is_some()
    })
}

async fn mega_download_source(
    node: &MegaPublicNode,
    settings: &Settings,
) -> Result<MegaDownloadSource, AppError> {
    let public_node = node
        .mega_node
        .as_ref()
        .ok_or_else(|| AppError::Backend("MEGA node download metadata is missing.".into()))?;
    let file_key = public_node
        .key
        .clone()
        .ok_or_else(|| AppError::Backend("MEGA file key is missing.".into()))?;
    let iv = public_node
        .iv
        .clone()
        .ok_or_else(|| AppError::Backend("MEGA file IV is missing.".into()))?;
    let meta_mac = public_node
        .meta_mac
        .clone()
        .ok_or_else(|| AppError::Backend("MEGA file MAC is missing.".into()))?;

    let client = configured_http_client(settings)?;
    let sequence = MEGA_API_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let response = client
        .post("https://g.api.mega.co.nz/cs")
        .query(&[("id", sequence.to_string()), ("ak", "axhQiYyQ".to_owned())])
        .json(&[serde_json::json!({"a": "g", "p": node.id})])
        .send()
        .await
        .map_err(|_| AppError::Backend("MEGA download-link lookup failed.".into()))?
        .error_for_status()
        .map_err(|_| AppError::Backend("MEGA download-link lookup failed.".into()))?
        .json::<serde_json::Value>()
        .await
        .map_err(|_| AppError::Backend("MEGA returned an invalid download response.".into()))?;
    let entry = response
        .as_array()
        .and_then(|entries| entries.first())
        .ok_or_else(|| AppError::Backend("MEGA returned an empty download response.".into()))?;
    if entry.as_i64().is_some_and(|code| code != 0) {
        return Err(AppError::Backend(
            "MEGA rejected the requested file download.".into(),
        ));
    }
    let url = entry
        .get("g")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| AppError::Backend("MEGA response has no download URL.".into()))?;
    let expected_cipher_size = entry
        .get("s")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| AppError::Backend("MEGA response has no file size.".into()))?;
    Ok(MegaDownloadSource {
        url: url.to_owned(),
        file_key,
        iv,
        meta_mac,
        expected_cipher_size: Some(expected_cipher_size),
    })
}

fn configured_http_client(settings: &Settings) -> Result<reqwest::Client, AppError> {
    let network = network_configuration(settings);
    network.validate().map_err(backend_error)?;
    let mut builder = reqwest::Client::builder().connect_timeout(Duration::from_secs(u64::from(
        settings.connect_timeout_seconds,
    )));
    match network.proxy_mode {
        ProxyMode::Direct => builder = builder.no_proxy(),
        ProxyMode::System => {}
        ProxyMode::Custom => {
            let proxy_url =
                NetworkConfiguration::custom_proxy(&network.proxy_url).map_err(backend_error)?;
            let mut proxy = reqwest::Proxy::all(proxy_url).map_err(backend_error)?;
            if !network.proxy_username.trim().is_empty() {
                proxy = proxy.basic_auth(&network.proxy_username, &network.proxy_password);
            }
            builder = builder.proxy(proxy);
        }
    }
    if network.dns_provider != DnsProviderMode::System {
        let resolver = cfb_net::dns::ConfiguredDnsResolver::new(&network, network.connect_timeout)
            .map_err(backend_error)?;
        builder = builder.dns_resolver(Arc::new(resolver));
    }
    builder.build().map_err(backend_error)
}

fn cloud_folder_node(folder: &CloudFolder) -> FileNode {
    let mut children = Vec::new();
    for subfolder in &folder.subfolders {
        children.push(cloud_folder_node(subfolder));
    }
    for file in &folder.files {
        children.push(FileNode {
            id: file.path.clone(),
            name: file.name.clone(),
            kind: NodeKind::File,
            created_utc: file.created.to_rfc3339(),
            modified_utc: file.modified.to_rfc3339(),
            size_bytes: u64::try_from(file.size.max(0)).unwrap_or_default(),
            check_state: Some(CheckState::Unchecked),
            children: Vec::new(),
        });
    }
    FileNode {
        id: if folder.path.is_empty() {
            folder.name.clone()
        } else {
            folder.path.clone()
        },
        name: folder.name.clone(),
        kind: NodeKind::Folder,
        created_utc: folder.created.to_rfc3339(),
        modified_utc: folder.modified.to_rfc3339(),
        size_bytes: u64::try_from(folder.size.max(0)).unwrap_or_default(),
        check_state: Some(CheckState::Unchecked),
        children,
    }
}

fn local_folder_node(folder: &LocalFolder) -> FileNode {
    let mut children = Vec::new();
    for subfolder in &folder.subfolders {
        children.push(local_folder_node(subfolder));
    }
    for file in &folder.files {
        children.push(FileNode {
            id: file.full_path.to_string_lossy().into_owned(),
            name: file.name.clone(),
            kind: NodeKind::File,
            created_utc: file.created.to_rfc3339(),
            modified_utc: file.modified.to_rfc3339(),
            size_bytes: u64::try_from(file.size.max(0)).unwrap_or_default(),
            check_state: None,
            children: Vec::new(),
        });
    }
    FileNode {
        id: folder.path.clone(),
        name: folder.name.clone(),
        kind: NodeKind::Folder,
        created_utc: folder.created.to_rfc3339(),
        modified_utc: folder.modified.to_rfc3339(),
        size_bytes: u64::try_from(folder.size.max(0)).unwrap_or_default(),
        check_state: None,
        children,
    }
}

fn comparison_row(item: &SyncPlanItem) -> ComparisonRow {
    ComparisonRow {
        id: item.file.path.clone(),
        file_name: item.file.name.clone(),
        cloud_path: item.file.path.clone(),
        target_name: item.target_name.clone(),
        action: match item.action {
            SyncPlanAction::Download => UiSyncPlanAction::Download,
            SyncPlanAction::Overwrite => UiSyncPlanAction::Overwrite,
            SyncPlanAction::Skip => UiSyncPlanAction::Skip,
            SyncPlanAction::Rename => UiSyncPlanAction::Rename,
        },
        difference: match item.difference {
            SyncDifference::Missing => UiSyncDifference::Missing,
            SyncDifference::UpToDate => UiSyncDifference::UpToDate,
            SyncDifference::SizeMismatch => UiSyncDifference::SizeMismatch,
            SyncDifference::ModifiedMismatch => UiSyncDifference::ModifiedMismatch,
            SyncDifference::ChecksumMismatch => UiSyncDifference::ChecksumMismatch,
            SyncDifference::Unverified => UiSyncDifference::Unverified,
        },
        reason: item.reason.clone(),
        size_bytes: u64::try_from(item.file.size.max(0)).unwrap_or_default(),
        created_utc: item.file.created.to_rfc3339(),
        modified_utc: item.file.modified.to_rfc3339(),
    }
}

fn from_ui_action(action: UiSyncPlanAction) -> SyncPlanAction {
    match action {
        UiSyncPlanAction::Download => SyncPlanAction::Download,
        UiSyncPlanAction::Overwrite => SyncPlanAction::Overwrite,
        UiSyncPlanAction::Skip => SyncPlanAction::Skip,
        UiSyncPlanAction::Rename => SyncPlanAction::Rename,
    }
}

fn transfer_job(job: &DownloadJob) -> TransferJob {
    TransferJob {
        id: job.id.clone(),
        file_name: job.file_name.clone(),
        cloud_path: job.cloud_path.clone(),
        save_path: job.save_path.clone(),
        status: DownloadJobStatus::Queued,
        bytes_downloaded: 0,
        total_bytes: job.expected_size.unwrap_or_default(),
        bytes_per_second: 0,
        eta_seconds: 0,
        route_id: job.requested_route_id.clone(),
        route_name: "Direct".into(),
        segments: 1,
        error: String::new(),
    }
}

fn sorted_queue(queue: &HashMap<String, TransferJob>) -> Vec<TransferJob> {
    let mut items: Vec<_> = queue.values().cloned().collect();
    items.sort_by(|left, right| left.id.cmp(&right.id));
    items
}

fn history_entry(entry: &DownloadHistoryEntry) -> HistoryEntry {
    HistoryEntry {
        id: entry.id.clone(),
        status: map_status(entry.status),
        provider: match entry.cloud_service {
            1 => "MEGA".into(),
            0 => "Yandex Disk".into(),
            2 => "WebDAV".into(),
            _ => "HTTP".into(),
        },
        route_name: if entry.effective_route_name.is_empty() {
            entry.requested_route_id.clone()
        } else {
            entry.effective_route_name.clone()
        },
        file_name: entry.file_name.clone(),
        save_path: entry.save_path.clone(),
        bytes_on_disk: entry.bytes_on_disk,
        updated_utc: entry.updated_utc.to_rfc3339(),
        error: entry.error.clone(),
    }
}

fn account_view(profile: &CloudAccountProfile) -> Account {
    Account {
        id: profile.id.to_string(),
        provider: match profile.provider.raw() {
            1 => AccountProvider::YandexDisk,
            2 => AccountProvider::WebDav,
            3 => AccountProvider::Dropbox,
            4 => AccountProvider::GoogleDrive,
            5 => AccountProvider::AllDebrid,
            6 => AccountProvider::RealDebrid,
            7 => AccountProvider::DebridLink,
            8 => AccountProvider::Premiumize,
            9 => AccountProvider::TorBox,
            _ => AccountProvider::Mega,
        },
        provider_name: profile.provider.provider_name(),
        display_name: profile.display_name.clone(),
        user_name: profile.user_name.clone(),
        server_url: profile.server_url.clone(),
        is_active: profile.is_active,
    }
}

fn account_provider(provider: AccountProvider) -> CloudAccountProvider {
    match provider {
        AccountProvider::Mega => CloudAccountProvider::MEGA,
        AccountProvider::YandexDisk => CloudAccountProvider::YANDEX_DISK,
        AccountProvider::WebDav => CloudAccountProvider::WEB_DAV,
        AccountProvider::Dropbox => CloudAccountProvider::DROPBOX,
        AccountProvider::GoogleDrive => CloudAccountProvider::GOOGLE_DRIVE,
        AccountProvider::AllDebrid => CloudAccountProvider::ALL_DEBRID,
        AccountProvider::RealDebrid => CloudAccountProvider::REAL_DEBRID,
        AccountProvider::DebridLink => CloudAccountProvider::DEBRID_LINK,
        AccountProvider::Premiumize => CloudAccountProvider::PREMIUMIZE,
        AccountProvider::TorBox => CloudAccountProvider::TOR_BOX,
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
    if settings.overwrite_mode > 3 || settings.dns_provider > 5 || settings.dns_transport > 2 {
        return Err(AppError::Validation(
            "A selected network/download mode is unknown.".into(),
        ));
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
    Ok(())
}

fn network_configuration(settings: &Settings) -> NetworkConfiguration {
    NetworkConfiguration {
        dns_provider: match settings.dns_provider {
            1 => DnsProviderMode::Cloudflare,
            2 => DnsProviderMode::Google,
            3 => DnsProviderMode::Quad9,
            4 => DnsProviderMode::AdGuard,
            5 => DnsProviderMode::Custom,
            _ => DnsProviderMode::System,
        },
        dns_transport: match settings.dns_transport {
            1 => DnsTransport::Https,
            2 => DnsTransport::Tls,
            _ => DnsTransport::Udp,
        },
        custom_dns_server: settings.custom_dns_server.clone(),
        fallback_to_system_dns: settings.dns_fallback_to_system,
        prefer_ipv6: settings.prefer_ipv6,
        proxy_mode: match settings.proxy_mode {
            0 => ProxyMode::Direct,
            2 => ProxyMode::Custom,
            _ => ProxyMode::System,
        },
        proxy_url: settings.proxy_url.clone(),
        proxy_username: settings.proxy_username.clone(),
        bypass_proxy_for_local: settings.proxy_bypass_local,
        connect_timeout: Duration::from_secs(u64::from(settings.connect_timeout_seconds)),
        ..NetworkConfiguration::default()
    }
}

fn download_configuration(settings: &Settings) -> DownloadConfig {
    DownloadConfig {
        max_concurrent: settings.maximum_downloads as usize,
        max_concurrent_per_host: settings.maximum_downloads_per_host as usize,
        max_retries: settings.retry_max,
        retry_delay: Duration::from_millis(u64::from(settings.retry_delay)),
        bandwidth_limit_kib_per_second: u64::from(settings.bandwidth_limit_kib_per_second),
        validate_remote_checksums: settings.check_downloaded_file_size,
        record_sha256: settings.verify_sha256,
        segmented_downloads_enabled: settings.segmented_downloads_enabled,
        maximum_segments_per_file: settings.maximum_segments_per_file as usize,
        archive_post_processing_enabled: settings.archive_post_processing_enabled,
        par2_repair_enabled: settings.par2_repair_enabled,
        archive_tool: (!settings.archive_tool_path.trim().is_empty())
            .then(|| settings.archive_tool_path.clone()),
        par2_tool: (!settings.par2_tool_path.trim().is_empty())
            .then(|| settings.par2_tool_path.clone()),
        ..DownloadConfig::default()
    }
}

fn is_debrid_provider(provider: CloudAccountProvider) -> bool {
    matches!(
        provider,
        CloudAccountProvider::ALL_DEBRID
            | CloudAccountProvider::REAL_DEBRID
            | CloudAccountProvider::DEBRID_LINK
            | CloudAccountProvider::PREMIUMIZE
            | CloudAccountProvider::TOR_BOX
    )
}

fn map_status(status: DownloadStatus) -> DownloadJobStatus {
    match status {
        DownloadStatus::Queued => DownloadJobStatus::Queued,
        DownloadStatus::Downloading => DownloadJobStatus::Downloading,
        DownloadStatus::Paused => DownloadJobStatus::Paused,
        DownloadStatus::Completed => DownloadJobStatus::Completed,
        DownloadStatus::Skipped => DownloadJobStatus::Skipped,
        DownloadStatus::Failed => DownloadJobStatus::Failed,
    }
}

fn download_status_name(status: DownloadStatus) -> &'static str {
    match status {
        DownloadStatus::Queued => "Queued",
        DownloadStatus::Downloading => "Downloading",
        DownloadStatus::Paused => "Paused",
        DownloadStatus::Completed => "Completed",
        DownloadStatus::Skipped => "Skipped",
        DownloadStatus::Failed => "Failed",
    }
}

fn parse_download_status(status: &str) -> DownloadJobStatus {
    match status {
        "Downloading" => DownloadJobStatus::Downloading,
        "Paused" => DownloadJobStatus::Paused,
        "Completed" => DownloadJobStatus::Completed,
        "Skipped" => DownloadJobStatus::Skipped,
        "Failed" => DownloadJobStatus::Failed,
        _ => DownloadJobStatus::Queued,
    }
}

fn percent_byte(percent: f64) -> Option<u8> {
    percent
        .is_finite()
        .then(|| percent.clamp(0.0, 100.0).round() as u8)
}

fn backup_settings(settings: &Settings) -> SettingsBackupSnapshot {
    SettingsBackupSnapshot {
        maximum_downloads: settings.maximum_downloads as i32,
        maximum_segments_per_file: settings.maximum_segments_per_file as i32,
        segmented_downloads_enabled: settings.segmented_downloads_enabled,
        maximum_downloads_per_host: settings.maximum_downloads_per_host as i32,
        overwrite_mode: i32::from(settings.overwrite_mode),
        folder_new_files: settings.folder_new_files,
        bandwidth_limit_kib_per_second: settings.bandwidth_limit_kib_per_second.min(i32::MAX as u32)
            as i32,
        retry_max: settings.retry_max.min(i32::MAX as u32) as i32,
        retry_delay: settings.retry_delay.min(i32::MAX as u32) as i32,
        check_downloaded_file_size: settings.check_downloaded_file_size,
        verify_sha256: settings.verify_sha256,
        check_file_size_error: settings.check_file_size_error,
        archive_post_processing_enabled: settings.archive_post_processing_enabled,
        par2_repair_enabled: settings.par2_repair_enabled,
        archive_tool_path: settings.archive_tool_path.clone(),
        par2_tool_path: settings.par2_tool_path.clone(),
        prefer_ipv6: settings.prefer_ipv6,
        dns_provider: i32::from(settings.dns_provider),
        dns_transport: i32::from(settings.dns_transport),
        custom_dns_server: settings.custom_dns_server.clone(),
        dns_fallback_to_system: settings.dns_fallback_to_system,
        proxy_mode: i32::from(settings.proxy_mode),
        proxy_url: settings.proxy_url.clone(),
        proxy_username: settings.proxy_username.clone(),
        proxy_bypass_local: settings.proxy_bypass_local,
        connect_timeout_seconds: settings.connect_timeout_seconds as i32,
        flare_solverr_enabled: settings.flare_solverr_enabled,
        flare_solverr_url: settings.flare_solverr_url.clone(),
        flare_solverr_timeout_seconds: settings.flare_solverr_timeout_seconds as i32,
        use_progress_bar: settings.use_progress_bar,
        preferred_debrid_account_id: route_ids::account_id_from_route_id(
            &settings.preferred_debrid_route_id,
        )
        .map_or_else(String::new, str::to_owned),
        ..SettingsBackupSnapshot::default()
    }
}

fn ui_settings(settings: &SettingsBackupSnapshot) -> Settings {
    Settings {
        maximum_downloads: settings.maximum_downloads.clamp(1, 32) as u32,
        maximum_segments_per_file: settings.maximum_segments_per_file.clamp(1, 8) as u32,
        segmented_downloads_enabled: settings.segmented_downloads_enabled,
        maximum_downloads_per_host: settings.maximum_downloads_per_host.clamp(1, 32) as u32,
        overwrite_mode: settings.overwrite_mode.clamp(0, 3) as u8,
        folder_new_files: settings.folder_new_files,
        bandwidth_limit_kib_per_second: settings.bandwidth_limit_kib_per_second.clamp(0, 1_000_000)
            as u32,
        retry_max: settings.retry_max.clamp(0, 100) as u32,
        retry_delay: settings.retry_delay.clamp(0, 600_000) as u32,
        check_downloaded_file_size: settings.check_downloaded_file_size,
        verify_sha256: settings.verify_sha256,
        check_file_size_error: settings.check_file_size_error.clamp(0.0, 1.0),
        archive_post_processing_enabled: settings.archive_post_processing_enabled,
        par2_repair_enabled: settings.par2_repair_enabled,
        archive_tool_path: settings.archive_tool_path.clone(),
        par2_tool_path: settings.par2_tool_path.clone(),
        prefer_ipv6: settings.prefer_ipv6,
        dns_provider: settings.dns_provider.clamp(0, 5) as u8,
        dns_transport: settings.dns_transport.clamp(0, 2) as u8,
        custom_dns_server: settings.custom_dns_server.clone(),
        dns_fallback_to_system: settings.dns_fallback_to_system,
        proxy_mode: settings.proxy_mode.clamp(0, 2) as u8,
        proxy_url: settings.proxy_url.clone(),
        proxy_username: settings.proxy_username.clone(),
        proxy_bypass_local: settings.proxy_bypass_local,
        connect_timeout_seconds: settings.connect_timeout_seconds.clamp(5, 120) as u32,
        flare_solverr_enabled: settings.flare_solverr_enabled,
        flare_solverr_url: settings.flare_solverr_url.clone(),
        flare_solverr_timeout_seconds: settings.flare_solverr_timeout_seconds.clamp(5, 600) as u32,
        preferred_debrid_route_id: if settings.preferred_debrid_account_id.trim().is_empty() {
            route_ids::AUTOMATIC.into()
        } else {
            route_ids::for_account(settings.preferred_debrid_account_id.trim())
        },
        use_progress_bar: settings.use_progress_bar,
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            maximum_downloads: 4,
            maximum_segments_per_file: 4,
            segmented_downloads_enabled: true,
            maximum_downloads_per_host: 2,
            overwrite_mode: 0,
            folder_new_files: false,
            bandwidth_limit_kib_per_second: 0,
            retry_max: 4,
            retry_delay: 1000,
            check_downloaded_file_size: true,
            verify_sha256: false,
            check_file_size_error: 0.0,
            archive_post_processing_enabled: false,
            par2_repair_enabled: false,
            archive_tool_path: String::new(),
            par2_tool_path: String::new(),
            prefer_ipv6: false,
            dns_provider: 0,
            dns_transport: 1,
            custom_dns_server: String::new(),
            dns_fallback_to_system: true,
            proxy_mode: 1,
            proxy_url: String::new(),
            proxy_username: String::new(),
            proxy_bypass_local: true,
            connect_timeout_seconds: 20,
            flare_solverr_enabled: false,
            flare_solverr_url: String::new(),
            flare_solverr_timeout_seconds: 60,
            preferred_debrid_route_id: "auto".into(),
            use_progress_bar: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_provider_mapping_uses_the_cfb_account_identifier() {
        let provider = account_provider(AccountProvider::Mega);
        assert_eq!(provider, CloudAccountProvider::MEGA);
    }

    #[test]
    fn settings_defaults_are_accepted_by_the_backend_validator() {
        assert!(validate_settings(&Settings::default()).is_ok());
    }
}
