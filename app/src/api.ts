// Data layer for the shell.
//
// The UI only ever talks to the `Api` interface. Two implementations exist:
//
//  * `TauriApi` — thin wrappers over the real `#[tauri::command]` adapters in
//    src-tauri/src/commands.rs (used inside the desktop app).
//  * `MockApi` — the same semantics implemented in TypeScript over the
//    bundled `mock-data.json`, so the shell can be previewed in a plain
//    browser (`npm run dev`). Validation messages and state rules mirror
//    the browser-only fixture. Keep its shapes aligned with the Api contract.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { openPath } from "@tauri-apps/plugin-opener";

import mockJson from "../mock-data.json";
import type {
  Account,
  AccountProvider,
  BackupPreview,
  CloudImportPreview,
  CloudImportResult,
  ComparisonRow,
  FlareSolverrTestResult,
  HistoryEntry,
  NetworkDiagnosticsView,
  NetworkTestResult,
  ProviderHealthResultView,
  ProviderProxyRuleInput,
  ProviderProxyRuleView,
  ProviderRouteOption,
  RouteOption,
  Settings,
  Share,
  Snapshot,
  ThemeMode,
  TransferAction,
  TransferJob,
} from "./types";

export interface Api {
  getSnapshot(): Promise<Snapshot>;
  getThemeMode(): Promise<ThemeMode>;
  setThemeMode(mode: ThemeMode): Promise<ThemeMode>;
  listShares(): Promise<Share[]>;
  saveShare(share: Share): Promise<Share[]>;
  deleteShare(id: string): Promise<Share[]>;
  selectShare(id: string): Promise<Snapshot>;
  onCredentialRequest(handler: (request: CredentialPrompt) => void): Promise<() => void>;
  onCredentialRequestCancelled(handler: (event: CredentialRequestCancelled) => void): Promise<() => void>;
  answerCredentialRequest(id: string, credentials: Credentials | null): Promise<boolean>;
  selectLocalFolder(path: string): Promise<Snapshot>;
  refreshLocalFolder(): Promise<Snapshot>;
  compareFolders(selectedPaths?: string[]): Promise<ComparisonRow[]>;
  saveComparison(rows: ComparisonRow[]): Promise<ComparisonRow[]>;
  startTransfers(): Promise<TransferJob[]>;
  listQueue(): Promise<TransferJob[]>;
  controlTransfer(id: string, action: TransferAction): Promise<TransferJob[]>;
  listHistory(): Promise<HistoryEntry[]>;
  clearCompletedHistory(): Promise<HistoryEntry[]>;
  retryHistory(ids: string[]): Promise<TransferJob[]>;
  listAccounts(): Promise<Account[]>;
  saveAccount(account: Account, secret?: string): Promise<Account[]>;
  activateAccount(id: string): Promise<Account[]>;
  removeAccount(id: string): Promise<Account[]>;
  listRoutes(): Promise<RouteOption[]>;
  getSettings(): Promise<Settings>;
  saveSettings(settings: Settings): Promise<Settings>;
  runNetworkTest(): Promise<NetworkTestResult>;
  onDownloadProgress(handler: (event: DownloadProgress) => void): () => void;
  exportSettingsBackup(password: string): Promise<number[]>;
  importSettingsBackup(data: number[], password: string): Promise<Snapshot>;
  previewSettingsBackup(data: number[], password: string): Promise<BackupPreview>;
  listProviderProxyRules(): Promise<ProviderProxyRuleView[]>;
  listProviderRouteOptions(): Promise<ProviderRouteOption[]>;
  saveProviderProxyRules(rules: ProviderProxyRuleInput[]): Promise<ProviderProxyRuleView[]>;
  checkProviderHealth(): Promise<ProviderHealthResultView[]>;
  testFlareSolverr(url: string, timeoutSeconds: number): Promise<FlareSolverrTestResult>;
  runNetworkDiagnostics(settings: Settings): Promise<NetworkDiagnosticsView>;
  clearDnsCache(): Promise<void>;
  cloudImportPreview(selectedPaths: string[]): Promise<CloudImportPreview>;
  importToCloudStorage(selectedPaths: string[]): Promise<CloudImportResult>;
  openFolder(path: string): Promise<void>;
  exportJDownloader(): Promise<string>;
  exportFogLink(serverAddress: string, sourceUrl: string): Promise<string>;
}

export interface CredentialPrompt {
  id: string;
  provider: string;
  share: string;
  kind: "password" | "login";
}

export interface CredentialRequestCancelled {
  id: string;
}

export interface Credentials {
  username: string;
  password: string;
  remember: boolean;
}

export interface DownloadProgress {
  jobId: string;
  status: TransferJob["status"];
  bytesTransferred: number;
  totalBytes: number | null;
  percent: number | null;
  bytesPerSecond: number;
  etaSeconds: number | null;
  error: string;
}

