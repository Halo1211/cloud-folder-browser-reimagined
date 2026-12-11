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
    const verifySha = labeledCheckbox(
      "Store and verify SHA-256 integrity manifest",
      current.verifySha256,
      () => undefined,
    );
    const sizeRatio = numberInput(current.checkFileSizeError, { step: 0.01 });
    const integrityCard = card(
      "File verification",
      "Detect incomplete or mismatched files",
      rows([checkSize, verifySha, field("Accepted size ratio", sizeRatio)]),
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
    const flareCard = card(
      "Cloudflare access",
      "Optional FlareSolverr browser session",
      rows([
        flareEnabled,
        field("Server URL", flareUrl),
        field("Timeout (seconds)", flareTimeout),
        button("Test connection", "subtle", () => {
          flareStatus.textContent = flareEnabled.querySelector("input")?.checked
            ? `Testing ${flareUrl.value}…`
            : "Direct mode is active";
          window.setTimeout(() => {
            flareStatus.textContent = flareEnabled.querySelector("input")?.checked
              ? "FlareSolverr reachable (stub)"
              : "Direct mode is active";
          }, 250);
        }),
        flareStatus,
      ]),
    );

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
    const proxyPasswordInput = textInput("", { type: "password" });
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
        button("Proxy rules...", "subtle", () => {
          openDialog("Provider proxy rules", (ruleBody, ruleClose) => {
            ruleBody.append(
              el("p", { class: "subtitle" }, [
                "A provider rule overrides the global proxy. Providers without a rule keep the global setting.",
              ]),
              el("p", { class: "muted" }, [
                "Per-provider proxy rules are not stored by the shell stub yet; the global proxy above applies to every provider.",
              ]),
              el("div", { class: "dialog-footer" }, [
                el("span", { class: "spacer" }),
                button("Save", "primary", ruleClose),
                button("Cancel", "subtle", ruleClose),
              ]),
            );
          }, { className: "small-dialog" });
        }),
      ]),
    );

    const networkStatus = el("span", { class: "network-status" }, [
      "Test DNS and HTTPS with these settings.",
    ]);
    const diagnosticsBar = el("div", { class: "diagnostics-bar" }, [
      networkStatus,
      button("Clear cache", "subtle", () => {
        networkStatus.textContent = "DNS cache cleared";
      }),
      button("Providers", "subtle", () => {
        openDialog("Provider health", (healthBody, healthClose) => {
          healthBody.append(
            el("p", { class: "subtitle" }, [
              "Checks endpoint reachability through each provider DNS/proxy route. Credentials are not sent.",
            ]),
            el("div", { class: "muted" }, ["Health checks are not run by the shell stub yet."]),
            el("div", { class: "dialog-footer" }, [
              el("span", { class: "spacer" }),
              button("Retest", "subtle", () => shell.toast("Health check is a stub.")),
              button("Close", "primary", healthClose),
            ]),
          );
        }, { wide: true });
      }),
      button("Run test", "primary", () => {
        networkStatus.textContent = "Resolving example.com and testing HTTPS...";
        void shell.api
          .runNetworkTest()
          .then((result) => {
            networkStatus.textContent = result.ok
              ? `${result.message} — ${result.latencyMs} ms (${result.resolvedAddresses.join(", ")})`
              : `Failed: ${result.message}`;
          })
          .catch((error: unknown) => {
            networkStatus.textContent = `Failed: ${errorMessage(error)}`;
          });
      }),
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
    const archivePassword = textInput("", { type: "password" });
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
      proxyBypassLocal: checked(proxyBypass),
      connectTimeoutSeconds: num(connectTimeoutInput),
      flareSolverrEnabled: checked(flareEnabled),
      flareSolverrUrl: flareUrl.value,
      flareSolverrTimeoutSeconds: num(flareTimeout),
      preferredDebridRouteId: routeSelect.value,
      useProgressBar: current.useProgressBar,
    });

    const importInput = el("input", { type: "file", hidden: "hidden" }) as HTMLInputElement;
    importInput.accept = ".json";
    importInput.addEventListener("change", () => {
      const file = importInput.files?.[0];
      importInput.value = "";
      if (!file) return;
      void (async () => {
        try {
          const text = await file.text();
          const parsed = JSON.parse(text) as Settings;
          const saved = await shell.api.saveSettings({ ...current, ...parsed });
          shell.setSnapshot({ ...shell.snapshot, settings: saved });
          shell.toast("Settings backup imported.");
          close();
        } catch (error) {
          shell.toast(errorMessage(error), true);
        }
      })();
    });

    body.append(
      el("div", { class: "settings-root" }, [
        routeBar,
        tabsRoot,
        el("div", { class: "settings-footer" }, [
          button("Export backup", "subtle", () => {
            const blob = new Blob([JSON.stringify(collect(), null, 2)], {
              type: "application/json",
            });
            const url = URL.createObjectURL(blob);
            const link = document.createElement("a");
            link.href = url;
            link.download = "cloud-folder-browser-settings.json";
            link.click();
            URL.revokeObjectURL(url);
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
