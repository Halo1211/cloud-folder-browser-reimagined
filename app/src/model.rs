//! View models for the native shell.
//!
//! These types mirror the WinForms controls that the frontend replicates:
//! `TreeViewAdv` columns (`Name`/`Created`/`Modified`/`Size`), the sync plan
//! (`SyncPlanItem`), the transfer queue (`SyncFilesForm`), the download history
//! grid (`DownloadManagerForm`), the account grid (`AccountManagerForm`) and the
//! settings surface (`SyncSettingsForm`).
//!
//! All field names are emitted in `camelCase` so the TypeScript `Api` interface
//! can consume them unchanged.

use serde::{Deserialize, Serialize};

/// Pause, resume, or cancel one queued transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferAction {
    Pause,
    Resume,
    Cancel,
}

/// Which palette the shell requests. Mirrors `AppThemeMode`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

/// A saved public-folder key shown in `publicFolders_comboBox`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Share {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub key: String,
    pub created_utc: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeKind {
    Folder,
    File,
}

/// Three-state checkbox state of `NodeCheckBox`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckState {
    Checked,
    Unchecked,
    Indeterminate,
}

/// One `TreeViewAdv` row: `NodeControl1..4` plus check state and icon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileNode {
    pub id: String,
    pub name: String,
    pub kind: NodeKind,
    pub created_utc: String,
    pub modified_utc: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_state: Option<CheckState>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<FileNode>,
}

impl FileNode {
    /// Total size of this node, summing folder children like `CloudFolder.Size`.
    pub fn aggregate_size(&self) -> u64 {
        if self.kind == NodeKind::File {
            return self.size_bytes;
        }
        self.children
            .iter()
            .map(FileNode::aggregate_size)
            .fold(0, u64::saturating_add)
    }

    /// Depth-first walk over this node and all descendants.
    pub fn walk(&self) -> Vec<&FileNode> {
        let mut nodes = vec![self];
        for child in &self.children {
            nodes.extend(child.walk());
        }
        nodes
    }
}

/// Mirrors `SyncPlanAction`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncPlanAction {
    Download,
    Overwrite,
    Skip,
    Rename,
}

/// Mirrors `SyncDifference`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncDifference {
    Missing,
    UpToDate,
    SizeMismatch,
    ModifiedMismatch,
    ChecksumMismatch,
    Unverified,
    PathConflict,
}

/// One row of `SyncPreviewForm` / the comparison result list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComparisonRow {
    pub id: String,
    pub file_name: String,
    pub cloud_path: String,
    pub target_name: String,
    pub action: SyncPlanAction,
    pub difference: SyncDifference,
    pub reason: String,
    pub size_bytes: u64,
    pub created_utc: String,
    pub modified_utc: String,
}

#[derive(Clone, Debug, Default)]
pub struct ComparisonOutcome {
    pub rows: Vec<ComparisonRow>,
    pub unchanged_cloud_paths: Vec<String>,
}

/// Mirrors `DownloadJobStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DownloadJobStatus {
    Queued,
    Downloading,
    Paused,
    Completed,
    Skipped,
    Failed,
}

impl DownloadJobStatus {
    /// Statuses whose `.part` file is kept on disk and can be resumed.
    pub fn is_resumable(self) -> bool {
        matches!(
            self,
            DownloadJobStatus::Paused | DownloadJobStatus::Failed | DownloadJobStatus::Queued
        )
    }
}

/// One transfer queue row (`SyncFilesForm` progress area, extended with speed/ETA).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferJob {
    pub id: String,
    pub file_name: String,
    pub cloud_path: String,
    pub save_path: String,
    pub status: DownloadJobStatus,
    pub bytes_downloaded: u64,
    pub total_bytes: u64,
    pub bytes_per_second: u64,
    pub eta_seconds: u64,
    pub route_id: String,
    pub route_name: String,
    pub segments: u32,
    #[serde(default)]
    pub error: String,
}

impl TransferJob {
    /// Fraction completed in `0.0..=1.0`; unknown sizes report `0.0`.
    pub fn progress(&self) -> f64 {
        if self.total_bytes == 0 {
            return 0.0;
        }
        (self.bytes_downloaded as f64 / self.total_bytes as f64).clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone)]
