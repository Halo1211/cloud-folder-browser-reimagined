// SyncPreviewForm: "Review synchronization actions" — editable Action
// (Download/Overwrite/Skip/Rename) and Target name per comparison row,
// with Transfer all / Reset suggested / Cancel / Continue.

import { errorMessage, type Shell } from "../context";
import { button, el, openDialog } from "../dom";
import { formatSelected } from "../format";
import type { ComparisonRow, SyncPlanAction } from "../types";

const ACTIONS: SyncPlanAction[] = ["Download", "Overwrite", "Skip", "Rename"];

export function openSyncPreviewDialog(
  shell: Shell,
  rows: ComparisonRow[],
  onContinue: (rows: ComparisonRow[]) => void,
): void {
  const working: ComparisonRow[] = structuredClone(rows);
  const suggested = structuredClone(rows);

  openDialog("Sync preview", (body, close) => {
    body.append(el("h2", {}, ["Review synchronization actions"]));

    const summary = el("div", { class: "muted" });
    const updateSummary = (): void => {
      const selected = working.filter((row) => row.action !== "Skip");
      const bytes = selected.reduce((sum, row) => sum + row.sizeBytes, 0);
      const skipped = working.length - selected.length;
      summary.textContent =
        `${selected.length} transfer(s), ${skipped} skipped, ` +
        `${(bytes / 1_048_576).toFixed(2)} MB selected`;
      summary.title = formatSelected(bytes, selected.length);
    };

    const gridWrap = el("div", { class: "grid-wrap" });
    const table = el("table", { class: "grid" });
    const head = el("thead");
    head.append(
      el("tr", {}, [
        el("th", { style: "width:140px" }, ["Action"]),
        el("th", { style: "width:250px" }, ["Target name"]),
        el("th", { style: "width:320px" }, ["Cloud path"]),
        el("th", { style: "width:175px" }, ["Difference"]),
        el("th", {}, ["Reason"]),
      ]),
    );
    const tbody = el("tbody");
    const rebuildRows = (): void => {
      tbody.replaceChildren();
      working.forEach((row, index) => {
        const tr = el("tr");
        const actionSelect = el("select", {}) as HTMLSelectElement;
        for (const action of ACTIONS) {
          const option = document.createElement("option");
          option.value = action;
          option.textContent = action;
          if (action === row.action) option.selected = true;
          actionSelect.append(option);
        }
        actionSelect.addEventListener("change", () => {
          row.action = actionSelect.value as SyncPlanAction;
          updateSummary();
        });
        const targetInput = el("input", { type: "text" }) as HTMLInputElement;
        targetInput.value = row.targetName;
        targetInput.addEventListener("input", () => {
          row.targetName = targetInput.value;
        });
        tr.append(
          el("td", {}, [actionSelect]),
          el("td", {}, [targetInput]),
          el("td", { title: row.cloudPath }, [row.cloudPath]),
          el("td", {}, [row.difference]),
          el("td", { title: row.reason }, [row.reason]),
        );
        tbody.append(tr);
        void index;
      });
      updateSummary();
    };
    rebuildRows();
    table.append(head, tbody);
    gridWrap.append(table);

    body.append(summary, el("div"), gridWrap);

    body.append(
      el("div", { class: "dialog-footer" }, [
        button("Transfer all", "subtle", () => {
          for (const row of working) {
            row.action =
              row.difference === "Missing" ? "Download" : "Overwrite";
          }
          rebuildRows();
        }),
        button("Reset suggested", "subtle", () => {
          working.forEach((row, index) => {
            const orig = suggested[index];
            if (orig) {
              row.action = orig.action;
              row.targetName = orig.targetName;
            }
          });
          rebuildRows();
        }),
        el("span", { class: "spacer" }),
        button("Cancel", "subtle", close),
        button("Continue", "primary", () => {
          const renamed = working.find(
            (row) =>
              row.action === "Rename" && row.targetName.trim() === "",
          );
          if (renamed) {
            shell.toast("A renamed file must have a target name.", true);
            return;
          }
          void (async () => {
            try {
              const saved = await shell.api.saveComparison(working);
              close();
              onContinue(saved);
            } catch (error) {
              shell.toast(errorMessage(error), true);
            }
          })();
        }),
      ]),
    );
    updateSummary();
  }, { wide: true, className: "preview-dialog" });
}
