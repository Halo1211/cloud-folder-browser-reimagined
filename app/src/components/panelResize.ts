import { el } from "../dom";

/** Minimum width of either file pane, in CSS pixels. */
export const FILE_PANE_MIN_PX = 300;

export const FILE_WORKSPACE_STORAGE_KEY = "cfb.file-pane-split-percent";

const DEFAULT_SPLIT_PERCENT = 50;
const KEY_STEP_PERCENT = 2;
const KEY_STEP_LARGE_PERCENT = 10;

export interface SplitStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

/** Valid percentage range for the left pane at a given available width. */
export function splitRangePercent(
  availablePx: number,
  minPanePx: number = FILE_PANE_MIN_PX,
): { min: number; max: number } {
  if (!Number.isFinite(availablePx) || availablePx <= minPanePx * 2) {
    return { min: DEFAULT_SPLIT_PERCENT, max: DEFAULT_SPLIT_PERCENT };
  }
  const min = (minPanePx / availablePx) * 100;
  return { min, max: 100 - min };
}

/** Clamp a split percentage so both panes keep at least `minPanePx`. */
export function clampSplitPercent(
  percent: number,
  availablePx: number,
  minPanePx: number = FILE_PANE_MIN_PX,
): number {
  if (!Number.isFinite(percent)) return DEFAULT_SPLIT_PERCENT;
  const { min, max } = splitRangePercent(availablePx, minPanePx);
  return Math.min(max, Math.max(min, percent));
}

/**
 * New split for a separator key press, or null when the key does not
 * resize (so the caller can leave Tab/typing behaviour untouched).
 * Arrows step 2% (Shift: 10%), Home/End jump to the valid extremes.
 */
export function splitPercentForKeyboard(
  currentPercent: number,
  key: string,
  availablePx: number,
  options?: { shiftKey?: boolean; minPanePx?: number },
): number | null {
  const step = options?.shiftKey ? KEY_STEP_LARGE_PERCENT : KEY_STEP_PERCENT;
  const range = splitRangePercent(availablePx, options?.minPanePx);
  switch (key) {
    case "ArrowRight":
    case "ArrowUp":
    case "PageUp":
      return clampSplitPercent(currentPercent + step, availablePx, options?.minPanePx);
    case "ArrowLeft":
    case "ArrowDown":
    case "PageDown":
      return clampSplitPercent(currentPercent - step, availablePx, options?.minPanePx);
    case "Home":
      return range.min;
    case "End":
      return range.max;
    default:
      return null;
  }
}

export function loadSplitPercent(
  storage: SplitStorage | null | undefined,
  key: string = FILE_WORKSPACE_STORAGE_KEY,
): number {
  try {
    const raw = storage?.getItem(key);
    if (raw === null || raw === undefined) return DEFAULT_SPLIT_PERCENT;
    const value = Number(raw);
    return Number.isFinite(value) && value > 0 && value < 100
      ? value
      : DEFAULT_SPLIT_PERCENT;
  } catch {
    return DEFAULT_SPLIT_PERCENT;
  }
}

export function saveSplitPercent(
  storage: SplitStorage | null | undefined,
  percent: number,
  key: string = FILE_WORKSPACE_STORAGE_KEY,
): void {
  if (!storage || !Number.isFinite(percent)) return;
  try {
    storage.setItem(key, String(percent));
  } catch {
    // Storage can be unavailable (private mode, webview quota); the
    // split simply is not remembered across restarts.
  }
}