/** True when running inside the Tauri webview (commands are available). */
export function isTauri(): boolean {
  return (
    typeof window !== "undefined" &&
    (window.__TAURI__ !== undefined || "__TAURI_INTERNALS__" in window)
  );
}

export class TauriApi implements Api {
  private readonly progressHandlers = new Set<(event: DownloadProgress) => void>();
  private progressSubscription: Promise<() => void> | null = null;

  /**
   * Subscribes to the backend progress event on first use rather than in
   * the constructor: the shell registers its API-error listener after
   * `createApi()`, so a startup failure could never be shown, and a failed
   * subscription is retried the next time a view asks for progress.
   */
  private ensureProgressSubscription(): void {
    if (this.progressSubscription) return;
    this.progressSubscription = listen<DownloadProgress>(
      "download-progress",
      (event) => {
        for (const handler of this.progressHandlers) handler(event.payload);
      },
    ).then(
      (unlisten) => unlisten,
      (cause: unknown) => {
        this.progressSubscription = null;
        if (typeof window !== "undefined") {
          window.dispatchEvent(
            new CustomEvent("cloud-folder-browser-api-error", { detail: cause }),
          );
        }
        return () => undefined;
      },
    );
  }

  getSnapshot(): Promise<Snapshot> {
    return invoke<Snapshot>("get_snapshot");
  }
  getThemeMode(): Promise<ThemeMode> {
    return invoke<ThemeMode>("get_theme_mode");
  }
  setThemeMode(mode: ThemeMode): Promise<ThemeMode> {
    return invoke<ThemeMode>("set_theme_mode", { mode });
  }
  listShares(): Promise<Share[]> {
    return invoke<Share[]>("list_shares");
  }
  saveShare(share: Share): Promise<Share[]> {
    return invoke<Share[]>("save_share", { share });
  }
  deleteShare(id: string): Promise<Share[]> {
    return invoke<Share[]>("delete_share", { id });
  }
  selectShare(id: string): Promise<Snapshot> {
    return invoke<Snapshot>("select_share", { id });
  }
  onCredentialRequest(handler: (request: CredentialPrompt) => void): Promise<() => void> {
    return listen<CredentialPrompt>("credential-request", (event) => handler(event.payload));
  }
  onCredentialRequestCancelled(
    handler: (event: CredentialRequestCancelled) => void,
  ): Promise<() => void> {
    return listen<CredentialRequestCancelled>("credential-request-cancelled", (event) =>
      handler(event.payload),
    );
  }
  answerCredentialRequest(id: string, credentials: Credentials | null): Promise<boolean> {
    return invoke<boolean>("answer_credential_request", { id, credentials });
  }
  selectLocalFolder(path: string): Promise<Snapshot> {
    return invoke<Snapshot>("select_local_folder", { path });
  }
  refreshLocalFolder(): Promise<Snapshot> {
    return invoke<Snapshot>("refresh_local_folder");
  }
  compareFolders(selectedPaths: string[] = []): Promise<ComparisonRow[]> {
    return invoke<ComparisonRow[]>("compare_folders", { selectedPaths });
  }
  saveComparison(rows: ComparisonRow[]): Promise<ComparisonRow[]> {
    return invoke<ComparisonRow[]>("save_comparison", { rows });
  }
  startTransfers(): Promise<TransferJob[]> {
    return invoke<TransferJob[]>("start_transfers");
  }
  listQueue(): Promise<TransferJob[]> {
    return invoke<TransferJob[]>("list_queue");
  }
  controlTransfer(id: string, action: TransferAction): Promise<TransferJob[]> {
    return invoke<TransferJob[]>("control_transfer", { id, action });
  }
  listHistory(): Promise<HistoryEntry[]> {
    return invoke<HistoryEntry[]>("list_history");
  }
  clearCompletedHistory(): Promise<HistoryEntry[]> {
    return invoke<HistoryEntry[]>("clear_completed_history");
  }
  retryHistory(ids: string[]): Promise<TransferJob[]> {
    return invoke<TransferJob[]>("retry_history", { ids });
  }
  listAccounts(): Promise<Account[]> {
    return invoke<Account[]>("list_accounts");
  }
  saveAccount(account: Account, secret?: string): Promise<Account[]> {
    return invoke<Account[]>("save_account", { account, secret: secret ?? null });
  }
  activateAccount(id: string): Promise<Account[]> {
    return invoke<Account[]>("activate_account", { id });
  }
  removeAccount(id: string): Promise<Account[]> {
    return invoke<Account[]>("remove_account", { id });
  }
  listRoutes(): Promise<RouteOption[]> {
    return invoke<RouteOption[]>("list_routes");
  }
  getSettings(): Promise<Settings> {
    return invoke<Settings>("get_settings");
  }
  saveSettings(settings: Settings): Promise<Settings> {
    return invoke<Settings>("save_settings", { settings });
  }
  runNetworkTest(): Promise<NetworkTestResult> {
    return invoke<NetworkTestResult>("run_network_test");
  }
  onDownloadProgress(handler: (event: DownloadProgress) => void): () => void {
    this.ensureProgressSubscription();
    this.progressHandlers.add(handler);
    return () => this.progressHandlers.delete(handler);
  }
  exportSettingsBackup(password: string): Promise<number[]> {
    return invoke<number[]>("export_settings_backup", { password });
  }
  importSettingsBackup(data: number[], password: string): Promise<Snapshot> {
    return invoke<Snapshot>("import_settings_backup", { data, password });
  }
  previewSettingsBackup(data: number[], password: string): Promise<BackupPreview> {
    return invoke<BackupPreview>("preview_settings_backup", { data, password });
  }
  listProviderProxyRules(): Promise<ProviderProxyRuleView[]> {
    return invoke<ProviderProxyRuleView[]>("list_provider_proxy_rules");
  }
  listProviderRouteOptions(): Promise<ProviderRouteOption[]> {
    return invoke<ProviderRouteOption[]>("list_provider_route_options");
  }
  saveProviderProxyRules(rules: ProviderProxyRuleInput[]): Promise<ProviderProxyRuleView[]> {
    return invoke<ProviderProxyRuleView[]>("save_provider_proxy_rules", { rules });
  }
  checkProviderHealth(): Promise<ProviderHealthResultView[]> {
    return invoke<ProviderHealthResultView[]>("check_provider_health");
  }
  testFlareSolverr(url: string, timeoutSeconds: number): Promise<FlareSolverrTestResult> {
    return invoke<FlareSolverrTestResult>("test_flare_solverr", { url, timeoutSeconds });
  }
  runNetworkDiagnostics(settings: Settings): Promise<NetworkDiagnosticsView> {
    return invoke<NetworkDiagnosticsView>("run_network_diagnostics", { settings });
  }
  clearDnsCache(): Promise<void> {
    return invoke<void>("clear_dns_cache");
  }
  cloudImportPreview(selectedPaths: string[]): Promise<CloudImportPreview> {
    return invoke<CloudImportPreview>("cloud_import_preview", { selectedPaths });
  }
  importToCloudStorage(selectedPaths: string[]): Promise<CloudImportResult> {
    return invoke<CloudImportResult>("import_to_cloud_storage", { selectedPaths });
  }
  openFolder(path: string): Promise<void> {
    return openPath(path);
  }
  exportJDownloader(): Promise<string> {
    return invoke<string>("export_jdownloader");
  }
  exportFogLink(serverAddress: string, sourceUrl: string): Promise<string> {
    return invoke<string>("export_foglink", { serverAddress, sourceUrl });
  }
}

