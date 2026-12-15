// SyncSettingsForm ("Download and network settings"): Default download
// route bar, three tabs (Downloads / DNS and proxy / Advanced) with the
// ModernUi cards, and Export/Import backup + Done footer.

import { errorMessage, type Shell } from "../context";
import {
  button,
  el,
  labeledCheckbox,
  numberInput,
  openDialog,
  selectInput,
  textInput,
} from "../dom";
import type { Settings } from "../types";
import { openAccountsDialog } from "./accounts";
import { openProviderProxyRulesDialog } from "./proxyRules";
import {
  openBackupPasswordDialog,
  openNetworkDiagnosticsDialog,
} from "./smallDialogs";

const OVERWRITE_LABELS = ["None", "Overwrite all", "Overwrite older", "Ask"];
const DNS_PROVIDER_LABELS = [
  "System (Windows)",
  "Cloudflare (1.1.1.1)",
  "Google (8.8.8.8)",
  "Quad9 (9.9.9.9)",
  "AdGuard (94.140.14.14)",
  "Custom",
];
const DNS_TRANSPORT_LABELS = ["DNS (UDP)", "DNS-over-HTTPS", "DNS-over-TLS"];
const PROXY_MODE_LABELS = ["Direct (no proxy)", "System proxy", "Custom proxy"];

function card(title: string, subtitle: string, body: HTMLElement): HTMLElement {
  return el("section", { class: "settings-card" }, [
    el("div", { class: "card-title" }, [title]),
    el("div", { class: "card-subtitle" }, [subtitle]),
    body,
  ]);
}

function rows(items: HTMLElement[]): HTMLElement {
  return el("div", {}, items);
}

function field(label: string, control: HTMLElement): HTMLElement {
  const row = el("div", { class: "field-row" }, [
    el("label", { class: "field-label" }, [label]),
    control,
  ]);
  return row;
}

function note(text: string): HTMLElement {
  return el("div", { class: "card-note" }, [text]);
}

const num = (elInput: HTMLInputElement): number => {
  const value = Number.parseInt(elInput.value, 10);
  return Number.isFinite(value) ? value : 0;
};

