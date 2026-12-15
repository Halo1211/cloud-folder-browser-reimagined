// SyncFilesForm ("Sync results"): Files to transfer tree on the left,
// Transfer actions panel on the right (summary, Flat file list, Download
// route, Export JDownloader links / Import to cloud storage /
// Download selected files, Transfer progress label + bars, Pause downloads)
// and — below the workspace — the transfer queue with progress, speed and
// ETA per job (the WinForms form shows the first four jobs as bars; the
// queue table renders every job).

import { FileTreeView } from "../components/tree";
import { errorMessage, type Shell } from "../context";
import { button, el, labeledCheckbox, openDialog } from "../dom";
import { formatCount, formatEta, formatSize, formatSpeed, progressPercent } from "../format";
import type { ComparisonRow, FileNode, TransferAction, TransferJob } from "../types";
import { openAccountsDialog } from "./accounts";
import { openSettingsDialog } from "./settings";

export interface TransferJobAction {
  action: TransferAction;
  label: string;
}

/**
 * The control actions a queue row validly offers for its status. Finished
 * rows (Completed/Failed/Skipped) have no live control left to pause,
 * resume, or cancel — recovery for them goes through download history.
 */
export function transferJobActions(
  job: Pick<TransferJob, "status">,
): TransferJobAction[] {
  switch (job.status) {
    case "Queued":
    case "Downloading":
      return [
        { action: "pause", label: "Pause" },
        { action: "cancel", label: "Cancel" },
      ];
    case "Paused":
      return [
        { action: "resume", label: "Resume" },
        { action: "cancel", label: "Cancel" },
      ];
    default:
      return [];
  }
}

/** Ids bulk-pause may act on: only queued/downloading jobs. */
export function pausableJobIds(
  jobs: readonly Pick<TransferJob, "id" | "status">[],
): string[] {
  return jobs
    .filter((job) => job.status === "Downloading" || job.status === "Queued")
    .map((job) => job.id);
}

function transferTree(rows: ComparisonRow[]): FileNode[] {
  const roots: FileNode[] = [];
  const folderByPath = new Map<string, FileNode>();
  const ensureFolder = (path: string): FileNode => {
    const existing = folderByPath.get(path);
    if (existing) return existing;
    const segments = path.split("/").filter((part) => part !== "");
    const name = segments[segments.length - 1] ?? path;
    const folder: FileNode = {
      id: `folder:${path}`,
      name,
      kind: "folder",
      createdUtc: "",
      modifiedUtc: "",
      sizeBytes: 0,
      checkState: "checked",
      children: [],
    };
    folderByPath.set(path, folder);
    if (segments.length <= 1) {
      roots.push(folder);
    } else {
      const parentPath = `/${segments.slice(0, -1).join("/")}`;
      const parent = ensureFolder(parentPath);
      parent.children = [...(parent.children ?? []), folder];
    }
    return folder;
  };
  for (const row of rows) {
    if (row.action === "Skip") continue;
    const slash = row.cloudPath.lastIndexOf("/");
    const dir = slash > 0 ? row.cloudPath.slice(0, slash) : "/";
    const file: FileNode = {
      id: row.id,
      // The backend only honours a renamed target for Rename rows; other
      // actions write the original file name, so show that.
      name: row.action === "Rename" ? row.targetName || row.fileName : row.fileName,
      kind: "file",
      createdUtc: row.createdUtc,
      modifiedUtc: row.modifiedUtc,
      sizeBytes: row.sizeBytes,
      checkState: "checked",
    };
    if (dir === "/") roots.push(file);
    else {
      const folder = ensureFolder(dir);
      folder.children = [...(folder.children ?? []), file];
    }
  }
  return roots;
}