// ---------------------------------------------------------------------------
// Mock implementation (browser preview).
// ---------------------------------------------------------------------------

const PROVIDER_NAMES: Record<AccountProvider, string> = {
  Mega: "MEGA",
  YandexDisk: "Yandex Disk",
  WebDav: "WebDAV / Nextcloud / ownCloud",
  Dropbox: "Dropbox",
  GoogleDrive: "Google Drive",
  AllDebrid: "AllDebrid",
  RealDebrid: "Real-Debrid",
  DebridLink: "Debrid-Link",
  Premiumize: "Premiumize.me",
  TorBox: "TorBox",
};

function clone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

function dnsProviderLabel(provider: number): string {
  switch (provider) {
    case 1:
      return "Cloudflare (1.1.1.1)";
    case 2:
      return "Google (8.8.8.8)";
    case 3:
      return "Quad9 (9.9.9.9)";
    case 4:
      return "AdGuard (94.140.14.14)";
    case 5:
      return "Custom";
    default:
      return "System (Windows)";
  }
}

function dnsTransportLabel(transport: number): string {
  switch (transport) {
    case 1:
      return "DNS-over-HTTPS";
    case 2:
      return "DNS-over-TLS";
    default:
      return "DNS (UDP)";
  }
}

function isResumable(status: TransferJob["status"]): boolean {
  return status === "Paused" || status === "Failed" || status === "Queued";
}

const ROUTE_OPTIONS: ProviderRouteOption[] = [
  { key: "Mega", name: "MEGA" },
  { key: "Yadisk", name: "Yandex Disk" },
  { key: "h5ai", name: "h5ai index" },
  { key: "Allsync", name: "AllSync / WebDAV share" },
  { key: "QCloud", name: "Qloud" },
  { key: "TheTrove", name: "The Trove" },
  { key: "Dropbox", name: "Dropbox" },
  { key: "GoogleDrive", name: "Google Drive" },
  { key: "TeraBox", name: "TeraBox" },
  { key: "Other", name: "Generic HTTP" },
  { key: "WebDav", name: "WebDAV account" },
  { key: "AllDebrid", name: "AllDebrid" },
  { key: "RealDebrid", name: "Real-Debrid" },
  { key: "DebridLink", name: "Debrid-Link" },
  { key: "Premiumize", name: "Premiumize.me" },
  { key: "TorBox", name: "TorBox" },
  { key: "FogLink", name: "FogLink" },
  { key: "FlareSolverr", name: "FlareSolverr" },
];

