// DownloadManagerForm: "Persistent download history" grid
// (Status/Provider/Route/File/Local path/Bytes/Updated/Error) with
// Refresh / Clear completed / Open folder / Resume / retry / Close.

import { errorMessage, type Shell } from "../context";
import { button, el, openDialog } from "../dom";
import { formatCount, formatDateTime, parentDirectory } from "../format";
import type { HistoryEntry } from "../types";

export function openDownloadHistoryDialog(shell: Shell): void {
  openDialog("Download manager", (body, close) => {
    body.append(
      el("h2", {}, ["Persistent download history"]),
      el("p", { class: "subtitle" }, [
        "Interrupted HTTP downloads keep their .part file and can be resumed.",
      ]),
    );
    const gridWrap = el("div", { class: "grid-wrap", style: "max-height:380px" });
    body.append(gridWrap);
    const selected = new Set<string>();
    let currentEntries: HistoryEntry[] = [];

    const render = (entries: HistoryEntry[]): void => {
      currentEntries = entries;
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
          ]),
        );
      const tbody = el("tbody");
      for (const entry of entries) {
        const checkbox = el("input", { type: "checkbox" }) as HTMLInputElement;
        checkbox.checked = selected.has(entry.id);
        checkbox.addEventListener("change", () => {
          if (checkbox.checked) selected.add(entry.id);
          else selected.delete(entry.id);
        });
        const badgeClass =
          entry.status === "Failed"
            ? "badge badge-failed"
            : entry.status === "Completed"
              ? "badge badge-completed"
              : entry.status === "Downloading"
                ? "badge badge-downloading"
                : "badge";
        const tr = el("tr", {}, [
          el("td", {}, [checkbox]),
          el("td", {}, [el("span", { class: badgeClass }, [entry.status])]),
          el("td", {}, [entry.provider]),
          el("td", {}, [entry.routeName]),
          el("td", { title: entry.fileName }, [entry.fileName]),
          el("td", { title: entry.savePath }, [entry.savePath]),
          el("td", { class: "num" }, [formatCount(entry.bytesOnDisk)]),
          el("td", {}, [formatDateTime(entry.updatedUtc)]),
          el("td", { title: entry.error }, [entry.error]),
        ]);
        tr.addEventListener("click", (event) => {
          if ((event.target as HTMLElement).tagName !== "INPUT") {
            const isSelected = selected.has(entry.id);
            if (isSelected) selected.delete(entry.id);
            else selected.add(entry.id);
            checkbox.checked = !isSelected;
          }
        });
        tbody.append(tr);
      }
      table.append(head, tbody);
      gridWrap.replaceChildren(table);
    };

    const refresh = (): void => {
      void shell.api
        .listHistory()
        .then(render)
        .catch((error: unknown) => shell.toast(errorMessage(error), true));
    };
    refresh();

    body.append(
      el("div", { class: "dialog-footer" }, [
        el("span", { class: "spacer" }),
        button("Refresh", "subtle", refresh),
        button("Clear completed", "subtle", () => {
          void shell.api
            .clearCompletedHistory()
            .then((entries) => {
              render(entries);
              shell.toast("Completed downloads cleared.");
            })
            .catch((error: unknown) => shell.toast(errorMessage(error), true));
        }),
        button("Open folder", "subtle", () => {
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
        }),
        button("Resume / retry", "primary", () => {
          void (async () => {
            try {
              const queue = await shell.api.retryHistory([...selected]);
              shell.setSnapshot({ ...shell.snapshot, queue });
              shell.toast(`${queue.length} transfer(s) queued for resume.`);
              close();
            } catch (error) {
              shell.toast(errorMessage(error), true);
            }
          })();
        }),
        button("Close", "subtle", close),
      ]),
    );
  }, { wide: true, className: "download-history-dialog" });
}
