// Shared shell context passed to every view. The main window owns the
// status line, the bottom progress bar and the busy overlay; dialogs only
// call back through this interface.

import type { Api } from "./api";
import type { Snapshot, ThemeMode } from "./types";

export interface Shell {
  api: Api;
  snapshot: Snapshot;
  setSnapshot(snapshot: Snapshot): void;
  /** comparisonStatus_label text (+ optional 0..100 progress bar value). */
  setCompareStatus(text: string, percentage?: number | null): void;
  /** ProgressLoading_panel overlay (honours the "Progress overlay" check). */
  setBusy(active: boolean, label?: string): void;
  toast(message: string, isError?: boolean): void;
  applyTheme(mode: ThemeMode): void;
  /** Reload the snapshot from the API and repaint the main window. */
  refreshMain(): Promise<void>;
}

export function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