// Browser-preview fixture for the encrypted backup envelope. The desktop
// app uses the real SettingsBackupService envelope; this only round-trips
// the mock snapshot so the dialogs can be exercised in a plain browser.
interface MockBackup {
  magic: string;
  password: string;
  settings: Settings;
  shares: Share[];
  accounts: Account[];
  proxyRules: ProviderProxyRuleView[];
}

class MockApi implements Api {
  private readonly data: Snapshot;
  private proxyRules: ProviderProxyRuleView[] = [
    {
      routeKey: "Mega",
      routeName: "MEGA",
      mode: 2,
      proxyUrl: "http://127.0.0.1:8080",
      username: "",
      hasPassword: false,
      bypassLocal: true,
    },
  ];

  constructor() {
    this.data = clone(mockJson) as unknown as Snapshot;
  }

  private snapshot(): Snapshot {
    return clone(this.data);
  }

  async getSnapshot(): Promise<Snapshot> {
    return this.snapshot();
  }

  async getThemeMode(): Promise<ThemeMode> {
    return this.data.themeMode;
  }

  async setThemeMode(mode: ThemeMode): Promise<ThemeMode> {
    this.data.themeMode = mode;
    return mode;
  }

  async listShares(): Promise<Share[]> {
    return clone(this.data.shares);
  }

  async saveShare(share: Share): Promise<Share[]> {
    if (share.name.trim() === "") throw new Error("invalid input: Enter a name for the saved share.");
    if (share.key.trim() === "") throw new Error("invalid input: Enter the public folder key.");
    const saved: Share = { ...share, name: share.name.trim(), key: share.key.trim() };
    const index = this.data.shares.findIndex((item) => item.id === saved.id);
    if (index >= 0) {
      this.data.shares[index] = saved;
    } else {
      if (saved.id.trim() === "") throw new Error("invalid input: The share needs an id.");
      this.data.shares.push(saved);
      this.data.activeShareId = saved.id;
    }
    return clone(this.data.shares);
  }

  async deleteShare(id: string): Promise<Share[]> {
    if (this.data.shares.length <= 1) {
      throw new Error("invalid input: At least one saved share must remain.");
    }
    const before = this.data.shares.length;
    this.data.shares = this.data.shares.filter((item) => item.id !== id);
    if (this.data.shares.length === before) throw new Error(`not found: share ${id}`);
    if (this.data.activeShareId === id) {
      const first = this.data.shares[0];
      if (first) this.data.activeShareId = first.id;
    }
    return clone(this.data.shares);
  }

  async selectShare(id: string): Promise<Snapshot> {
    const share = this.data.shares.find((item) => item.id === id);
    if (!share) {
      throw new Error(`not found: share ${id}`);
    }
    // Browser-preview failure scenario: the demo "expired" share simulates a
    // load error so the failed-then-successful flow can be exercised locally
    // without any real network/cloud account.
    if (share.id === "share-broken" && share.key === "https://mega.nz/folder/expired#demo") {
      throw new Error(
        "Failed to load share: the link is unavailable or expired. Check the key and try again.",
      );
    }
    this.data.activeShareId = id;
    return this.snapshot();
  }

  async onCredentialRequest(_handler: (request: CredentialPrompt) => void): Promise<() => void> {
    return () => undefined;
  }

  async onCredentialRequestCancelled(
    _handler: (event: CredentialRequestCancelled) => void,
  ): Promise<() => void> {
    return () => undefined;
  }

  async answerCredentialRequest(_id: string, _credentials: Credentials | null): Promise<boolean> {
    return true;
  }

  async selectLocalFolder(path: string): Promise<Snapshot> {
    const trimmed = path.trim();
    if (trimmed === "") throw new Error("invalid input: Choose a local folder first.");
    this.data.localFolderPath = trimmed;
    return this.snapshot();
  }

  async refreshLocalFolder(): Promise<Snapshot> {
    this.data.comparison = [];
    return this.snapshot();
  }

  async compareFolders(selectedPaths: string[] = []): Promise<ComparisonRow[]> {
    if (selectedPaths.length === 0) return clone(this.data.comparison);
    const selected = new Set(selectedPaths);
    return clone(
      this.data.comparison.filter((row) => {
        if (selected.has(row.cloudPath)) return true;
        // Allow folder selections to match contained files.
        return selectedPaths.some(
          (path) => path !== "" && row.cloudPath.startsWith(path.endsWith("/") ? path : `${path}/`),
        );
      }),
    );
  }