function defaultStorage(): SplitStorage | null {
  if (typeof window === "undefined") return null;
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

function availablePx(workspace: HTMLElement, separator: HTMLElement): number {
  const rect = workspace.getBoundingClientRect();
  const style = window.getComputedStyle(workspace);
  const padding =
    (Number.parseFloat(style.paddingLeft) || 0) +
    (Number.parseFloat(style.paddingRight) || 0);
  const separatorWidth = separator.offsetWidth || 16;
  return Math.max(0, rect.width - padding - separatorWidth);
}

function paddingLeftPx(workspace: HTMLElement): number {
  return Number.parseFloat(window.getComputedStyle(workspace).paddingLeft) || 0;
}

/**
 * Replace the spacer between the two `.file-pane` children of a
 * `.file-workspace` with a draggable/keyboard-adjustable separator.
 * Returns the separator, or null when the workspace shape is unexpected.
 */
export function enhanceFileWorkspace(workspace: HTMLElement): HTMLDivElement | null {
  const existing = workspace.querySelector<HTMLDivElement>(".panel-separator");
  if (existing) return existing;

  const panes = Array.from(workspace.children).filter((child) =>
    child.classList.contains("file-pane"),
  );
  if (panes.length < 2) return null;

  const separator = el("div", {
    class: "panel-separator",
    role: "separator",
    "aria-orientation": "vertical",
    "aria-label": "Resize cloud and local file panes",
    title: "Drag or use arrow keys to resize panes; double-click resets",
    tabindex: "0",
  }) as HTMLDivElement;

  const middle = workspace.children[1];
  if (middle && middle !== panes[1] && !middle.classList.contains("file-pane")) {
    workspace.replaceChild(separator, middle);
  } else {
    workspace.insertBefore(separator, panes[1]);
  }

  const storage = defaultStorage();
  let preferred = loadSplitPercent(storage);
  let dragging = false;

  const apply = (): void => {
    const available = availablePx(workspace, separator);
    if (available <= 0) return;
    const effective = clampSplitPercent(preferred, available);
    workspace.style.setProperty("--file-split-ratio", String(effective / 100));
    const range = splitRangePercent(available);
    const now = Math.round(effective);
    separator.setAttribute("aria-valuemin", String(Math.round(range.min)));
    separator.setAttribute("aria-valuemax", String(Math.round(range.max)));
    separator.setAttribute("aria-valuenow", String(now));
    separator.setAttribute(
      "aria-valuetext",
      `${now}% cloud files, ${100 - now}% local files`,
    );
  };

  const setPreferred = (percent: number, persist = true): void => {
    preferred = clampSplitPercent(percent, availablePx(workspace, separator));
    if (persist) saveSplitPercent(storage, preferred);
    apply();
  };

  const percentAtClientX = (clientX: number): number => {
    const available = availablePx(workspace, separator);
    if (available <= 0) return preferred;
    const rect = workspace.getBoundingClientRect();
    const leftPx = clientX - rect.left - paddingLeftPx(workspace);
    return (leftPx / available) * 100;
  };

  separator.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    dragging = true;
    separator.classList.add("panel-separator-dragging");
    separator.focus();
    try {
      separator.setPointerCapture(event.pointerId);
    } catch {
      // Pointer capture is a nicety; move/up still fire on the element
      // while the press started here in most browsers.
    }
    setPreferred(percentAtClientX(event.clientX), false);
    event.preventDefault();
  });
  separator.addEventListener("pointermove", (event) => {
    if (!dragging) return;
    setPreferred(percentAtClientX(event.clientX), false);
  });
  const endDrag = (event: PointerEvent): void => {
    if (!dragging) return;
    dragging = false;
    saveSplitPercent(storage, preferred);
    separator.classList.remove("panel-separator-dragging");
    try {
      separator.releasePointerCapture(event.pointerId);
    } catch {
      // Already released implicitly (pointercancel/blur).
    }
  };
  separator.addEventListener("pointerup", endDrag);
  separator.addEventListener("pointercancel", endDrag);
  separator.addEventListener("dblclick", () => setPreferred(DEFAULT_SPLIT_PERCENT));
  separator.addEventListener("keydown", (event) => {
    const available = availablePx(workspace, separator);
    const current = clampSplitPercent(preferred, available);
    const next = splitPercentForKeyboard(current, event.key, available, {
      shiftKey: event.shiftKey,
    });
    if (next === null) return;
    event.preventDefault();
    setPreferred(next);
  });

  if (typeof ResizeObserver !== "undefined") {
    new ResizeObserver(() => apply()).observe(workspace);
  } else {
    window.addEventListener("resize", apply);
  }

  apply();
  return separator;
}
