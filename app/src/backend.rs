//! Adapters from the UI's view models to the Rust service crates.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

#[cfg(test)]
use cfb_accounts::AesGcmSecretProtector;
use cfb_accounts::{
    AppSettings, CloudAccountProfile, CloudAccountProvider, CloudAccountStore,
    KeyringSecretProtector, ProviderProxyRule as AccountsProxyRule, SecretProtector,
    SettingsBackupService, SettingsBackupSnapshot, ShareCredentialCacheCodec,
};
use cfb_download::{
    DownloadConfig, DownloadControl, DownloadEvent, DownloadHistoryEntry, DownloadHistoryStore,
    DownloadJob, DownloadManager, DownloadSource, DownloadStatus, GlobalLimits, MegaDownloadSource,
    OverwriteMode, TransferDestination,
};
use cfb_export::{FogLinkServer, create_archive, create_jd_export_link};
use cfb_model::{
    ChecksumManifestStore, CloudFile, CloudFolder, LocalFolder, SyncDifference, SyncPlanAction,
    SyncPlanBuilder, SyncPlanItem, build_sync_plan_cancellable,
};
use cfb_net::{
    CloudflareSession, DnsProviderMode, DnsTransport, DownloadLinkResolver, FlareSolverrClient,
    NetworkConfiguration, NetworkDiagnosticResult, ProviderHealthCheckService, ProviderHealthState,
    ProxyMode,
    dns::{CustomDnsResolver, DnsServerEndpoint, SecureDnsResolver},
    route_ids,
};
use cfb_providers::{
    CloudProviderLoadContext, CloudProviderRegistry, CloudServiceType, CredentialBroker,
    MegaPublicNode, MegaPublicNodeKind,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::{
    error::AppError,
    events::{AppEvent, EventSink},
    model::{
        Account, AccountProvider, BackupPreview, CheckState, CloudImportPreview, CloudImportResult,
        ComparisonOutcome, ComparisonRow, DownloadJobStatus, FileNode, FlareSolverrTestResult,
        HistoryEntry, NetworkDiagnosticsView, NetworkTestResult, NodeKind,
        ProviderHealthResultView, ProviderProxyRuleInput, ProviderProxyRuleView,
        ProviderRouteOption, RouteKind, RouteOption, Settings, Share, Snapshot,
        SyncDifference as UiSyncDifference, SyncPlanAction as UiSyncPlanAction, ThemeMode,
        TransferAction, TransferJob,
    },
};

const PRODUCT_NAME: &str = "Cloud Folder Browser Reimagined";
const REPOSITORY_URL: &str = "https://github.com/Halo1211/cloud-folder-browser-reimagined";

/// Minimum spacing between forwarded `Progress` updates for one job
/// (O3). The download manager emits progress per chunk/piece, which at
/// high throughput is far denser than the UI can usefully render; the
/// bridge forwards at most one progress update per interval per job and
/// flushes the latest pending one before any other event. Measured on
/// the deterministic 10,000-event replay in `backend_tests.rs`: 10,000
/// baseline forwards become 101 (98.99% fewer progress applies/emits).
pub(crate) const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(100);
const MAX_TRANSFER_ROWS: usize = 500;
static MEGA_API_SEQUENCE: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct SavedShares {
    #[serde(default)]
    active_share_id: String,
    #[serde(default)]
    shares: Vec<Share>,
}

/// Reads both this app's `SavedShares` and the C# `Dictionary<string,string>`
/// of display name -> share URL that older backups stored in the same field.
fn parse_saved_shares(json: &str) -> Result<SavedShares, serde_json::Error> {
    let value: serde_json::Value = serde_json::from_str(json)?;
    // A legacy dictionary can have a share whose display name is `shares`.
    if value
        .get("shares")
        .is_some_and(|shares| !shares.is_string())
    {
        return serde_json::from_value(value);
    }
    let mut shares = Vec::new();
    if let Some(entries) = value.as_object() {
        for (name, url) in entries {
            let Some(key) = url.as_str() else {
                continue;
            };
            shares.push(Share {
                id: format!("share-{}", uuid::Uuid::new_v4()),
                name: name.clone(),
                provider: String::new(),
                key: key.to_owned(),
                created_utc: chrono::Utc::now()
                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            });
        }
    }
    let active_share_id = shares
        .first()
        .map(|share| share.id.clone())
        .unwrap_or_default();
    Ok(SavedShares {
        active_share_id,
        shares,
    })
}

struct Backend {
    shares: SavedShares,
    remote_folder: Option<CloudFolder>,
    remote_revision: u64,
    mega_nodes: Vec<MegaPublicNode>,
    cloudflare_session: Option<CloudflareSession>,
    local_folder: Option<PathBuf>,
    local_tree_generation: u64,
    local_tree_cache: Option<CachedLocalTree>,
    comparison: Vec<ComparisonRow>,
    unchanged_cloud_paths: Vec<String>,
    plan: Vec<SyncPlanItem>,
    plan_revision: u64,
    queue: HashMap<String, TransferJob>,
    active_transfers: HashMap<String, ActiveTransfer>,
    settings: Settings,
    theme_mode: ThemeMode,
    network_test: NetworkTestResult,
    provider_proxy_rules: Vec<StoredProxyRule>,
}

struct ActiveTransfer {
    control: DownloadControl,
    destination: TransferDestination,
}

impl Backend {
    fn clear_comparison(&mut self) {
        self.comparison.clear();
        self.unchanged_cloud_paths.clear();
        self.plan.clear();
        self.plan_revision = self.plan_revision.wrapping_add(1);
    }

    fn ensure_transfer_available(&self, job: &DownloadJob) -> Result<(), AppError> {
        let destination = TransferDestination::from(job);
        if self.active_transfers.contains_key(&job.id)
            || self
                .active_transfers
                .values()
                .any(|transfer| destination.overlaps(&transfer.destination))
        {
            return Err(AppError::Validation(format!(
                "An active transfer is already using the destination for {}.",
                job.file_name
            )));
        }
        Ok(())
    }

    fn register_transfer(&mut self, job: &DownloadJob, control: &DownloadControl) {
        self.queue.insert(job.id.clone(), transfer_job(job));
        self.active_transfers.insert(
            job.id.clone(),
            ActiveTransfer {
                control: control.clone(),
                destination: TransferDestination::from(job),
            },
        );
    }
}

#[derive(Clone)]
struct CachedLocalTree {
    path: PathBuf,
    generation: u64,
    tree: Vec<FileNode>,
}

/// Persisted per-provider proxy override (`providerProxyRulesJson` in C#):
/// the password stays in its protected form at rest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredProxyRule {
    route_key: String,
    mode: i32,
    proxy_url: String,
    username: String,
    protected_password: String,
    bypass_local: bool,
}