  async saveComparison(rows: ComparisonRow[]): Promise<ComparisonRow[]> {
    if (rows.length === 0) throw new Error("invalid input: The comparison plan is empty.");
    this.data.comparison = clone(rows);
    return clone(this.data.comparison);
  }

  async startTransfers(): Promise<TransferJob[]> {
    const folder = this.data.localFolderPath.replace(/\\+$/, "");
    const routeId = this.data.settings.preferredDebridRouteId;
    const routeName =
      this.data.routes.find((route) => route.id === routeId)?.name ?? "Automatic";
    const segments = this.data.settings.segmentedDownloadsEnabled
      ? Math.min(8, Math.max(1, this.data.settings.maximumSegmentsPerFile))
      : 1;
    for (const row of this.data.comparison) {
      if (row.action === "Skip") continue;
      const id = `job-${row.id}`;
      if (this.data.queue.some((job) => job.id === id)) continue;
      const target = row.targetName.trim() === "" ? row.fileName : row.targetName;
      this.data.queue.push({
        id,
        fileName: target,
        cloudPath: row.cloudPath,
        savePath: folder === "" ? target : `${folder}\\${target}`,
        status: "Queued",
        bytesDownloaded: 0,
        totalBytes: row.sizeBytes,
        bytesPerSecond: 0,
        etaSeconds: 0,
        routeId,
        routeName,
        segments,
        error: "",
      });
    }
    return clone(this.data.queue);
  }

  async listQueue(): Promise<TransferJob[]> {
    return clone(this.data.queue);
  }

  async controlTransfer(id: string, action: TransferAction): Promise<TransferJob[]> {
    if (action === "cancel") {
      const before = this.data.queue.length;
      this.data.queue = this.data.queue.filter((job) => job.id !== id);
      if (this.data.queue.length === before) throw new Error(`not found: transfer ${id}`);
      return clone(this.data.queue);
    }
    const job = this.data.queue.find((item) => item.id === id);
    if (!job) throw new Error(`not found: transfer ${id}`);
    if (action === "pause") {
      if (job.status !== "Queued" && job.status !== "Downloading") {
        throw new Error("invalid input: Only active transfers can be paused.");
      }
      job.status = "Paused";
      job.bytesPerSecond = 0;
      job.etaSeconds = 0;
    } else {
      if (!isResumable(job.status)) throw new Error("invalid input: That transfer already finished.");
      const speed = job.bytesPerSecond === 0 ? 1_048_576 : job.bytesPerSecond;
      job.status = "Downloading";
      job.bytesPerSecond = speed;
      const remaining = Math.max(0, job.totalBytes - job.bytesDownloaded);
      job.etaSeconds = Math.max(1, Math.ceil(remaining / speed));
    }
    return clone(this.data.queue);
  }

  async listHistory(): Promise<HistoryEntry[]> {
    return clone(this.data.history);
  }

  async clearCompletedHistory(): Promise<HistoryEntry[]> {
    this.data.history = this.data.history.filter((entry) => entry.status !== "Completed");
    return clone(this.data.history);
  }

  async retryHistory(ids: string[]): Promise<TransferJob[]> {
    if (ids.length === 0) {
      throw new Error(
        "invalid input: Select one or more paused, failed, or queued downloads.",
      );
    }
    for (const id of ids) {
      const entry = this.data.history.find((item) => item.id === id);
      if (!entry) throw new Error(`not found: history entry ${id}`);
      if (!isResumable(entry.status)) {
        throw new Error(`invalid input: ${entry.fileName} is not resumable.`);
      }
      if (this.data.queue.some((job) => job.id === entry.id)) continue;
      this.data.queue.push({
        id: entry.id,
        fileName: entry.fileName,
        cloudPath: entry.savePath,
        savePath: entry.savePath,
        status: "Queued",
        bytesDownloaded: entry.bytesOnDisk,
        totalBytes: entry.bytesOnDisk,
        bytesPerSecond: 0,
        etaSeconds: 0,
        routeId: "auto",
        routeName: entry.routeName,
        segments: 1,
        error: "",
      });
    }
    return clone(this.data.queue);
  }

  async listAccounts(): Promise<Account[]> {
    return clone(this.data.accounts);
  }

  private activateSingle(provider: AccountProvider, id: string): void {
    for (const account of this.data.accounts) {
      if (account.provider === provider) account.isActive = account.id === id;
    }
  }