export function openSyncResultsDialog(shell: Shell): void {
  void (async () => {
    let queue: TransferJob[];
    try {
      queue = await shell.api.listQueue();
    } catch (error) {
      shell.toast(errorMessage(error), true);
      return;
    }
    const rows = shell.snapshot.comparison;

    let stopProgress = (): void => undefined;
    openDialog("Sync results", (body, close) => {
      body.classList.add("sync-dialog-body");

      const headerRow = el("div", { class: "dialog-footer", style: "padding:0 0 10px" }, [
        el("span", { class: "dialog-title-text" }, ["Sync results"]),
        el("span", { class: "spacer" }),
        button("Settings", "subtle", () => {
          close();
          openSettingsDialog(shell);
        }),
      ]);
      body.append(headerRow);

      const summary = el("div", { class: "transfer-summary" });
      const updateSummary = (jobs: TransferJob[]): void => {
        const active = jobs.filter(
          (job) => job.status === "Downloading" || job.status === "Queued",
        ).length;
        const total = jobs.reduce((sum, job) => sum + job.totalBytes, 0);
        const done = jobs.reduce((sum, job) => sum + job.bytesDownloaded, 0);
        summary.textContent = jobs.length === 0
          ? "No files queued yet. Choose Download selected files to start."
          : `${jobs.length} job(s), ${active} active — ${formatSize(done)} of ${formatSize(total)} transferred`;
      };

      const tree = new FileTreeView({
        checkboxes: true,
        flat: false,
        filter: "",
        fromDate: "",
        toDate: "",
        contextMenu: "cloud",
      });
      tree.setData(transferTree(rows));

      const resultsPanel = el("section", { class: "results-panel" }, [
        el("div", { class: "pane-title" }, ["Files to transfer"]),
        tree.element,
      ]);
      const filterInput = el("input", {
        type: "text",
        class: "input",
        placeholder: "Filter files by name",
      }) as HTMLInputElement;
      filterInput.addEventListener("input", () => {
        tree.setOptions({ filter: filterInput.value.trim().toLowerCase() });
      });
      resultsPanel.append(
        el("div", { class: "results-filter" }, [filterInput]),
      );

      const progressLabel = el("div", { class: "muted" }, ["No transfer started yet"]);
      const progressList = el("div", { class: "progress-list" });
      const routeSelect = el("select", { class: "input select" }) as HTMLSelectElement;
      for (const route of shell.snapshot.routes) {
        const option = document.createElement("option");
        option.value = route.id;
        option.textContent = route.name;
        if (route.id === (shell.snapshot.settings.preferredDebridRouteId || "auto")) {
          option.selected = true;
        }
        routeSelect.append(option);
      }

      const actionPanel = el("section", { class: "action-panel" }, [
        el("div", { class: "pane-title" }, ["Transfer actions"]),
        summary,
        labeledCheckbox("Flat file list", false, (checked) =>
          tree.setOptions({ flat: checked }),
        ),
        el("div", { class: "section-label" }, ["Download route"]),
        routeSelect,
        button("Export JDownloader links", "subtle", () => {
          void shell.api
            .exportJDownloader()
            .then((path) => shell.toast(`JDownloader archive saved: ${path}`))
            .catch((error: unknown) => shell.toast(errorMessage(error), true));
        }),
        button("Import to cloud storage", "subtle", () => {
          // importMega_button_Click: checked files are imported into the
          // signed-in account of the share's provider; without one the
          // account manager opens instead. Confirmed with the C#
          // "{n} new files found. Size: {MB} MB. Download?" prompt.
          void (async () => {
            // The tree stores row ids; the import APIs expect cloud paths.
            const cloudPathById = new Map(rows.map((row) => [row.id, row.cloudPath]));
            const paths = tree
              .checkedFilePaths()
              .map((id) => cloudPathById.get(id))
              .filter((path): path is string => path !== undefined);
            if (paths.length === 0) {
              shell.toast("No files checked!");
              return;
            }
            let preview;
            try {
              preview = await shell.api.cloudImportPreview(paths);
            } catch (cause) {
              shell.toast(errorMessage(cause), true);
              return;
            }
            if (preview.provider === "None" || preview.needsAccount) {
              openAccountsDialog(shell);
              return;
            }
            const mb = Math.round(preview.totalBytes / 10_000) / 100;
            openDialog("Import to cloud storage", (confirmBody, confirmClose) => {
              confirmBody.append(
                el("p", {}, [
                  `${preview.fileCount} new files found. Size: ${mb} MB. Download?`,
                ]),
                el("div", { class: "dialog-footer" }, [
                  el("span", { class: "spacer" }),
                  button("No", "subtle", confirmClose),
                  button("Yes", "primary", () => {
                    confirmClose();
                    void shell.api
                      .importToCloudStorage(paths)
                      .then((result) => shell.toast(result.message || "Finished"))
                      .catch((cause: unknown) =>
                        shell.toast(errorMessage(cause), true),
                      );
                  }),
                ]),
              );
            }, { className: "small-dialog" });
          })();
        }),
        button("Download selected files", "primary", () => {
          void (async () => {
            try {
              const settings = await shell.api.saveSettings({
                ...shell.snapshot.settings,
                preferredDebridRouteId: routeSelect.value,
              });
              shell.setSnapshot({ ...shell.snapshot, settings });
              queue = await shell.api.startTransfers();
              renderQueue();
              progressLabel.textContent = `${queue.length} transfer(s) queued`;
              shell.setCompareStatus(`${queue.length} transfer(s) queued`, 0);
            } catch (error) {
              shell.toast(errorMessage(error), true);
            }
          })();
        }),
        el("div", { class: "section-label" }, ["Transfer progress"]),
        progressLabel,
        progressList,
        button("Pause downloads", "danger-subtle", () => {
          void (async () => {
            try {
              for (const id of pausableJobIds(queue)) {
                await shell.api.controlTransfer(id, "pause").catch(() => undefined);
              }
              queue = await shell.api.listQueue();
              renderQueue();
              progressLabel.textContent = "Downloads paused";
            } catch (error) {
              shell.toast(errorMessage(error), true);
            }
          })();
        }),
      ]);

      const workspace = el("div", { class: "sync-workspace" }, [
        resultsPanel,
        el("div"),
        actionPanel,
      ]);
      body.append(workspace);

      // Transfer queue table: progress / speed / ETA / route / segments.
      const queuePanel = el("section", { class: "queue-panel" }, [
        el("div", { class: "pane-title" }, ["Transfer queue"]),
      ]);
      const gridWrap = el("div", { class: "grid-wrap" });
      queuePanel.append(gridWrap);
      body.append(queuePanel);

      const renderQueue = (): void => {
        updateSummary(queue);
        progressList.replaceChildren();
        for (const job of queue.slice(0, 4)) {
          const pct = progressPercent(job.bytesDownloaded, job.totalBytes);
          const label = el("div", { class: "progress-item-label" }, [
            `${job.fileName} — ${pct.toFixed(1)}% · ${formatSpeed(job.bytesPerSecond)} · ETA ${formatEta(job.etaSeconds)} (${job.status})`,
          ]);
          const fill = el("div", { class: "progress-fill" });
          fill.style.width = `${pct}%`;
          const bar = el("div", { class: "progress" }, [fill]);
          progressList.append(el("div", { class: "progress-item" }, [label, bar]));
        }
        if (queue.length > 0) {
          const downloading = queue.find((job) => job.status === "Downloading");
          progressLabel.textContent = downloading
            ? `${downloading.fileName} — ${formatSpeed(downloading.bytesPerSecond)}, ETA ${formatEta(downloading.etaSeconds)}`
            : "No transfer started yet";
        }

        const table = el("table", { class: "grid" });
        const head = el("thead");
        head.append(
          el("tr", {}, [
            el("th", {}, ["File"]),
            el("th", {}, ["Status"]),
            el("th", { style: "width:170px" }, ["Progress"]),
            el("th", { style: "width:110px" }, ["Speed"]),
            el("th", { style: "width:80px" }, ["ETA"]),
            el("th", {}, ["Route"]),
            el("th", { style: "width:90px" }, ["Segments"]),
            el("th", { style: "width:150px" }, [""]),
          ]),
        );
        const tbody = el("tbody");
        for (const job of queue) {
          const pct = progressPercent(job.bytesDownloaded, job.totalBytes);
          const badgeClass =
            job.status === "Failed"
              ? "badge badge-failed"
              : job.status === "Completed"
                ? "badge badge-completed"
                : job.status === "Downloading"
                  ? "badge badge-downloading"
                  : "badge";
          const fill = el("div", { class: "progress-fill" });
          fill.style.width = `${pct}%`;
          const progressCell = el("td", {}, [
            el("div", { class: "progress", style: "height:12px" }, [fill]),
            `${pct.toFixed(1)}% (${formatCount(job.bytesDownloaded)} / ${formatCount(job.totalBytes)})`,
          ]);
          const actions = el("div", { class: "row-actions" });
          for (const { action, label } of transferJobActions(job)) {
            const btn = button(label, "subtle", () => {
              // Disable while the control call is in flight so a fast
              // second click cannot issue the same action twice.
              btn.disabled = true;
              void (async () => {
                try {
                  queue = await shell.api.controlTransfer(job.id, action);
                  renderQueue();
                } catch (error) {
                  btn.disabled = false;
                  shell.toast(errorMessage(error), true);
                }
              })();
            });
            actions.append(btn);
          }
          const tr = el("tr", {}, [
            el("td", { title: job.savePath }, [job.fileName]),
            el("td", {}, [el("span", { class: badgeClass }, [job.status])]),
            progressCell,
            el("td", {}, [formatSpeed(job.bytesPerSecond)]),
            el("td", {}, [formatEta(job.etaSeconds)]),
            el("td", {}, [job.routeName]),
            el("td", { class: "num" }, [String(job.segments)]),
            el("td", {}, [actions]),
          ]);
          if (job.error) tr.title = job.error;
          tbody.append(tr);
        }
        table.append(head, tbody);
        gridWrap.replaceChildren(table);
      };

      stopProgress = shell.api.onDownloadProgress((event) => {
        if (!body.isConnected) {
          stopProgress();
          return;
        }
        const job = queue.find((item) => item.id === event.jobId);
        if (!job) return;
        job.status = event.status;
        job.bytesDownloaded = event.bytesTransferred;
        job.totalBytes = event.totalBytes ?? job.totalBytes;
        job.bytesPerSecond = event.bytesPerSecond;
        job.etaSeconds = event.etaSeconds ?? 0;
        job.error = event.error;
        renderQueue();
      });
      renderQueue();
    }, { wide: true, className: "sync-results-dialog", onClose: () => stopProgress() });
  })();
}