/// Shared application state. All mutable UI/backend state is protected by a
/// Tokio mutex; file-backed crates retain their own synchronization.
pub struct AppState {
    data_directory: PathBuf,
    backend: Mutex<Backend>,
    local_tree_scan: Mutex<()>,
    transfer_enqueue: Mutex<()>,
    accounts: CloudAccountStore,
    history: Arc<DownloadHistoryStore>,
    protector: Arc<dyn SecretProtector>,
    providers: CloudProviderRegistry,
    global_limits: std::sync::RwLock<Arc<GlobalLimits>>,
    share_load_cancellation: Mutex<CancellationToken>,
    comparison_requests: Arc<AtomicU64>,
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
        let directory = application_data_directory()?.join("CloudFolderBrowser");
        Self::open_in(directory)
    }

    /// Opens the state in an explicit data directory (installed or portable).
    pub fn open_in(data_directory: PathBuf) -> Result<Self, AppError> {
        let protector = KeyringSecretProtector::load("CloudFolderBrowser", "Application")
            .map_err(backend_error)?;
        let protector: Arc<dyn SecretProtector> = Arc::new(protector);
        Self::new(data_directory, protector)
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
        let mut settings = read_json_or_default::<Settings>(&data_directory.join("settings.json"))?;
        settings.proxy_password = cfb_accounts::unprotect_or_empty(
            protector.as_ref(),
            cfb_accounts::PROXY_SECRET_PURPOSE,
            &settings.protected_proxy_password,
        );
        settings.archive_password = cfb_accounts::unprotect_or_empty(
            protector.as_ref(),
            cfb_accounts::PROXY_SECRET_PURPOSE,
            &settings.protected_archive_password,
        );
        let theme_mode = settings.theme_mode;
        // C# restores `lastSyncFolderPath` into the sync-folder box on
        // startup (`MainForm` constructor); mirror that here.
        let local_folder = (!settings.last_sync_folder_path.trim().is_empty())
            .then(|| PathBuf::from(&settings.last_sync_folder_path));
        let global_limits = Arc::new(global_limits_from_settings(&settings));
        let provider_proxy_rules = read_json_or_default::<Vec<StoredProxyRule>>(
            &data_directory.join("provider-proxy-rules.json"),
        )?;
        let credential_path = data_directory.join("share-credentials.json");
        let credential_path_for_load = credential_path.clone();
        let credential_path_for_save = credential_path;
        // A read error is not "no saved passwords": remember it so the next
        // save cannot overwrite the (possibly intact) file with a partial map.
        let credential_read_failed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let read_failed = Arc::clone(&credential_read_failed);
        let providers = CloudProviderRegistry::create_default_with_encrypted_allsync_password_store(
            ShareCredentialCacheCodec::new(protector.clone()),
            Arc::new(
                move || match fs::read_to_string(&credential_path_for_load) {
                    Ok(text) => Some(text),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                    Err(_) => {
                        read_failed.store(true, std::sync::atomic::Ordering::SeqCst);
                        None
                    }
                },
            ),
            Arc::new(move |serialized| {
                if credential_read_failed.load(std::sync::atomic::Ordering::SeqCst) {
                    return;
                }
                // Atomic replace: a crash mid-write must not erase every
                // saved share password.
                let temporary = credential_path_for_save
                    .with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4()));
                if fs::write(&temporary, serialized).is_ok()
                    && fs::rename(&temporary, &credential_path_for_save).is_err()
                {
                    let _ = fs::remove_file(&temporary);
                }
            }),
        );
        Ok(Self {
            data_directory,
            backend: Mutex::new(Backend {
                shares,
                remote_folder: None,
                remote_revision: 0,
                mega_nodes: Vec::new(),
                cloudflare_session: None,
                local_folder,
                local_tree_generation: 0,
                local_tree_cache: None,
                comparison: Vec::new(),
                unchanged_cloud_paths: Vec::new(),
                plan: Vec::new(),
                plan_revision: 0,
                queue: HashMap::new(),
                active_transfers: HashMap::new(),
                settings,
                theme_mode,
                network_test: NetworkTestResult {
                    ok: false,
                    message: "Network diagnostics have not been run.".into(),
                    resolved_addresses: Vec::new(),
                    latency_ms: 0,
                },
                provider_proxy_rules,
            }),
            local_tree_scan: Mutex::new(()),
            transfer_enqueue: Mutex::new(()),
            accounts,
            history,
            protector,
            providers,
            global_limits: std::sync::RwLock::new(global_limits),
            share_load_cancellation: Mutex::new(CancellationToken::new()),
            comparison_requests: Arc::new(AtomicU64::new(0)),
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
        let mut state = self.backend.lock().await;
        state.remote_folder = Some(folder);
        state.remote_revision = state.remote_revision.wrapping_add(1);
    }

    pub(crate) async fn begin_share_load(&self) -> CancellationToken {
        let mut active = self.share_load_cancellation.lock().await;
        active.cancel();
        let next = CancellationToken::new();
        *active = next.clone();
        next
    }

    async fn lock_active_share_load(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<tokio::sync::MutexGuard<'_, CancellationToken>, AppError> {
        let active = self.share_load_cancellation.lock().await;
        if cancellation.is_cancelled() {
            return Err(AppError::Validation("Share loading was superseded.".into()));
        }
        Ok(active)
    }

    #[cfg(test)]
    pub(crate) async fn hold_backend_lock_for_test(
        &self,
        ready: tokio::sync::oneshot::Sender<()>,
        release: tokio::sync::oneshot::Receiver<()>,
    ) {
        let _state = self.backend.lock().await;
        let _ = ready.send(());
        let _ = release.await;
    }

    pub async fn snapshot(&self) -> Result<Snapshot, AppError> {
        loop {
            let (local_folder_path, local_tree, local_tree_generation) =
                self.local_tree_snapshot().await?;
            let (
                remote_folder,
                theme_mode,
                active_share_id,
                shares,
                comparison,
                unchanged_cloud_paths,
                queue,
                settings,
                network_test,
            ) = {
                let state = self.backend.lock().await;
                (
                    state.remote_folder.clone(),
                    state.theme_mode,
                    state.shares.active_share_id.clone(),
                    state.shares.shares.clone(),
                    state.comparison.clone(),
                    state.unchanged_cloud_paths.clone(),
                    sorted_queue(&state.queue),
                    state.settings.clone(),
                    state.network_test.clone(),
                )
            };
            let accounts = self.accounts()?;
            let history = self.history_entries().await?;
            let cloud_tree = remote_folder
                .as_ref()
                .map(|folder| vec![cloud_folder_node(folder)])
                .unwrap_or_default();
            let routes = self.routes()?;
            if !self
                .local_tree_generation_is_current(local_tree_generation)
                .await
            {
                continue;
            }
            return Ok(Snapshot {
                product_name: PRODUCT_NAME.into(),
                app_version: env!("CARGO_PKG_VERSION").into(),
                repository_url: REPOSITORY_URL.into(),
                theme_mode,
                local_folder_path,
                active_share_id,
                shares,
                cloud_tree,
                local_tree,
                comparison,
                unchanged_cloud_paths,
                queue,
                history,
                accounts,
                routes,
                settings,
                network_test,
            });
        }
    }

    async fn local_tree_snapshot(&self) -> Result<(String, Vec<FileNode>, u64), AppError> {
        let _scan_guard = self.local_tree_scan.lock().await;
        loop {
            let (path, generation, cached) = {
                let state = self.backend.lock().await;
                (
                    state.local_folder.clone(),
                    state.local_tree_generation,
                    state.local_tree_cache.clone(),
                )
            };
            let Some(path) = path else {
                return Ok((String::new(), Vec::new(), generation));
            };
            if let Some(cached) = cached
                && cached.path == path
                && cached.generation == generation
            {
                return Ok((path.to_string_lossy().into_owned(), cached.tree, generation));
            }

            let scan_path = path.clone();
            let folder = tokio::task::spawn_blocking(move || LocalFolder::scan(&scan_path))
                .await
                .map_err(backend_error)?;
            let tree = vec![local_folder_node(&folder)];
            if self
                .publish_local_tree_if_current(&path, generation, tree.clone())
                .await
            {
                return Ok((path.to_string_lossy().into_owned(), tree, generation));
            }
        }
    }

    async fn local_tree_generation_is_current(&self, generation: u64) -> bool {
        self.backend.lock().await.local_tree_generation == generation
    }

    async fn publish_local_tree_if_current(
        &self,
        path: &Path,
        generation: u64,
        tree: Vec<FileNode>,
    ) -> bool {
        let mut state = self.backend.lock().await;
        if state.local_tree_generation != generation || state.local_folder.as_deref() != Some(path)
        {
            return false;
        }
        state.local_tree_cache = Some(CachedLocalTree {
            path: path.to_path_buf(),
            generation,
            tree,
        });
        true
    }

    fn invalidate_local_tree(&self, state: &mut Backend, clear_comparison: bool) {
        state.local_tree_generation = state.local_tree_generation.wrapping_add(1);
        state.local_tree_cache = None;
        if clear_comparison {
            state.clear_comparison();
            self.invalidate_comparison();
        }
    }

    /// Starts a comparison generation. A result may only be committed while
    /// its generation is still the latest one.
    fn begin_comparison(&self) -> u64 {
        self.comparison_requests.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn comparison_is_current(&self, request_id: u64) -> bool {
        self.comparison_requests.load(Ordering::Relaxed) == request_id
    }

    /// Supersedes a comparison that is still running so its result cannot
    /// repopulate the preview after the share, local folder, or saved state
    /// it was computed from changed. Called under the backend lock, after
    /// the state switch, so a comparison that starts afterwards reads the
    /// new state.
    fn invalidate_comparison(&self) {
        self.comparison_requests.fetch_add(1, Ordering::Relaxed);
    }

    /// Publishes a finished comparison only when no newer request (or state
    /// switch) superseded it while it was running.
    async fn commit_comparison(
        &self,
        request_id: u64,
        rows: Vec<ComparisonRow>,
        plan: Vec<SyncPlanItem>,
        selected_paths: &[String],
        unchanged_cloud_paths: Vec<String>,
    ) -> Result<ComparisonOutcome, AppError> {
        if !self.comparison_is_current(request_id) {
            return Err(comparison_superseded());
        }
        let mut state = self.backend.lock().await;
        if !self.comparison_is_current(request_id) {
            return Err(comparison_superseded());
        }
        state.comparison.clone_from(&rows);
        state.plan = plan;
        state.plan_revision = state.plan_revision.wrapping_add(1);
        let selected: std::collections::HashSet<_> = selected_paths.iter().collect();
        state
            .unchanged_cloud_paths
            .retain(|path| !selected.contains(path));
        state.unchanged_cloud_paths.extend(unchanged_cloud_paths);
        Ok(ComparisonOutcome {
            rows,
            unchanged_cloud_paths: state.unchanged_cloud_paths.clone(),
        })
    }

    pub async fn theme_mode(&self) -> ThemeMode {
        self.backend.lock().await.theme_mode
    }

    pub async fn set_theme_mode(&self, mode: ThemeMode) -> Result<ThemeMode, AppError> {
        let mut state = self.backend.lock().await;
        let mut settings = state.settings.clone();
        settings.theme_mode = mode;
        // The in-memory settings carry the *plaintext* proxy/archive
        // passwords; only their protected forms may reach disk (as in
        // `save_settings`).
        write_json(
            &self.data_directory.join("settings.json"),
            &persisted_settings(&settings),
        )?;
        state.theme_mode = mode;
        state.settings = settings;
        Ok(mode)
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
        let mut active_load = self.share_load_cancellation.lock().await;
        let mut state = self.backend.lock().await;
        if state
            .shares
            .shares
            .iter()
            .any(|saved| saved.id != share.id && saved.name.eq_ignore_ascii_case(&share.name))
        {
            return Err(AppError::Validation("Folder name should be unique!".into()));
        }
        let mut shares = state.shares.clone();
        match shares.shares.iter_mut().find(|saved| saved.id == share.id) {
            Some(existing) => *existing = share,
            None => {
                shares.active_share_id.clone_from(&share.id);
                shares.shares.push(share);
            }
        }
        // Persist first: a failed write must not leave the UI showing a share
        // that was never saved.
        write_json(&self.data_directory.join("shares.json"), &shares)?;
        active_load.cancel();
        *active_load = CancellationToken::new();
        state.shares = shares;
        state.remote_folder = None;
        state.remote_revision = state.remote_revision.wrapping_add(1);
        state.mega_nodes.clear();
        state.cloudflare_session = None;
        state.clear_comparison();
        self.invalidate_comparison();
        Ok(state.shares.shares.clone())
    }

    pub async fn delete_share(&self, id: &str) -> Result<Vec<Share>, AppError> {
        let active_load = self.share_load_cancellation.lock().await;
        let mut state = self.backend.lock().await;
        if state.shares.shares.len() <= 1 {
            return Err(AppError::Validation(
                "At least one saved share must remain.".into(),
            ));
        }
        let mut shares = state.shares.clone();
        let before = shares.shares.len();
        shares.shares.retain(|share| share.id != id);
        if shares.shares.len() == before {
            return Err(AppError::NotFound(format!("share {id}")));
        }
        if shares.active_share_id == id {
            shares.active_share_id = shares
                .shares
                .first()
                .map_or_else(String::new, |share| share.id.clone());
        }
        // Persist first: a failed write must not drop the share from the UI.
        write_json(&self.data_directory.join("shares.json"), &shares)?;
        active_load.cancel();
        state.shares = shares;
        state.remote_folder = None;
        state.remote_revision = state.remote_revision.wrapping_add(1);
        state.mega_nodes.clear();
        state.cloudflare_session = None;
        state.clear_comparison();
        self.invalidate_comparison();
        Ok(state.shares.shares.clone())
    }

    pub async fn select_share(
        &self,
        id: &str,
        credential_broker: Arc<dyn CredentialBroker>,
    ) -> Result<Snapshot, AppError> {
        let cancellation = self.begin_share_load().await;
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
        let settings = self.get_settings().await;
        let context = provider_load_context(&settings, self.network_configuration(&settings).await)
            .with_credential_broker(credential_broker);
        let loaded = self
            .providers
            .load_async(&share.key, &context, None, &cancellation)
            .await;
        if cancellation.is_cancelled() {
            return Err(AppError::Validation("Share loading was superseded.".into()));
        }
        let loaded = loaded.map_err(backend_error)?;
        self.commit_loaded_share(
            share,
            loaded.folder,
            loaded.mega_nodes,
            loaded.cloudflare_session,
            &cancellation,
        )
        .await
    }

    pub(crate) async fn commit_loaded_share(
        &self,
        share: Share,
        mut folder: CloudFolder,
        mega_nodes: Vec<MegaPublicNode>,
        cloudflare_session: Option<CloudflareSession>,
        cancellation: &CancellationToken,
    ) -> Result<Snapshot, AppError> {
        folder.calculate_folder_size();
        let active_load = self.lock_active_share_load(cancellation).await?;
        let mut state = self.backend.lock().await;
        if cancellation.is_cancelled() {
            return Err(AppError::Validation("Share loading was superseded.".into()));
        }
        let current_share = state
            .shares
            .shares
            .iter()
            .find(|current| current.id == share.id);
        if current_share
            .is_none_or(|current| current.key != share.key || current.provider != share.provider)
        {
            return Err(AppError::Validation("Share loading was superseded.".into()));
        }
        let mut shares = state.shares.clone();
        shares.active_share_id = share.id;
        write_json(&self.data_directory.join("shares.json"), &shares)?;
        state.shares = shares;
        state.remote_folder = Some(folder);
        state.remote_revision = state.remote_revision.wrapping_add(1);
        state.mega_nodes = mega_nodes;
        state.cloudflare_session = cloudflare_session;
        state.clear_comparison();
        self.invalidate_comparison();
        drop(state);
        drop(active_load);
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
        // C# `browseSyncFolder_button_Click` persists the chosen folder to
        // `lastSyncFolderPath` and restores it on the next start.
        let mut settings = state.settings.clone();
        settings.last_sync_folder_path = path.to_string_lossy().into_owned();
        write_json(
            &self.data_directory.join("settings.json"),
            &persisted_settings(&settings),
        )?;
        state.local_folder = Some(path);
        state.settings = settings;
        self.invalidate_local_tree(&mut state, true);
        drop(state);
        self.snapshot().await
    }

    pub async fn refresh_local_folder(&self) -> Result<Snapshot, AppError> {
        {
            let mut state = self.backend.lock().await;
            if state.local_folder.is_none() {
                return Err(AppError::Validation(
                    "Choose a local folder before refreshing it.".into(),
                ));
            }
            self.invalidate_local_tree(&mut state, true);
        }
        self.snapshot().await
    }

    pub async fn compare_folders(
        &self,
        selected_paths: &[String],
        only_changed: bool,
    ) -> Result<Vec<ComparisonRow>, AppError> {
        Ok(self
            .compare_folders_with_matches(selected_paths, only_changed)
            .await?
            .rows)
    }

    pub(crate) async fn compare_folders_with_matches(
        &self,
        selected_paths: &[String],
        only_changed: bool,
    ) -> Result<ComparisonOutcome, AppError> {
        if selected_paths.is_empty() {
            return Ok(ComparisonOutcome::default());
        }
        let request_id = self.begin_comparison();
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
        let selected_for_plan = selected_paths.to_vec();
        let checksums_path = self.data_directory.join("checksums.json");
        let comparison_requests = Arc::clone(&self.comparison_requests);
        let result = spawn_blocking_result(move || {
            let cancelled = || comparison_requests.load(Ordering::Relaxed) != request_id;
            let selected: std::collections::HashSet<&str> =
                selected_for_plan.iter().map(String::as_str).collect();
            let mut selected_folder = CloudFolder::default();
            for file in remote.iter_files() {
                if cancelled() {
                    return Err(cfb_model::ModelError::Cancelled);
                }
                if selected.contains(file.path.as_str()) {
                    selected_folder.files.push(file.clone());
                }
            }
            let checksum_store = ChecksumManifestStore::new(checksums_path);
            build_sync_plan_cancellable(
                &[],
                &[selected_folder],
                &local_path,
                false,
                settings.verify_sha256,
                SyncPlanBuilder {
                    checksum_store: settings.verify_sha256.then_some(&checksum_store),
                    ..SyncPlanBuilder::default()
                },
                cancelled,
            )
        })
        .await;
        if !self.comparison_is_current(request_id) {
            return Err(comparison_superseded());
        }
        let mut plan = result?;
        let unchanged_cloud_paths = plan
            .iter()
            .filter(|item| item.difference == SyncDifference::UpToDate)
            .map(|item| item.file.path.clone())
            .collect();
        if only_changed {
            plan.retain(|item| {
                !matches!(
                    item.difference,
                    SyncDifference::UpToDate | SyncDifference::Unverified
                )
            });
        }
        let mut rows: Vec<ComparisonRow> = plan.iter().map(comparison_row).collect();
        for row in &mut rows {
            row.id = format!("{request_id}:{}", row.id);
        }
        self.commit_comparison(
            request_id,
            rows,
            plan,
            selected_paths,
            unchanged_cloud_paths,
        )
        .await
    }

    pub async fn save_comparison(
        &self,
        rows: Vec<ComparisonRow>,
    ) -> Result<Vec<ComparisonRow>, AppError> {
        if rows.is_empty() {
            return Err(AppError::Validation("The comparison plan is empty.".into()));
        }
        let mut state = self.backend.lock().await;
        let changes: HashMap<_, _> = rows
            .iter()
            .map(|row| (row.cloud_path.as_str(), row))
            .collect();
        if changes.len() != rows.len()
            || rows.len() != state.comparison.len()
            || state.comparison.iter().any(|current| {
                changes
                    .get(current.cloud_path.as_str())
                    .is_none_or(|row| current.id != row.id)
            })
        {
            return Err(AppError::Validation(
                "This comparison preview is stale. Run Compare folders again.".into(),
            ));
        }
        let edits = state
            .plan
            .iter()
            .map(|item| {
                changes
                    .get(item.file.path.as_str())
                    .copied()
                    .ok_or_else(comparison_superseded)
            })
            .collect::<Result<Vec<_>, _>>()?;
        for (item, row) in state.plan.iter_mut().zip(edits) {
            item.action = from_ui_action(row.action);
            item.target_name.clone_from(&row.target_name);
            item.apply();
        }
        state.plan_revision = state.plan_revision.wrapping_add(1);
        state.comparison.clone_from(&rows);
        Ok(state.comparison.clone())
    }

    pub async fn queue(&self) -> Vec<TransferJob> {
        sorted_queue(&self.backend.lock().await.queue)
    }

    pub async fn start_transfers(
        self: &Arc<Self>,
        selected_paths: Vec<String>,
        sink: EventSink,
    ) -> Result<Vec<TransferJob>, AppError> {
        Ok(self.start_transfer_batch(selected_paths, sink).await?.queue)
    }

    pub(crate) async fn start_transfer_batch(
        self: &Arc<Self>,
        selected_paths: Vec<String>,
        sink: EventSink,
    ) -> Result<crate::model::StartedTransfers, AppError> {
        let (
            plan,
            plan_revision,
            settings,
            mega_nodes,
            cloudflare_session,
            local_folder,
            source_url,
        ) = {
            let mut state = self.backend.lock().await;
            prune_transfer_queue(&mut state.queue);
            let selected: std::collections::HashSet<&str> =
                selected_paths.iter().map(String::as_str).collect();
            let plan: Vec<_> = state
                .plan
                .iter()
                .filter(|item| {
                    item.action != SyncPlanAction::Skip
                        && selected.contains(item.file.path.as_str())
                })
                .cloned()
                .collect();
            let new_jobs = planned_new_transfer_count(&plan, &state.queue);
            ensure_transfer_queue_capacity(state.queue.len(), new_jobs)?;
            (
                plan,
                state.plan_revision,
                state.settings.clone(),
                state.mega_nodes.clone(),
                state.cloudflare_session.clone(),
                state.local_folder.clone(),
                state
                    .remote_folder
                    .as_ref()
                    .and_then(|folder| folder.original_string.clone())
                    .or_else(|| {
                        state
                            .shares
                            .shares
                            .iter()
                            .find(|share| share.id == state.shares.active_share_id)
                            .map(|share| share.key.clone())
                    }),
            )
        };
        if plan.is_empty() {
            // A finished run clears the plan; the old code returned the
            // existing queue, so the UI reported it as newly queued.
            return Err(AppError::Validation(
                "Nothing to transfer. Compare the folders again to build a new plan.".into(),
            ));
        }
        let config = download_configuration(&settings);
        let global_network = self.network_configuration(&settings).await;
        let route_key = source_url
            .as_deref()
            .and_then(|url| self.providers.route_key_for_url(url));
        let network = apply_provider_route(global_network.clone(), route_key.as_deref());
        let client = http_client_for_network(&network, None)?;
        // Phase 1: prepare every job (network, destinations, managers)
        // without holding the enqueue lock - resolving MEGA links is a
        // network round trip per file, and a retry from the UI must not
        // wait for it.
        let mut prepared = Vec::new();
        for item in plan {
            let file_name = if item.action == SyncPlanAction::Rename {
                cfb_model::paths::get_safe_path_name(&item.target_name)
            } else {
                item.file.name.clone()
            };
            let mut destination = item
                .get_target_local_path_for(item.action, &file_name)
                .map_err(backend_error)?;
            if settings.folder_new_files {
                // C# uses the local date (DateTime.Now), not the UTC day.
                let day = dated_folder_name(chrono::Local::now().fixed_offset());
                let root = local_folder
                    .as_deref()
                    .unwrap_or_else(|| destination.parent().unwrap_or_else(|| Path::new(".")));
                destination = new_files_destination(root, &item.file.path, &file_name, &day)?;
            }
            let mut file = item.file;
            file.local_name_override.clone_from(&file_name);
            let client_for_node = client.clone();
            let mut job = match mega_public_node(&file, &mega_nodes) {
                Some(node) => {
                    let source = mega_download_source(node, &client_for_node).await?;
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
            if settings.flare_solverr_enabled
                && matches!(&job.source, DownloadSource::Http { .. })
                && let Some(session) = cloudflare_session.clone()
            {
                job = job.with_cloudflare_session(session);
            }
            job.file_name.clone_from(&file_name);
            job.cloud_path = file.path.clone();
            job.requested_route_id = settings.preferred_debrid_route_id.clone();
            // An explicit Overwrite action in the plan wins over the global
            // mode; otherwise the configured mode applies.
            job.overwrite_mode = if item.action == SyncPlanAction::Overwrite {
                OverwriteMode::Always
            } else {
                overwrite_mode_for(settings.overwrite_mode)
            };
            let checksum_store = Arc::new(ChecksumManifestStore::new(
                self.data_directory.join("checksums.json"),
            ));
            let manager = DownloadManager::new(config.clone(), Some(checksum_store))
                .with_global_limits(self.global_limits())
                .with_http_client(client.clone())
                .with_history_store(self.history.clone());
            let manager =
                configure_download_manager(manager, &settings, network.clone(), sink.clone())?;
            let manager = if job.requires_link_resolver {
                match self.link_resolver(&settings.preferred_debrid_route_id, &global_network)? {
                    Some(resolver) => manager.with_link_resolver(resolver),
                    None => manager,
                }
            } else {
                manager
            };
            let manager = Arc::new(manager);
            let control = manager.control();
            prepared.push((job, manager, control));
        }
        let jobs: Vec<cfb_download::DownloadJob> =
            prepared.iter().map(|(job, _, _)| job.clone()).collect();
        let submitted = prepared.len();
        // Each job runs in its own manager, so cross-job artifact collisions
        // (`file` + `file.part`) must be checked over the whole batch.
        cfb_download::validate_jobs(&jobs).map_err(backend_error)?;
        // Phase 2: insert each queue row with its control (after every
        // fallible preparation), then spawn. Capacity is checked once so a
        // failure cannot leave half the plan running.
        let _enqueue_guard = self.transfer_enqueue.lock().await;
        {
            let mut state = self.backend.lock().await;
            if state.plan_revision != plan_revision {
                return Err(AppError::Validation("The comparison changed while preparing transfers. Review the current plan before starting again.".into()));
            }
            prune_transfer_queue(&mut state.queue);
            let new_jobs = prepared
                .iter()
                .filter(|(job, _, _)| !state.queue.contains_key(&job.id))
                .count();
            ensure_transfer_queue_capacity(state.queue.len(), new_jobs)?;
            for (job, _, _) in &prepared {
                state.ensure_transfer_available(job)?;
            }
            for (job, _, control) in &prepared {
                state.register_transfer(job, control);
            }
        }
        for (job, manager, control) in prepared {
            spawn_download(Arc::clone(self), sink.clone(), manager, job, control);
        }
        Ok(crate::model::StartedTransfers {
            queue: self.queue().await,
            submitted,
        })
    }

    pub async fn control_transfer(
        self: &Arc<Self>,
        id: &str,
        action: TransferAction,
        sink: EventSink,
    ) -> Result<Vec<TransferJob>, AppError> {
        // A paused transfer whose manager run already finished has no
        // control left to resume; restart it from its history `.part`
        // instead of reporting it missing. (While the run is still alive
        // the control exists and resume happens in place below.) Native
        // MEGA rows are refused by `retry_history` there, since their
        // history URL alone cannot decrypt the CDN payload.
        if action == TransferAction::Resume {
            let stale_paused = {
                let state = self.backend.lock().await;
                !state.active_transfers.contains_key(id)
                    && state
                        .queue
                        .get(id)
                        .is_some_and(|job| job.status == DownloadJobStatus::Paused)
            };
            if stale_paused {
                return self.retry_history(&[id.to_owned()], sink).await;
            }
        }
        let mut state = self.backend.lock().await;
        let control = state
            .active_transfers
            .get(id)
            .map(|transfer| transfer.control.clone())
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
                // The worker retains ownership of its files until it exits.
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
        sink: EventSink,
    ) -> Result<Vec<TransferJob>, AppError> {
        let _enqueue_guard = self.transfer_enqueue.lock().await;
        let entries = self.history.get_all().await.map_err(backend_error)?;
        if ids.is_empty() {
            return Err(AppError::Validation(
                "Select one or more paused, failed, or queued downloads.".into(),
            ));
        }
        let mut seen = std::collections::HashSet::new();
        let ids: Vec<_> = ids.iter().filter(|id| seen.insert(*id)).collect();
        let settings = {
            let mut state = self.backend.lock().await;
            for id in &ids {
                if retry_is_blocked(
                    state.active_transfers.contains_key(*id),
                    state.queue.get(*id).map(|job| job.status),
                ) {
                    return Err(AppError::Validation(format!(
                        "Download {id} is already active."
                    )));
                }
            }
            prune_transfer_queue(&mut state.queue);
            let new_jobs = ids
                .iter()
                .filter(|id| !state.queue.contains_key(id.as_str()))
                .count();
            ensure_transfer_queue_capacity(state.queue.len(), new_jobs)?;
            state.settings.clone()
        };
        let mut jobs = Vec::with_capacity(ids.len());
        for id in ids {
            let entry = entries
                .iter()
                .find(|entry| &entry.id == id)
                .ok_or_else(|| AppError::NotFound(format!("history entry {id}")))?;
            if !retry_status_allowed(entry.status) {
                return Err(AppError::Validation(format!(
                    "{} cannot be resumed.",
                    entry.file_name
                )));
            }
            let mut job = history_retry_job(entry)?;
            job.overwrite_mode = overwrite_mode_for(settings.overwrite_mode);
            jobs.push(job);
        }
        cfb_download::validate_jobs(&jobs).map_err(backend_error)?;

        let config = download_configuration(&settings);
        let global_network = self.network_configuration(&settings).await;
        let mut prepared = Vec::with_capacity(jobs.len());
        for job in jobs {
            let route_key = self
                .providers
                .route_key_for_url(job.source_url())
                .or_else(|| route_key_for_cloud_service(job.cloud_service).map(str::to_owned));
            let network = apply_provider_route(global_network.clone(), route_key.as_deref());
            let client = http_client_for_network(&network, None)?;
            let checksum_store = Arc::new(ChecksumManifestStore::new(
                self.data_directory.join("checksums.json"),
            ));
            let manager = DownloadManager::new(config.clone(), Some(checksum_store))
                .with_global_limits(self.global_limits())
                .with_http_client(client.clone())
                .with_history_store(self.history.clone());
            let manager = configure_download_manager(manager, &settings, network, sink.clone())?;
            let manager = if job.requires_link_resolver {
                match self.link_resolver(&job.requested_route_id, &global_network)? {
                    Some(resolver) => Arc::new(manager.with_link_resolver(resolver)),
                    None => Arc::new(manager),
                }
            } else {
                Arc::new(manager)
            };
            let control = manager.control();
            prepared.push((job, manager, control));
        }

        // Commit the selection together so an invalid entry cannot start a partial batch.
        {
            let mut state = self.backend.lock().await;
            for (job, _, _) in &prepared {
                state.ensure_transfer_available(job)?;
            }
            for (job, _, control) in &prepared {
                state.register_transfer(job, control);
            }
        }
        for (job, manager, control) in prepared {
            spawn_download(Arc::clone(self), sink.clone(), manager, job, control);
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

    pub async fn save_account(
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
        let had_existing = existing.is_some();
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
        // The editor disables the provider for an existing account. A stored
        // provider this build does not know is shown as MEGA; saving without a
        // new secret must not rewrite it to MEGA.
        let keep_unknown_provider = had_existing
            && !profile.provider.is_known()
            && provider == CloudAccountProvider::MEGA
            && secret
                .as_ref()
                .is_none_or(|secret| secret.trim().is_empty());
        if !keep_unknown_provider
            && profile.provider != provider
            && secret
                .as_ref()
                .is_none_or(|secret| secret.trim().is_empty())
        {
            return Err(AppError::Validation(
                "Enter a new credential when changing the account provider.".into(),
            ));
        }
        if !keep_unknown_provider {
            profile.provider = provider;
        }
        profile.display_name = account.display_name;
        profile.user_name = account.user_name;
        profile.server_url = account.server_url;
        profile.is_active = account.is_active;
        if let Some(secret) = secret.filter(|secret| !secret.is_empty()) {
            profile.secret = secret;
        }
        if account.is_active {
            self.validate_account_credentials(&profile).await?;
        }
        self.accounts
            .upsert(&mut profile, account.is_active)
            .map_err(backend_error)?;
        self.accounts()
    }

    async fn validate_account_credentials(
        &self,
        profile: &CloudAccountProfile,
    ) -> Result<(), AppError> {
        if profile.secret.trim().is_empty() {
            return Err(AppError::Validation(
                "Enter a valid account credential.".into(),
            ));
        }
        match profile.provider {
            CloudAccountProvider::MEGA => {
                let user_name = profile.user_name.clone();
                let password = profile.secret.clone();
                // The MEGA login must honour the configured proxy and DNS,
                // like every other provider check.
                let settings = self.get_settings().await;
                let network = self.network_configuration(&settings).await;
                let transport = mega_client::ReqwestTransport::with_client(
                    blocking_client_for_network(&network)?,
                );
                tokio::task::spawn_blocking(move || {
                    let mut client = mega_client::MegaClient::new(transport);
                    client.login_with_password(&user_name, &password)
                })
                .await
                .map_err(backend_error)?
                .map_err(backend_error)?;
            }
            CloudAccountProvider::YANDEX_DISK => {
                let settings = self.get_settings().await;
                let client = self.configured_http_client(&settings).await?;
                let client = yandex_disk::RestClient::with_http_client(
                    client,
                    Some(profile.secret.clone()),
                    "https://cloud-api.yandex.net/",
                )
                .map_err(backend_error)?;
                client.get_disk(None).await.map_err(backend_error)?;
            }
            CloudAccountProvider::WEB_DAV => {
                let settings = self.get_settings().await;
                let client = self.configured_http_client(&settings).await?;
                let request = client
                    .request(
                        reqwest::Method::from_bytes(b"PROPFIND").map_err(backend_error)?,
                        &profile.server_url,
                    )
                    .basic_auth(&profile.user_name, Some(&profile.secret))
                    .header("Depth", "0")
                    .send()
                    .await
                    .map_err(backend_error)?;
                if !(request.status().is_success() || request.status().as_u16() == 207) {
                    return Err(AppError::Validation(
                        "WebDAV rejected the account credentials.".into(),
                    ));
                }
            }
            CloudAccountProvider::DROPBOX | CloudAccountProvider::GOOGLE_DRIVE => {
                let settings = self.get_settings().await;
                let client = self.configured_http_client(&settings).await?;
                let request = match profile.provider {
                    CloudAccountProvider::DROPBOX => client
                        .post("https://api.dropboxapi.com/2/users/get_current_account"),
                    _ => client.get("https://www.googleapis.com/drive/v3/about?fields=user(displayName,emailAddress)"),
                }
                .bearer_auth(&profile.secret)
                .send()
                .await
                .map_err(backend_error)?;
                if !request.status().is_success() {
                    return Err(AppError::Validation(
                        "The provider rejected the account credential.".into(),
                    ));
                }
            }
            _ => {
                // Debrid providers are registered before settings load, so
                // hand them the configured client before validating.
                let settings = self.get_settings().await;
                let client = self.configured_http_client(&settings).await?;
                self.providers.set_http_client(client);
                self.providers
                    .validate_account(profile, &CancellationToken::new())
                    .await
                    .map_err(backend_error)?;
            }
        }
        Ok(())
    }

    /// Verifies the stored credentials before making an account active, like
    /// the WinForms form's connect-then-SetActive flow.
    pub async fn activate_account(&self, id: &str) -> Result<Vec<Account>, AppError> {
        let id =
            uuid::Uuid::parse_str(id).map_err(|_| AppError::NotFound(format!("account {id}")))?;
        let profile = self
            .accounts
            .get_all()
            .map_err(backend_error)?
            .into_iter()
            .find(|profile| profile.id == id)
            .ok_or_else(|| AppError::NotFound(format!("account {id}")))?;
        self.validate_account_credentials(&profile).await?;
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

    fn link_resolver(
        &self,
        route_id: &str,
        network: &NetworkConfiguration,
    ) -> Result<Option<Arc<dyn DownloadLinkResolver>>, AppError> {
        // A failing account store must not silently degrade into "no
        // resolver": the download would fail later with a generic error.
        let profiles = self.accounts.get_all().map_err(backend_error)?;
        let requested_id = route_ids::account_id_from_route_id(route_id);
        if requested_id.is_none() && route_id.eq_ignore_ascii_case(route_ids::AUTOMATIC) {
            // The C# automatic resolver tries every usable active account,
            // not just the newest one.
            let usable: Vec<_> = profiles
                .iter()
                .filter(|profile| {
                    is_debrid_provider(profile.provider)
                        && profile.is_active
                        && !profile.secret.trim().is_empty()
                })
                .collect();
            if usable.is_empty() {
                return Ok(None);
            }
            let route_key = usable
                .first()
                .and_then(|profile| debrid_route_key(profile.provider));
            let resolver_network = apply_provider_route(network.clone(), route_key);
            let resolver_client = http_client_for_network(&resolver_network, None)?;
            self.providers.set_http_client(resolver_client);
            let resolvers: Vec<(String, String, Arc<dyn DownloadLinkResolver>)> = usable
                .iter()
                .filter_map(|profile| {
                    self.providers
                        .create_link_resolver(profile)
                        .map(|resolver| {
                            (
                                route_ids::for_account(&profile.id.to_string()),
                                format!(
                                    "{} — {}",
                                    profile.provider.provider_name(),
                                    profile.display_name
                                ),
                                Arc::from(resolver),
                            )
                        })
                })
                .collect();
            if resolvers.is_empty() {
                return Ok(None);
            }
            return Ok(Some(Arc::new(
                cfb_net::AutomaticDownloadLinkResolver::with_resolvers(resolvers),
            )));
        }
        let profile = match requested_id {
            Some(id) => profiles.iter().find(|profile| {
                is_debrid_provider(profile.provider) && profile.id.to_string() == id
            }),
            // Direct and MEGA native use no debrid resolver at all.
            None => None,
        };
        let Some(profile) = profile else {
            return Ok(None);
        };
        // The debrid API is its own hop: use the debrid provider's proxy rule,
        // not the share provider's.
        let resolver_network =
            apply_provider_route(network.clone(), debrid_route_key(profile.provider));
        let resolver_client = http_client_for_network(&resolver_network, None)?;
        self.providers.set_http_client(resolver_client);
        Ok(self.providers.create_link_resolver(profile).map(Arc::from))
    }

    pub async fn get_settings(&self) -> Settings {
        self.backend.lock().await.settings.clone()
    }

    pub async fn save_settings(&self, settings: Settings) -> Result<Settings, AppError> {
        validate_settings(&settings)?;
        let mut settings = settings;
        let mut state = self.backend.lock().await;
        let previous = &state.settings;
        let limits_changed = settings.maximum_downloads != previous.maximum_downloads
            || settings.maximum_downloads_per_host != previous.maximum_downloads_per_host
            || settings.bandwidth_limit_kib_per_second != previous.bandwidth_limit_kib_per_second;
        let verification_changed = settings.verify_sha256 != previous.verify_sha256;
        if settings.proxy_password.is_empty() {
            settings.proxy_password.clone_from(&previous.proxy_password);
        }
        if settings.archive_password.is_empty() {
            settings
                .archive_password
                .clone_from(&previous.archive_password);
        }
        // The settings dialog has no field for the sync folder; an empty
        // value means "unchanged", like the password fields above.
        if settings.last_sync_folder_path.trim().is_empty() {
            settings
                .last_sync_folder_path
                .clone_from(&previous.last_sync_folder_path);
        }
        settings.protected_proxy_password = cfb_accounts::protect_to_base64(
            self.protector.as_ref(),
            cfb_accounts::PROXY_SECRET_PURPOSE,
            &settings.proxy_password,
        )
        .map_err(backend_error)?;
        settings.protected_archive_password = cfb_accounts::protect_to_base64(
            self.protector.as_ref(),
            cfb_accounts::PROXY_SECRET_PURPOSE,
            &settings.archive_password,
        )
        .map_err(backend_error)?;
        let persisted = persisted_settings(&settings);
        write_json(&self.data_directory.join("settings.json"), &persisted)?;
        state.theme_mode = settings.theme_mode;
        state.settings = settings.clone();
        if verification_changed {
            state.clear_comparison();
            self.invalidate_comparison();
        }
        if limits_changed && let Ok(mut limits) = self.global_limits.write() {
            *limits = Arc::new(global_limits_from_settings(&settings));
        }
        Ok(settings)
    }

    fn global_limits(&self) -> Arc<GlobalLimits> {
        self.global_limits
            .read()
            .map(|limits| Arc::clone(&limits))
            .unwrap_or_else(|poisoned| Arc::clone(&poisoned.into_inner()))
    }

    async fn network_configuration(&self, settings: &Settings) -> NetworkConfiguration {
        let rules = self.backend.lock().await.provider_proxy_rules.clone();
        network_configuration(settings, &rules, self.protector.as_ref())
    }

    async fn configured_http_client(
        &self,
        settings: &Settings,
    ) -> Result<reqwest::Client, AppError> {
        let network = self.network_configuration(settings).await;
        http_client_for_network(&network, None)
    }

    /// Saved per-provider proxy overrides, sorted by display name like
    /// `ProviderProxyRulesForm.RefreshList`.
    pub async fn provider_proxy_rules(&self) -> Vec<ProviderProxyRuleView> {
        let mut rules = self.backend.lock().await.provider_proxy_rules.clone();
        rules.sort_by_key(|rule| {
            cfb_accounts::ProviderRouteCatalog::get_display_name(&rule.route_key)
                .to_ascii_lowercase()
        });
        rules.iter().map(proxy_rule_view).collect()
    }

    pub fn provider_route_options(&self) -> Vec<ProviderRouteOption> {
        cfb_accounts::ProviderRouteCatalog::OPTIONS
            .iter()
            .map(|(key, name)| ProviderRouteOption {
                key: (*key).to_owned(),
                name: (*name).to_owned(),
            })
            .collect()
    }

    /// Validates and persists the whole rule list (`ProviderProxyRuleStore.Save`):
    /// grouped by route key (OrdinalIgnoreCase, last wins), sorted by route key.
    /// A `None` password keeps the stored one for that route.
    pub async fn save_provider_proxy_rules(
        &self,
        inputs: Vec<ProviderProxyRuleInput>,
    ) -> Result<Vec<ProviderProxyRuleView>, AppError> {
        let existing = self.backend.lock().await.provider_proxy_rules.clone();
        let mut stored: Vec<StoredProxyRule> = Vec::new();
        for input in &inputs {
            let route_key = input.route_key.trim().to_owned();
            let previous = existing
                .iter()
                .find(|rule| rule.route_key.eq_ignore_ascii_case(&route_key));
            let mut rule = AccountsProxyRule {
                route_key: route_key.clone(),
                mode: i32::from(input.mode),
                proxy_url: input.proxy_url.trim().to_owned(),
                username: input.username.trim().to_owned(),
                protected_password: previous
                    .map_or_else(String::new, |rule| rule.protected_password.clone()),
                bypass_local: input.bypass_local,
            };
            rule.validate()
                .map_err(|error| AppError::Validation(error.to_string()))?;
            match &input.password {
                Some(password) if password.is_empty() => rule.protected_password.clear(),
                Some(password) => rule
                    .set_password(password, self.protector.as_ref())
                    .map_err(backend_error)?,
                None => {}
            }
            let next = accounts_to_stored(&rule);
            match stored
                .iter_mut()
                .find(|existing| existing.route_key.eq_ignore_ascii_case(&next.route_key))
            {
                Some(slot) => *slot = next,
                None => stored.push(next),
            }
        }
        stored.sort_by_key(|rule| rule.route_key.to_ascii_lowercase());
        write_json(
            &self.data_directory.join("provider-proxy-rules.json"),
            &stored,
        )?;
        self.backend
            .lock()
            .await
            .provider_proxy_rules
            .clone_from(&stored);
        Ok(self.provider_proxy_rules().await)
    }

    /// The DNS resolvers in this build are created per request, so there is
    /// no process-wide cache to clear; kept as its own command to mirror the
    /// C# "Clear cache" button.
    pub fn clear_dns_cache(&self) -> Result<(), AppError> {
        Ok(())
    }

    pub async fn run_network_test(&self) -> Result<NetworkTestResult, AppError> {
        let settings = self.get_settings().await;
        let network = self.network_configuration(&settings).await;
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

    /// Targets for `ProviderHealthForm`: registry health definitions, one per
    /// WebDAV account, plus FogLink / FlareSolverr when configured.
    fn health_target_drafts(
        &self,
        settings: &Settings,
    ) -> Result<Vec<HealthTargetDraft>, AppError> {
        let definitions = self.providers.get_health_definitions();
        let profiles = self.accounts.get_all().map_err(backend_error)?;
        let accounts: Vec<(bool, &str, &str)> = profiles
            .iter()
            .map(|profile| {
                (
                    profile.provider == CloudAccountProvider::WEB_DAV,
                    profile.display_name.as_str(),
                    profile.server_url.as_str(),
                )
            })
            .collect();
        let fog_link = (!settings.fog_link_address.trim().is_empty())
            .then_some(settings.fog_link_address.as_str());
        Ok(build_provider_health_targets(
            &definitions,
            &accounts,
            fog_link,
            settings.flare_solverr_enabled,
            Some(settings.flare_solverr_endpoint()),
        ))
    }

    pub async fn check_provider_health(&self) -> Result<Vec<ProviderHealthResultView>, AppError> {
        let settings = self.get_settings().await;
        let network = self.network_configuration(&settings).await;
        network.validate().map_err(backend_error)?;
        let targets: Vec<_> = self
            .health_target_drafts(&settings)?
            .iter()
            .filter_map(|draft| {
                ProviderHealthCheckService::create_safe_target(
                    draft.route_key.clone(),
                    draft.display_name.clone(),
                    draft.endpoint.as_str(),
                )
            })
            .collect();
        let mut checks = tokio::task::JoinSet::new();
        for (index, target) in targets.into_iter().enumerate() {
            let configuration = network.clone();
            checks.spawn(async move {
                let result = ProviderHealthCheckService::check(target, &configuration).await;
                (index, result)
            });
        }
        let mut results: Vec<(usize, ProviderHealthResultView)> = Vec::new();
        while let Some(joined) = checks.join_next().await {
            let (index, result) = joined.map_err(backend_error)?;
            let latency_ms = u64::try_from(result.elapsed.as_millis()).unwrap_or(u64::MAX);
            let latency_label = if result.elapsed.as_secs() >= 10 {
                format!("{:.1} s", result.elapsed.as_secs_f64())
            } else {
                format!("{latency_ms} ms")
            };
            results.push((
                index,
                ProviderHealthResultView {
                    provider: result.target.display_name.clone(),
                    state: match result.state {
                        ProviderHealthState::Online => "Online".into(),
                        ProviderHealthState::Degraded => "Degraded".into(),
                        ProviderHealthState::Unreachable => "Offline".into(),
                    },
                    latency_label,
                    latency_ms,
                    status_code: result.status_code,
                    route: result.route_description.clone(),
                    detail: result.detail.clone(),
                },
            ));
        }
        results.sort_by_key(|(index, _)| *index);
        Ok(results.into_iter().map(|(_, view)| view).collect())
    }

    /// C# `flareSolverrTest_button_Click`: session for https://example.com/
    /// through the configured FlareSolverr endpoint. Failures are reported
    /// in-band; the caller renders `Ready ({n} cookies)` / `Failed: …`.
    pub async fn test_flare_solverr(
        &self,
        url: &str,
        timeout_seconds: u32,
    ) -> Result<FlareSolverrTestResult, AppError> {
        let settings = self.get_settings().await;
        let network = self.network_configuration(&settings).await;
        let client = FlareSolverrClient::from_configuration(
            url,
            Duration::from_secs(u64::from(timeout_seconds.max(1))),
            &network,
        );
        let client = match client {
            Ok(client) => client,
            Err(error) => {
                return Ok(FlareSolverrTestResult {
                    ok: false,
                    message: error.to_string(),
                    cookie_count: 0,
                });
            }
        };
        let target = match reqwest::Url::parse("https://example.com/") {
            Ok(target) => target,
            Err(error) => {
                return Ok(FlareSolverrTestResult {
                    ok: false,
                    message: error.to_string(),
                    cookie_count: 0,
                });
            }
        };
        match client.get_session(&target, &CancellationToken::new()).await {
            Ok(session) => {
                let count = u32::try_from(session.cookies.len()).unwrap_or(u32::MAX);
                Ok(FlareSolverrTestResult {
                    ok: true,
                    message: format!("Ready ({count} cookies)"),
                    cookie_count: count,
                })
            }
            Err(error) => Ok(FlareSolverrTestResult {
                ok: false,
                message: error.to_string(),
                cookie_count: 0,
            }),
        }
    }

    /// C# `TestNetwork_Click` / `AppHttpClientFactory.TestAsync`, built from
    /// the (possibly unsaved) settings passed by the dialog.
    pub async fn run_network_diagnostics(
        &self,
        settings: Settings,
    ) -> Result<NetworkDiagnosticsView, AppError> {
        let network = self.network_configuration(&settings).await;
        network.validate().map_err(backend_error)?;

        let dns_started = std::time::Instant::now();
        let (addresses, fallback_used) = resolve_diagnostics_addresses(&network).await?;
        let dns_elapsed = dns_started.elapsed();

        let timeout = Duration::from_secs(
            (settings.connect_timeout_seconds as u64)
                .saturating_add(5)
                .max(10),
        );
        let client = http_client_for_network(&network, Some(timeout))?;
        let http_started = std::time::Instant::now();
        let response = client
            .head("https://example.com/")
            .send()
            .await
            .map_err(backend_error)?;
        let http_elapsed = http_started.elapsed();
        let status_code = response.status().as_u16();
        let http_version = match response.version() {
            reqwest::Version::HTTP_09 => "0.9",
            reqwest::Version::HTTP_10 => "1.0",
            reqwest::Version::HTTP_11 => "1.1",
            reqwest::Version::HTTP_2 => "2.0",
            reqwest::Version::HTTP_3 => "3.0",
            _ => "unknown",
        }
        .to_owned();
        let route_description = match network.proxy_mode {
            ProxyMode::Direct => "direct".into(),
            ProxyMode::System => "system proxy".into(),
            ProxyMode::Custom => network.describe_route().to_lowercase(),
        };
        let dns_description = if network.dns_provider == DnsProviderMode::System {
            "Windows system resolver".into()
        } else {
            format!(
                "{} via {}",
                settings.dns_provider_label(),
                match settings.dns_transport {
                    1 => "DNS-over-HTTPS",
                    2 => "DNS-over-TLS",
                    _ => "DNS (UDP)",
                }
            )
        };
        let diagnostic = NetworkDiagnosticResult {
            addresses,
            dns_elapsed,
            http_elapsed,
            status_code,
            http_version,
            route_description,
            dns_description,
            used_system_dns_fallback: fallback_used,
            tls_protocol: "Unavailable".into(),
            cipher_suite: None,
            certificate_subject: String::new(),
            certificate_issuer: String::new(),
            certificate_expiry_utc: String::new(),
            tls_probe_error: "Direct TLS probe is not available in this build.".into(),
        };
        let view = NetworkDiagnosticsView {
            report: diagnostic.to_report(),
            dns_latency_ms: u32::try_from(diagnostic.dns_elapsed.as_millis()).unwrap_or(u32::MAX),
            http_latency_ms: u32::try_from(diagnostic.http_elapsed.as_millis()).unwrap_or(u32::MAX),
            status_code,
            resolved_addresses: diagnostic
                .addresses
                .iter()
                .map(ToString::to_string)
                .collect(),
        };
        self.backend.lock().await.network_test = NetworkTestResult {
            ok: true,
            message: format!(
                "Ready — DNS {} ms; HTTPS {} in {} ms",
                view.dns_latency_ms, view.status_code, view.http_latency_ms
            ),
            resolved_addresses: view.resolved_addresses.clone(),
            latency_ms: view.http_latency_ms,
        };
        Ok(view)
    }

    /// Decrypts a backup without applying it, so the dialog can confirm the
    /// account count first (C# shows it before `SettingsBackupService.Apply`).
    pub async fn preview_settings_backup(
        &self,
        data: &[u8],
        password: &str,
    ) -> Result<BackupPreview, AppError> {
        let codec = ShareCredentialCacheCodec::new(self.protector.clone());
        let document =
            SettingsBackupService::decrypt(data, password, &codec).map_err(backend_error)?;
        Ok(BackupPreview {
            account_count: document.accounts.len(),
        })
    }

    pub async fn export_settings_backup(&self, password: &str) -> Result<Vec<u8>, AppError> {
        let settings = self.get_settings().await;
        let codec = ShareCredentialCacheCodec::new(self.protector.clone());
        let mut values = backup_settings(&settings);
        // The saved share-password cache lives in its own file; without this
        // the backup would carry an empty cache and an import would erase it.
        let saved_passwords =
            fs::read_to_string(self.data_directory.join("share-credentials.json")).ok();
        values.saved_passwords_json = codec
            .to_portable_json(saved_passwords.as_deref())
            .map_err(backend_error)?;
        values.public_folders_json =
            serde_json::to_string(&self.backend.lock().await.shares).map_err(backend_error)?;
        let provider_proxy_rules = self
            .backend
            .lock()
            .await
            .provider_proxy_rules
            .iter()
            .map(stored_to_accounts)
            .collect();
        let app_settings = AppSettings {
            values,
            protected_archive_password: settings.protected_archive_password.clone(),
            protected_proxy_password: settings.protected_proxy_password.clone(),
            provider_proxy_rules,
        };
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
        self.import_settings_backup_using(data, password, |source, target| {
            fs::rename(source, target)
        })
        .await
    }

    #[cfg(test)]
    pub(crate) async fn import_settings_backup_with_rename(
        &self,
        data: &[u8],
        password: &str,
        rename: impl FnMut(&Path, &Path) -> std::io::Result<()> + Send,
    ) -> Result<Snapshot, AppError> {
        self.import_settings_backup_using(data, password, rename)
            .await
    }

    async fn import_settings_backup_using(
        &self,
        data: &[u8],
        password: &str,
        rename: impl FnMut(&Path, &Path) -> std::io::Result<()> + Send,
    ) -> Result<Snapshot, AppError> {
        let codec = ShareCredentialCacheCodec::new(self.protector.clone());
        let document =
            SettingsBackupService::decrypt(data, password, &codec).map_err(backend_error)?;
        let imported_shares = if document.settings.public_folders_json.trim().is_empty() {
            None
        } else {
            Some(
                parse_saved_shares(&document.settings.public_folders_json)
                    .map_err(backend_error)?,
            )
        };
        let app_settings =
            SettingsBackupService::prepare_settings(&document, &codec, self.protector.as_ref())
                .map_err(backend_error)?;
        let accounts: Vec<_> = document
            .accounts
            .iter()
            .filter(|account| {
                account.id != uuid::Uuid::nil()
                    && account.provider.is_known()
                    && !account.display_name.trim().is_empty()
            })
            .cloned()
            .collect();
        let accounts_json = self
            .accounts
            .prepare_upserts_json(&accounts)
            .map_err(backend_error)?;
        let mut settings = ui_settings(&app_settings.values);
        settings.archive_password = cfb_accounts::unprotect_or_empty(
            self.protector.as_ref(),
            cfb_accounts::PROXY_SECRET_PURPOSE,
            &app_settings.protected_archive_password,
        );
        settings.proxy_password = cfb_accounts::unprotect_or_empty(
            self.protector.as_ref(),
            cfb_accounts::PROXY_SECRET_PURPOSE,
            &app_settings.protected_proxy_password,
        );
        // `ui_settings` starts the protected forms empty; carry the prepared
        // ones over or the persisted settings lose both passwords on the
        // next start (only the plaintext, kept in memory, would survive).
        settings.protected_proxy_password = app_settings.protected_proxy_password.clone();
        settings.protected_archive_password = app_settings.protected_archive_password.clone();
        settings.theme_mode = match document.settings.theme_mode {
            1 => ThemeMode::Light,
            2 => ThemeMode::Dark,
            _ => ThemeMode::System,
        };
        validate_settings(&settings)?;
        let stored_rules: Vec<StoredProxyRule> = app_settings
            .provider_proxy_rules
            .iter()
            .map(accounts_to_stored)
            .collect();
        let shares = imported_shares.unwrap_or_else(|| {
            fs::read(self.data_directory.join("shares.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default()
        });
        let saved_credentials = if document.settings.saved_passwords_json.trim().is_empty() {
            // No cache in the backup: keep the existing file instead of
            // replacing it with an empty one.
            None
        } else {
            Some(
                codec
                    .serialize(
                        &codec
                            .deserialize(Some(&document.settings.saved_passwords_json))
                            .map_err(backend_error)?,
                    )
                    .map_err(backend_error)?,
            )
        };
        let persisted_settings = persisted_settings(&settings);
        let mut files = vec![
            ImportFile {
                target: self.data_directory.join("accounts.json"),
                contents: accounts_json,
            },
            ImportFile {
                target: self.data_directory.join("settings.json"),
                contents: serde_json::to_vec_pretty(&persisted_settings).map_err(backend_error)?,
            },
            ImportFile {
                target: self.data_directory.join("provider-proxy-rules.json"),
                contents: serde_json::to_vec_pretty(&stored_rules).map_err(backend_error)?,
            },
            ImportFile {
                target: self.data_directory.join("shares.json"),
                contents: serde_json::to_vec_pretty(&shares).map_err(backend_error)?,
            },
        ];
        if let Some(saved_credentials) = saved_credentials {
            files.push(ImportFile {
                target: self.data_directory.join("share-credentials.json"),
                contents: saved_credentials.into_bytes(),
            });
        }
        commit_import_files_with(&files, rename)?;

        let mut active_load = self.share_load_cancellation.lock().await;
        active_load.cancel();
        *active_load = CancellationToken::new();
        let mut state = self.backend.lock().await;
        state.settings = settings;
        state.theme_mode = state.settings.theme_mode;
        let imported_local_folder = (!state.settings.last_sync_folder_path.trim().is_empty())
            .then(|| PathBuf::from(&state.settings.last_sync_folder_path));
        if state.local_folder != imported_local_folder {
            self.invalidate_local_tree(&mut state, false);
        }
        state.local_folder = imported_local_folder;
        state.provider_proxy_rules = stored_rules;
        state.shares = shares;
        state.remote_folder = None;
        state.remote_revision = state.remote_revision.wrapping_add(1);
        state.mega_nodes.clear();
        state.cloudflare_session = None;
        state.clear_comparison();
        self.invalidate_comparison();
        if let Ok(mut limits) = self.global_limits.write() {
            *limits = Arc::new(global_limits_from_settings(&state.settings));
        }
        drop(state);
        drop(active_load);
        self.snapshot().await
    }

    pub async fn export_jdownloader(&self) -> Result<String, AppError> {
        let (files, folder_name) = {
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
            (files, folder_name)
        };
        let directory = self.data_directory.clone();
        let path = spawn_blocking_result(move || {
            create_archive(&files, &folder_name, &directory, create_jd_export_link)
        })
        .await?;
        Ok(path.to_string_lossy().into_owned())
    }

    pub async fn export_foglink(
        &self,
        server_address: &str,
        source_url: &str,
    ) -> Result<String, AppError> {
        let server = FogLinkServer::new(server_address).map_err(backend_error)?;
        let endpoint = server.encode_request_url(source_url);
        let settings = self.get_settings().await;
        let client = self.configured_http_client(&settings).await?;
        let response = client
            .get(endpoint)
            .timeout(Duration::from_secs(45))
            .send()
            .await
            .map_err(|_| AppError::Backend("Unable to reach the FogLink server.".into()))?;
        if !response.status().is_success() {
            return Err(AppError::Backend(format!(
                "FogLink server returned HTTP {}.",
                response.status().as_u16()
            )));
        }
        response
            .text()
            .await
            .map_err(|_| AppError::Backend("FogLink returned an invalid response.".into()))
    }

    /// Import preview (`SyncFilesForm.importMega_button_Click` up to the
    /// Yes/No confirmation): provider for the active share, whether its
    /// account must be connected first (C# opens the account manager then),
    /// and the checked file count/size.
    pub async fn cloud_import_preview(
        &self,
        selected_paths: &[String],
    ) -> Result<CloudImportPreview, AppError> {
        let context = self.cloud_import_context(selected_paths, None).await?;
        Ok(CloudImportPreview {
            provider: context.provider.label().into(),
            provider_name: context.provider.display_name().into(),
            needs_account: context.needs_account,
            file_count: context.files.len(),
            source_revision: context.source_revision,
            total_bytes: context
                .files
                .iter()
                .map(|file| u64::try_from(file.size.max(0)).unwrap_or_default())
                .fold(0_u64, u64::saturating_add),
        })
    }

    /// Confirmed import to the active MEGA or Yandex Disk account, mirroring
    /// `ImportCheckedToMega` / `AddCheckedFilesToYadiskAsync`.
    pub async fn import_to_cloud_storage(
        &self,
        selected_paths: &[String],
    ) -> Result<CloudImportResult, AppError> {
        self.import_confirmed_to_cloud(selected_paths, None).await
    }

    pub(crate) async fn import_confirmed_to_cloud(
        &self,
        selected_paths: &[String],
        source_revision: Option<u64>,
    ) -> Result<CloudImportResult, AppError> {
        let context = self
            .cloud_import_context(selected_paths, source_revision)
            .await?;
        if context.needs_account {
            return Err(AppError::Validation(format!(
                "Connect the {} account before importing files.",
                context.provider.display_name()
            )));
        }
        match context.provider {
            CloudImportProvider::Mega => self.import_checked_to_mega(&context).await,
            CloudImportProvider::YandexDisk => self.import_checked_to_yandex(&context).await,
            CloudImportProvider::None => Err(AppError::Validation(
                "Importing is only available for MEGA and Yandex Disk shares.".into(),
            )),
        }
    }

    async fn cloud_import_context(
        &self,
        selected_paths: &[String],
        source_revision: Option<u64>,
    ) -> Result<CloudImportContext, AppError> {
        let (files, provider, source_revision, yandex_source, mega_nodes) = {
            let state = self.backend.lock().await;
            if source_revision.is_some_and(|revision| revision != state.remote_revision) {
                return Err(AppError::Validation(
                    "The cloud share changed. Review the files again before importing.".into(),
                ));
            }
            let remote = state
                .remote_folder
                .as_ref()
                .ok_or_else(|| AppError::Validation("Connect to a cloud share first.".into()))?;
            if selected_paths.is_empty() {
                return Err(AppError::Validation("No files checked!".into()));
            }
            let selected: std::collections::HashSet<&str> =
                selected_paths.iter().map(String::as_str).collect();
            let files: Vec<CloudFile> = remote
                .iter_files()
                .filter(|file| selected.contains(file.path.as_str()))
                .cloned()
                .collect();
            if files.is_empty() {
                return Err(AppError::Validation("No files checked!".into()));
            }
            let active_key = remote.original_string.as_deref().or_else(|| {
                state
                    .shares
                    .shares
                    .iter()
                    .find(|share| share.id == state.shares.active_share_id)
                    .map(|share| share.key.as_str())
            });
            let service = active_key
                .and_then(|key| self.providers.resolve(key))
                .map(|provider| provider.service_type());
            let provider = match service {
                _ if !state.mega_nodes.is_empty() => CloudImportProvider::Mega,
                Some(CloudServiceType::Mega) => CloudImportProvider::Mega,
                Some(CloudServiceType::Yadisk) => CloudImportProvider::YandexDisk,
                _ => CloudImportProvider::None,
            };
            let yandex_source = if provider == CloudImportProvider::YandexDisk {
                remote
                    .public_key
                    .as_deref()
                    .filter(|key| !key.trim().is_empty())
                    .or(active_key)
                    .filter(|key| !key.trim().is_empty())
                    .map(|key| YandexImportSource {
                        public_key: key.to_owned(),
                        root_name: remote.name.clone(),
                        single_file: remote.is_single_file_share,
                    })
            } else {
                None
            };
            let mega_nodes = if provider == CloudImportProvider::Mega {
                files
                    .iter()
                    .map(|file| {
                        mega_public_node(file, &state.mega_nodes)
                            .and_then(|node| node.mega_node.clone())
                    })
                    .collect()
            } else {
                Vec::new()
            };
            (
                files,
                provider,
                state.remote_revision,
                yandex_source,
                mega_nodes,
            )
        };
        let needs_account = match provider {
            CloudImportProvider::Mega => self
                .accounts
                .get_active(CloudAccountProvider::MEGA)
                .map_err(backend_error)?
                .is_none(),
            CloudImportProvider::YandexDisk => self
                .accounts
                .get_active(CloudAccountProvider::YANDEX_DISK)
                .map_err(backend_error)?
                .is_none(),
            CloudImportProvider::None => false,
        };
        Ok(CloudImportContext {
            files,
            provider,
            needs_account,
            source_revision,
            yandex_source,
            mega_nodes,
        })
    }

    async fn import_checked_to_yandex(
        &self,
        context: &CloudImportContext,
    ) -> Result<CloudImportResult, AppError> {
        let profile = self
            .accounts
            .get_active(CloudAccountProvider::YANDEX_DISK)
            .map_err(backend_error)?
            .ok_or_else(|| {
                AppError::Validation("Connect Yandex account before importing files.".into())
            })?;
        let settings = self.get_settings().await;
        let http_client = self.configured_http_client(&settings).await?;
        let client = yandex_disk::RestClient::with_http_client(
            http_client,
            Some(profile.secret.clone()),
            "https://cloud-api.yandex.net/",
        )
        .map_err(backend_error)?;
        let total_bytes: i64 = context
            .files
            .iter()
            .map(|file| file.size.max(0))
            .fold(0_i64, i64::saturating_add);
        if let Ok(disk) = client.get_disk(None).await
            && disk.total_space > 0
            // The API can report more used than total space; saturate instead
            // of overflowing (a debug build would panic).
            && total_bytes > disk.total_space.saturating_sub(disk.used_space)
        {
            // C# spelling kept (`Not enougt free space on Yandex disk`).
            return Err(AppError::Validation(
                "Not enougt free space on Yandex disk".into(),
            ));
        }
        let source = context.yandex_source.as_ref().ok_or_else(|| {
            AppError::Backend("Yandex Disk is not ready. Reload the share and try again.".into())
        })?;
        let mut attempted: std::collections::HashSet<String> = std::collections::HashSet::new();
        for file in &context.files {
            let folders = yandex_import_folders(&source.root_name, &file.path);
            for folder in &folders {
                if attempted.insert(folder.clone()) {
                    // Already-existing folders error here in C# too (guarded
                    // by its local model); the save below is the real check.
                    let _ = client.create_resource(folder, None).await;
                }
            }
            let save_path = folders.last().cloned().unwrap_or_default();
            client
                .save_to_disk_public_resource(
                    &source.public_key,
                    Some(&file.name),
                    (!source.single_file).then_some(file.path.as_str()),
                    Some(&save_path),
                )
                .await
                .map_err(|error| {
                    AppError::Backend(format!("Unable to import files to Yandex Disk: {error}"))
                })?;
        }
        Ok(CloudImportResult {
            provider: context.provider.label().into(),
            message: "Finished".into(),
            imported_count: context.files.len(),
        })
    }

    async fn import_checked_to_mega(
        &self,
        context: &CloudImportContext,
    ) -> Result<CloudImportResult, AppError> {
        let profile = self
            .accounts
            .get_active(CloudAccountProvider::MEGA)
            .map_err(backend_error)?
            .ok_or_else(|| {
                AppError::Validation("Connect MEGA account before importing files.".into())
            })?;
        let mut public_nodes: Vec<mega_client::node::PublicNode> = Vec::new();
        for (file, node) in context.files.iter().zip(&context.mega_nodes) {
            let node = node.clone().ok_or_else(|| {
                AppError::Backend(format!("MEGA node metadata is missing for {}.", file.name))
            })?;
            public_nodes.push(node);
        }
        let email = profile.user_name.clone();
        let password = profile.secret.clone();
        let settings = self.get_settings().await;
        let network = self.network_configuration(&settings).await;
        // The MEGA login must honour the configured proxy and DNS.
        let transport =
            mega_client::ReqwestTransport::with_client(blocking_client_for_network(&network)?);
        let (session_id, master_key) = tokio::task::spawn_blocking(move || {
            let mut client = mega_client::MegaClient::new(transport);
            let token = client.login_with_password(&email, &password)?;
            Ok::<(String, Vec<u8>), mega_client::MegaError>((
                token.session_id.clone(),
                token.master_key.clone(),
            ))
        })
        .await
        .map_err(backend_error)?
        .map_err(backend_error)?;
        let client = self.configured_http_client(&settings).await?;
        let root_id = mega_root_node_id(&client, &session_id, &master_key).await?;
        let payload = mega_import_payload(&public_nodes, &root_id, &master_key)?;
        mega_api_post(&client, &session_id, &payload).await?;
        Ok(CloudImportResult {
            provider: context.provider.label().into(),
            message: "Finished".into(),
            imported_count: public_nodes.len(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloudImportProvider {
    Mega,
    YandexDisk,
    None,
}

impl CloudImportProvider {
    fn label(self) -> &'static str {
        match self {
            Self::Mega => "Mega",
            Self::YandexDisk => "YandexDisk",
            Self::None => "None",
        }
    }

    fn display_name(self) -> &'static str {
        match self {
            Self::Mega => "MEGA",
            Self::YandexDisk => "Yandex Disk",
            Self::None => "",
        }
    }
}

struct CloudImportContext {
    files: Vec<CloudFile>,
    provider: CloudImportProvider,
    needs_account: bool,
    source_revision: u64,
    yandex_source: Option<YandexImportSource>,
    mega_nodes: Vec<Option<mega_client::node::PublicNode>>,
}

#[derive(Debug, PartialEq, Eq)]
struct YandexImportSource {
    public_key: String,
    root_name: String,
    single_file: bool,
}

/// Cumulative Yandex folders for one file (`root/segment/...`), mirroring
/// the `AddCheckedFilesToYadiskAsync` folder walk.
pub fn yandex_import_folders(root_name: &str, file_path: &str) -> Vec<String> {
    let mut folders = vec![root_name.to_owned()];
    let segments: Vec<&str> = file_path
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    // The last segment is the file itself; folders are its parents.
    for segment in segments.iter().take(segments.len().saturating_sub(1)) {
        let next = format!(
            "{}/{}",
            folders.last().cloned().unwrap_or_default(),
            segment
        );
        folders.push(next);
    }
    folders
}

/// Builds the MEGA `"p"` import payload (`MegaApiClient.ImportNodes`):
/// single share-root node uses the `ph` file form, otherwise the folder form
/// with `p` only when the parent is imported too.
pub fn mega_import_payload(
    nodes: &[mega_client::node::PublicNode],
    root_id: &str,
    master_key: &[u8],
) -> Result<serde_json::Value, AppError> {
    use mega_client::{
        crypto::{encrypt_attributes_with, encrypt_key},
        encoding::encode_base64_url,
        node::NodeType,
    };
    if nodes.is_empty() {
        return Err(AppError::Validation("No files checked!".into()));
    }
    let ids: std::collections::HashSet<&str> = nodes.iter().map(|node| node.id.as_str()).collect();
    let mut entries = Vec::with_capacity(nodes.len());
    for node in nodes {
        let name = node
            .name
            .clone()
            .filter(|name| !name.trim().is_empty())
            .ok_or_else(|| AppError::Backend("MEGA node has no name to import.".into()))?;
        let key = node
            .key
            .clone()
            .ok_or_else(|| AppError::Backend("MEGA node key is missing.".into()))?;
        // Keep the original fingerprint: it carries the modification time
        // and CRC of the node being imported.
        let fingerprint = node
            .attributes
            .as_ref()
            .and_then(|attributes| attributes.fingerprint.as_deref());
        let attributes =
            encrypt_attributes_with(&name, fingerprint, &key).map_err(backend_error)?;
        let key_to_encrypt = if node.node_type == NodeType::Directory {
            key.clone()
        } else {
            node.full_key.clone().unwrap_or_else(|| key.clone())
        };
        let encrypted = encrypt_key(&key_to_encrypt, master_key).map_err(backend_error)?;
        let single_root_file = nodes.len() == 1 && node.parent_id.is_none();
        let mut entry = serde_json::Map::new();
        if single_root_file {
            entry.insert("ph".into(), serde_json::Value::String(node.id.clone()));
            entry.insert("t".into(), serde_json::json!(0));
        } else {
            entry.insert("h".into(), serde_json::Value::String(node.id.clone()));
            entry.insert("t".into(), serde_json::json!(node.node_type as u8));
            if let Some(parent_id) = &node.parent_id
                && ids.contains(parent_id.as_str())
            {
                entry.insert("p".into(), serde_json::Value::String(parent_id.clone()));
            }
        }
        entry.insert(
            "a".into(),
            serde_json::Value::String(encode_base64_url(&attributes)),
        );
        entry.insert(
            "k".into(),
            serde_json::Value::String(encode_base64_url(&encrypted)),
        );
        entries.push(serde_json::Value::Object(entry));
    }
    Ok(serde_json::json!({
        "a": "p",
        "t": root_id,
        "n": entries,
    }))
}

async fn mega_api_post(
    client: &reqwest::Client,
    session_id: &str,
    payload: &serde_json::Value,
) -> Result<serde_json::Value, AppError> {
    let sequence = MEGA_API_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let response = client
        .post("https://g.api.mega.co.nz/cs")
        .query(&[
            ("id", sequence.to_string()),
            ("ak", "axhQiYyQ".to_owned()),
            ("sid", session_id.to_owned()),
        ])
        .json(std::slice::from_ref(payload))
        .send()
        .await
        .map_err(|_| AppError::Backend("MEGA API request failed.".into()))?
        .error_for_status()
        .map_err(|_| AppError::Backend("MEGA API request failed.".into()))?
        .json::<serde_json::Value>()
        .await
        .map_err(|_| AppError::Backend("MEGA returned an invalid response.".into()))?;
    let first = response
        .as_array()
        .and_then(|entries| entries.first())
        .cloned()
        .ok_or_else(|| AppError::Backend("MEGA returned an empty response.".into()))?;
    if let Some(code) = first.as_i64()
        && code != 0
    {
        return Err(AppError::Backend(format!(
            "MEGA API request failed ({code})."
        )));
    }
    Ok(first)
}

async fn mega_root_node_id(
    client: &reqwest::Client,
    session_id: &str,
    master_key: &[u8],
) -> Result<String, AppError> {
    let first = mega_api_post(
        client,
        session_id,
        &serde_json::json!({"a": "f", "c": 1, "r": 1}),
    )
    .await?;
    let serialized = serde_json::to_string(&first).map_err(backend_error)?;
    let nodes =
        mega_client::node::decode_nodes(&serialized, master_key, &[]).map_err(backend_error)?;
    nodes
        .iter()
        .find(|node| node.node_type == mega_client::node::NodeType::Root)
        .map(|node| node.id.clone())
        .ok_or_else(|| AppError::Backend("MEGA root node was not found.".into()))
}

/// Coalesces bursty per-chunk `Progress` events for one job. The first
/// progress event and every non-progress event (queued, started, retry,
/// status changes including terminal ones) are forwarded immediately;
/// progress events inside the emit interval replace a single pending
/// slot, so the latest bytes/speed are what a later flush forwards.
/// Events are forwarded in the order they were pushed, which keeps
/// per-job ordering (one coalescer per spawned download).
#[derive(Debug)]
pub(crate) struct DownloadProgressCoalescer {
    interval: Duration,
    last_forwarded_at: Option<Instant>,
    pending_progress: Option<DownloadEvent>,
}

impl DownloadProgressCoalescer {
    pub(crate) fn new(interval: Duration) -> Self {
        Self {
            interval,
            last_forwarded_at: None,
            pending_progress: None,
        }
    }

    /// Returns the events to apply and emit to the UI, in order.
    pub(crate) fn push(&mut self, event: DownloadEvent, now: Instant) -> Vec<DownloadEvent> {
        if !matches!(event, DownloadEvent::Progress { .. }) {
            let mut forwarded = Vec::new();
            if let Some(pending) = self.pending_progress.take() {
                self.last_forwarded_at = Some(now);
                forwarded.push(pending);
            }
            forwarded.push(event);
            return forwarded;
        }
        let due = self
            .last_forwarded_at
            .is_none_or(|last| now.saturating_duration_since(last) >= self.interval);
        if due {
            self.last_forwarded_at = Some(now);
            self.pending_progress = None;
            vec![event]
        } else {
            self.pending_progress = Some(event);
            Vec::new()
        }
    }

    /// Takes the latest coalesced progress event, if any, so the caller
    /// can flush it when the manager's channel closes.
    pub(crate) fn finish(&mut self, now: Instant) -> Option<DownloadEvent> {
        let pending = self.pending_progress.take();
        if pending.is_some() {
            self.last_forwarded_at = Some(now);
        }
        pending
    }
}

async fn apply_and_emit_download_event(
    state: &AppState,
    sink: &EventSink,
    event: &DownloadEvent,
    run: &DownloadControl,
) {
    if let Some(progress) = state.apply_download_event(event, Some(run)).await {
        sink.send(AppEvent::DownloadProgress(progress));
    }
}

fn spawn_download(
    state: Arc<AppState>,
    sink: EventSink,
    manager: Arc<DownloadManager>,
    job: DownloadJob,
    control: DownloadControl,
) {
    tokio::spawn(async move {
        let id = job.id.clone();
        let (sender, mut receiver) = tokio::sync::mpsc::channel(128);
        let run_manager = Arc::clone(&manager);
        let run = tokio::spawn(async move { run_manager.run(vec![job], sender).await });
        let mut coalescer = DownloadProgressCoalescer::new(PROGRESS_EMIT_INTERVAL);
        while let Some(event) = receiver.recv().await {
            for event in coalescer.push(event, Instant::now()) {
                apply_and_emit_download_event(&state, &sink, &event, &control).await;
            }
        }
        if let Some(pending) = coalescer.finish(Instant::now()) {
            apply_and_emit_download_event(&state, &sink, &pending, &control).await;
        }
        let outcome = match run.await {
            Ok(Ok(report)) => Ok(report),
            Ok(Err(error)) => Err(error.to_string()),
            Err(error) => Err(format!("Download worker task failed: {error}")),
        };
        let progress = {
            let mut backend = state.backend.lock().await;
            finalize_transfer_run(&mut backend, &id, &control, outcome)
        };
        if let Some(progress) = progress {
            sink.send(AppEvent::DownloadProgress(progress));
        }
    });
}

fn finalize_transfer_run(
    backend: &mut Backend,
    id: &str,
    owned: &DownloadControl,
    outcome: Result<cfb_download::DownloadReport, String>,
) -> Option<DownloadProgressEvent> {
    if !backend
        .active_transfers
        .get(id)
        .is_some_and(|current| current.control.same_run(owned))
    {
        return None;
    }
    backend.active_transfers.remove(id);
    let item = backend.queue.get_mut(id)?;
    match outcome {
        Ok(report) => {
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
        Err(error) => {
            item.status = DownloadJobStatus::Failed;
            item.error = error;
        }
    }
    Some(DownloadProgressEvent {
        job_id: id.to_owned(),
        status: format!("{:?}", item.status),
        bytes_transferred: item.bytes_downloaded,
        total_bytes: Some(item.total_bytes),
        percent: None,
        bytes_per_second: item.bytes_per_second,
        eta_seconds: Some(item.eta_seconds),
        error: item.error.clone(),
    })
}

impl AppState {
    /// Applies one download event to the queue row. `run` is the control of
    /// the run that produced it: events from a superseded run (the job was
    /// cancelled and retried) are dropped so they cannot overwrite the new
    /// run's row.
    async fn apply_download_event(
        &self,
        event: &DownloadEvent,
        run: Option<&DownloadControl>,
    ) -> Option<DownloadProgressEvent> {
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
        if let Some(run) = run
            && (run.is_cancelled()
                || !state
                    .active_transfers
                    .get(id)
                    .is_some_and(|current| current.control.same_run(run)))
        {
            return None;
        }
        let progress = if let Some(job) = state.queue.get_mut(id) {
            job.status = parse_download_status(status);
            if let Some(bytes) = bytes {
                job.bytes_downloaded = bytes;
            }
            if let Some(total) = total {
                job.total_bytes = total;
            }
            // Only derive bytes from the rounded percent when the event has
            // no exact byte count; otherwise it skews real progress.
            if bytes.is_none()
                && let Some(percent) = percent
                && job.total_bytes > 0
            {
                job.bytes_downloaded = u64::from(percent) * job.total_bytes / 100;
            }
            job.bytes_per_second = speed;
            job.eta_seconds = eta.unwrap_or_default();
            if !error.is_empty() {
                job.error = error.clone();
            } else if matches!(
                job.status,
                DownloadJobStatus::Queued
                    | DownloadJobStatus::Downloading
                    | DownloadJobStatus::Completed
                    | DownloadJobStatus::Skipped
            ) {
                // A retry error must not stick to a job that later succeeds.
                job.error.clear();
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
        };
        let local_tree_changed = matches!(status, "Completed" | "Failed" | "Paused")
            && state.local_folder.as_deref().is_some_and(|local_folder| {
                state
                    .queue
                    .get(id)
                    .is_some_and(|job| Path::new(&job.save_path).starts_with(local_folder))
            });
        if local_tree_changed {
            self.invalidate_local_tree(&mut state, true);
        }
        if matches!(status, "Completed" | "Failed" | "Skipped") {
            prune_transfer_queue(&mut state.queue);
        }
        Some(progress)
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
        Ok(json) => match serde_json::from_str(&json) {
            Ok(value) => Ok(value),
            Err(_) => {
                let recovery = path.with_extension("json.corrupt");
                if !recovery.exists() {
                    let _ = fs::rename(path, recovery);
                }
                Ok(T::default())
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(backend_error(error)),
    }
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<(), AppError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(backend_error)?;
    }
    let json = serde_json::to_vec_pretty(value).map_err(backend_error)?;
    let temporary = path.with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4()));
    fs::write(&temporary, json).map_err(backend_error)?;
    match fs::rename(&temporary, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(temporary);
            Err(backend_error(error))
        }
    }
}

/// Settings as written to `settings.json`: the plaintext proxy/archive
/// passwords are blanked (only their `protected_*` forms are stored), every
/// other field is persisted as-is.
fn persisted_settings(settings: &Settings) -> Settings {
    let mut persisted = settings.clone();
    persisted.proxy_password.clear();
    persisted.archive_password.clear();
    persisted
}

struct ImportFile {
    target: PathBuf,
    contents: Vec<u8>,
}

fn commit_import_files_with(
    files: &[ImportFile],
    mut rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), AppError> {
    let mut temporaries = Vec::with_capacity(files.len());
    let mut backups = Vec::with_capacity(files.len());
    for file in files {
        let temporary = suffixed_path(&file.target, ".import-tmp");
        let backup = suffixed_path(&file.target, ".import-bak");
        if let Some(parent) = file.target.parent()
            && let Err(error) = fs::create_dir_all(parent)
        {
            cleanup_import_files(&temporaries);
            return Err(backend_error(error));
        }
        if let Err(error) = fs::write(&temporary, &file.contents) {
            cleanup_import_files(&temporaries);
            return Err(backend_error(error));
        }
        temporaries.push(temporary);
        backups.push((file.target.clone(), backup));
    }

    for (target, backup) in &backups {
        if target.exists() {
            if let Err(error) = fs::copy(target, backup) {
                cleanup_import_files(&temporaries);
                return Err(backend_error(error));
            }
        } else if backup.exists()
            && let Err(error) = fs::remove_file(backup)
        {
            cleanup_import_files(&temporaries);
            return Err(backend_error(error));
        }
    }

    for (index, file) in files.iter().enumerate() {
        if let Err(error) = rename(&temporaries[index], &file.target) {
            let rollback_error = restore_import_files(&backups).err();
            cleanup_import_files(&temporaries);
            let message = rollback_error.map_or_else(
                || error.to_string(),
                |rollback| format!("{error}; rollback failed: {rollback}"),
            );
            return Err(AppError::Backend(message));
        }
    }
    Ok(())
}

fn suffixed_path(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

fn restore_import_files(backups: &[(PathBuf, PathBuf)]) -> std::io::Result<()> {
    let mut first_error = None;
    for (target, backup) in backups {
        let result = if backup.exists() {
            fs::copy(backup, target).map(|_| ())
        } else {
            match fs::remove_file(target) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error),
            }
        };
        if let Err(error) = result
            && first_error.is_none()
        {
            first_error = Some(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

fn cleanup_import_files(temporaries: &[PathBuf]) {
    for temporary in temporaries {
        let _ = fs::remove_file(temporary);
    }
}

fn comparison_superseded() -> AppError {
    AppError::Validation("Comparison was superseded by a newer request.".into())
}

fn backend_error(error: impl std::fmt::Display) -> AppError {
    AppError::Backend(error.to_string())
}

pub(crate) async fn spawn_blocking_result<T, E, F>(operation: F) -> Result<T, AppError>
where
    T: Send + 'static,
    E: std::fmt::Display + Send + 'static,
    F: FnOnce() -> Result<T, E> + Send + 'static,
{
    tokio::task::spawn_blocking(operation)
        .await
        .map_err(backend_error)?
        .map_err(backend_error)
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
    client: &reqwest::Client,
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

    let sequence = MEGA_API_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let response = client
        .post("https://g.api.mega.co.nz/cs")
        .query(&mega_download_query(sequence, &public_node.share_id))
        .json(&[mega_download_request(&node.id)])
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

fn mega_download_query(sequence: u64, share_id: &str) -> Vec<(&'static str, String)> {
    // The `g` request for a public folder node needs the share id in the
    // query (`n`), like the C# DownloadUrlRequest; the body's `n` is the
    // node id.
    vec![
        ("id", sequence.to_string()),
        ("ak", "axhQiYyQ".to_owned()),
        ("n", share_id.to_owned()),
    ]
}

fn mega_download_request(node_id: &str) -> serde_json::Value {
    serde_json::json!({"a": "g", "g": 1, "n": node_id})
}

/// `<local root>/0_New Files/<day>/<cloud path>`, mirroring the C#
/// constructors: `DownloadFolderPath` is `<base>/0_New Files/<date>` and
/// the file's save path is
/// `GetSafeDownloadPath(DownloadFolderPath, ApplyFileNameOverride(path, override))`.
/// The override substitution applies the established rename handling
/// (the sanitized target name replaces the final segment) and
/// `get_safe_download_path` sanitizes every remaining segment — nested
/// folders included — and guarantees the result stays under the dated
/// folder, instead of joining the raw cloud path by hand.
fn new_files_destination(
    local_root: &Path,
    cloud_path: &str,
    file_name: &str,
    day: &str,
) -> Result<PathBuf, AppError> {
    let dated_root = local_root.join("0_New Files").join(day);
    let effective_cloud_path = cfb_model::paths::apply_file_name_override(cloud_path, file_name);
    cfb_model::paths::get_safe_download_path(&dated_root, &effective_cloud_path)
        .map_err(backend_error)
}

/// Builds the retry job for a history entry. Native MEGA entries are
/// refused with the C# guidance (their persisted URL is the encrypted
/// CDN payload, without the node metadata needed to decrypt it); plain
/// HTTP entries retry as before.
fn history_retry_job(entry: &DownloadHistoryEntry) -> Result<DownloadJob, AppError> {
    entry.to_retry_job().ok_or_else(|| {
        if entry.is_native_mega() {
            AppError::Validation(
                "MEGA jobs need their encrypted node metadata. Reload the original \
                 MEGA share, then compare again to retry those files."
                    .into(),
            )
        } else {
            AppError::Validation(format!("{} cannot be resumed.", entry.file_name))
        }
    })
}

/// Whether a history retry must be refused because the transfer is still
/// live: a registered control (manager run in flight, possibly paused and
/// resumable in place) or a queued/downloading queue row. A paused row
/// with no control is the leftover of a finished-but-paused run; retrying
/// it from `.part` is exactly how it resumes.
fn retry_is_blocked(has_control: bool, queue_status: Option<DownloadJobStatus>) -> bool {
    has_control
        || matches!(
            queue_status,
            Some(DownloadJobStatus::Queued | DownloadJobStatus::Downloading)
        )
}

fn retry_status_allowed(status: DownloadStatus) -> bool {
    matches!(
        status,
        DownloadStatus::Paused | DownloadStatus::Failed | DownloadStatus::Queued
    )
}

fn provider_load_context(
    settings: &Settings,
    network: NetworkConfiguration,
) -> CloudProviderLoadContext {
    let context = CloudProviderLoadContext::default().with_network(network);
    if settings.flare_solverr_enabled {
        context.with_flare_solverr(
            settings.flare_solverr_endpoint(),
            Duration::from_secs(u64::from(settings.flare_solverr_timeout_seconds.max(1))),
        )
    } else {
        context
    }
}

fn configure_download_manager(
    manager: DownloadManager,
    settings: &Settings,
    network: NetworkConfiguration,
    sink: EventSink,
) -> Result<DownloadManager, AppError> {
    let manager = manager.with_overwrite_prompt(move |job| {
        let sink = sink.clone();
        async move { sink.request_overwrite(job.save_path).await }
    });
    if !settings.flare_solverr_enabled {
        return Ok(manager);
    }
    let sensitive_client = http_client_for_network_with_redirects(&network, None, false)?;
    Ok(manager
        .with_flare_solverr(
            settings.flare_solverr_endpoint(),
            Duration::from_secs(u64::from(settings.flare_solverr_timeout_seconds.max(1))),
            network,
        )
        .with_sensitive_http_client(sensitive_client))
}

/// The custom proxy for `network`, honouring "Bypass proxy for local
/// addresses" like the C# `WebProxy(BypassProxyForLocal)`.
fn network_proxy(network: &NetworkConfiguration) -> Result<Option<reqwest::Proxy>, AppError> {
    if network.proxy_mode != ProxyMode::Custom {
        return Ok(None);
    }
    let mut proxy_url =
        NetworkConfiguration::custom_proxy(&network.proxy_url).map_err(backend_error)?;
    let bypass_local = network.bypass_proxy_for_local;
    let username = network.proxy_username.trim().to_owned();
    let password = network.proxy_password.clone();
    // reqwest only applies basic_auth to HTTP proxies; SOCKS authenticates
    // from the proxy URI's userinfo.
    let socks = matches!(proxy_url.scheme(), "socks4" | "socks4a" | "socks5");
    if socks && !username.is_empty() {
        proxy_url
            .set_username(&username)
            .map_err(|()| backend_error("invalid proxy username"))?;
        proxy_url
            .set_password(Some(&password))
            .map_err(|()| backend_error("invalid proxy password"))?;
    }
    let proxy_uri = proxy_url.to_string();
    let mut proxy = reqwest::Proxy::custom(move |target| {
        if bypass_local && cfb_net::is_local_target(target) {
            None
        } else {
            Some(proxy_uri.clone())
        }
    });
    if !socks && !username.is_empty() {
        proxy = proxy.basic_auth(&username, &password);
    }
    Ok(Some(proxy))
}

fn http_client_for_network(
    network: &NetworkConfiguration,
    timeout: Option<Duration>,
) -> Result<reqwest::Client, AppError> {
    http_client_for_network_with_redirects(network, timeout, true)
}

fn http_client_for_network_with_redirects(
    network: &NetworkConfiguration,
    timeout: Option<Duration>,
    allow_redirects: bool,
) -> Result<reqwest::Client, AppError> {
    network.validate().map_err(backend_error)?;
    let mut builder = reqwest::Client::builder().connect_timeout(network.connect_timeout);
    builder = builder.redirect(if allow_redirects {
        reqwest::redirect::Policy::limited(10)
    } else {
        reqwest::redirect::Policy::none()
    });
    if let Some(timeout) = timeout {
        builder = builder.timeout(timeout);
    }
    match network.proxy_mode {
        ProxyMode::Direct => builder = builder.no_proxy(),
        ProxyMode::System => builder = cfb_net::apply_system_proxy(builder),
        ProxyMode::Custom => {
            if let Some(proxy) = network_proxy(network)? {
                builder = builder.proxy(proxy);
            }
        }
    }
    if network.dns_provider != DnsProviderMode::System {
        let resolver = cfb_net::dns::ConfiguredDnsResolver::new(network, network.connect_timeout)
            .map_err(backend_error)?;
        builder = builder.dns_resolver(Arc::new(resolver));
    }
    builder.build().map_err(backend_error)
}

/// Blocking counterpart of [`http_client_for_network`] for the MEGA
/// transport, which runs outside the async runtime.
fn blocking_client_for_network(
    network: &NetworkConfiguration,
) -> Result<reqwest::blocking::Client, AppError> {
    network.validate().map_err(backend_error)?;
    let mut builder = reqwest::blocking::Client::builder().connect_timeout(network.connect_timeout);
    match network.proxy_mode {
        ProxyMode::Direct => builder = builder.no_proxy(),
        ProxyMode::System => builder = cfb_net::apply_system_proxy_blocking(builder),
        ProxyMode::Custom => {
            if let Some(proxy) = network_proxy(network)? {
                builder = builder.proxy(proxy);
            }
        }
    }
    if network.dns_provider != DnsProviderMode::System {
        let resolver = cfb_net::dns::ConfiguredDnsResolver::new(network, network.connect_timeout)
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
            SyncDifference::PathConflict => UiSyncDifference::PathConflict,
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

fn ensure_transfer_queue_capacity(current: usize, pending: usize) -> Result<(), AppError> {
    if current.saturating_add(pending) > MAX_TRANSFER_ROWS {
        return Err(AppError::Validation(format!(
            "The transfer queue is limited to {MAX_TRANSFER_ROWS} items. Finish or remove existing transfers before starting this plan."
        )));
    }
    Ok(())
}

fn planned_new_transfer_count(
    plan: &[SyncPlanItem],
    queue: &HashMap<String, TransferJob>,
) -> usize {
    let mut ids: std::collections::HashSet<String> = queue.keys().cloned().collect();
    let mut count = 0;
    for item in plan
        .iter()
        .filter(|item| item.action != SyncPlanAction::Skip)
    {
        if let Some(id) = &item.file.download_history_id {
            if ids.insert(id.clone()) {
                count += 1;
            }
        } else {
            count += 1;
        }
    }
    count
}

fn prune_transfer_queue(queue: &mut HashMap<String, TransferJob>) {
    let finished_count = queue
        .values()
        .filter(|job| is_finished_transfer(job))
        .count();
    let remove_count = finished_count.saturating_sub(MAX_TRANSFER_ROWS / 2);
    if remove_count == 0 {
        return;
    }
    let mut finished: Vec<_> = queue
        .values()
        .filter(|job| is_finished_transfer(job))
        .collect();
    finished.sort_by(|left, right| left.id.cmp(&right.id));
    let ids: Vec<_> = finished
        .into_iter()
        .take(remove_count)
        .map(|job| job.id.clone())
        .collect();
    for id in ids {
        queue.remove(&id);
    }
}

fn is_finished_transfer(job: &TransferJob) -> bool {
    matches!(
        job.status,
        DownloadJobStatus::Completed | DownloadJobStatus::Failed | DownloadJobStatus::Skipped
    )
}

fn history_entry(entry: &DownloadHistoryEntry) -> HistoryEntry {
    HistoryEntry {
        id: entry.id.clone(),
        status: map_status(entry.status),
        provider: history_provider_name(entry.cloud_service),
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

/// A health-check target before conversion to the `cfb-net` type (that
/// crate does not re-export `ProviderHealthTarget` by name).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthTargetDraft {
    pub route_key: String,
    pub display_name: String,
    pub endpoint: reqwest::Url,
}

/// Mirrors `ProviderHealthCheckService.CreateTargets`: built-in definitions,
/// WebDAV accounts, FogLink, FlareSolverr; query/fragment stripped and
/// credentialed endpoints dropped via `create_safe_target`; deduped by
/// display name + endpoint (OrdinalIgnoreCase).
pub fn build_provider_health_targets(
    definitions: &[cfb_providers::CloudProviderHealthDefinition],
    accounts: &[(bool, &str, &str)],
    fog_link_address: Option<&str>,
    flare_solverr_enabled: bool,
    flare_solverr_address: Option<&str>,
) -> Vec<HealthTargetDraft> {
    let mut drafts: Vec<HealthTargetDraft> = Vec::new();
    let push_safe =
        |route_key: &str, display_name: &str, value: &str, drafts: &mut Vec<HealthTargetDraft>| {
            if let Some(target) = ProviderHealthCheckService::create_safe_target(
                route_key.to_owned(),
                display_name.to_owned(),
                value,
            ) {
                drafts.push(HealthTargetDraft {
                    route_key: target.route_key.clone(),
                    display_name: target.display_name.clone(),
                    endpoint: target.endpoint.clone(),
                });
            }
        };
    for definition in definitions {
        push_safe(
            &definition.route_key.clone(),
            &definition.display_name.clone(),
            definition.endpoint.as_str(),
            &mut drafts,
        );
    }
    for (is_webdav, display_name, server_url) in accounts {
        if !is_webdav {
            continue;
        }
        let name = if display_name.trim().is_empty() {
            "WebDAV".to_owned()
        } else {
            format!("WebDAV — {}", display_name.trim())
        };
        push_safe("WebDav", &name.clone(), server_url, &mut drafts);
    }
    if let Some(fog_link) = fog_link_address {
        push_safe("FogLink", "FogLink", fog_link, &mut drafts);
    }
    if flare_solverr_enabled && let Some(address) = flare_solverr_address {
        push_safe("FlareSolverr", "FlareSolverr", address, &mut drafts);
    }
    let mut seen: Vec<String> = Vec::new();
    drafts.retain(|draft| {
        let key = format!(
            "{}\n{}",
            draft.display_name.to_ascii_lowercase(),
            draft.endpoint.as_str().to_ascii_lowercase()
        );
        if seen.contains(&key) {
            false
        } else {
            seen.push(key);
            true
        }
    });
    drafts
}

async fn system_lookup_addresses(host: &str) -> Result<Vec<std::net::IpAddr>, AppError> {
    let mut addresses = tokio::net::lookup_host((host, 0))
        .await
        .map_err(backend_error)?
        .map(|address| address.ip())
        .collect::<Vec<_>>();
    addresses.dedup();
    if addresses.is_empty() {
        return Err(AppError::Backend(format!(
            "DNS lookup for {host} returned no addresses."
        )));
    }
    Ok(addresses)
}

/// DNS step of `AppHttpClientFactory.TestAsync`: configured resolver first,
/// system fallback when enabled (reported in the diagnostic result).
pub(crate) fn diagnostics_udp_endpoint(
    network: &NetworkConfiguration,
) -> Result<DnsServerEndpoint, AppError> {
    // Use the selected provider's server; `custom_dns_server` is empty unless
    // the provider is Custom.
    DnsServerEndpoint::parse(network.dns_server()).map_err(backend_error)
}

async fn resolve_diagnostics_addresses(
    network: &NetworkConfiguration,
) -> Result<(Vec<std::net::IpAddr>, bool), AppError> {
    if network.dns_provider == DnsProviderMode::System {
        return system_lookup_addresses("example.com")
            .await
            .map(|a| (a, false));
    }
    let resolved = match network.dns_transport {
        DnsTransport::Udp => {
            let endpoint = diagnostics_udp_endpoint(network)?;
            CustomDnsResolver::new(endpoint, network.connect_timeout)
                .resolve("example.com", network.prefer_ipv6, None)
                .await
        }
        DnsTransport::Https | DnsTransport::Tls => {
            SecureDnsResolver::new(network, network.connect_timeout)
                .map_err(backend_error)?
                .resolve("example.com", network.prefer_ipv6, None)
                .await
        }
    };
    match resolved {
        Ok(addresses) => Ok((addresses, false)),
        Err(error) if network.fallback_to_system_dns => {
            match system_lookup_addresses("example.com").await {
                Ok(addresses) => Ok((addresses, true)),
                Err(_) => Err(backend_error(error)),
            }
        }
        Err(error) => Err(backend_error(error)),
    }
}

fn stored_to_accounts(rule: &StoredProxyRule) -> AccountsProxyRule {
    AccountsProxyRule {
        route_key: rule.route_key.clone(),
        mode: rule.mode,
        proxy_url: rule.proxy_url.clone(),
        username: rule.username.clone(),
        protected_password: rule.protected_password.clone(),
        bypass_local: rule.bypass_local,
    }
}

fn accounts_to_stored(rule: &AccountsProxyRule) -> StoredProxyRule {
    StoredProxyRule {
        route_key: rule.route_key.clone(),
        mode: rule.mode,
        proxy_url: rule.proxy_url.clone(),
        username: rule.username.clone(),
        protected_password: rule.protected_password.clone(),
        bypass_local: rule.bypass_local,
    }
}

fn stored_to_net_rule(
    rule: &StoredProxyRule,
    protector: &dyn SecretProtector,
) -> cfb_net::ProviderProxyRule {
    let accounts_rule = stored_to_accounts(rule);
    cfb_net::ProviderProxyRule {
        route_key: rule.route_key.clone(),
        mode: ProxyMode::from_i32(rule.mode).unwrap_or_default(),
        proxy_url: rule.proxy_url.clone(),
        username: rule.username.clone(),
        password: accounts_rule.password(protector),
        protected_password: rule.protected_password.clone(),
        bypass_local: rule.bypass_local,
    }
}

fn proxy_rule_view(rule: &StoredProxyRule) -> ProviderProxyRuleView {
    ProviderProxyRuleView {
        route_key: rule.route_key.clone(),
        route_name: cfb_accounts::ProviderRouteCatalog::get_display_name(&rule.route_key),
        mode: u8::try_from(rule.mode).unwrap_or(1),
        proxy_url: rule.proxy_url.clone(),
        username: rule.username.clone(),
        has_password: !rule.protected_password.is_empty(),
        bypass_local: rule.bypass_local,
    }
}

fn network_configuration(
    settings: &Settings,
    proxy_rules: &[StoredProxyRule],
    protector: &dyn SecretProtector,
) -> NetworkConfiguration {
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
        proxy_password: settings.proxy_password.clone(),
        bypass_proxy_for_local: settings.proxy_bypass_local,
        connect_timeout: Duration::from_secs(u64::from(settings.connect_timeout_seconds)),
        provider_proxy_rules: proxy_rules
            .iter()
            .map(|rule| stored_to_net_rule(rule, protector))
            .collect(),
    }
}

fn overwrite_mode_for(settings_mode: u8) -> OverwriteMode {
    match settings_mode {
        0 => OverwriteMode::Never,
        2 => OverwriteMode::IfRemoteNewer,
        3 => OverwriteMode::Ask,
        _ => OverwriteMode::Always,
    }
}

fn download_configuration(settings: &Settings) -> DownloadConfig {
    DownloadConfig {
        max_concurrent: settings.maximum_downloads as usize,
        max_concurrent_per_host: settings.maximum_downloads_per_host as usize,
        max_retries: settings.retry_max,
        retry_delay: Duration::from_millis(u64::from(settings.retry_delay)),
        bandwidth_limit_kib_per_second: u64::from(settings.bandwidth_limit_kib_per_second),
        check_file_size_error: settings.check_file_size_error,
        check_downloaded_file_size: settings.check_downloaded_file_size,
        validate_remote_checksums: settings.remote_checksum_validation_enabled,
        record_sha256: settings.verify_sha256,
        segmented_downloads_enabled: settings.segmented_downloads_enabled,
        maximum_segments_per_file: settings.maximum_segments_per_file as usize,
        archive_post_processing_enabled: settings.archive_post_processing_enabled,
        par2_repair_enabled: settings.par2_repair_enabled,
        archive_tool: (!settings.archive_tool_path.trim().is_empty())
            .then(|| settings.archive_tool_path.clone()),
        archive_password: (!settings.archive_password.is_empty())
            .then(|| settings.archive_password.clone()),
        par2_tool: (!settings.par2_tool_path.trim().is_empty())
            .then(|| settings.par2_tool_path.clone()),
        ..DownloadConfig::default()
    }
}

fn global_limits_from_settings(settings: &Settings) -> GlobalLimits {
    GlobalLimits::new(
        settings.maximum_downloads as usize,
        settings.maximum_downloads_per_host as usize,
        u64::from(settings.bandwidth_limit_kib_per_second),
    )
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

/// C# displays the `CloudServiceType` member name (or the number for an
/// unknown value), so the history grid must use the same catalog.
fn history_provider_name(service: i32) -> String {
    match service {
        0 => "Yadisk".to_owned(),
        1 => "Mega".to_owned(),
        2 => "h5ai".to_owned(),
        3 => "Allsync".to_owned(),
        4 => "QCloud".to_owned(),
        5 => "TheTrove".to_owned(),
        6 => "Other".to_owned(),
        7 => "Dropbox".to_owned(),
        8 => "GoogleDrive".to_owned(),
        9 => "TeraBox".to_owned(),
        other => other.to_string(),
    }
}

fn route_key_for_cloud_service(service: i32) -> Option<&'static str> {
    // Fallback for retries whose source URL no longer identifies a provider.
    match service {
        1 => Some("Mega"),
        _ => None,
    }
}

fn debrid_route_key(provider: CloudAccountProvider) -> Option<&'static str> {
    match provider {
        CloudAccountProvider::ALL_DEBRID => Some("AllDebrid"),
        CloudAccountProvider::REAL_DEBRID => Some("RealDebrid"),
        CloudAccountProvider::DEBRID_LINK => Some("DebridLink"),
        CloudAccountProvider::PREMIUMIZE => Some("Premiumize"),
        CloudAccountProvider::TOR_BOX => Some("TorBox"),
        _ => None,
    }
}

/// Applies a provider-specific proxy rule (if any) to a network
/// configuration, like the C# client factory's route key.
fn apply_provider_route(
    network: NetworkConfiguration,
    route_key: Option<&str>,
) -> NetworkConfiguration {
    let Some(route_key) = route_key else {
        return network;
    };
    cfb_net::ProviderProxyRuleStore::apply(&network, route_key, &network.provider_proxy_rules)
}

fn dated_folder_name(now: chrono::DateTime<chrono::FixedOffset>) -> String {
    now.format("%Y-%m-%d").to_string()
}

fn saturating_i32(value: u32) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

fn backup_settings(settings: &Settings) -> SettingsBackupSnapshot {
    SettingsBackupSnapshot {
        maximum_downloads: saturating_i32(settings.maximum_downloads),
        maximum_segments_per_file: saturating_i32(settings.maximum_segments_per_file),
        segmented_downloads_enabled: settings.segmented_downloads_enabled,
        maximum_downloads_per_host: saturating_i32(settings.maximum_downloads_per_host),
        overwrite_mode: i32::from(settings.overwrite_mode),
        folder_new_files: settings.folder_new_files,
        bandwidth_limit_kib_per_second: settings.bandwidth_limit_kib_per_second.min(i32::MAX as u32)
            as i32,
        retry_max: settings.retry_max.min(i32::MAX as u32) as i32,
        retry_delay: settings.retry_delay.min(i32::MAX as u32) as i32,
        check_downloaded_file_size: settings.check_downloaded_file_size,
        remote_checksum_validation_enabled: settings.remote_checksum_validation_enabled,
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
        proxy_password: settings.proxy_password.clone(),
        archive_password: settings.archive_password.clone(),
        proxy_bypass_local: settings.proxy_bypass_local,
        connect_timeout_seconds: saturating_i32(settings.connect_timeout_seconds),
        flare_solverr_enabled: settings.flare_solverr_enabled,
        flare_solverr_url: settings.flare_solverr_url.clone(),
        flare_solverr_timeout_seconds: saturating_i32(settings.flare_solverr_timeout_seconds),
        use_progress_bar: settings.use_progress_bar,
        fog_link_address: settings.fog_link_address.clone(),
        // C# captures `value.themeMode` / `value.lastSyncFolderPath`; both
        // were previously left at the snapshot default and lost on import.
        theme_mode: match settings.theme_mode {
            ThemeMode::Light => 1,
            ThemeMode::Dark => 2,
            ThemeMode::System => 0,
        },
        last_sync_folder_path: settings.last_sync_folder_path.clone(),
        preferred_debrid_account_id: route_ids::account_id_from_route_id(
            &settings.preferred_debrid_route_id,
        )
        .map_or_else(String::new, str::to_owned),
        ..SettingsBackupSnapshot::default()
    }
}

fn ui_settings(settings: &SettingsBackupSnapshot) -> Settings {
    Settings {
        theme_mode: ThemeMode::System,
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
        remote_checksum_validation_enabled: settings.remote_checksum_validation_enabled,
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
        proxy_password: settings.proxy_password.clone(),
        archive_password: settings.archive_password.clone(),
        protected_proxy_password: String::new(),
        protected_archive_password: String::new(),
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
        fog_link_address: settings.fog_link_address.clone(),
        last_sync_folder_path: settings.last_sync_folder_path.clone(),
        file_split_percent: crate::model::default_split_percent(),
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::System,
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
            remote_checksum_validation_enabled: false,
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
            proxy_password: String::new(),
            archive_password: String::new(),
            protected_proxy_password: String::new(),
            protected_archive_password: String::new(),
            proxy_bypass_local: true,
            connect_timeout_seconds: 20,
            flare_solverr_enabled: false,
            flare_solverr_url: cfb_net::DEFAULT_FLARE_SOLVERR_URL.into(),
            flare_solverr_timeout_seconds: 60,
            preferred_debrid_route_id: "auto".into(),
            use_progress_bar: true,
            fog_link_address: String::new(),
            last_sync_folder_path: String::new(),
            file_split_percent: crate::model::default_split_percent(),
        }
    }
}

#[cfg(test)]
mod app_regression_tests {
    use super::*;

    fn scratch_directory() -> PathBuf {
        let suffix = uuid::Uuid::new_v4();
        std::env::temp_dir().join(format!("cfb-app-regression-{suffix}"))
    }

    #[tokio::test]
    async fn retry_in_ask_mode_waits_for_an_overwrite_decision()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = scratch_directory();
        let state = Arc::new(AppState::for_test(&directory)?);
        let destination = directory.join("existing.bin");
        fs::write(&destination, "existing")?;
        state.backend.lock().await.settings.overwrite_mode = 3;
        let mut entry = DownloadHistoryEntry::new("existing.bin", destination.to_string_lossy());
        entry.source_url = "http://127.0.0.1:1/unused".into();
        entry.status = DownloadStatus::Failed;
        state.history.upsert(&entry).await?;
        let (sink, mut events) = EventSink::new(egui::Context::default());
        state.retry_history(&[entry.id.clone()], sink).await?;
        let mut asked = false;
        let outcome = tokio::time::timeout(Duration::from_secs(3), async {
            while let Some(event) = events.recv().await {
                if let AppEvent::OverwriteRequested(request) = event {
                    asked = true;
                    assert_eq!(request.destination, destination.to_string_lossy());
                    request.decision.try_send(false)?;
                    continue;
                }
                if let AppEvent::DownloadProgress(progress) = event
                    && matches!(progress.status.as_str(), "Skipped" | "Failed" | "Completed")
                {
                    return Ok::<_, Box<dyn std::error::Error>>(progress.status);
                }
            }
            Ok(String::new())
        })
        .await??;
        assert!(asked);
        assert_eq!(outcome, "Skipped");
        assert_eq!(fs::read_to_string(destination)?, "existing");
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[tokio::test]
    async fn yandex_import_keeps_prepared_source_and_rejects_stale_confirmation()
    -> Result<(), AppError> {
        let directory = scratch_directory();
        let state = AppState::for_test(&directory)?;
        let folder = |name: &str, key: &str| CloudFolder {
            name: name.to_owned(),
            original_string: Some(format!("https://yadi.sk/d/{key}")),
            public_key: Some(key.to_owned()),
            files: vec![CloudFile {
                path: "/same.bin".into(),
                ..CloudFile::new(
                    "same.bin",
                    cfb_model::min_datetime(),
                    cfb_model::min_datetime(),
                    1,
                )
            }],
            ..CloudFolder::default()
        };
        state
            .set_remote_folder_for_test(folder("First", "first"))
            .await;
        let paths = ["/same.bin".to_owned()];
        let preview = state.cloud_import_preview(&paths).await?;
        let prepared = state
            .cloud_import_context(&paths, Some(preview.source_revision))
            .await?;
        state
            .set_remote_folder_for_test(folder("Second", "second"))
            .await;

        assert_eq!(
            prepared.yandex_source,
            Some(YandexImportSource {
                public_key: "first".into(),
                root_name: "First".into(),
                single_file: false
            })
        );
        assert!(
            state
                .import_confirmed_to_cloud(&paths, Some(preview.source_revision))
                .await
                .is_err_and(|error| error.to_string().contains("share changed"))
        );
        fs::remove_dir_all(directory).map_err(backend_error)?;
        Ok(())
    }

    #[tokio::test]
    async fn allsync_share_metadata_does_not_select_yandex_import() -> Result<(), AppError> {
        let directory = scratch_directory();
        let state = AppState::for_test(&directory)?;
        let file = CloudFile {
            path: "/example.bin".into(),
            ..CloudFile::new(
                "example.bin",
                cfb_model::min_datetime(),
                cfb_model::min_datetime(),
                1,
            )
        };
        state.backend.lock().await.remote_folder = Some(CloudFolder {
            original_string: Some("https://share.allsync.com/s/example".into()),
            public_key: Some("share-id".into()),
            files: vec![file],
            ..CloudFolder::default()
        });
        let preview = state.cloud_import_preview(&["/example.bin".into()]).await?;
        fs::remove_dir_all(directory).map_err(backend_error)?;
        assert_eq!(preview.provider, CloudImportProvider::None.label());
        Ok(())
    }

    #[tokio::test]
    async fn cloud_import_preview_handles_large_combined_sizes() -> Result<(), AppError> {
        let directory = scratch_directory();
        let state = AppState::for_test(&directory)?;
        let paths = [
            "/a.bin".to_owned(),
            "/b.bin".to_owned(),
            "/c.bin".to_owned(),
        ];
        let files = paths
            .iter()
            .map(|path| CloudFile {
                path: path.clone(),
                ..CloudFile::new(
                    &path[1..],
                    cfb_model::min_datetime(),
                    cfb_model::min_datetime(),
                    i64::MAX,
                )
            })
            .collect();
        state.backend.lock().await.remote_folder = Some(CloudFolder {
            original_string: Some("https://yadi.sk/d/example".into()),
            files,
            ..CloudFolder::default()
        });
        let preview = state.cloud_import_preview(&paths).await?;
        fs::remove_dir_all(directory).map_err(backend_error)?;
        assert_eq!(preview.provider, CloudImportProvider::YandexDisk.label());
        assert_eq!(preview.total_bytes, u64::MAX);
        Ok(())
    }

    #[test]
    fn json_write_commits_temp_file_without_rotating_destination() -> Result<(), AppError> {
        let directory = scratch_directory();
        fs::create_dir_all(&directory).map_err(backend_error)?;
        let path = directory.join("settings.json");
        write_json(&path, &Settings::default())?;
        let updated = Settings {
            theme_mode: ThemeMode::Dark,
            ..Settings::default()
        };
        write_json(&path, &updated)?;
        let loaded: Settings = read_json_or_default(&path)?;
        assert_eq!(loaded.theme_mode, ThemeMode::Dark);
        assert!(!directory.join("settings.json.bak").exists());
        assert!(!directory.join("settings.json.tmp").exists());
        fs::remove_dir_all(directory).map_err(backend_error)?;
        Ok(())
    }

    #[test]
    fn invalid_settings_are_preserved_and_replaced_with_defaults() -> Result<(), AppError> {
        let directory = scratch_directory();
        fs::create_dir_all(&directory).map_err(backend_error)?;
        let path = directory.join("settings.json");
        fs::write(&path, "{ broken").map_err(backend_error)?;
        let loaded: Settings = read_json_or_default(&path)?;
        assert_eq!(loaded.theme_mode, ThemeMode::System);
        assert!(!path.exists());
        assert!(directory.join("settings.json.corrupt").exists());
        fs::remove_dir_all(directory).map_err(backend_error)?;
        Ok(())
    }

    #[test]
    fn mega_download_request_marks_download_and_node_id() {
        assert_eq!(
            mega_download_request("node-123"),
            serde_json::json!({
                "a": "g", "g": 1, "n": "node-123"
            })
        );
    }

    #[test]
    fn retry_status_allows_only_resumable_history_entries() {
        assert!(retry_status_allowed(DownloadStatus::Paused));
        assert!(retry_status_allowed(DownloadStatus::Failed));
        assert!(retry_status_allowed(DownloadStatus::Queued));
        assert!(!retry_status_allowed(DownloadStatus::Downloading));
        assert!(!retry_status_allowed(DownloadStatus::Completed));
    }

    #[test]
    fn new_files_are_placed_under_dated_subfolder() -> Result<(), AppError> {
        // C# `DownloadFolderPath` is `<sync root>/0_New Files/<date>` and the
        // file's relative cloud path is appended below it (via
        // `GetSafeDownloadPath`, which absolutizes the root), so a nested
        // file lands under the sync root, not inside its mirrored subfolder.
        let root = std::path::absolute(Path::new("Downloads")).map_err(backend_error)?;
        let dated_root = root.join("0_New Files").join("2026-12-12");
        assert_eq!(
            new_files_destination(&root, "/videos/2026/clip.mp4", "clip.mp4", "2026-12-12")?,
            dated_root.join("videos").join("2026").join("clip.mp4")
        );
        assert_eq!(
            new_files_destination(&root, "/example.zip", "example.zip", "2026-12-12")?,
            dated_root.join("example.zip")
        );
        Ok(())
    }

    #[test]
    fn new_files_destination_sanitizes_nested_folders_and_file_names() -> Result<(), AppError> {
        // Ordinary Windows-illegal names — a reserved device name and
        // invalid filename characters, in nested folders as well as in the
        // file name itself — must be sanitized by the same
        // `GetSafeDownloadPath` handling used for regular destinations,
        // not joined onto the dated folder verbatim.
        let root = std::path::absolute(Path::new("Downloads")).map_err(backend_error)?;
        let dated_root = root.join("0_New Files").join("2026-12-12");
        assert_eq!(
            new_files_destination(&root, "/videos/2026/CON.txt", "CON.txt", "2026-12-12")?,
            dated_root.join("videos").join("2026").join("_CON.txt")
        );
        assert_eq!(
            new_files_destination(
                &root,
                "/my:videos/2026/clip*.mp4",
                "clip*.mp4",
                "2026-12-12"
            )?,
            dated_root.join("my_videos").join("2026").join("clip_.mp4")
        );
        // The rename override replaces the final cloud segment (and is
        // sanitized as part of the same established handling).
        assert_eq!(
            new_files_destination(&root, "/videos/2026/clip.mp4", "renamed?.mp4", "2026-12-12")?,
            dated_root.join("videos").join("2026").join("renamed_.mp4")
        );
        Ok(())
    }

    #[test]
    fn history_retry_refuses_native_mega_but_retains_http_retries() {
        // The stale-Resume path delegates to `retry_history`, which builds
        // its jobs through `history_retry_job`: a native MEGA entry (whose
        // persisted URL is the encrypted CDN payload) must be refused,
        // while plain HTTP entries keep retrying.
        let mut mega = DownloadHistoryEntry::new(
            "mega.bin",
            std::env::temp_dir()
                .join("mega.bin")
                .to_string_lossy()
                .into_owned(),
        );
        mega.cloud_service = 1;
        mega.effective_route_id = "mega-native".into();
        mega.effective_route_name = "MEGA native".into();
        mega.source_url = "https://cdn.example/mega.bin".into();
        let refused = history_retry_job(&mega);
        assert!(
            matches!(&refused, Err(AppError::Validation(message)) if message.contains("encrypted node metadata"))
        );

        let mut plain = DownloadHistoryEntry::new(
            "plain.bin",
            std::env::temp_dir()
                .join("plain.bin")
                .to_string_lossy()
                .into_owned(),
        );
        plain.cloud_service = 6;
        plain.source_url = "https://files.example/plain.bin".into();
        let retried = history_retry_job(&plain);
        assert!(
            matches!(&retried, Ok(job) if job.source_url() == "https://files.example/plain.bin")
        );
    }

    #[test]
    fn retry_is_blocked_only_by_a_live_or_active_transfer() {
        // A paused row whose manager already finished (control removed) is
        // stale: history retry must be allowed to restart it from `.part`.
        assert!(!retry_is_blocked(false, Some(DownloadJobStatus::Paused)));
        assert!(retry_is_blocked(true, Some(DownloadJobStatus::Paused)));
        assert!(retry_is_blocked(
            false,
            Some(DownloadJobStatus::Downloading)
        ));
        assert!(retry_is_blocked(false, Some(DownloadJobStatus::Queued)));
        assert!(!retry_is_blocked(false, None));
        assert!(!retry_is_blocked(false, Some(DownloadJobStatus::Completed)));
    }

    #[tokio::test]
    async fn concurrent_share_saves_cannot_commit_the_same_name() -> Result<(), AppError> {
        use std::{future::Future, task::Poll};

        let directory = scratch_directory();
        let state = AppState::for_test(&directory)?;
        let first = Share {
            id: "first".into(),
            name: "Projects".into(),
            provider: String::new(),
            key: "https://example.com/first".into(),
            created_utc: String::new(),
        };
        let second = Share {
            id: "second".into(),
            key: "https://example.com/second".into(),
            ..first.clone()
        };
        let active_load = state.share_load_cancellation.lock().await;
        let mut save_first = Box::pin(state.save_share(first));
        let mut save_second = Box::pin(state.save_share(second));
        assert!(
            std::future::poll_fn(|cx| Poll::Ready(save_first.as_mut().poll(cx).is_pending())).await
        );
        assert!(
            std::future::poll_fn(|cx| Poll::Ready(save_second.as_mut().poll(cx).is_pending()))
                .await
        );
        drop(active_load);

        save_first.await?;
        assert!(matches!(save_second.await, Err(AppError::Validation(_))));
        assert_eq!(
            state
                .shares()
                .await
                .iter()
                .filter(|share| share.name == "Projects")
                .count(),
            1
        );
        fs::remove_dir_all(directory).map_err(backend_error)?;
        Ok(())
    }

    #[tokio::test]
    async fn failed_share_selection_save_keeps_the_previous_share_loaded()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = scratch_directory();
        let state = AppState::for_test(&directory)?;
        let first = Share {
            id: "first".into(),
            name: "First".into(),
            provider: "".into(),
            key: "https://example.com/first".into(),
            created_utc: String::new(),
        };
        let second = Share {
            id: "second".into(),
            name: "Second".into(),
            key: "https://example.com/second".into(),
            ..first.clone()
        };
        state.save_share(second.clone()).await?;
        state.save_share(first.clone()).await?;
        state
            .set_remote_folder_for_test(CloudFolder::new(
                "First",
                cfb_model::min_datetime(),
                cfb_model::min_datetime(),
                0,
            ))
            .await;
        fs::remove_file(directory.join("shares.json"))?;
        fs::create_dir(directory.join("shares.json"))?;
        let cancellation = state.begin_share_load().await;
        let new_folder = CloudFolder::new(
            "Second",
            cfb_model::min_datetime(),
            cfb_model::min_datetime(),
            0,
        );

        assert!(
            state
                .commit_loaded_share(second, new_folder, Vec::new(), None, &cancellation)
                .await
                .is_err()
        );
        let snapshot = state.snapshot().await?;
        assert_eq!(snapshot.active_share_id, first.id);
        assert_eq!(snapshot.cloud_tree[0].name, "First");
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[tokio::test]
    async fn unrelated_settings_save_preserves_the_live_download_limits()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = scratch_directory();
        let state = AppState::for_test(&directory)?;
        let previous = state.global_limits();
        let mut settings = state.get_settings().await;
        settings.use_progress_bar = !settings.use_progress_bar;

        state.save_settings(settings).await?;

        assert!(Arc::ptr_eq(&previous, &state.global_limits()));
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[tokio::test]
    async fn prepared_transfer_is_rejected_after_the_local_folder_changes()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::{future::Future, task::Poll};

        let directory = scratch_directory();
        let state = Arc::new(AppState::for_test(&directory)?);
        let first = directory.join("first");
        let second = directory.join("second");
        fs::create_dir(&first)?;
        fs::create_dir(&second)?;
        state
            .select_local_folder(first.to_string_lossy().as_ref())
            .await?;
        let mut folder = CloudFolder::default();
        let mut file = CloudFile::new(
            "report.bin",
            cfb_model::min_datetime(),
            cfb_model::min_datetime(),
            5,
        );
        file.path = "/report.bin".into();
        file.public_url = Some("http://127.0.0.1:9/report.bin".into());
        folder.files.push(file);
        state.set_remote_folder_for_test(folder).await;
        let selected = vec!["/report.bin".to_owned()];
        state.compare_folders(&selected, true).await?;
        let enqueue = state.transfer_enqueue.lock().await;
        let (sink, _receiver) = EventSink::new(egui::Context::default());
        let mut start = Box::pin(state.start_transfers(selected, sink));
        assert!(std::future::poll_fn(|cx| Poll::Ready(start.as_mut().poll(cx).is_pending())).await);

        state
            .select_local_folder(second.to_string_lossy().as_ref())
            .await?;
        drop(enqueue);

        assert!(matches!(start.await, Err(AppError::Validation(_))));
        assert!(state.queue().await.is_empty());
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[tokio::test]
    async fn cancelled_transfer_still_blocks_retry_until_its_worker_finishes()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = scratch_directory();
        let state = Arc::new(AppState::for_test(&directory)?);
        let destination = directory.join("report.bin");
        let mut entry = DownloadHistoryEntry::new("report.bin", destination.to_string_lossy());
        entry.source_url = "http://127.0.0.1:9/report.bin".to_owned();
        entry.status = DownloadStatus::Paused;
        state.history.upsert(&entry).await?;
        let job = history_retry_job(&entry)?;
        let control = DownloadManager::new(DownloadConfig::default(), None).control();
        {
            let mut backend = state.backend.lock().await;
            backend.register_transfer(&job, &control);
        }
        let (sink, _receiver) = EventSink::new(egui::Context::default());
        assert!(
            state
                .control_transfer(&entry.id, TransferAction::Cancel, sink.clone())
                .await?
                .is_empty()
        );
        assert!(control.is_cancelled());
        assert!(matches!(
            state.retry_history(&[entry.id], sink).await,
            Err(AppError::Validation(_))
        ));
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[tokio::test]
    async fn retry_cannot_use_the_same_destination_as_an_active_download()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = scratch_directory();
        let state = Arc::new(AppState::for_test(&directory)?);
        let destination = directory.join("report.bin");
        let mut retry = DownloadHistoryEntry::new("report.bin", destination.to_string_lossy());
        retry.source_url = "http://127.0.0.1:9/report.bin".to_owned();
        retry.status = DownloadStatus::Paused;
        state.history.upsert(&retry).await?;
        let job = DownloadJob::http(
            "current",
            "report.bin",
            &retry.source_url,
            &destination,
            None,
        );
        let control = DownloadManager::new(DownloadConfig::default(), None).control();
        {
            let mut backend = state.backend.lock().await;
            backend.register_transfer(&job, &control);
        }
        let (sink, _receiver) = EventSink::new(egui::Context::default());

        assert!(state.retry_history(&[retry.id], sink).await.is_err());
        let queue = state.queue().await;
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].id, "current");
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[tokio::test]
    async fn retry_batch_with_missing_entry_does_not_queue_an_earlier_valid_entry()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = scratch_directory();
        let state = Arc::new(AppState::for_test(&directory)?);
        let destination = directory.join("report.bin");
        let mut entry = DownloadHistoryEntry::new("report.bin", destination.to_string_lossy());
        entry.source_url = "http://127.0.0.1:9/report.bin".to_owned();
        entry.status = DownloadStatus::Paused;
        state.history.upsert(&entry).await?;
        let (sink, _receiver) = EventSink::new(egui::Context::default());

        let error = state
            .retry_history(&[entry.id, "missing".into()], sink)
            .await;

        assert!(matches!(error, Err(AppError::NotFound(_))));
        assert!(state.queue().await.is_empty());
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn provider_load_context_uses_local_flaresolverr_for_blank_saved_urls() {
        let network = NetworkConfiguration::default();
        let mut settings = Settings::default();
        assert_eq!(settings.flare_solverr_url, "http://127.0.0.1:8191");
        let disabled = provider_load_context(&settings, network.clone());
        assert!(format!("{disabled:?}").contains("has_flare_solverr: false"));

        settings.flare_solverr_enabled = true;
        settings.flare_solverr_url = "  ".into();
        assert_eq!(settings.flare_solverr_endpoint(), "http://127.0.0.1:8191");
        settings.flare_solverr_timeout_seconds = 0;
        let enabled = provider_load_context(&settings, network);
        assert!(format!("{enabled:?}").contains("has_flare_solverr: true"));

        settings.flare_solverr_url = " http://trawl.example:9000/v1 ".into();
        assert_eq!(
            settings.flare_solverr_endpoint(),
            "http://trawl.example:9000/v1"
        );
    }

    #[test]
    fn download_configuration_keeps_checksum_and_size_settings_independent() {
        let settings = Settings {
            check_downloaded_file_size: false,
            remote_checksum_validation_enabled: true,
            ..Settings::default()
        };

        let configuration = download_configuration(&settings);

        assert!(!configuration.check_downloaded_file_size);
        assert!(configuration.validate_remote_checksums);
    }

    #[test]
    fn remote_checksum_setting_survives_backup_mapping() {
        let settings = Settings {
            remote_checksum_validation_enabled: true,
            ..Settings::default()
        };

        let backup = backup_settings(&settings);
        let restored = ui_settings(&backup);

        assert!(backup.remote_checksum_validation_enabled);
        assert!(restored.remote_checksum_validation_enabled);
    }

    #[test]
    fn legacy_public_folders_dictionary_imports_as_shares() {
        let shares = parse_saved_shares(r#"{"Family":"https://mega.nz/folder/a#b"}"#)
            .unwrap_or_else(|error| panic!("legacy shares should parse: {error}"));
        assert_eq!(shares.shares.len(), 1);
        assert_eq!(shares.shares[0].name, "Family");
        assert_eq!(shares.shares[0].key, "https://mega.nz/folder/a#b");
        assert_eq!(shares.active_share_id, shares.shares[0].id);
    }

    #[test]
    fn legacy_public_folders_can_have_a_share_named_shares() -> Result<(), serde_json::Error> {
        let shares = parse_saved_shares(r#"{"shares":"https://example.com/folder/"}"#)?;
        assert_eq!(shares.shares.len(), 1);
        assert_eq!(shares.shares[0].name, "shares");
        assert_eq!(shares.shares[0].key, "https://example.com/folder/");
        Ok(())
    }

    #[test]
    fn provider_route_keys_follow_the_share_url() {
        let registry = CloudProviderRegistry::create_default();
        assert_eq!(
            registry
                .route_key_for_url("https://mega.nz/folder/a#b")
                .as_deref(),
            Some("Mega")
        );
        assert_eq!(
            registry
                .route_key_for_url("https://yadi.sk/d/example")
                .as_deref(),
            Some("Yadisk")
        );
        assert_eq!(registry.route_key_for_url("not a url"), None);
    }

    #[test]
    fn dated_new_files_folder_uses_the_local_day() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-01-02T01:00:00+07:00")
            .unwrap_or_else(|error| panic!("fixture date: {error}"));
        assert_eq!(dated_folder_name(now), "2026-01-02");
        // The same instant is still 2026-01-01 in UTC.
        assert_eq!(
            now.with_timezone(&chrono::Utc)
                .format("%Y-%m-%d")
                .to_string(),
            "2026-01-01"
        );
    }

    #[test]
    fn debrid_route_keys_match_the_registry_names() {
        assert_eq!(
            debrid_route_key(CloudAccountProvider::REAL_DEBRID),
            Some("RealDebrid")
        );
        assert_eq!(
            debrid_route_key(CloudAccountProvider::TOR_BOX),
            Some("TorBox")
        );
        assert_eq!(debrid_route_key(CloudAccountProvider::MEGA), None);
    }

    #[test]
    fn route_rules_apply_only_when_a_key_matches() {
        let network = NetworkConfiguration::default();
        assert_eq!(
            apply_provider_route(network.clone(), None).proxy_mode,
            network.proxy_mode
        );
        let routed = apply_provider_route(network, Some("Mega"));
        assert_eq!(routed.proxy_mode, cfb_net::ProxyMode::System);
    }

    #[test]
    fn mega_transfers_use_the_mega_route_key() {
        assert_eq!(route_key_for_cloud_service(1), Some("Mega"));
        assert_eq!(route_key_for_cloud_service(6), None);
        assert_eq!(route_key_for_cloud_service(42), None);
    }

    #[test]
    fn mega_download_lookup_carries_the_share_id() {
        let query = mega_download_query(7, "share1");
        assert!(query.contains(&("n", "share1".to_owned())), "{query:?}");
        assert!(query.contains(&("id", "7".to_owned())), "{query:?}");
        assert_eq!(mega_download_request("node1")["n"], "node1");
    }

    #[test]
    fn oversized_settings_saturate_instead_of_turning_negative_in_a_backup() {
        let settings = Settings {
            maximum_downloads: u32::MAX,
            maximum_downloads_per_host: u32::MAX,
            maximum_segments_per_file: u32::MAX,
            connect_timeout_seconds: u32::MAX,
            flare_solverr_timeout_seconds: u32::MAX,
            ..Settings::default()
        };

        let backup = backup_settings(&settings);

        assert_eq!(backup.maximum_downloads, i32::MAX);
        assert_eq!(backup.maximum_downloads_per_host, i32::MAX);
        assert_eq!(backup.maximum_segments_per_file, i32::MAX);
        assert_eq!(backup.connect_timeout_seconds, i32::MAX);
        assert_eq!(backup.flare_solverr_timeout_seconds, i32::MAX);
    }

    #[tokio::test]
    async fn failed_download_worker_finalizes_its_queue_row_and_releases_control()
    -> Result<(), AppError> {
        let id = "failed-worker";
        let directory = scratch_directory();
        let state = AppState::for_test(&directory)?;
        let mut backend = state.backend.lock().await;
        let job = DownloadJob::http(
            id,
            "file.bin",
            "https://example.com/file.bin",
            directory.join("file.bin"),
            Some(10),
        );
        let manager = DownloadManager::new(DownloadConfig::default(), None);
        let control = manager.control();
        backend.register_transfer(&job, &control);

        finalize_transfer_run(
            &mut backend,
            id,
            &control,
            Err("worker failed before returning a report".into()),
        );

        assert_eq!(
            backend.queue.get(id).map(|job| job.status),
            Some(DownloadJobStatus::Failed)
        );
        assert!(
            backend
                .queue
                .get(id)
                .is_some_and(|job| job.error.contains("worker failed"))
        );
        assert!(!backend.active_transfers.contains_key(id));
        fs::remove_dir_all(directory).map_err(backend_error)?;
        Ok(())
    }

    #[test]
    fn transfer_queue_capacity_rejects_work_that_would_be_silently_dropped() {
        assert!(ensure_transfer_queue_capacity(MAX_TRANSFER_ROWS - 1, 1).is_ok());
        assert!(ensure_transfer_queue_capacity(MAX_TRANSFER_ROWS - 1, 2).is_err());
        assert!(ensure_transfer_queue_capacity(0, MAX_TRANSFER_ROWS).is_ok());
    }

    #[tokio::test]
    async fn switching_the_local_folder_invalidates_an_in_flight_comparison() -> Result<(), AppError>
    {
        let directory = scratch_directory();
        fs::create_dir_all(&directory).map_err(backend_error)?;
        let first = directory.join("first");
        let second = directory.join("second");
        fs::create_dir_all(&first).map_err(backend_error)?;
        fs::create_dir_all(&second).map_err(backend_error)?;
        let state = AppState::for_test(&directory)?;
        state
            .select_local_folder(first.to_string_lossy().as_ref())
            .await?;
        let request_id = state.begin_comparison();

        state
            .select_local_folder(second.to_string_lossy().as_ref())
            .await?;

        assert!(
            state
                .commit_comparison(request_id, Vec::new(), Vec::new(), &[], Vec::new())
                .await
                .is_err()
        );
        fs::remove_dir_all(directory).map_err(backend_error)?;
        Ok(())
    }

    #[tokio::test]
    async fn saving_a_share_invalidates_an_in_flight_comparison() -> Result<(), AppError> {
        let directory = scratch_directory();
        fs::create_dir_all(&directory).map_err(backend_error)?;
        let state = AppState::for_test(&directory)?;
        let request_id = state.begin_comparison();

        state
            .save_share(Share {
                id: "share-in-flight".into(),
                name: "In flight".into(),
                provider: "MEGA".into(),
                key: "https://mega.nz/folder/in-flight#key".into(),
                created_utc: "2026-01-01T00:00:00Z".into(),
            })
            .await?;

        assert!(
            state
                .commit_comparison(request_id, Vec::new(), Vec::new(), &[], Vec::new())
                .await
                .is_err()
        );
        fs::remove_dir_all(directory).map_err(backend_error)?;
        Ok(())
    }

    #[tokio::test]
    async fn deleting_a_share_invalidates_an_in_flight_comparison() -> Result<(), AppError> {
        let directory = scratch_directory();
        fs::create_dir_all(&directory).map_err(backend_error)?;
        let state = AppState::for_test(&directory)?;
        for id in ["first-share", "second-share"] {
            state
                .save_share(Share {
                    id: id.into(),
                    name: id.into(),
                    provider: "MEGA".into(),
                    key: format!("https://mega.nz/folder/{id}#key"),
                    created_utc: "2026-01-01T00:00:00Z".into(),
                })
                .await?;
        }
        let request_id = state.begin_comparison();

        state.delete_share("first-share").await?;

        assert!(
            state
                .commit_comparison(request_id, Vec::new(), Vec::new(), &[], Vec::new())
                .await
                .is_err()
        );
        fs::remove_dir_all(directory).map_err(backend_error)?;
        Ok(())
    }

    #[tokio::test]
    async fn importing_a_backup_invalidates_an_in_flight_comparison() -> Result<(), AppError> {
        let source_directory = scratch_directory();
        fs::create_dir_all(&source_directory).map_err(backend_error)?;
        let source = AppState::for_test(&source_directory)?;
        let backup = source.export_settings_backup("backup-password").await?;

        let target_directory = scratch_directory();
        fs::create_dir_all(&target_directory).map_err(backend_error)?;
        let target = AppState::for_test(&target_directory)?;
        let request_id = target.begin_comparison();

        target
            .import_settings_backup(&backup, "backup-password")
            .await?;

        assert!(
            target
                .commit_comparison(request_id, Vec::new(), Vec::new(), &[], Vec::new())
                .await
                .is_err()
        );
        fs::remove_dir_all(source_directory).map_err(backend_error)?;
        fs::remove_dir_all(target_directory).map_err(backend_error)?;
        Ok(())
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

    #[tokio::test]
    async fn bypass_proxy_for_local_targets_skips_the_custom_proxy() {
        use std::io::{Read as _, Write as _};

        let listener = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap_or_else(|error| panic!("test server should bind: {error}"));
        listener
            .set_nonblocking(true)
            .unwrap_or_else(|error| panic!("test listener should be nonblocking: {error}"));
        let address = listener
            .local_addr()
            .unwrap_or_else(|error| panic!("test listener should have an address: {error}"));
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let mut buffer = [0_u8; 1024];
                        let _ = stream.read(&mut buffer);
                        let _ = stream.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                        );
                        return;
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        if std::time::Instant::now() >= deadline {
                            return;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(_) => return,
                }
            }
        });

        let network = NetworkConfiguration {
            proxy_mode: ProxyMode::Custom,
            proxy_url: "http://127.0.0.1:1".into(),
            bypass_proxy_for_local: true,
            ..NetworkConfiguration::default()
        };
        let client = http_client_for_network(&network, None)
            .unwrap_or_else(|error| panic!("client should build: {error}"));

        let response = client
            .get(format!("http://{address}/"))
            .send()
            .await
            .unwrap_or_else(|error| panic!("local request should bypass the proxy: {error}"));

        assert!(response.status().is_success());
        server
            .join()
            .unwrap_or_else(|_| panic!("test server thread should finish"));
    }

    #[test]
    fn settings_defaults_are_accepted_by_the_backend_validator() {
        assert!(validate_settings(&Settings::default()).is_ok());
    }

    #[tokio::test]
    async fn saving_settings_rebuilds_shared_download_limits()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = std::env::temp_dir().join(format!(
            "cloud-folder-browser-global-limits-{}",
            uuid::Uuid::new_v4()
        ));
        let state = AppState::for_test(&directory)?;
        let previous = state.global_limits();
        let settings = Settings {
            maximum_downloads: 3,
            maximum_downloads_per_host: 1,
            bandwidth_limit_kib_per_second: 12,
            ..Settings::default()
        };

        state.save_settings(settings).await?;

        assert!(!Arc::ptr_eq(&previous, &state.global_limits()));
        std::fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn download_config_receives_the_mega_size_tolerance_and_archive_password() {
        let settings = Settings {
            check_file_size_error: 0.975,
            archive_password: "archive secret".into(),
            ..Settings::default()
        };
        let config = download_configuration(&settings);
        assert_eq!(config.check_file_size_error, 0.975);
        assert_eq!(config.archive_password.as_deref(), Some("archive secret"));
    }

    #[test]
    fn transfer_queue_prunes_old_finished_rows_and_keeps_active_rows() {
        let mut queue = HashMap::new();
        for index in 0..270 {
            let id = format!("finished-{index:03}");
            queue.insert(
                id.clone(),
                TransferJob {
                    id,
                    file_name: String::new(),
                    cloud_path: String::new(),
                    save_path: String::new(),
                    status: DownloadJobStatus::Completed,
                    bytes_downloaded: 0,
                    total_bytes: 0,
                    bytes_per_second: 0,
                    eta_seconds: 0,
                    route_id: String::new(),
                    route_name: String::new(),
                    segments: 1,
                    error: String::new(),
                },
            );
        }
        queue.insert(
            "active".into(),
            TransferJob {
                id: "active".into(),
                file_name: String::new(),
                cloud_path: String::new(),
                save_path: String::new(),
                status: DownloadJobStatus::Downloading,
                bytes_downloaded: 0,
                total_bytes: 0,
                bytes_per_second: 0,
                eta_seconds: 0,
                route_id: String::new(),
                route_name: String::new(),
                segments: 1,
                error: String::new(),
            },
        );
        prune_transfer_queue(&mut queue);
        assert_eq!(
            queue
                .values()
                .filter(|job| is_finished_transfer(job))
                .count(),
            MAX_TRANSFER_ROWS / 2
        );
        assert!(queue.contains_key("active"));
    }

    #[tokio::test]
    async fn stale_local_tree_scan_cannot_replace_the_new_folder_cache()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = std::env::temp_dir().join(format!(
            "cloud-folder-browser-local-cache-generation-{}",
            uuid::Uuid::new_v4()
        ));
        let first = directory.join("first");
        let second = directory.join("second");
        std::fs::create_dir_all(&first)?;
        std::fs::create_dir_all(&second)?;
        std::fs::write(first.join("old.txt"), b"old")?;
        std::fs::write(second.join("new.txt"), b"new")?;
        let state = AppState::for_test(&directory)?;
        state
            .select_local_folder(first.to_string_lossy().as_ref())
            .await?;
        let old_generation = state.backend.lock().await.local_tree_generation;

        state
            .select_local_folder(second.to_string_lossy().as_ref())
            .await?;
        let stale_tree = vec![local_folder_node(&LocalFolder::scan(&first))];

        assert!(!state.local_tree_generation_is_current(old_generation).await);
        assert!(
            !state
                .publish_local_tree_if_current(&first, old_generation, stale_tree)
                .await
        );
        let snapshot = state.snapshot().await?;
        assert_eq!(snapshot.local_folder_path, second.to_string_lossy());
        assert_eq!(snapshot.local_tree[0].children[0].name, "new.txt");
        std::fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[tokio::test]
    async fn successful_download_status_invalidates_local_tree_and_comparison()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = std::env::temp_dir().join(format!(
            "cloud-folder-browser-local-download-invalidation-{}",
            uuid::Uuid::new_v4()
        ));
        let local = directory.join("local");
        std::fs::create_dir_all(&local)?;
        let state = AppState::for_test(&directory)?;
        state
            .select_local_folder(local.to_string_lossy().as_ref())
            .await?;
        let row = ComparisonRow {
            id: "row".into(),
            file_name: "report.bin".into(),
            cloud_path: "/report.bin".into(),
            target_name: "report.bin".into(),
            action: UiSyncPlanAction::Download,
            difference: UiSyncDifference::Missing,
            reason: "missing".into(),
            size_bytes: 5,
            created_utc: String::new(),
            modified_utc: String::new(),
        };
        {
            let mut backend = state.backend.lock().await;
            backend.queue.insert(
                "completed".into(),
                TransferJob {
                    id: "completed".into(),
                    file_name: "report.bin".into(),
                    cloud_path: "/report.bin".into(),
                    save_path: local.join("report.bin").to_string_lossy().into_owned(),
                    status: DownloadJobStatus::Downloading,
                    bytes_downloaded: 0,
                    total_bytes: 5,
                    bytes_per_second: 0,
                    eta_seconds: 0,
                    route_id: String::new(),
                    route_name: String::new(),
                    segments: 1,
                    error: String::new(),
                },
            );
            backend.comparison.push(row.clone());
        }

        state
            .apply_download_event(
                &DownloadEvent::StatusChanged {
                    id: "completed".into(),
                    status: DownloadStatus::Completed,
                },
                None,
            )
            .await;

        let backend = state.backend.lock().await;
        assert!(backend.local_tree_cache.is_none());
        assert!(backend.comparison.is_empty());
        drop(backend);

        state.snapshot().await?;
        {
            let mut backend = state.backend.lock().await;
            backend.comparison.push(row);
            backend.queue.insert(
                "outside".into(),
                TransferJob {
                    id: "outside".into(),
                    file_name: "outside.bin".into(),
                    cloud_path: "/outside.bin".into(),
                    save_path: directory
                        .join("outside")
                        .join("outside.bin")
                        .to_string_lossy()
                        .into_owned(),
                    status: DownloadJobStatus::Downloading,
                    bytes_downloaded: 0,
                    total_bytes: 5,
                    bytes_per_second: 0,
                    eta_seconds: 0,
                    route_id: String::new(),
                    route_name: String::new(),
                    segments: 1,
                    error: String::new(),
                },
            );
        }
        state
            .apply_download_event(
                &DownloadEvent::StatusChanged {
                    id: "outside".into(),
                    status: DownloadStatus::Completed,
                },
                None,
            )
            .await;
        let backend = state.backend.lock().await;
        assert!(backend.local_tree_cache.is_some());
        assert_eq!(backend.comparison.len(), 1);
        drop(backend);
        std::fs::remove_dir_all(directory)?;
        Ok(())
    }
}
