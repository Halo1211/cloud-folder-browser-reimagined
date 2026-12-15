// View models shared with src-tauri/src/model.rs (serde camelCase).
// Field names and enum spellings must stay identical to the Rust structs:
// ThemeMode/NodeKind/CheckState/SyncPlanAction/SyncDifference/
// DownloadJobStatus/AccountProvider serialise as their variant names
// (NodeKind/CheckState/RouteKind are lowercase), everything else camelCase.

export type ThemeMode = "System" | "Light" | "Dark";

export interface Share {
  id: string;
  name: string;
  provider: string;
  key: string;
  createdUtc: string;
}

export type NodeKind = "folder" | "file";
export type CheckState = "checked" | "unchecked" | "indeterminate";

export interface FileNode {
  id: string;
  name: string;
  kind: NodeKind;
  createdUtc: string;
  modifiedUtc: string;
  sizeBytes: number;
  checkState?: CheckState;
  children?: FileNode[];
}

export type SyncPlanAction = "Download" | "Overwrite" | "Skip" | "Rename";

export type SyncDifference =
  | "Missing"
  | "UpToDate"
  | "SizeMismatch"
  | "ModifiedMismatch"
  | "ChecksumMismatch"
  | "Unverified";

export interface ComparisonRow {
  id: string;
  fileName: string;
  cloudPath: string;
  targetName: string;
  action: SyncPlanAction;
  difference: SyncDifference;
  reason: string;
  sizeBytes: number;
  createdUtc: string;
  modifiedUtc: string;
}

export type DownloadJobStatus =
  | "Queued"
  | "Downloading"
  | "Paused"
  | "Completed"
  | "Skipped"
  | "Failed";

export interface TransferJob {
  id: string;
  fileName: string;
  cloudPath: string;
  savePath: string;
  status: DownloadJobStatus;
  bytesDownloaded: number;
  totalBytes: number;
  bytesPerSecond: number;
  etaSeconds: number;
  routeId: string;
  routeName: string;
  segments: number;
  error: string;
}

export interface HistoryEntry {
  id: string;
  status: DownloadJobStatus;
  provider: string;
  routeName: string;
  fileName: string;
  savePath: string;
  bytesOnDisk: number;
  updatedUtc: string;
  error: string;
}

export type AccountProvider =
  | "Mega"
  | "YandexDisk"
  | "WebDav"
  | "Dropbox"
  | "GoogleDrive"
  | "AllDebrid"
  | "RealDebrid"
  | "DebridLink"
  | "Premiumize"
  | "TorBox";

export interface Account {
  id: string;
  provider: AccountProvider;
  providerName: string;
  displayName: string;
  userName: string;
  serverUrl: string;
  isActive: boolean;
}

export type RouteKind = "automatic" | "direct" | "native" | "debrid";

export interface RouteOption {
  id: string;
  name: string;
  kind: RouteKind;
}

export interface Settings {
  themeMode: ThemeMode;
  maximumDownloads: number;
  maximumSegmentsPerFile: number;
  segmentedDownloadsEnabled: boolean;
  maximumDownloadsPerHost: number;
  /** 0 = None, 1 = Overwrite all, 2 = Overwrite older, 3 = Ask. */
  overwriteMode: number;
  folderNewFiles: boolean;
  bandwidthLimitKibPerSecond: number;
  retryMax: number;
  retryDelay: number;
  checkDownloadedFileSize: boolean;
  remoteChecksumValidationEnabled: boolean;
  verifySha256: boolean;
  checkFileSizeError: number;
  archivePostProcessingEnabled: boolean;
  par2RepairEnabled: boolean;
  archiveToolPath: string;
  par2ToolPath: string;
  preferIpv6: boolean;
  /** 0 System, 1 Cloudflare, 2 Google, 3 Quad9, 4 AdGuard, 5 Custom. */
  dnsProvider: number;
  /** 0 UDP, 1 DNS-over-HTTPS, 2 DNS-over-TLS. */
  dnsTransport: number;
  customDnsServer: string;
  dnsFallbackToSystem: boolean;
  /** 0 Direct, 1 System proxy, 2 Custom proxy. */
  proxyMode: number;
  proxyUrl: string;
  proxyUsername: string;
  proxyPassword: string;
  archivePassword: string;
  proxyBypassLocal: boolean;
  connectTimeoutSeconds: number;
  flareSolverrEnabled: boolean;
  flareSolverrUrl: string;
  flareSolverrTimeoutSeconds: number;
  preferredDebridRouteId: string;
  useProgressBar: boolean;
  /** Saved FogLink server address; "" = unset (App.config default). */
  fogLinkAddress: string;
}

/** One saved per-provider proxy override (`ProviderProxyRulesForm` list row). */
export interface ProviderProxyRuleView {
  routeKey: string;
  routeName: string;
  /** 0 = Direct, 1 = System, 2 = Custom. */
  mode: number;
  proxyUrl: string;
  username: string;
  hasPassword: boolean;
  bypassLocal: boolean;
}

/** Editor input; `password: null` keeps the stored password. */
export interface ProviderProxyRuleInput {
  routeKey: string;
  mode: number;
  proxyUrl: string;
  username: string;
  password: string | null;
  bypassLocal: boolean;
}

export interface ProviderRouteOption {
  key: string;
  name: string;
}

export interface BackupPreview {
  accountCount: number;
}

export interface FlareSolverrTestResult {
  ok: boolean;
  message: string;
  cookieCount: number;
}

export interface ProviderHealthResultView {
  provider: string;
  /** "Online" | "Degraded" | "Offline" (C# cell texts). */
  state: string;
  latencyLabel: string;
  latencyMs: number;
  statusCode: number | null;
  route: string;
  detail: string;
}

export interface NetworkDiagnosticsView {
  report: string;
  dnsLatencyMs: number;
  httpLatencyMs: number;
  statusCode: number;
  resolvedAddresses: string[];
}

export interface CloudImportPreview {
  /** "Mega" | "YandexDisk" | "None". */
  provider: string;
  providerName: string;
  needsAccount: boolean;
  fileCount: number;
  totalBytes: number;
}

export interface CloudImportResult {
  provider: string;
  message: string;
  importedCount: number;
}

export interface NetworkTestResult {
  ok: boolean;
  message: string;
  resolvedAddresses: string[];
  latencyMs: number;
}

export interface Snapshot {
  productName: string;
  appVersion: string;
  repositoryUrl: string;
  themeMode: ThemeMode;
  localFolderPath: string;
  activeShareId: string;
  shares: Share[];
  cloudTree: FileNode[];
  localTree: FileNode[];
  comparison: ComparisonRow[];
  queue: TransferJob[];
  history: HistoryEntry[];
  accounts: Account[];
  routes: RouteOption[];
  settings: Settings;
  networkTest: NetworkTestResult;
}

/** Pause/Resume/Cancel, mirroring `TransferAction` in mock.rs (lowercase serde). */
export type TransferAction = "pause" | "resume" | "cancel";
