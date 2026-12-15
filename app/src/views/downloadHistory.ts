// DownloadManagerForm: "Persistent download history" grid
// (Status/Provider/Route/File/Local path/Bytes/Updated/Error) with
// Refresh / Clear completed / Open folder / Resume / retry / Close.

import { errorMessage, type Shell } from "../context";
import { button, el, openDialog } from "../dom";
import { formatCount, formatDateTime, parentDirectory } from "../format";
import { LatestRequest } from "../latestRequest";
import type { DownloadJobStatus, HistoryEntry } from "../types";

export type HistoryStatusFilter = "All" | DownloadJobStatus;

export interface HistoryFilter {
  status: HistoryStatusFilter;
  query: string;
}

/** Statuses offered by the history filter, in lifecycle order. */
export const HISTORY_STATUSES: DownloadJobStatus[] = [
  "Queued",
  "Downloading",
  "Paused",
  "Completed",
  "Skipped",
  "Failed",
];

export function filterHistoryEntries(
  entries: readonly HistoryEntry[],
  filter: HistoryFilter,
): HistoryEntry[] {
  const query = filter.query.trim().toLowerCase();
  return entries.filter(
    (entry) =>
      (filter.status === "All" || entry.status === filter.status) &&
      (query === "" || entry.fileName.toLowerCase().includes(query)),
  );
}

export type HistoryActionKind = "resume" | "retry" | "open-share" | "none";

export interface HistoryEntryAction {
  kind: HistoryActionKind;
  label: string;
  hint: string;
}

/**
 * Native MEGA history rows cannot be retried from the persisted URL alone:
 * the decryption metadata (key/IV/MAC) is not stored with the history entry
 * (backend `is_native_mega`). The view models expose the two markers that
 * survive serialization — the "MEGA" provider label and the
 * "MEGA native" route name.
 */
export function isNativeMegaHistoryEntry(entry: HistoryEntry): boolean {
  return (
    entry.provider === "MEGA" ||
    entry.routeName.trim().toLowerCase() === "mega native"
  );
}

/**
 * The one recovery action a history row offers. Mirrors the backend retry
 * gate (`retry_status_allowed`: Paused | Failed | Queued) and refuses
 * native MEGA rows with guidance to reopen the original share.
 */
export function historyEntryAction(entry: HistoryEntry): HistoryEntryAction {
  if (
    entry.status !== "Paused" &&
    entry.status !== "Failed" &&
    entry.status !== "Queued"
  ) {
    return {
      kind: "none",
      label: "—",
      hint: `${entry.fileName} is ${entry.status}; nothing to resume.`,
    };
  }
  if (isNativeMegaHistoryEntry(entry)) {
    return {
      kind: "open-share",
      label: "Open original share",
      hint: "MEGA history has no decryption metadata. Reopen the original share and compare again to retry this file.",
    };
  }
  if (entry.status === "Failed") {
    return {
      kind: "retry",
      label: "Retry",
      hint: entry.error || "Retry this download from history.",
    };
  }
  if (entry.bytesOnDisk > 0) {
    return {
      kind: "resume",
      label: "Resume",
      hint: `Resume from ${formatCount(entry.bytesOnDisk)} bytes already on disk.`,
    };
  }
  return {
    kind: "retry",
    label: "Retry",
    hint: "Nothing on disk yet; start this download again.",
  };
}

export interface HistorySelectionPartition {
  eligibleIds: string[];
  resumeIds: string[];
  retryIds: string[];
  blocked: HistoryEntry[];
  duplicateDestinationIds: string[];
}

