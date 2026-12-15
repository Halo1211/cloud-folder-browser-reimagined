// MainForm (ModernUi layout): header bar, Cloud share / Local folder
// source cards, filter bar, Cloud files / Local files panes and the
// compare/status bar — in the same order and with the same labels as
// MainForm.Designer.cs + MainForm.ModernUi.cs.

import { isTauri } from "../api";
import { FileTreeView } from "../components/tree";
import { changedOnlyTree } from "../changedOnly";
import { openUrl } from "@tauri-apps/plugin-opener";
import { LatestRequest } from "../latestRequest";
import { errorMessage, type Shell } from "../context";
import { button, el, labeledCheckbox, openDialog, textInput } from "../dom";
import { formatSelected, parseIsoDate } from "../format";
import type { Share, ThemeMode } from "../types";
import { APP_VERSION } from "../version";
import { openAccountsDialog } from "./accounts";
import { openDownloadHistoryDialog } from "./downloadHistory";
import { openFogLinkDialog } from "./smallDialogs";
import { openSettingsDialog } from "./settings";
import { openSyncPreviewDialog } from "./syncPreview";
import { openSyncResultsDialog } from "./syncResults";
import { renderWindowTitlebar } from "./windowTitlebar";

function activeShare(snapshot: Shell["snapshot"]): Share | undefined {
  return snapshot.shares.find((share) => share.id === snapshot.activeShareId);
}

export function finishShareLoad(
  shareSelect: Pick<HTMLSelectElement, "disabled">,
  connectButton: Pick<HTMLButtonElement, "disabled"> | null,
  compareButton: Pick<HTMLButtonElement, "disabled"> | null,
  setBusy: (active: boolean) => void,
): void {
  shareSelect.disabled = false;
  if (connectButton) connectButton.disabled = false;
  if (compareButton) compareButton.disabled = false;
  setBusy(false);
}

export function describeShareLoadFailure(
  share: Pick<Share, "name">,
  cause: unknown,
  activeShareName?: string,
): string {
  const raw = errorMessage(cause);
  const lower = raw.toLowerCase();
  let reason = "The share could not be loaded.";
  let action = "Choose Fix link to review the saved link, or select the share again to retry.";
  if (lower.includes("expired") || lower.includes("unavailable") || lower.includes("not found")) {
    reason = "The link is unavailable or expired.";
    action = "Choose Fix link to correct the saved key, or select a different share.";
  } else if (lower.includes("timed out") || lower.includes("timeout")) {
    reason = "The connection timed out.";
    action = "Check your network, DNS, or proxy settings, then select the share again to retry.";
  } else if (lower.includes("invalid") || lower.includes("malformed")) {
    reason = "The share key or URL is invalid.";
    action = "Choose Fix link to correct the saved key, then select the share again.";
  } else if (
    lower.includes("denied") ||
    lower.includes("credential") ||
    lower.includes("password") ||
    lower.includes("unauthor") ||
    lower.includes("forbidden") ||
    lower.includes("access")
  ) {
    reason = "Access was denied.";
    action = "Check credentials or the password, then select the share again.";
  }
  const activeNote =
    activeShareName && activeShareName !== share.name
      ? ` The currently loaded share "${activeShareName}" remains active.`
      : "";
  return `Could not open "${share.name}". ${reason} ${action}${activeNote}`;
}

/**
 * WinForms DateTimePicker with CustomFormat "yyyy-MM-dd" (ModernUi
 * BuildFilterBar): a white edit box always showing yyyy-MM-dd plus the
 * drop-down calendar button. A native input[type=date] formats by the
 * browser locale (MM/DD/YYYY in en-US), so the visible part is a text
 * box and the native picker sits invisibly over the chevron button;
 * both stay in sync and getValue() only reports valid yyyy-MM-dd text.
 */