pub struct StartedTransfers {
    pub queue: Vec<TransferJob>,
    pub submitted: usize,
}

/// One row of the download history grid (`DownloadManagerForm`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: String,
    pub status: DownloadJobStatus,
    pub provider: String,
    pub route_name: String,
    pub file_name: String,
    pub save_path: String,
    pub bytes_on_disk: u64,
    pub updated_utc: String,
    #[serde(default)]
    pub error: String,
}

/// Account provider identifiers, mirroring `CloudAccountProvider`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccountProvider {
    Mega,
    YandexDisk,
    WebDav,
    Dropbox,
    GoogleDrive,
    AllDebrid,
    RealDebrid,
    DebridLink,
    Premiumize,
    TorBox,
}

/// One row of the account manager grid (`AccountManagerForm`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub provider: AccountProvider,
    pub provider_name: String,
    pub display_name: String,
    #[serde(default)]
    pub user_name: String,
    #[serde(default)]
    pub server_url: String,
    pub is_active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RouteKind {
    Automatic,
    Direct,
    Native,
    Debrid,
}

/// Entry of the "Download route" combo boxes. Mirrors `DownloadRouteIds`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteOption {
    pub id: String,
    pub name: String,
    pub kind: RouteKind,
}

/// Persistent settings, mirroring the `Properties.Settings` keys used by
/// `SyncSettingsForm`. Overwrite modes: 0 = none, 1 = overwrite all,
/// 2 = overwrite older, 3 = ask.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default)]
    pub theme_mode: ThemeMode,
    pub maximum_downloads: u32,
    pub maximum_segments_per_file: u32,
    pub segmented_downloads_enabled: bool,
    pub maximum_downloads_per_host: u32,
    pub overwrite_mode: u8,
    pub folder_new_files: bool,
    pub bandwidth_limit_kib_per_second: u32,
    pub retry_max: u32,
    pub retry_delay: u32,
    pub check_downloaded_file_size: bool,
    pub remote_checksum_validation_enabled: bool,
    pub verify_sha256: bool,
    pub check_file_size_error: f64,
    pub archive_post_processing_enabled: bool,
    pub par2_repair_enabled: bool,
    pub archive_tool_path: String,
    pub par2_tool_path: String,
    pub prefer_ipv6: bool,
    /// 0 = system, 1 = Cloudflare, 2 = Google, 3 = Quad9, 4 = AdGuard, 5 = custom.
    pub dns_provider: u8,
    /// 0 = UDP, 1 = DNS-over-HTTPS, 2 = DNS-over-TLS.
    pub dns_transport: u8,
    pub custom_dns_server: String,
    pub dns_fallback_to_system: bool,
    /// 0 = direct, 1 = system proxy, 2 = custom proxy.
    pub proxy_mode: u8,
    pub proxy_url: String,
    pub proxy_username: String,
    pub proxy_password: String,
    pub archive_password: String,
    #[serde(default)]
    pub protected_proxy_password: String,
    #[serde(default)]
    pub protected_archive_password: String,
    pub proxy_bypass_local: bool,
    pub connect_timeout_seconds: u32,
    pub flare_solverr_enabled: bool,
    pub flare_solverr_url: String,
    pub flare_solverr_timeout_seconds: u32,
    pub preferred_debrid_route_id: String,
    pub use_progress_bar: bool,
    /// Saved FogLink server address (`fogLinkAddress`); empty = unset, so
    /// provider health checks add no FogLink target (C# default).
    #[serde(default)]
    pub fog_link_address: String,
    /// Last local sync folder (`lastSyncFolderPath` in C#), restored on
    /// startup; empty = never chosen. The settings dialog does not edit it,
    /// so an empty value on save keeps the stored one.
    #[serde(default)]
    pub last_sync_folder_path: String,
    /// Cloud pane share of the file workspace split, remembered across runs
    /// like the web view's localStorage entry.
    #[serde(default = "default_split_percent")]
    pub file_split_percent: f32,
}

pub fn default_split_percent() -> f32 {
    50.0
}

impl Settings {
    pub(crate) fn flare_solverr_endpoint(&self) -> &str {
        match self.flare_solverr_url.trim() {
            "" => cfb_net::DEFAULT_FLARE_SOLVERR_URL,
            endpoint => endpoint,
        }
    }