export function openSettingsDialog(shell: Shell): void {
  const current: Settings = structuredClone(shell.snapshot.settings);

  openDialog("Download and network settings", (body, close) => {
    // ---- Default download route bar ----
    const routeSelect = selectInput(
      shell.snapshot.routes.map((route) => route.id),
      current.preferredDebridRouteId || "auto",
      shell.snapshot.routes.map((route) => route.name),
    );
    const routeBar = el("div", { class: "route-bar" }, [
      el("label", { class: "field-label" }, ["Default download route"]),
      routeSelect,
      el("div"),
      button("Manage accounts", "primary", () => openAccountsDialog(shell)),
    ]);

    // ---- Downloads tab controls ----
    const maxDownloads = numberInput(current.maximumDownloads, { min: 1, max: 32 });
    const maxSegments = numberInput(current.maximumSegmentsPerFile, { min: 1, max: 8 });
    const overwriteSelect = selectInput(
      OVERWRITE_LABELS.map((_, index) => String(index)),
      String(current.overwriteMode),
      OVERWRITE_LABELS,
    );
    const folderNewFiles = labeledCheckbox(
      'Use a dated "New Files" folder',
      current.folderNewFiles,
      () => undefined,
    );
    const bandwidth = numberInput(current.bandwidthLimitKibPerSecond, { min: 0, max: 1_000_000 });
    const downloadCard = card(
      "Download behavior",
      "How files are written to disk",
      rows([
        field("Concurrent downloads", maxDownloads),
        field("Segments per large file", maxSegments),
        field("Existing file", overwriteSelect),
        folderNewFiles,
        field("Speed limit (KiB/s)", bandwidth),
      ]),
    );
    const checkSize = labeledCheckbox(
      "Verify downloaded file size",
      current.checkDownloadedFileSize,
      () => undefined,
    );
    const validateRemoteChecksums = labeledCheckbox(
      "Validate remote checksums when provided",
      current.remoteChecksumValidationEnabled,
      () => undefined,
    );
    const verifySha = labeledCheckbox(
      "Store and verify SHA-256 integrity manifest",
      current.verifySha256,
      () => undefined,
    );
    const sizeRatio = numberInput(current.checkFileSizeError, { step: 0.01 });
    const integrityCard = card(
      "File verification",
      "Detect incomplete or mismatched files",
      rows([
        checkSize,
        validateRemoteChecksums,
        verifySha,
        field("Accepted size ratio", sizeRatio),
      ]),
    );
    const retryMaxInput = numberInput(current.retryMax);
    const retryDelayInput = numberInput(current.retryDelay);
    const retryCard = card(
      "Recovery policy",
      "Retries used for interrupted transfers",
      rows([
        field("Maximum retries", retryMaxInput),
        field("Base delay (ms)", retryDelayInput),
        note("Retries use exponential backoff. Partial .part files remain available for HTTP Range resume."),
      ]),
    );
    const flareEnabled = labeledCheckbox(
      "Use FlareSolverr when challenged",
      current.flareSolverrEnabled,
      () => undefined,
    );
    const flareUrl = textInput(current.flareSolverrUrl, {
      placeholder: "http://127.0.0.1:8191",
    });
    const flareTimeout = numberInput(current.flareSolverrTimeoutSeconds, { min: 5, max: 600 });
    const flareStatus = el("div", { class: "muted" }, ["Direct mode is active"]);
    const flareTestButton = button("Test connection", "subtle", () => {
      // flareSolverrTest_button_Click: "Testing..." → "Ready (N cookies)"
      // or "Failed: {message}".
      flareTestButton.disabled = true;
      flareStatus.className = "muted";
      flareStatus.textContent = "Testing...";
      void shell.api
        .testFlareSolverr(flareUrl.value.trim(), num(flareTimeout))
        .then((result) => {
          if (result.ok) {
            flareStatus.className = "success-text";
            flareStatus.textContent = result.message;
          } else {
            flareStatus.className = "danger-text";
            flareStatus.textContent = `Failed: ${result.message}`;
          }
        })
        .catch((cause: unknown) => {
          flareStatus.className = "danger-text";
          flareStatus.textContent = `Failed: ${errorMessage(cause)}`;
        })
        .finally(() => updateFlareControls());
    });
    // UpdateFlareSolverrControls: URL/timeout/test only when enabled.
    function updateFlareControls(): void {
      const enabled = flareEnabled.querySelector("input")?.checked ?? false;
      flareUrl.disabled = !enabled;
      flareTimeout.disabled = !enabled;
      flareTestButton.disabled = !enabled;
      if (!enabled) {
        flareStatus.className = "muted";
        flareStatus.textContent = "Direct mode is active";
      }
    }
    flareEnabled.addEventListener("change", updateFlareControls);
    const flareCard = card(
      "Cloudflare access",
      "Optional FlareSolverr browser session",
      rows([
        flareEnabled,
        field("Server URL", flareUrl),
        field("Timeout (seconds)", flareTimeout),
        flareTestButton,
        flareStatus,
      ]),
    );
    updateFlareControls();

    // ---- DNS and proxy tab controls ----
    const dnsProviderSelect = selectInput(
      DNS_PROVIDER_LABELS.map((_, index) => String(index)),
      String(current.dnsProvider),
      DNS_PROVIDER_LABELS,
    );
    const dnsTransportSelect = selectInput(
      DNS_TRANSPORT_LABELS.map((_, index) => String(index)),
      String(current.dnsTransport),
      DNS_TRANSPORT_LABELS,
    );
    const customDnsInput = textInput(current.customDnsServer, {
      placeholder: "IP address or IP:port",
    });
    const dnsFallback = labeledCheckbox(
      "Fall back to Windows DNS if unavailable",
      current.dnsFallbackToSystem,
      () => undefined,
    );
    const preferIpv6 = labeledCheckbox(
      "Prefer IPv6 addresses",
      current.preferIpv6,
      () => undefined,
    );
    const dnsCard = card(
      "DNS resolver",
      "Choose a preset or enter your own DNS server",
      rows([
        field("Resolver", dnsProviderSelect),
        field("Protocol", dnsTransportSelect),
        field("Custom endpoint", customDnsInput),
        dnsFallback,
        preferIpv6,
        note("Encrypted DNS uses verified TLS. Results are cached using the server-provided TTL."),
      ]),
    );

    const proxyModeSelect = selectInput(
      PROXY_MODE_LABELS.map((_, index) => String(index)),
      String(current.proxyMode),
      PROXY_MODE_LABELS,
    );
    const proxyUrlInput = textInput(current.proxyUrl, {
      placeholder: "http://host:port or socks5://host:port",
    });
    const proxyUsernameInput = textInput(current.proxyUsername);
    // Like SyncSettingsForm.LoadSettings: the password boxes hold the saved
    // value, so Done keeps it and "Run test" authenticates with the same
    // proxy password. Blank would mean "no password" to diagnostics.
    const proxyPasswordInput = textInput(current.proxyPassword, { type: "password" });
    const connectTimeoutInput = numberInput(current.connectTimeoutSeconds, { min: 5, max: 120 });
    const proxyBypass = labeledCheckbox(
      "Bypass proxy for local addresses",
      current.proxyBypassLocal,
      () => undefined,
    );
    const proxyCard = card(
      "Proxy",
      "Direct, Windows system proxy, HTTP(S), or SOCKS",
      rows([
        field("Mode", proxyModeSelect),
        field("Proxy URL", proxyUrlInput),
        field("Username", proxyUsernameInput),
        field("Password", proxyPasswordInput),
        field("Connect timeout", connectTimeoutInput),
        proxyBypass,
        note("Passwords are encrypted for this Windows user."),
        button("Proxy rules...", "subtle", () =>
          openProviderProxyRulesDialog(shell),
        ),
      ]),
    );

    const networkStatus = el("span", { class: "network-status" }, [
      "Test DNS and HTTPS with these settings.",
    ]);
    const setNetworkStatus = (text: string, tone: "muted" | "success-text" | "danger-text"): void => {
      networkStatus.className = `network-status ${tone}`;
      networkStatus.textContent = text;
    };

    const openProviderHealth = (): void => {
      // ProviderHealth_Click persists the controls first, then runs checks.
      openDialog("Provider health", (healthBody, healthClose) => {
        const status = el("div", { class: "muted selection-info" }, [
          "Checking providers…",
        ]);
        const gridWrap = el("div", { class: "grid-wrap" });
        const retest = button("Retest", "primary", () => runChecks());
        const runChecks = (): void => {
          retest.disabled = true;
          status.className = "muted selection-info";
          status.textContent = "Checking providers…";
          gridWrap.replaceChildren();
          void shell.api
            .checkProviderHealth()
            .then((results) => {
              const table = el("table", { class: "grid" });
              const head = el("thead");
              head.append(
                el("tr", {}, [
                  el("th", { style: "width:180px" }, ["Provider"]),
                  el("th", { style: "width:110px" }, ["State"]),
                  el("th", { style: "width:100px" }, ["Latency"]),
                  el("th", { style: "width:64px" }, ["HTTP"]),
                  el("th", { style: "width:190px" }, ["Route"]),
                  el("th", {}, ["Detail"]),
                ]),
              );
              const tbody = el("tbody");
              let online = 0;
              let degraded = 0;
              let unreachable = 0;
              for (const result of results) {
                if (result.state === "Online") online += 1;
                else if (result.state === "Degraded") degraded += 1;
                else unreachable += 1;
                const stateClass =
                  result.state === "Online"
                    ? "success-text"
                    : result.state === "Degraded"
                      ? "accent-text"
                      : "danger-text";
                tbody.append(
                  el("tr", {}, [
                    el("td", {}, [result.provider]),
                    el("td", { class: stateClass }, [result.state]),
                    el("td", {}, [result.latencyLabel]),
                    el("td", {}, [
                      result.statusCode === null ? "—" : String(result.statusCode),
                    ]),
                    el("td", {}, [result.route]),
                    el("td", { title: result.detail }, [result.detail]),
                  ]),
                );
              }
              table.append(head, tbody);
              gridWrap.replaceChildren(table);
              status.className =
                unreachable > 0
                  ? "danger-text selection-info"
                  : degraded > 0
                    ? "muted selection-info"
                    : "success-text selection-info";
              status.textContent = `${online} online • ${degraded} degraded • ${unreachable} unreachable`;
            })
            .catch((cause: unknown) => {
              status.className = "danger-text selection-info";
              status.textContent = `Failed: ${errorMessage(cause)}`;
            })
            .finally(() => {
              retest.disabled = false;
            });
        };
        healthBody.append(
          el("p", { class: "subtitle" }, [
            "Checks endpoint reachability through each provider DNS/proxy route. Credentials are not sent.",
          ]),
          gridWrap,
          el("div", { class: "dialog-footer" }, [
            status,
            el("span", { class: "spacer" }),
            retest,
            button("Close", "subtle", healthClose),
          ]),
        );
        runChecks();
      }, { wide: true, className: "provider-health-dialog" });
    };

    const runTestButton = button("Run test", "primary", () => {
      // TestNetwork_Click: build from the controls, then show the report.
      runTestButton.disabled = true;
      setNetworkStatus("Resolving example.com and testing HTTPS...", "muted");
      void shell.api
        .runNetworkDiagnostics(collect())
        .then((result) => {
          setNetworkStatus(
            `Ready — DNS ${result.dnsLatencyMs} ms; HTTPS ${result.statusCode} in ${result.httpLatencyMs} ms`,
            "success-text",
          );
          openNetworkDiagnosticsDialog(result.report);
        })
        .catch((cause: unknown) => {
          setNetworkStatus(`Failed: ${errorMessage(cause)}`, "danger-text");
        })
        .finally(() => {
          runTestButton.disabled = false;
        });
    });

    const diagnosticsBar = el("div", { class: "diagnostics-bar" }, [
      networkStatus,
      button("Clear cache", "subtle", () => {
        void shell.api
          .clearDnsCache()
          .then(() => setNetworkStatus("DNS cache cleared", "success-text"))
          .catch((cause: unknown) => {
            setNetworkStatus(`Failed: ${errorMessage(cause)}`, "danger-text");
          });
      }),
      button("Providers", "subtle", () => {
        void (async () => {
          try {
            const saved = await shell.api.saveSettings(collect());
            shell.setSnapshot({ ...shell.snapshot, settings: saved });
            openProviderHealth();
          } catch (cause) {
            shell.toast(
              `Invalid network settings: ${errorMessage(cause).replace(/^invalid input: /, "")}`,
              true,
            );
          }
        })();
      }),
      runTestButton,
    ]);

    const updateNetworkControls = (): void => {
      const provider = Number.parseInt(dnsProviderSelect.value, 10);
      const transport = Number.parseInt(dnsTransportSelect.value, 10);
      customDnsInput.disabled = provider !== 5;
      dnsTransportSelect.disabled = provider === 0;
      customDnsInput.placeholder =
        transport === 1
          ? "https://dns.example/dns-query"
          : transport === 2
            ? "dns.example:853"
            : "IP address or IP:port";
      const customProxy = proxyModeSelect.value === "2";
      proxyUrlInput.disabled = !customProxy;
      proxyUsernameInput.disabled = !customProxy;
      proxyPasswordInput.disabled = !customProxy;
      const bypassInput = proxyBypass.querySelector("input");
      if (bypassInput) bypassInput.disabled = !customProxy;
    };
    dnsProviderSelect.addEventListener("change", updateNetworkControls);
    dnsTransportSelect.addEventListener("change", updateNetworkControls);
    proxyModeSelect.addEventListener("change", updateNetworkControls);
    updateNetworkControls();

    // ---- Advanced tab controls ----
    const segmented = labeledCheckbox(
      "Enable segmented downloads",
      current.segmentedDownloadsEnabled,
      () => undefined,
    );
    const perHost = numberInput(current.maximumDownloadsPerHost, { min: 1, max: 32 });
    const transferCard = card(
      "Transfer engine",
      "Download concurrency and automatic reliability",
      rows([
        segmented,
        field("Downloads per host", perHost),
        note("Resume data, checksum validation, route scoring, adaptive workers, and fair scheduling are applied automatically."),
      ]),
    );
    const archiveEnabled = labeledCheckbox(
      "Extract completed archives",
      current.archivePostProcessingEnabled,
      () => undefined,
    );
    const par2Enabled = labeledCheckbox(
      "Run PAR2 repair before extraction",
      current.par2RepairEnabled,
      () => undefined,
    );
    const archiveTool = textInput(current.archiveToolPath, {
      placeholder: "Optional; ZIP has a built-in fallback",
    });
    const par2Tool = textInput(current.par2ToolPath, {
      placeholder: "par2.exe or par2cmdline.exe",
    });
    const archivePassword = textInput(current.archivePassword, { type: "password" });
    const postCard = card(
      "Post-processing",
      "Optional extraction and recovery tools",
      rows([
        archiveEnabled,
        par2Enabled,
        field("7-Zip executable", archiveTool),
        field("PAR2 executable", par2Tool),
        field("Archive password", archivePassword),
        note("Passwords are protected for this Windows user. RAR and 7z require 7-Zip; PAR2 requires an external executable."),
      ]),
    );

    // ---- Tabs ----
    const tabsRoot = el("div", { class: "tabs" });
    const strip = el("div", { class: "tab-strip", role: "tablist" });
    const pages: Array<{ label: string; content: HTMLElement }> = [
      {
        label: "Downloads",
        content: el("div", { class: "cards-grid" }, [
          downloadCard, integrityCard, retryCard, flareCard,
        ]),
      },
      {
        label: "DNS and proxy",
        content: el("div", {}, [
          el("div", { class: "cards-grid" }, [dnsCard, proxyCard]),
          diagnosticsBar,
        ]),
      },
      {
        label: "Advanced",
        content: el("div", { class: "cards-grid" }, [transferCard, postCard]),
      },
    ];
    const pageHost = el("div", { class: "tab-page" });
    const activateTab = (index: number): void => {
      strip.querySelectorAll(".tab-button").forEach((item, itemIndex) => {
        item.classList.toggle("active", itemIndex === index);
      });
      const page = pages[index];
      pageHost.replaceChildren();
      if (page) pageHost.append(page.content);
    };
    pages.forEach((page, index) => {
      const tabButton = el(
        "button",
        { type: "button", class: "tab-button", role: "tab" },
        [page.label],
      );
      tabButton.addEventListener("click", () => activateTab(index));
      strip.append(tabButton);
    });
    tabsRoot.append(strip, pageHost);
    activateTab(0);

    const checked = (label: HTMLLabelElement): boolean =>
      label.querySelector("input")?.checked ?? false;

    const collect = (): Settings => ({
      themeMode: current.themeMode,
      maximumDownloads: num(maxDownloads),
      maximumSegmentsPerFile: num(maxSegments),
      segmentedDownloadsEnabled: checked(segmented),
      maximumDownloadsPerHost: num(perHost),
      overwriteMode: Number.parseInt(overwriteSelect.value, 10),
      folderNewFiles: checked(folderNewFiles),
      bandwidthLimitKibPerSecond: num(bandwidth),
      retryMax: num(retryMaxInput),
      retryDelay: num(retryDelayInput),
      checkDownloadedFileSize: checked(checkSize),
      remoteChecksumValidationEnabled: checked(validateRemoteChecksums),
      verifySha256: checked(verifySha),
      checkFileSizeError: Number.parseFloat(sizeRatio.value) || 0,
      archivePostProcessingEnabled: checked(archiveEnabled),
      par2RepairEnabled: checked(par2Enabled),
      archiveToolPath: archiveTool.value,
      par2ToolPath: par2Tool.value,
      preferIpv6: checked(preferIpv6),
      dnsProvider: Number.parseInt(dnsProviderSelect.value, 10),
      dnsTransport: Number.parseInt(dnsTransportSelect.value, 10),
      customDnsServer: customDnsInput.value,
      dnsFallbackToSystem: checked(dnsFallback),
      proxyMode: Number.parseInt(proxyModeSelect.value, 10),
      proxyUrl: proxyUrlInput.value,
      proxyUsername: proxyUsernameInput.value,
      proxyPassword: proxyPasswordInput.value,
      archivePassword: archivePassword.value,
      proxyBypassLocal: checked(proxyBypass),
      connectTimeoutSeconds: num(connectTimeoutInput),
      flareSolverrEnabled: checked(flareEnabled),
      flareSolverrUrl: flareUrl.value,
      flareSolverrTimeoutSeconds: num(flareTimeout),
      preferredDebridRouteId: routeSelect.value,
      useProgressBar: current.useProgressBar,
      fogLinkAddress: current.fogLinkAddress ?? "",
    });

    const importInput = el("input", { type: "file", hidden: "hidden" }) as HTMLInputElement;
    importInput.accept = ".cfbackup";
    importInput.addEventListener("change", () => {
      const file = importInput.files?.[0];
      importInput.value = "";
      if (!file) return;
      void (async () => {
        let data: number[];
        try {
          data = Array.from(new Uint8Array(await file.arrayBuffer()));
        } catch (cause) {
          shell.toast(errorMessage(cause), true);
          return;
        }
        // ImportBackup_Click: pick file, ask password, confirm merge count,
        // apply, then reload the controls from the imported settings.
        openBackupPasswordDialog(shell, false, (password) => {
          void (async () => {
            try {
              const preview = await shell.api.previewSettingsBackup(data, password);
              openDialog("Import encrypted backup", (confirmBody, confirmClose) => {
                confirmBody.append(
                  el("p", {}, [
                    `Ready to import this backup. This will replace current settings, saved shares, and provider proxy rules, then merge ${preview.accountCount} account(s) (matching IDs are updated).`,
                  ]),
                  el("p", { class: "muted" }, [
                    "Local folder paths from the backup will be restored as saved. If a folder no longer exists, review it in the main window after import.",
                  ]),
                  el("p", { class: "muted" }, [
                    "Choose Cancel to keep your current setup unchanged.",
                  ]),
                  el("div", { class: "dialog-footer" }, [
                    el("span", { class: "spacer" }),
                    button("Cancel", "subtle", confirmClose),
                    button("Import backup", "primary", () => {
                      confirmClose();
                      void (async () => {
                        try {
                          const next = await shell.api.importSettingsBackup(data, password);
                          shell.setSnapshot(next);
                          shell.applyTheme(next.themeMode);
                          // The import replaces shares, the active share, the
                          // local folder and settings: repaint the main
                          // window behind the dialog, not just the snapshot.
                          try {
                            await shell.refreshMain();
                          } catch (cause) {
                            shell.toast(errorMessage(cause), true);
                          }
                          shell.toast(
                            "Backup imported. Settings and account list are now active. Review the local folder if its location changed.",
                          );
                          // Reopen from the imported snapshot even if the
                          // repaint failed: the old dialog's controls would
                          // otherwise save stale values over the import.
                          close();
                          openSettingsDialog(shell);
                        } catch (cause) {
                          shell.toast(errorMessage(cause), true);
                        }
                      })();
                    }),
                  ]),
                );
              }, { className: "small-dialog" });
            } catch (cause) {
              shell.toast(errorMessage(cause), true);
            }
          })();
        });
      })();
    });

    body.append(
      el("div", { class: "settings-root" }, [
        routeBar,
        tabsRoot,
        el("div", { class: "settings-footer" }, [
          button("Export backup", "subtle", () => {
            void (async () => {
              try {
                // ExportBackup_Click persists the controls before capturing.
                const saved = await shell.api.saveSettings(collect());
                shell.setSnapshot({ ...shell.snapshot, settings: saved });
              } catch (cause) {
                shell.toast(errorMessage(cause), true);
                return;
              }
              openBackupPasswordDialog(shell, true, (password) => {
                void (async () => {
                  try {
                    const bytes = await shell.api.exportSettingsBackup(password);
                    const blob = new Blob([new Uint8Array(bytes)], {
                      type: "application/octet-stream",
                    });
                    const url = URL.createObjectURL(blob);
                    const link = document.createElement("a");
                    link.href = url;
                    const stamp = new Date().toISOString().slice(0, 10).replace(/-/g, "");
                    link.download = `CloudFolderBrowser-backup-${stamp}.cfbackup`;
                    link.click();
                    URL.revokeObjectURL(url);
                    shell.toast("Encrypted backup exported successfully.");
                  } catch (cause) {
                    shell.toast(errorMessage(cause), true);
                  }
                })();
              });
            })();
          }),
          button("Import backup", "subtle", () => importInput.click()),
          el("span", { class: "spacer" }),
          button("Done", "primary", () => {
            void (async () => {
              try {
                const saved = await shell.api.saveSettings(collect());
                shell.setSnapshot({ ...shell.snapshot, settings: saved });
                close();
              } catch (error) {
                shell.toast(errorMessage(error), true);
              }
            })();
          }),
          importInput,
        ]),
      ]),
    );
  }, { wide: true, className: "settings-dialog" });
}