function windowsDestinationKey(path: string): string {
  const normalized = path.trim().replace(/\//g, "\\");
  const isUnc = normalized.startsWith("\\\\");
  const isRooted = normalized.startsWith("\\");
  const drive = /^([a-z]:)(?:\\|$)/i.exec(normalized)?.[1];
  const segments = normalized.split("\\").filter(Boolean);
  const rootSegments = isUnc ? segments.slice(0, 2) : drive ? segments.slice(0, 1) : [];
  const remaining = segments.slice(rootSegments.length);
  const resolved: string[] = [];
  for (const segment of remaining) {
    if (segment === ".") continue;
    if (segment === "..") {
      if (resolved.length > 0 && resolved.at(-1) !== "..") resolved.pop();
      else if (!isRooted) resolved.push(segment);
      continue;
    }
    resolved.push(segment);
  }
  const root = isUnc
    ? `\\\\${rootSegments.join("\\")}`
    : drive
      ? `${drive}\\`
      : isRooted
        ? "\\"
        : "";
  return `${root}${resolved.join("\\")}`.toLowerCase();
}

/**
 * Splits a (possibly mixed) selection into the entries `retry_history`
 * will accept and the ones it would refuse, so the dialog never sends a
 * doomed batch and can explain what was skipped.
 */
export function partitionHistorySelection(
  entries: readonly HistoryEntry[],
  selectedIds: Iterable<string>,
): HistorySelectionPartition {
  const wanted = new Set(selectedIds);
  const eligibleIds: string[] = [];
  const resumeIds: string[] = [];
  const retryIds: string[] = [];
  const blocked: HistoryEntry[] = [];
  const duplicateDestinationIds: string[] = [];
  const seenDestinations = new Set<string>();
  for (const entry of entries) {
    if (!wanted.has(entry.id)) continue;
    const { kind } = historyEntryAction(entry);
    if (kind !== "resume" && kind !== "retry") {
      blocked.push(entry);
      continue;
    }
    const destination = windowsDestinationKey(entry.savePath);
    if (seenDestinations.has(destination)) {
      duplicateDestinationIds.push(entry.id);
      continue;
    }
    seenDestinations.add(destination);
    eligibleIds.push(entry.id);
    (kind === "resume" ? resumeIds : retryIds).push(entry.id);
  }
  return { eligibleIds, resumeIds, retryIds, blocked, duplicateDestinationIds };
}

export function historySelectionHint(partition: HistorySelectionPartition): string {
  const { resumeIds, retryIds, blocked, duplicateDestinationIds } = partition;
  if (
    resumeIds.length === 0 &&
    retryIds.length === 0 &&
    blocked.length === 0 &&
    duplicateDestinationIds.length === 0
  ) return "";
  const parts: string[] = [];
  if (resumeIds.length > 0) parts.push(`${resumeIds.length} can resume`);
  if (retryIds.length > 0) parts.push(`${retryIds.length} can retry`);
  if (duplicateDestinationIds.length > 0) {
    parts.push(`${duplicateDestinationIds.length} duplicate destination(s) omitted`);
  }
  if (blocked.length > 0) {
    const needsShare = blocked.filter((entry) => isNativeMegaHistoryEntry(entry)).length;
    parts.push(
      needsShare > 0
        ? `${blocked.length} cannot — reopen the original share for the MEGA item(s)`
        : `${blocked.length} cannot be resumed from history`,
    );
  }
  return `${parts.join("; ")}.`;
}

function statusBadgeClass(status: DownloadJobStatus): string {
  switch (status) {
    case "Failed":
      return "badge badge-failed";
    case "Completed":
      return "badge badge-completed";
    case "Downloading":
      return "badge badge-downloading";
    default:
      return "badge";
  }
}

/** Filter-dropdown options: every lifecycle status, zero counts included. */
export function historyStatusOptions(
  entries: readonly HistoryEntry[],
): Array<{ value: HistoryStatusFilter; label: string }> {
  const options: Array<{ value: HistoryStatusFilter; label: string }> = [
    { value: "All", label: `All statuses (${entries.length})` },
  ];
  for (const status of HISTORY_STATUSES) {
    const count = entries.filter((entry) => entry.status === status).length;
    options.push({ value: status, label: `${status} (${count})` });
  }
  return options;
}

export function openDownloadHistoryDialog(shell: Shell): void {
  openDialog("Download manager", (body, close) => {
    body.append(
      el("h2", {}, ["Persistent download history"]),
      el("p", { class: "subtitle" }, [
        "Interrupted HTTP downloads keep their .part file and can be resumed.",
      ]),
    );

    const statusSelect = el("select", {
      class: "input select",
      "aria-label": "History status",
    }) as HTMLSelectElement;
    const searchInput = el("input", {
      type: "text",
      class: "input",
      placeholder: "Search file name",
      "aria-label": "Search history by file name",
    }) as HTMLInputElement;
    const countLabel = el("span", { class: "muted" }, [""]);
    body.append(
      el("div", { class: "dialog-footer", style: "padding:0 0 10px" }, [
        el("span", {}, ["Status"]),
        statusSelect,
        searchInput,
        el("span", { class: "spacer" }),
        countLabel,
      ]),
    );

    const gridWrap = el("div", { class: "grid-wrap", style: "max-height:380px" });
    body.append(gridWrap);
    const selected = new Set<string>();
    let currentEntries: HistoryEntry[] = [];
    let retryInFlight = false;

    const selectionHint = el("div", { class: "muted", style: "padding-top:8px" }, [""]);
    const resumeButton = button("Resume / retry", "primary", () => {
      void (async () => {
        if (retryInFlight) return;
        const partition = partitionHistorySelection(currentEntries, selected);
        if (partition.eligibleIds.length === 0) {
          shell.toast(
            partition.blocked.some((entry) => isNativeMegaHistoryEntry(entry))
              ? "MEGA downloads cannot be resumed from history. Reopen the original share and compare again."
              : "Select a paused, failed, or queued download to resume or retry.",
            true,
          );
          return;
        }
        retryInFlight = true;
        resumeButton.disabled = true;
        try {
          const queue = await shell.api.retryHistory(partition.eligibleIds);
          shell.setSnapshot({ ...shell.snapshot, queue });
          for (const id of partition.eligibleIds) selected.delete(id);
          const skipped =
            partition.blocked.length > 0
              ? ` ${partition.blocked.length} selected item(s) were skipped because they cannot be resumed from history.`
              : "";
          const duplicateNote =
            partition.duplicateDestinationIds.length > 0
              ? ` ${partition.duplicateDestinationIds.length} duplicate destination(s) were omitted.`
              : "";
          const actionCounts = [
            partition.resumeIds.length > 0
              ? `${partition.resumeIds.length} resume`
              : "",
            partition.retryIds.length > 0
              ? `${partition.retryIds.length} retry`
              : "",
          ].filter(Boolean);
          shell.toast(
            `${actionCounts.join(" / ")} transfer(s) queued; ${queue.length} in queue.${duplicateNote}${skipped}`,
          );
          close();
        } catch (error) {
          shell.toast(errorMessage(error), true);
        } finally {
          retryInFlight = false;
          resumeButton.disabled = false;
        }
      })();
    });
    const openFolderButton = button("Open folder", "subtle", () => {
      // DownloadManagerForm.Open_Click: parent of the current row's
      // save path, opened with the shell (silent when nothing selected).
      const first = [...selected][0];
      const entry = currentEntries.find((item) => item.id === first);
      if (!entry) return;
      const directory = parentDirectory(entry.savePath);
      if (directory === "") return;
      void shell.api
        .openFolder(directory)
        .catch((cause: unknown) => shell.toast(errorMessage(cause), true));
    });

    const syncSelectionAffordance = (): void => {
      const partition = partitionHistorySelection(currentEntries, selected);
      const eligible = partition.eligibleIds.length;
      const actionLabel = [
        partition.resumeIds.length > 0 ? `Resume (${partition.resumeIds.length})` : "",
        partition.retryIds.length > 0 ? `Retry (${partition.retryIds.length})` : "",
      ].filter(Boolean);
      resumeButton.textContent = actionLabel.length > 0
        ? actionLabel.join(" / ")
        : "Resume / retry";
      resumeButton.disabled = retryInFlight || eligible === 0;
      resumeButton.title =
        eligible === 0 && selected.size > 0
          ? "None of the selected downloads can be resumed from history."
          : "Resume or retry the selected downloads.";
      const first = [...selected][0];
      const openEntry = currentEntries.find((item) => item.id === first);
      openFolderButton.disabled =
        !openEntry || parentDirectory(openEntry.savePath) === "";
      selectionHint.textContent = historySelectionHint(partition);
    };

    const render = (entries: HistoryEntry[]): void => {
      currentEntries = entries;
      const stillPresent = new Set(entries.map((entry) => entry.id));
      for (const id of [...selected]) {
        if (!stillPresent.has(id)) selected.delete(id);
      }
      // Rebuild status options with fresh counts, keeping the current pick.
      const previousStatus = statusSelect.value as HistoryStatusFilter;
      const options = historyStatusOptions(entries);
      statusSelect.replaceChildren();
      for (const option of options) {
        const node = document.createElement("option");
        node.value = option.value;
        node.textContent = option.label;
        statusSelect.append(node);
      }
      statusSelect.value = options.some((option) => option.value === previousStatus)
        ? previousStatus
        : "All";

      const filter: HistoryFilter = {
        status: statusSelect.value as HistoryStatusFilter,
        query: searchInput.value,
      };
      const visible = filterHistoryEntries(entries, filter);
      countLabel.textContent =
        filter.status === "All" && filter.query.trim() === ""
          ? `${entries.length} entr${entries.length === 1 ? "y" : "ies"}`
          : `${visible.length} of ${entries.length} shown`;

      const table = el("table", { class: "grid" });
      const head = el("thead");
      head.append(
        el("tr", {}, [
          el("th", { style: "width:28px" }, [""]),
          el("th", { style: "width:95px" }, ["Status"]),
          el("th", { style: "width:90px" }, ["Provider"]),
          el("th", { style: "width:125px" }, ["Route"]),
          el("th", { style: "width:190px" }, ["File"]),
          el("th", {}, ["Local path"]),
          el("th", { style: "width:105px", class: "num" }, ["Bytes"]),
          el("th", { style: "width:145px" }, ["Updated"]),
          el("th", { style: "width:210px" }, ["Error"]),
          el("th", { style: "width:150px" }, ["Action"]),
        ]),
      );
      const tbody = el("tbody");
      if (visible.length === 0) {
        tbody.append(
          el("tr", {}, [
            el("td", { colspan: "10" }, [
              entries.length === 0
                ? "No downloads in history yet."
                : "No history entries match this filter.",
            ]),
          ]),
        );
      }
      for (const entry of visible) {
        const checkbox = el("input", { type: "checkbox" }) as HTMLInputElement;
        checkbox.checked = selected.has(entry.id);
        checkbox.addEventListener("change", () => {
          if (checkbox.checked) selected.add(entry.id);
          else selected.delete(entry.id);
          syncSelectionAffordance();
        });
        const action = historyEntryAction(entry);
        const tr = el("tr", {}, [
          el("td", {}, [checkbox]),
          el("td", {}, [el("span", { class: statusBadgeClass(entry.status) }, [entry.status])]),
          el("td", {}, [entry.provider]),
          el("td", {}, [entry.routeName]),
          el("td", { title: entry.fileName }, [entry.fileName]),
          el("td", { title: entry.savePath }, [entry.savePath]),
          el("td", { class: "num" }, [formatCount(entry.bytesOnDisk)]),
          el("td", {}, [formatDateTime(entry.updatedUtc)]),
          el("td", { title: entry.error }, [entry.error]),
          el("td", { title: action.hint }, [action.label]),
        ]);
        tr.addEventListener("click", (event) => {
          if ((event.target as HTMLElement).tagName !== "INPUT") {
            const isSelected = selected.has(entry.id);
            if (isSelected) selected.delete(entry.id);
            else selected.add(entry.id);
            checkbox.checked = !isSelected;
            syncSelectionAffordance();
          }
        });
        tbody.append(tr);
      }
      table.append(head, tbody);
      gridWrap.replaceChildren(table);
      syncSelectionAffordance();
    };

    const applyFilter = (): void => render(currentEntries);
    statusSelect.addEventListener("change", applyFilter);
    searchInput.addEventListener("input", applyFilter);

    const historyRequests = new LatestRequest();
    const refresh = (): void => {
      const generation = historyRequests.begin();
      void shell.api
        .listHistory()
        .then((entries) => {
          if (historyRequests.isCurrent(generation)) render(entries);
        })
        .catch((error: unknown) => {
          if (historyRequests.isCurrent(generation)) {
            shell.toast(errorMessage(error), true);
          }
        });
    };
    refresh();

    body.append(
      selectionHint,
      el("div", { class: "dialog-footer" }, [
        el("span", { class: "spacer" }),
        button("Refresh", "subtle", refresh),
        button("Clear completed", "subtle", () => {
          // Invalidate any in-flight refresh so it cannot resurrect the
          // cleared rows when it resolves later.
          historyRequests.begin();
          void shell.api
            .clearCompletedHistory()
            .then((entries) => {
              const remaining = new Set(entries.map((entry) => entry.id));
              for (const id of [...selected]) {
                if (!remaining.has(id)) selected.delete(id);
              }
              render(entries);
              shell.toast("Completed downloads cleared.");
            })
            .catch((error: unknown) => shell.toast(errorMessage(error), true));
        }),
        openFolderButton,
        resumeButton,
        button("Close", "subtle", close),
      ]),
    );
    syncSelectionAffordance();
  }, { wide: true, className: "download-history-dialog" });
}