    /// Label shown by the "Resolver" combo box in `SyncSettingsForm`.
    pub fn dns_provider_label(&self) -> &'static str {
        match self.dns_provider {
            1 => "Cloudflare (1.1.1.1)",
            2 => "Google (8.8.8.8)",
            3 => "Quad9 (9.9.9.9)",
            4 => "AdGuard (94.140.14.14)",
            5 => "Custom",
            _ => "System (Windows)",
        }
    }

    /// Label shown by the "Protocol" combo box in `SyncSettingsForm`.
    pub fn dns_transport_label(&self) -> &'static str {
        match self.dns_transport {
            1 => "DNS-over-HTTPS",
            2 => "DNS-over-TLS",
            _ => "DNS (UDP)",
        }
    }
}

/// Result of the "Run test" button on the DNS and proxy tab.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkTestResult {
    pub ok: bool,
    pub message: String,
    pub resolved_addresses: Vec<String>,
    pub latency_ms: u32,
}

/// One saved per-provider proxy override (`ProviderProxyRulesForm` list).
/// The password itself never leaves the backend: `has_password` only says
/// whether one is stored (the editor keeps it when the field stays blank).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderProxyRuleView {
    pub route_key: String,
    pub route_name: String,
    /// Proxy mode: 0 = direct, 1 = system proxy, 2 = custom proxy.
    pub mode: u8,
    pub proxy_url: String,
    pub username: String,
    pub has_password: bool,
    pub bypass_local: bool,
}

/// Editor input for one proxy rule. `password: null` keeps the stored
/// password, `Some("")` clears it, `Some(value)` replaces it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderProxyRuleInput {
    pub route_key: String,
    pub mode: u8,
    pub proxy_url: String,
    pub username: String,
    #[serde(default)]
    pub password: Option<String>,
    pub bypass_local: bool,
}

/// One entry of the provider combo in the proxy-rule editor
/// (`ProviderRouteCatalog.Options`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRouteOption {
    pub key: String,
    pub name: String,
}

/// Account count inside an encrypted backup (shown before importing).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupPreview {
    pub account_count: usize,
}

/// Result of the FlareSolverr "Test connection" button. Connection failures
/// are reported in-band (like the C# status label), not as command errors.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlareSolverrTestResult {
    pub ok: bool,
    pub message: String,
    pub cookie_count: u32,
}

/// One row of `ProviderHealthForm`. `state` uses the C# cell texts:
/// Online / Degraded / Offline (for Unreachable).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderHealthResultView {
    pub provider: String,
    pub state: String,
    pub latency_label: String,
    pub latency_ms: u64,
    pub status_code: Option<u16>,
    pub route: String,
    pub detail: String,
}

/// Full network diagnostics run (`NetworkDiagnosticsForm` report text plus
/// the timing fields the settings status line is built from).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkDiagnosticsView {
    pub report: String,
    pub dns_latency_ms: u32,
    pub http_latency_ms: u32,
    pub status_code: u16,
    pub resolved_addresses: Vec<String>,
}

/// What "Import to cloud storage" would do, before the Yes/No confirmation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudImportPreview {
    /// "Mega", "YandexDisk" or "None" (no importable provider for the share).
    pub provider: String,
    pub provider_name: String,
    pub needs_account: bool,
    pub file_count: usize,
    pub total_bytes: u64,
    #[serde(default)]
    pub source_revision: u64,
}

/// Outcome of a confirmed cloud-storage import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudImportResult {
    pub provider: String,
    pub message: String,
    pub imported_count: usize,
}

/// Everything the shell needs to paint its first frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub product_name: String,
    pub app_version: String,
    pub repository_url: String,
    pub theme_mode: ThemeMode,
    pub local_folder_path: String,
    pub active_share_id: String,
    pub shares: Vec<Share>,
    pub cloud_tree: Vec<FileNode>,
    pub local_tree: Vec<FileNode>,
    pub comparison: Vec<ComparisonRow>,
    #[serde(default)]
    pub unchanged_cloud_paths: Vec<String>,
    pub queue: Vec<TransferJob>,
    pub history: Vec<HistoryEntry>,
    pub accounts: Vec<Account>,
    pub routes: Vec<RouteOption>,
    pub settings: Settings,
    pub network_test: NetworkTestResult,
}