function createDateField(
  initialValue: string,
  ariaLabel: string,
  onCommit: () => void,
): { element: HTMLElement; getValue: () => string } {
  const textInput = el("input", {
    type: "text",
    class: "date-text",
    "aria-label": ariaLabel,
    autocomplete: "off",
    spellcheck: "false",
  }) as HTMLInputElement;
  textInput.value = initialValue;
  const nativeInput = el("input", {
    type: "date",
    class: "date-native",
    "aria-label": `${ariaLabel} calendar`,
    tabindex: "-1",
  }) as HTMLInputElement;
  nativeInput.value = initialValue;

  const validValue = (): string => parseIsoDate(textInput.value);
  const syncFromText = (): void => {
    const value = validValue();
    if (value !== "") nativeInput.value = value;
    onCommit();
  };
  textInput.addEventListener("input", syncFromText);
  textInput.addEventListener("change", syncFromText);
  nativeInput.addEventListener("change", () => {
    textInput.value = nativeInput.value;
    onCommit();
  });

  const element = el("div", { class: "date-field" }, [
    textInput,
    el("span", { class: "date-chevron", "aria-hidden": "true" }),
    nativeInput,
  ]);
  return { element, getValue: validValue };
}

export function renderMainWindow(shell: Shell): HTMLElement {
  const snapshot = shell.snapshot;
  const root = el("div", { class: "main-window" });
  root.append(renderWindowTitlebar());

  // ---- Header (BuildHeader): title, version, actions, theme combo ----
  const header = el("div", { class: "app-header" });
  header.append(el("div", { class: "app-title" }, ["Cloud Folder Browser"]));
  const version = el(
    "button",
    { type: "button", class: "version-link", title: snapshot.repositoryUrl },
    // package.json version (mirrors the C# csproj <Version>), never mock data.
    [`v ${APP_VERSION}`],
  );
  version.addEventListener("click", () => {
    void openUrl(snapshot.repositoryUrl).catch((cause: unknown) =>
      shell.toast(errorMessage(cause), true),
    );
  });
  header.append(version);

  const openListInput = el("input", { type: "file", hidden: "hidden" }) as HTMLInputElement;
  openListInput.accept = ".txt,.json";
  openListInput.addEventListener("change", () => {
    void (async () => {
      const file = openListInput.files?.[0];
      openListInput.value = "";
      if (!file) return;
      try {
        const content = await file.text();
        // Shares file format (Save list): one "name<TAB>key" line per share.
        // A JSON snapshot is accepted too and its shares are imported.
        const shares: Share[] = [];
        const trimmed = content.trim();
        if (trimmed.startsWith("{")) {
          const parsed = JSON.parse(trimmed) as { shares?: Share[] };
          for (const share of parsed.shares ?? []) {
            if (!share || typeof share.key !== "string" || share.key.trim() === "") {
              throw new Error("The share list contains an entry without a link.");
            }
            shares.push(share);
          }
        } else {
          for (const line of trimmed.split(/\r?\n/)) {
            if (line.trim() === "") continue;
            const tab = line.indexOf("\t");
            shares.push({
              id: `share-${Date.now().toString(36)}-${shares.length}`,
              name: tab >= 0 ? line.slice(0, tab) : line.trim(),
              provider: "",
              key: tab >= 0 ? line.slice(tab + 1).trim() : line.trim(),
              createdUtc: new Date().toISOString(),
            });
          }
        }
        let imported = 0;
        try {
          for (const share of shares) {
            await shell.api.saveShare(share);
            imported += 1;
          }
        } finally {
          // Even a partial import changed backend state; repaint before
          // reporting the error so the share dropdown matches it.
          if (imported > 0) await shell.refreshMain();
        }
        shell.toast(`Opened list with ${shares.length} share(s).`);
      } catch (error) {
        shell.toast(errorMessage(error), true);
      }
    })();
  });

  header.append(
    button("Open list", "ghost", () => openListInput.click(), "header-btn"),
    button("Save list", "ghost", () => {
      const lines = shell.snapshot.shares.map((share) => `${share.name}\t${share.key}`);
      const blob = new Blob([lines.join("\n")], { type: "text/plain" });
      const url = URL.createObjectURL(blob);
      const link = document.createElement("a");
      link.href = url;
      link.download = "cloud-folder-browser-shares.txt";
      link.click();
      URL.revokeObjectURL(url);
      shell.toast("Share list saved.");
    }, "header-btn"),
    button("FogLink", "ghost", () => openFogLinkDialog(shell), "header-btn"),
    button("Settings", "ghost", () => openSettingsDialog(shell), "header-btn"),
    button("Accounts", "primary", () => openAccountsDialog(shell), "accounts-btn"),
  );

  const themeSelect = el("select", {
    class: "input select theme-select",
    "aria-label": "Theme",
  }) as HTMLSelectElement;
  for (const mode of ["System", "Light", "Dark"] satisfies ThemeMode[]) {
    const option = document.createElement("option");
    option.value = mode;
    option.textContent = mode;
    if (mode === snapshot.themeMode) option.selected = true;
    themeSelect.append(option);
  }
  themeSelect.addEventListener("change", () => {
    const previous = shell.snapshot.themeMode;
    const mode = themeSelect.value as ThemeMode;
    shell.setSnapshot({
      ...shell.snapshot,
      themeMode: mode,
      settings: { ...shell.snapshot.settings, themeMode: mode },
    });
    shell.applyTheme(mode);
    // Serialize saves: two in-flight requests can persist out of order.
    themeSelect.disabled = true;
    void shell.api.setThemeMode(mode)
      .catch((error: unknown) => {
        themeSelect.value = previous;
        shell.setSnapshot({
          ...shell.snapshot,
          themeMode: previous,
          settings: { ...shell.snapshot.settings, themeMode: previous },
        });
        shell.applyTheme(previous);
        shell.toast(errorMessage(error), true);
      })
      .finally(() => {
        themeSelect.disabled = false;
      });
  });
  header.append(themeSelect, openListInput);
  root.append(header);

  // ---- Source bar (BuildSourceBar) ----
  const shareSelect = el("select", {
    class: "input select",
    "aria-label": "Saved cloud shares",
  }) as HTMLSelectElement;
  const keyInput = textInput("", { readonly: true });
  keyInput.setAttribute("aria-label", "Public folder key");
  // Assigned when the "Delete" button is built below; fillShares runs
  // before that on first paint, hence the undefined guard.
  let deleteShareButton: HTMLButtonElement | undefined;
  let editShareButton: HTMLButtonElement | undefined;
  let pendingShareEdit: Share | undefined;

  const fillShares = (): void => {
    shareSelect.replaceChildren();
    for (const share of shell.snapshot.shares) {
      const option = document.createElement("option");
      option.value = share.id;
      option.textContent = share.name;
      if (share.id === shell.snapshot.activeShareId) option.selected = true;
      shareSelect.append(option);
    }
    const active = activeShare(shell.snapshot);
    keyInput.value = active?.key ?? "";
    // MainForm.UpdatePublicFoldersSetting: Delete is disabled while only
    // one share remains (the grey/disabled look in the original
    // screenshot, where a single example share exists).
    if (deleteShareButton) {
      deleteShareButton.disabled = shell.snapshot.shares.length <= 1;
    }
    if (editShareButton) editShareButton.textContent = pendingShareEdit ? "Fix link" : "Edit";
  };
  fillShares();

  const shareLoadRequests = new LatestRequest();
  let connectButton: HTMLButtonElement | null = null;
  const restoreAfterShareFailure = (attempted: Share | undefined, error: unknown): void => {
    pendingShareEdit = attempted;
    fillShares();
    const active = activeShare(shell.snapshot);
    shell.setCompareStatus(
      active ? `Still showing "${active.name}". The requested share did not load.` : "The share did not load.",
      100,
    );
    shell.toast(
      describeShareLoadFailure(attempted ?? { name: "selected share" }, error, active?.name),
      true,
    );
  };

  shareSelect.addEventListener("change", () => {
    const attempted = shell.snapshot.shares.find((share) => share.id === shareSelect.value);
    const generation = shareLoadRequests.begin();
    comparisonRequests.begin();
    shareSelect.disabled = true;
    if (connectButton) connectButton.disabled = true;
    if (compareButton) compareButton.disabled = true;
    void (async () => {
      try {
        const next = await shell.api.selectShare(shareSelect.value);
        if (!shareLoadRequests.isCurrent(generation)) return;
        comparisonRequests.begin();
        shell.setSnapshot(next);
        pendingShareEdit = undefined;
        fillShares();
        refreshTrees();
        shell.setCompareStatus(`Connected to ${activeShare(next)?.name ?? ""}`, 100);
      } catch (error) {
        if (shareLoadRequests.isCurrent(generation)) {
          restoreAfterShareFailure(attempted, error);
        }
      } finally {
        if (shareLoadRequests.isCurrent(generation)) {
          finishShareLoad(shareSelect, connectButton, compareButton, (active) =>
            shell.setBusy(active),
          );
        }
      }
    })();
  });

  const openShareEditor = (existing: Share | null): void => {
    openDialog(existing ? "Edit link" : "Add link", (body, close) => {
      const nameInput = textInput(existing?.name ?? "");
      const urlInput = textInput(existing?.key ?? "");
      body.append(
        el("div", { class: "field-stack" }, [
          el("label", { class: "field-label" }, ["Name"]),
          nameInput,
        ]),
        el("div", { class: "field-stack" }, [
          el("label", { class: "field-label" }, ["URL"]),
          urlInput,
        ]),
      );
      const save = button("Save", "primary", () => {
        if (save.disabled) return;
        save.disabled = true;
        void (async () => {
          try {
            const share: Share = {
              id: existing?.id ?? `share-${Date.now().toString(36)}`,
              name: nameInput.value,
              provider: existing?.provider ?? "",
              key: urlInput.value,
              createdUtc: existing?.createdUtc ?? new Date().toISOString(),
            };
            shell.setSnapshot({ ...shell.snapshot, shares: await shell.api.saveShare(share) });
            pendingShareEdit = undefined;
            // save_share clears the loaded remote folder, comparison and
            // plan, so repaint the trees from the fresh snapshot too.
            await shell.refreshMain();
            close();
          } catch (error) {
            save.disabled = false;
            shell.toast(errorMessage(error), true);
          }
        })();
      });
      body.append(
        el("div", { class: "dialog-footer" }, [
          el("span", { class: "spacer" }),
          button("Cancel", "subtle", close),
          save,
        ]),
      );
    }, { className: "small-dialog" });
  };

  // Grey subtle button like Add/Edit — and disabled (muted text) while
  // a single share remains (fillShares / UpdatePublicFoldersSetting).
  // In the original screenshot this is the disabled grey "Delete";
  // it must not be the red danger-subtle of the dialogs.
  deleteShareButton = button("Delete", "subtle", () => {
    const target = activeShare(shell.snapshot);
    if (!target) return;
    openDialog("Delete share", (body, close) => {
      body.append(el("p", {}, [
        `Delete "${target.name}"? The saved public folder key will be removed.`,
      ]));
      body.append(
        el("div", { class: "dialog-footer" }, [
          el("span", { class: "spacer" }),
          button("Cancel", "subtle", close),
          button("Delete", "danger", () => {
            void (async () => {
              try {
                shell.setSnapshot({
                  ...shell.snapshot,
                  shares: await shell.api.deleteShare(target.id),
                });
                // delete_share clears the loaded remote folder, comparison
                // and plan, so repaint the trees from the fresh snapshot.
                pendingShareEdit = undefined;
                await shell.refreshMain();
                close();
              } catch (error) {
                shell.toast(errorMessage(error), true);
              }
            })();
          }),
        ]),
      );
    }, { className: "small-dialog" });
  });
  deleteShareButton.disabled = shell.snapshot.shares.length <= 1;

  connectButton = button("Connect", "primary", () => {
    void (async () => {
      const attempted = shell.snapshot.shares.find((share) => share.id === shareSelect.value);
      const generation = shareLoadRequests.begin();
      comparisonRequests.begin();
      shell.setBusy(true, "Loading cloud folder…");
      if (connectButton) connectButton.disabled = true;
      shareSelect.disabled = true;
      if (compareButton) compareButton.disabled = true;
      try {
        const next = await shell.api.selectShare(shareSelect.value);
        if (!shareLoadRequests.isCurrent(generation)) return;
        comparisonRequests.begin();
        shell.setSnapshot(next);
        pendingShareEdit = undefined;
        fillShares();
        cloudTree.setData(
          changedOnlyTree(
            next.cloudTree,
            next.comparison,
            onlyChangedCheck.querySelector("input")?.checked ?? true,
          ),
        );
        shell.setCompareStatus(
          `Connected to ${activeShare(next)?.name ?? "cloud share"}`,
          100,
        );
      } catch (error) {
        if (shareLoadRequests.isCurrent(generation)) {
          restoreAfterShareFailure(attempted, error);
        }
      } finally {
        if (shareLoadRequests.isCurrent(generation)) {
          finishShareLoad(shareSelect, connectButton, compareButton, (active) =>
            shell.setBusy(active),
          );
        }
      }
    })();
  });
  editShareButton = button("Edit", "subtle", () => {
    openShareEditor(pendingShareEdit ?? activeShare(shell.snapshot) ?? null);
  });
  const cloudSection = el("section", { class: "section" }, [
    el("div", { class: "section-title" }, ["Cloud share"]),
    el("div", { class: "section-body" }, [
      el("div", { class: "share-row" }, [
        shareSelect,
        button("Add", "subtle", () => openShareEditor(null)),
        editShareButton,
        deleteShareButton,
      ]),
      el("div", { class: "path-row" }, [
        keyInput,
        connectButton,
      ]),
    ]),
  ]);

  const localPathInput = textInput(snapshot.localFolderPath, { readonly: true });
  localPathInput.setAttribute("aria-label", "Local sync folder");
  const localSection = el("section", { class: "section local-section" }, [
    el("div", { class: "section-title" }, ["Local folder"]),
    el("div", { class: "section-body" }, [
      el("div", { class: "path-row" }, [
        localPathInput,
        button("Browse", "primary", () => {
          void (async () => {
            let path = "";
            if (isTauri()) {
              try {
                const { open } = await import("@tauri-apps/plugin-dialog");
                const picked = await open({
                  directory: true,
                  multiple: false,
                  defaultPath: shell.snapshot.localFolderPath,
                });
                if (typeof picked === "string") path = picked;
              } catch {
                path = "";
              }
            }
            if (!path) {
              path = await new Promise<string>((resolve) => {
                openDialog("Select local folder", (body, close) => {
                  const input = textInput(shell.snapshot.localFolderPath);
                  body.append(
                    el("div", { class: "field-stack" }, [
                      el("label", { class: "field-label" }, ["Folder"]),
                      input,
                    ]),
                  );
                  body.append(
                    el("div", { class: "dialog-footer" }, [
                      el("span", { class: "spacer" }),
                      button("Cancel", "subtle", () => {
                        close();
                        resolve("");
                      }),
                      button("Open", "primary", () => {
                        const value = input.value;
                        close();
                        resolve(value);
                      }),
                    ]),
                  );
                }, { className: "small-dialog", onClose: () => resolve("") });
              });
            }
            if (!path.trim()) return;
            try {
              const next = await shell.api.selectLocalFolder(path);
              shell.setSnapshot(next);
              refreshTrees();
              localTree.setData(next.localTree);
              localPathInput.value = next.localFolderPath;
              shell.setCompareStatus(`Local folder: ${next.localFolderPath}`);
            } catch (error) {
              shell.toast(errorMessage(error), true);
            }
          })();
        }),
      ]),
    ]),
  ]);

  const sourceBar = el("div", { class: "source-bar" }, [
    cloudSection,
    el("div"),
    localSection,
  ]);
  root.append(sourceBar);

  // ---- Filter bar (BuildFilterBar) ----
  const filterInput = textInput("", {
    placeholder: "Search cloud files by name",
  });
  filterInput.className = "input filter-input";
  filterInput.setAttribute("aria-label", "Search cloud files by name");
  // yyyy-MM-dd fields (see createDateField); refreshTrees is hoisted.
  const fromField = createDateField("2012-01-01", "Modified from", () =>
    refreshTrees(),
  );
  const toField = createDateField(
    new Date().toISOString().slice(0, 10),
    "Modified to",
    () => refreshTrees(),
  );
  const flatCheck = labeledCheckbox("Flat list", false, () => refreshTrees());
  const selectedLabel = el("span", { class: "selected-label" }, [
    formatSelected(0, 0),
  ]);

  const filterBar = el("div", { class: "filter-bar" }, [
    filterInput,
    el("span", { class: "filter-label" }, ["From"]),
    fromField.element,
    el("span", { class: "filter-label" }, ["To"]),
    toField.element,
    flatCheck,
    selectedLabel,
  ]);
  root.append(filterBar);

  // ---- File workspace (BuildFileWorkspace) ----
  const cloudTree = new FileTreeView({
    checkboxes: true,
    flat: false,
    filter: "",
    fromDate: "",
    toDate: "",
    contextMenu: "cloud",
    onCheckChanged: (files, bytes) => {
      selectedLabel.textContent = formatSelected(bytes, files);
    },
  });
  const localTree = new FileTreeView({
    checkboxes: false,
    flat: false,
    filter: "",
    fromDate: "",
    toDate: "",
    contextMenu: "local",
    onOpenFolder: () => {
      // MainForm.openFolder_menuItem_Click: shell-open the sync folder.
      const path = shell.snapshot.localFolderPath;
      if (path === "") return;
      void shell.api
        .openFolder(path)
        .catch((cause: unknown) => shell.toast(errorMessage(cause), true));
    },
    onRefreshFolder: () => {
      void shell.api.refreshLocalFolder().then((next) => {
        shell.setSnapshot(next);
        refreshTrees();
        localTree.setData(next.localTree);
        localPathInput.value = next.localFolderPath;
      }).catch((cause: unknown) => shell.toast(errorMessage(cause), true));
    },
  });

  const cloudPane = el("section", { class: "file-pane" }, [
    el("div", { class: "pane-title" }, ["Cloud files"]),
    cloudTree.element,
  ]);
  const localPane = el("section", { class: "file-pane" }, [
    el("div", { class: "pane-title" }, ["Local files"]),
    localTree.element,
  ]);
  root.append(
    el("div", { class: "file-workspace" }, [cloudPane, el("div"), localPane]),
  );

  // ---- Compare / status bar (BuildCompareBar) ----
  const statusLabel = el("span", { class: "comparison-status" }, [
    "Choose a cloud share and local folder",
  ]);
  const statusFill = el("div", { class: "progress-fill" });
  statusFill.style.width = "0%";
  const statusBar = el("div", { class: "progress compare-progress" }, [statusFill]);

  const progressOverlayCheck = labeledCheckbox(
    "Progress overlay",
    shell.snapshot.settings.useProgressBar,
    () => undefined,
  );
  const overlayCheckboxInput = progressOverlayCheck.querySelector("input");
  const onlyChangedCheck = labeledCheckbox(
    "Only changed files",
    true,
    () => refreshTrees(),
  );
  const onlyChangedInput = onlyChangedCheck.querySelector("input") as HTMLInputElement;

  // Bound here because the checkboxes/trees are referenced from closures
  // created above (Connect, refresh).
  function refreshTrees(): void {
    const flatInput = filterBar.querySelector(
      ".check input",
    ) as HTMLInputElement | null;
    const flat = flatInput ? flatInput.checked : false;
    cloudTree.setOptions({
      flat,
      filter: filterInput.value.trim().toLowerCase(),
      fromDate: fromField.getValue(),
      toDate: toField.getValue(),
    });
    cloudTree.setData(
      changedOnlyTree(
        shell.snapshot.cloudTree,
        shell.snapshot.comparison,
        onlyChangedInput ? onlyChangedInput.checked : true,
      ),
      { preserveChecks: true, preserveExpanded: true },
    );
    localTree.setOptions({ flat: false, filter: "", fromDate: "", toDate: "" });
  }
  filterInput.addEventListener("input", refreshTrees);

  const comparisonRequests = new LatestRequest();
  const compareButton = button("Compare folders", "primary", () => {
      const selectedPaths = cloudTree.checkedFilePaths();
      if (selectedPaths.length === 0) {
        shell.setCompareStatus("No files selected", 100);
        return;
      }
      const generation = comparisonRequests.begin();
      compareButton.disabled = true;
      shell.setBusy(true, "Preparing comparison…");
      shell.setCompareStatus("Preparing comparison.", 0);
      void (async () => {
        try {
          const rows = await shell.api.compareFolders(selectedPaths);
          if (!comparisonRequests.isCurrent(generation)) return;
          shell.setSnapshot({ ...shell.snapshot, comparison: rows });
          refreshTrees();
          shell.setBusy(false);
          if (rows.length === 0) {
            shell.setCompareStatus("Everything is up to date", 100);
            return;
          }
          openSyncPreviewDialog(shell, rows, (saved) => {
            shell.setSnapshot({ ...shell.snapshot, comparison: saved });
            refreshTrees();
            const transfers = saved.filter((row) => row.action !== "Skip").length;
            const skipped = saved.length - transfers;
            shell.setCompareStatus(
              `${transfers} transfer(s), ${skipped} skipped`,
              100,
            );
            openSyncResultsDialog(shell);
          });
        } catch (error) {
          if (comparisonRequests.isCurrent(generation)) {
            shell.setBusy(false);
            shell.toast(errorMessage(error), true);
          }
        } finally {
          if (comparisonRequests.isCurrent(generation)) compareButton.disabled = false;
        }
      })();
    });
  const compareBar = el("div", { class: "compare-bar" }, [
    statusLabel,
    progressOverlayCheck,
    onlyChangedCheck,
    button("Download history", "primary", () =>
      openDownloadHistoryDialog(shell),
    ),
    button("Open results", "subtle", () => openSyncResultsDialog(shell)),
    compareButton,
    statusBar,
  ]);
  root.append(compareBar);

  // Shell callbacks wired by main.ts after mount.
  shell.setCompareStatus = (text: string, percentage?: number | null) => {
    statusLabel.textContent = text;
    if (percentage === null || percentage === undefined) {
      statusFill.className = "progress-fill indeterminate";
      statusFill.style.width = "";
    } else {
      statusFill.className = "progress-fill";
      statusFill.style.width = `${Math.min(100, Math.max(0, percentage))}%`;
    }
  };
  shell.refreshMain = async () => {
    const next = await shell.api.getSnapshot();
    shell.setSnapshot(next);
    fillShares();
    localPathInput.value = next.localFolderPath;
    themeSelect.value = next.themeMode;
    refreshTrees();
    localTree.setData(next.localTree);
    return undefined;
  };

  // Expose the overlay checkbox choice to setBusy via a data attribute the
  // shell reads (kept simple: main.ts queries the checkbox by label).
  root.dataset.progressOverlay = overlayCheckboxInput?.checked ? "on" : "off";
  progressOverlayCheck.addEventListener("change", () => {
    const enabled = overlayCheckboxInput?.checked ?? false;
    const previous = root.dataset.progressOverlay;
    root.dataset.progressOverlay = enabled ? "on" : "off";
    if (overlayCheckboxInput) overlayCheckboxInput.disabled = true;
    void shell.api.saveSettings({ ...shell.snapshot.settings, useProgressBar: enabled })
      .then((settings) => shell.setSnapshot({ ...shell.snapshot, settings }))
      .catch((cause: unknown) => {
        root.dataset.progressOverlay = previous ?? "off";
        if (overlayCheckboxInput) {
          overlayCheckboxInput.checked = previous === "on";
        }
        shell.toast(errorMessage(cause), true);
      })
      .finally(() => {
        if (overlayCheckboxInput) overlayCheckboxInput.disabled = false;
      });
  });

  refreshTrees();
  localTree.setData(snapshot.localTree);
  return root;
}
