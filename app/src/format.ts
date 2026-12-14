// Display formatting used by the WinForms grids/labels.

/** TreeViewAdv size cells are plain byte counts in the original model; the
 *  status label converts to MB with two decimals (`size * b2Mb`, b2Mb = 1/2^20). */
export function formatSize(bytes: number): string {
  if (bytes === 0) return "";
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KiB", "MiB", "GiB", "TiB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(2)} ${units[unit]}`;
}

/** `Selected: 0 MB | 0 files` — the designer text of checkedFiles_label. */
export function formatSelected(bytes: number, files: number): string {
  const mb = Math.round(bytes * (1 / 1_048_576) * 100) / 100;
  return `Selected: ${mb} MB | ${files} files`;
}

export function formatCount(bytes: number): string {
  return bytes.toLocaleString("en-US");
}

/** DateTimePicker / grid "g" style: short local date + time. */
export function formatDateTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return date.toLocaleString("en-GB", {
    day: "2-digit",
    month: "2-digit",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

/** Tree date cells: C# `ColumnNode` uses `ToShortDateString()` (date only). */
export function formatShortDate(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return date.toLocaleDateString("en-GB", {
    day: "2-digit",
    month: "2-digit",
    year: "numeric",
  });
}

/** ETA seconds -> "1:53" / "2:05:09" style remaining time. */
export function formatEta(totalSeconds: number): string {
  if (totalSeconds <= 0) return "—";
  const seconds = Math.floor(totalSeconds % 60);
  const minutes = Math.floor((totalSeconds / 60) % 60);
  const hours = Math.floor(totalSeconds / 3600);
  const pad = (n: number): string => String(n).padStart(2, "0");
  return hours > 0 ? `${hours}:${pad(minutes)}:${pad(seconds)}` : `${minutes}:${pad(seconds)}`;
}

/** Bytes/second -> "5.60 MB/s" style speed readout. */
export function formatSpeed(bytesPerSecond: number): string {
  if (bytesPerSecond <= 0) return "—";
  return `${formatSize(bytesPerSecond)}/s`;
}

export function progressPercent(downloaded: number, total: number): number {
  if (total <= 0) return 0;
  return Math.min(100, Math.max(0, (downloaded / total) * 100));
}

/**
 * Parses the filter bar's `yyyy-MM-dd` text into a canonical date, or ""
 * when the text is malformed or names a day that does not exist (the
 * WinForms DateTimePicker could never produce 2024-02-31).
 */
export function parseIsoDate(value: string): string {
  const trimmed = value.trim();
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(trimmed);
  if (!match) return "";
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  const date = new Date(Date.UTC(year, month - 1, day));
  return date.getUTCFullYear() === year &&
    date.getUTCMonth() === month - 1 &&
    date.getUTCDate() === day
    ? trimmed
    : "";
}

/** `Path.GetDirectoryName(savePath)` for both separator styles. */
export function parentDirectory(path: string): string {
  const trimmed = path.replace(/[\\/]+$/, "");
  const index = Math.max(trimmed.lastIndexOf("\\"), trimmed.lastIndexOf("/"));
  if (index < 0) return "";
  if (index === 0) return trimmed.slice(0, 1);
  const parent = trimmed.slice(0, index);
  return /^[A-Za-z]:$/.test(parent) ? `${parent}\\` : parent;
}

export function newId(prefix: string): string {
  return `${prefix}-${Date.now().toString(36)}-${Math.floor(Math.random() * 1e6).toString(36)}`;
}
