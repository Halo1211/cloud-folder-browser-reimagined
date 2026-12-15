// SyncPreviewForm: "Review synchronization actions" — editable Action
// (Download/Overwrite/Skip/Rename) and Target name per comparison row,
// with Transfer all / Reset suggested / Cancel / Continue.

import { errorMessage, type Shell } from "../context";
import { button, el, openDialog } from "../dom";
import { formatSelected } from "../format";
import type { ComparisonRow, SyncPlanAction } from "../types";

const ACTIONS: SyncPlanAction[] = ["Download", "Overwrite", "Skip", "Rename"];

const RESERVED_WINDOWS_NAMES = new Set([
  "CON", "PRN", "AUX", "NUL",
  ...Array.from({ length: 9 }, (_, index) => `COM${index + 1}`),
  ...Array.from({ length: 9 }, (_, index) => `LPT${index + 1}`),
  "COM¹", "COM²", "COM³", "LPT¹", "LPT²", "LPT³",
]);

function decodePathSegment(segment: string): string {
  const decodeEscapeRun = (escapes: string[]): string => {
    const bytes = escapes.map((escape) => Number.parseInt(escape.slice(1), 16));
    let output = "";
    let offset = 0;
    while (offset < bytes.length) {
      const first = bytes[offset]!;
      let length = 0;
      let secondMin = 0x80;
      let secondMax = 0xbf;
      if (first <= 0x7f) length = 1;
      else if (first >= 0xc2 && first <= 0xdf) length = 2;
      else if (first === 0xe0) {
        length = 3;
        secondMin = 0xa0;
      } else if (
        (first >= 0xe1 && first <= 0xec) ||
        (first >= 0xee && first <= 0xef)
      ) length = 3;
      else if (first === 0xed) {
        length = 3;
        secondMax = 0x9f;
      } else if (first === 0xf0) {
        length = 4;
        secondMin = 0x90;
      } else if (first >= 0xf1 && first <= 0xf3) length = 4;
      else if (first === 0xf4) {
        length = 4;
        secondMax = 0x8f;
      }

      const scalarBytes = bytes.slice(offset, offset + length);
      const valid =
        length > 0 &&
        scalarBytes.length === length &&
        (length === 1 ||
          (scalarBytes[1]! >= secondMin &&
            scalarBytes[1]! <= secondMax &&
            scalarBytes.slice(2).every((byte) => byte >= 0x80 && byte <= 0xbf)));
      if (!valid) {
        // Match the backend decoder: preserve invalid bytes in their original
        // escape spelling, but continue decoding the rest of the run.
        output += escapes[offset];
        offset += 1;
        continue;
      }
      let codePoint = first & (length === 1 ? 0x7f : (1 << (7 - length)) - 1);
      for (let index = 1; index < length; index += 1) {
        codePoint = (codePoint << 6) | (scalarBytes[index]! & 0x3f);
      }
      output += String.fromCodePoint(codePoint);
      offset += length;
    }
    return output;
  };

  let output = "";
  let offset = 0;
  while (offset < segment.length) {
    if (segment[offset] !== "%" || !/^[\da-f]{2}$/i.test(segment.slice(offset + 1, offset + 3))) {
      const codePoint = segment.codePointAt(offset)!;
      const character = String.fromCodePoint(codePoint);
      output += character;
      offset += character.length;
      continue;
    }
    const escapes: string[] = [];
    while (
      segment[offset] === "%" &&
      /^[\da-f]{2}$/i.test(segment.slice(offset + 1, offset + 3))
    ) {
      escapes.push(segment.slice(offset, offset + 3));
      offset += 3;
    }
    output += decodeEscapeRun(escapes);
  }
  return output;
}

/** Mirrors the backend's Windows-safe path segment conversion. */
function safeWindowsPathSegment(segment: string): string {
  const replaced = [...segment]
    .map((character) =>
      /[<>:"/\\|?*]/.test(character) || character.charCodeAt(0) < 0x20
        ? "_"
        : character,
    )
    .join("");
  const trimmed = replaced.replace(/[ .]+$/g, "");
  if (trimmed.trim() === "") return "_";
  const baseName = trimmed.split(".", 1)[0] ?? "";
  return RESERVED_WINDOWS_NAMES.has(baseName.toUpperCase())
    ? `_${trimmed}`
    : trimmed;
}

function targetPathKey(row: ComparisonRow): string {
  const segments = row.cloudPath
    .replace(/\\/g, "/")
    .split("/")
    .filter(Boolean);
  const fileName = segments.pop() ?? row.fileName;
  const directory = segments.map((segment) =>
    safeWindowsPathSegment(decodePathSegment(segment)),
  );
  const targetName = row.action === "Rename"
    ? safeWindowsPathSegment(
        decodePathSegment(safeWindowsPathSegment(row.targetName.trim())),
      )
    : safeWindowsPathSegment(decodePathSegment(fileName));
  return [...directory, targetName].join("\\").toLowerCase();
}

/**
 * Port of the checks in SyncPreviewForm.Apply_Click: a renamed file needs a
 * target name, and two transfers must not map to the same download path
 * (the backend sanitizes names, so a collision really overwrites a file).
 * Returns the first problem, or null when the plan can be saved.
 */
export function validatePreviewRows(rows: readonly ComparisonRow[]): string | null {
  const seen = new Set<string>();
  for (const row of rows) {
    if (row.action === "Skip") continue;
    const targetName = row.action === "Rename" ? row.targetName.trim() : row.fileName.trim();
    if (row.action === "Rename" && targetName === "") {
      return "A renamed file must have a target name.";
    }
    const key = targetPathKey(row);
    if (seen.has(key)) {
      return `Multiple files map to the same download target: ${targetName}`;
    }
    seen.add(key);
  }
  return null;
}

export function openSyncPreviewDialog(
  shell: Shell,
  rows: ComparisonRow[],
  onContinue: (rows: ComparisonRow[]) => void,
): void {
  const working: ComparisonRow[] = structuredClone(rows);
  const suggested = structuredClone(rows);
  let cancelled = false;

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

    const continueButton = button("Continue", "primary", () => {
      const problem = validatePreviewRows(working);
      if (problem) {
        shell.toast(problem, true);
        return;
      }
      // The save is async: a second click while it runs would open a second
      // results dialog, so the button stays disabled until a failure.
      continueButton.disabled = true;
      cancelButton.disabled = true;
      void (async () => {
        try {
          const saved = await shell.api.saveComparison(working);
          // Esc/backdrop can still close the dialog while the save runs.
          if (cancelled) return;
          close();
          onContinue(saved);
        } catch (error) {
          continueButton.disabled = false;
          cancelButton.disabled = false;
          shell.toast(errorMessage(error), true);
        }
      })();
    });
    const cancelButton = button("Cancel", "subtle", close);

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
        cancelButton,
        continueButton,
      ]),
    );
    updateSummary();
  }, { wide: true, className: "preview-dialog", onClose: () => { cancelled = true; } });
}