  async saveAccount(account: Account, _secret?: string): Promise<Account[]> {
    if (account.displayName.trim() === "") {
      throw new Error("invalid input: Enter an account name.");
    }
    const saved: Account = {
      ...account,
      displayName: account.displayName.trim(),
      userName: account.userName.trim(),
      serverUrl: account.serverUrl.trim(),
      providerName:
        account.providerName.trim() === ""
          ? PROVIDER_NAMES[account.provider]
          : account.providerName,
    };
    const index = this.data.accounts.findIndex((item) => item.id === saved.id);
    if (index >= 0) {
      this.data.accounts[index] = saved;
    } else {
      if (saved.id.trim() === "") throw new Error("invalid input: The account needs an id.");
      this.data.accounts.push(saved);
    }
    if (saved.isActive) this.activateSingle(saved.provider, saved.id);
    return clone(this.data.accounts);
  }

  async activateAccount(id: string): Promise<Account[]> {
    const account = this.data.accounts.find((item) => item.id === id);
    if (!account) throw new Error(`not found: account ${id}`);
    this.activateSingle(account.provider, id);
    return clone(this.data.accounts);
  }

  async removeAccount(id: string): Promise<Account[]> {
    const removed = this.data.accounts.find((item) => item.id === id);
    if (!removed) throw new Error(`not found: account ${id}`);
    this.data.accounts = this.data.accounts.filter((item) => item.id !== id);
    if (removed.isActive) {
      const sibling = this.data.accounts.find((item) => item.provider === removed.provider);
      if (sibling) this.activateSingle(removed.provider, sibling.id);
    }
    return clone(this.data.accounts);
  }

  async listRoutes(): Promise<RouteOption[]> {
    return clone(this.data.routes);
  }

  async getSettings(): Promise<Settings> {
    return clone(this.data.settings);
  }

  async saveSettings(settings: Settings): Promise<Settings> {
    validateSettings(settings);
    const previous = this.data.settings;
    const next = clone(settings);
    // Match backend semantics: an empty password means "keep the existing one".
    if (next.proxyPassword === "" && previous.proxyPassword !== "") {
      next.proxyPassword = previous.proxyPassword;
    }
    if (next.archivePassword === "" && previous.archivePassword !== "") {
      next.archivePassword = previous.archivePassword;
    }
    this.data.settings = next;
    return clone(next);
  }

  async runNetworkTest(): Promise<NetworkTestResult> {
    const result = clone(this.data.networkTest);
    if (this.data.settings.proxyMode === 2 && this.data.settings.proxyUrl.trim() === "") {
      return {
        ok: false,
        message: "Custom proxy selected without a proxy URL",
        resolvedAddresses: [],
        latencyMs: 0,
      };
    }
    result.ok = true;
    result.message = `DNS and HTTPS reachable via ${dnsTransportLabel(this.data.settings.dnsTransport)} (${dnsProviderLabel(this.data.settings.dnsProvider)})`;
    return result;
  }

  onDownloadProgress(_handler: (event: DownloadProgress) => void): () => void {
    return () => undefined;
  }
  async exportSettingsBackup(password: string): Promise<number[]> {
    if (password.length < 8) throw new Error("invalid input: Use at least 8 characters.");
    const payload: MockBackup = {
      magic: "CFB-MOCK-BACKUP",
      password,
      settings: clone(this.data.settings),
      shares: clone(this.data.shares),
      accounts: clone(this.data.accounts),
      proxyRules: clone(this.proxyRules),
    };
    return Array.from(new TextEncoder().encode(JSON.stringify(payload)));
  }

  private decodeMockBackup(data: number[], password: string): MockBackup {
    let payload: MockBackup;
    try {
      payload = JSON.parse(
        new TextDecoder().decode(new Uint8Array(data)),
      ) as MockBackup;
    } catch {
      throw new Error("Backend: The backup file could not be read.");
    }
    if (payload.magic !== "CFB-MOCK-BACKUP") {
      throw new Error("Backend: The backup file could not be read.");
    }
    if (payload.password !== password) {
      throw new Error("Backend: The backup password is incorrect or the backup is damaged.");
    }
    return payload;
  }

  async previewSettingsBackup(data: number[], password: string): Promise<BackupPreview> {
    const payload = this.decodeMockBackup(data, password);
    return { accountCount: payload.accounts.length };
  }

  async importSettingsBackup(data: number[], password: string): Promise<Snapshot> {
    const payload = this.decodeMockBackup(data, password);
    this.data.settings = clone(payload.settings);
    this.data.shares = clone(payload.shares);
    this.data.accounts = clone(payload.accounts);
    this.proxyRules = clone(payload.proxyRules);
    if (!this.data.shares.some((share) => share.id === this.data.activeShareId)) {
      this.data.activeShareId = this.data.shares[0]?.id ?? "";
    }
    return this.snapshot();
  }

  async listProviderProxyRules(): Promise<ProviderProxyRuleView[]> {
    return clone(this.proxyRules);
  }

  async listProviderRouteOptions(): Promise<ProviderRouteOption[]> {
    return clone(ROUTE_OPTIONS);
  }

  async saveProviderProxyRules(
    rules: ProviderProxyRuleInput[],
  ): Promise<ProviderProxyRuleView[]> {
    const previous = new Map(
      this.proxyRules.map((rule) => [rule.routeKey.toLowerCase(), rule]),
    );
    const deduped = new Map<string, ProviderProxyRuleView>();
    for (const rule of rules) {
      const option = ROUTE_OPTIONS.find(
        (item) => item.key.toLowerCase() === rule.routeKey.trim().toLowerCase(),
      );
      if (!option) throw new Error("invalid input: Select a supported provider.");
      if (rule.mode > 2) throw new Error("invalid input: Select a supported proxy mode.");
      if (rule.mode === 2 && rule.proxyUrl.trim() === "") {
        throw new Error(
          "invalid input: Proxy must be an HTTP(S) or SOCKS server URL without credentials or a path, for example http://127.0.0.1:8080 or socks5://127.0.0.1:1080.",
        );
      }
      const before = previous.get(option.key.toLowerCase());
      deduped.set(option.key.toLowerCase(), {
        routeKey: option.key,
        routeName: option.name,
        mode: rule.mode,
        proxyUrl: rule.proxyUrl.trim(),
        username: rule.username.trim(),
        hasPassword:
          rule.password === null
            ? (before?.hasPassword ?? false)
            : rule.password !== "",
        bypassLocal: rule.bypassLocal,
      });
    }
    this.proxyRules = [...deduped.values()].sort((a, b) =>
      a.routeKey.toLowerCase().localeCompare(b.routeKey.toLowerCase()),
    );
    return clone(this.proxyRules);
  }

  async checkProviderHealth(): Promise<ProviderHealthResultView[]> {
    // C# ProviderHealthForm.LoadPreviewRows fixture values.
    return [
      { provider: "MEGA", state: "Online", latencyLabel: "84 ms", latencyMs: 84, statusCode: 200, route: "Direct", detail: "Endpoint responded normally" },
      { provider: "Google Drive", state: "Online", latencyLabel: "132 ms", latencyMs: 132, statusCode: 403, route: "System proxy", detail: "Reachable; authentication required" },
      { provider: "Premiumize.me", state: "Degraded", latencyLabel: "428 ms", latencyMs: 428, statusCode: 429, route: "Custom proxy (127.0.0.1:8080)", detail: "Provider is rate limiting requests" },
      { provider: "WebDAV — Team storage", state: "Offline", latencyLabel: "15.0 s", latencyMs: 15000, statusCode: null, route: "Direct", detail: "Timed out after 15 seconds" },
    ];
  }

  async testFlareSolverr(url: string, _timeoutSeconds: number): Promise<FlareSolverrTestResult> {
    let valid = false;
    try {
      const parsed = new URL(url.trim() === "" ? "http://127.0.0.1:8191" : url);
      valid = parsed.protocol === "http:" || parsed.protocol === "https:";
    } catch {
      valid = false;
    }
    if (!valid) {
      return {
        ok: false,
        message: "FlareSolverr endpoint or target URL is invalid",
        cookieCount: 0,
      };
    }
    // Browser preview fixture; the desktop app performs a real session request.
    return { ok: true, message: "Ready (2 cookies)", cookieCount: 2 };
  }

  async runNetworkDiagnostics(settings: Settings): Promise<NetworkDiagnosticsView> {
    if (settings.proxyMode === 2 && settings.proxyUrl.trim() === "") {
      throw new Error("Backend: custom proxy URL is invalid");
    }
    const route =
      settings.proxyMode === 0
        ? "direct"
        : settings.proxyMode === 2
          ? `custom proxy (${settings.proxyUrl})`
          : "system proxy";
    const report = [
      "Cloud Folder Browser network diagnostics",
      `Generated (UTC): ${new Date().toISOString()}`,
      "",
      `DNS: ${dnsProviderLabel(settings.dnsProvider)} via ${dnsTransportLabel(settings.dnsTransport)}`,
      "DNS latency: 12 ms",
      "DNS fallback used: No",
      "Resolved addresses: 93.184.216.34, 2606:2800:220:1:248:1893:25c8:1946",
      "",
      `Route: ${route}`,
      "HTTPS status: 200 OK",
      "HTTP version: 2.0",
      "HTTPS latency: 34 ms",
      "",
      "Direct TLS probe (example.com:443):",
      "TLS protocol: Unavailable",
      "Cipher suite: Unavailable",
      "Certificate subject: Unavailable",
      "Certificate issuer: Unavailable",
      "Certificate expires (UTC): Unavailable",
      "TLS probe note: Direct TLS probe is not available in this build.",
      "",
    ].join("\n");
    return {
      report,
      dnsLatencyMs: 12,
      httpLatencyMs: 34,
      statusCode: 200,
      resolvedAddresses: ["93.184.216.34", "2606:2800:220:1:248:1893:25c8:1946"],
    };
  }

  async clearDnsCache(): Promise<void> {
    return undefined;
  }

  private mockImportFiles(selectedPaths: string[]): { count: number; bytes: number } {
    let count = 0;
    let bytes = 0;
    for (const path of selectedPaths) {
      if (path.startsWith("folder:")) continue;
      const row =
        this.data.comparison.find((item) => item.id === path || item.cloudPath === path) ??
        this.data.comparison.find((item) => item.fileName === path);
      if (row) {
        count += 1;
        bytes += row.sizeBytes;
      }
    }
    if (count === 0 && selectedPaths.length > 0) {
      const active = this.data.comparison.filter((row) => row.action !== "Skip");
      count = active.length;
      bytes = active.reduce((sum, row) => sum + row.sizeBytes, 0);
    }
    return { count, bytes };
  }

  async cloudImportPreview(selectedPaths: string[]): Promise<CloudImportPreview> {
    if (selectedPaths.length === 0) {
      throw new Error("invalid input: No files checked!");
    }
    const share = this.data.shares.find((item) => item.id === this.data.activeShareId);
    const provider =
      share?.provider === "Mega"
        ? "Mega"
        : share?.provider === "YandexDisk"
          ? "YandexDisk"
          : "None";
    const providerName = provider === "Mega" ? "MEGA" : provider === "YandexDisk" ? "Yandex Disk" : "";
    const accountProvider: AccountProvider | null =
      provider === "Mega" ? "Mega" : provider === "YandexDisk" ? "YandexDisk" : null;
    const needsAccount =
      accountProvider !== null &&
      !this.data.accounts.some(
        (account) => account.provider === accountProvider && account.isActive,
      );
    const { count, bytes } = this.mockImportFiles(selectedPaths);
    return {
      provider,
      providerName,
      needsAccount,
      fileCount: count,
      totalBytes: bytes,
    };
  }

  async importToCloudStorage(selectedPaths: string[]): Promise<CloudImportResult> {
    const preview = await this.cloudImportPreview(selectedPaths);
    if (preview.provider === "None") {
      throw new Error(
        "invalid input: Importing is only available for MEGA and Yandex Disk shares.",
      );
    }
    if (preview.needsAccount) {
      throw new Error(
        `invalid input: Connect the ${preview.providerName} account before importing files.`,
      );
    }
    return { provider: preview.provider, message: "Finished", importedCount: preview.fileCount };
  }

  async openFolder(_path: string): Promise<void> {
    throw new Error("Opening folders is only available in the desktop app.");
  }
  async exportJDownloader(): Promise<string> {
    return "jdownloader-links.txt (browser preview)";
  }
  async exportFogLink(serverAddress: string, sourceUrl: string): Promise<string> {
    const base = serverAddress.endsWith("/") ? serverAddress : `${serverAddress}/`;
    return `${base}MegaPrivater/encode?url=${encodeURIComponent(sourceUrl)}`;
  }
}

function validateSettings(settings: Settings): void {
  const fail = (message: string): never => {
    throw new Error(`invalid input: ${message}`);
  };
  if (settings.maximumDownloads < 1 || settings.maximumDownloads > 32) {
    fail("Concurrent downloads must be between 1 and 32.");
  }
  if (settings.maximumSegmentsPerFile < 1 || settings.maximumSegmentsPerFile > 8) {
    fail("Segments per large file must be between 1 and 8.");
  }
  if (settings.maximumDownloadsPerHost < 1 || settings.maximumDownloadsPerHost > 32) {
    fail("Downloads per host must be between 1 and 32.");
  }
  if (settings.overwriteMode > 3) fail("Unknown overwrite mode.");
  if (settings.dnsProvider > 5) fail("Unknown DNS resolver.");
  if (settings.dnsTransport > 2) fail("Unknown DNS protocol.");
  if (settings.dnsProvider === 5 && settings.customDnsServer.trim() === "") {
    fail("Enter a custom DNS endpoint.");
  }
  if (settings.proxyMode > 2) fail("Unknown proxy mode.");
  if (settings.connectTimeoutSeconds < 5 || settings.connectTimeoutSeconds > 120) {
    fail("The connect timeout must be between 5 and 120 seconds.");
  }
  if (settings.checkFileSizeError < 0 || settings.checkFileSizeError > 1) {
    fail("The accepted size ratio must be between 0 and 1.");
  }
  if (settings.retryMax > 100) fail("Maximum retries must not exceed 100.");
  if (settings.retryDelay > 600_000) fail("The base retry delay must not exceed 600000 ms.");
  if (settings.flareSolverrTimeoutSeconds < 5 || settings.flareSolverrTimeoutSeconds > 600) {
    fail("The FlareSolverr timeout must be between 5 and 600 seconds.");
  }
}

/** Pick the Tauri implementation inside the desktop app, mock otherwise. */
export function createApi(): Api {
  return isTauri() ? new TauriApi() : new MockApi();
}

export { PROVIDER_NAMES };
