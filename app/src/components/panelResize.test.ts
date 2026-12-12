import { describe, expect, it } from "vitest";
import { readFile } from "node:fs/promises";
import {
  clampSplitPercent,
  loadSplitPercent,
  saveSplitPercent,
  splitPercentForKeyboard,
  splitRangePercent,
  FILE_PANE_MIN_PX,
  FILE_WORKSPACE_STORAGE_KEY,
} from "./panelResize";

// Available pane width (window width minus workspace padding and the
// separator track) at the F1 sizes: 900x560 minimum and 1000x625 default
// use the compact rules (12px padding, 10px separator); 2560 wide uses
// the desktop rules (20px padding, 16px separator).
const AVAILABLE_AT_MINIMUM = 900 - 24 - 10; // 866
const AVAILABLE_AT_DEFAULT = 1000 - 24 - 10; // 966
const AVAILABLE_AT_WIDE = 2560 - 40 - 16; // 2504

function fakeStorage(initial: Record<string, string> = {}) {
  const map = new Map(Object.entries(initial));
  return {
    getItem: (key: string) => map.get(key) ?? null,
    setItem: (key: string, value: string) => void map.set(key, value),
    map,
  };
}

describe("resizable file panes: split maths", () => {
  it("keeps both panes at or above the minimum at the minimum window size", () => {
    const range = splitRangePercent(AVAILABLE_AT_MINIMUM);
    expect(range.min).toBeCloseTo((FILE_PANE_MIN_PX / AVAILABLE_AT_MINIMUM) * 100, 6);
    expect(range.max).toBeCloseTo(100 - range.min, 6);
    // Even a stored extreme split stays valid at 900px wide.
    expect(clampSplitPercent(98, AVAILABLE_AT_MINIMUM)).toBeCloseTo(range.max, 6);
    expect(clampSplitPercent(2, AVAILABLE_AT_MINIMUM)).toBeCloseTo(range.min, 6);
    expect(clampSplitPercent(50, AVAILABLE_AT_MINIMUM)).toBe(50);
  });

  it("re-clamps a wide-screen split when the window shrinks to the default size", () => {
    // A 90% split chosen on the wide monitor would starve the local pane
    // at 1000px; the effective split must clamp, not overflow.
    const effective = clampSplitPercent(90, AVAILABLE_AT_DEFAULT);
    expect(effective).toBeLessThan(90);
    expect(effective * AVAILABLE_AT_DEFAULT / 100).toBeGreaterThanOrEqual(FILE_PANE_MIN_PX - 0.001);
    expect((100 - effective) * AVAILABLE_AT_DEFAULT / 100).toBeGreaterThanOrEqual(FILE_PANE_MIN_PX - 0.001);
  });

  it("allows a wide range on a wide screen", () => {
    const range = splitRangePercent(AVAILABLE_AT_WIDE);
    expect(range.min).toBeLessThan(20);
    expect(range.max).toBeGreaterThan(80);
    expect(clampSplitPercent(85, AVAILABLE_AT_WIDE)).toBe(85);
  });

  it("falls back to an even split when there is no room for two panes", () => {
    expect(splitRangePercent(400)).toEqual({ min: 50, max: 50 });
    expect(clampSplitPercent(80, 400)).toBe(50);
    expect(clampSplitPercent(Number.NaN, AVAILABLE_AT_DEFAULT)).toBe(50);
  });
});

describe("resizable file panes: keyboard", () => {
  it("moves the split with arrow keys and bigger steps with Shift", () => {
    expect(splitPercentForKeyboard(50, "ArrowRight", AVAILABLE_AT_DEFAULT)).toBeCloseTo(52, 6);
    expect(splitPercentForKeyboard(50, "ArrowLeft", AVAILABLE_AT_DEFAULT)).toBeCloseTo(48, 6);
    expect(splitPercentForKeyboard(50, "ArrowRight", AVAILABLE_AT_DEFAULT, { shiftKey: true }))
      .toBeCloseTo(60, 6);
    expect(splitPercentForKeyboard(50, "ArrowDown", AVAILABLE_AT_DEFAULT)).toBeCloseTo(48, 6);
  });

  it("jumps to the valid extremes with Home and End", () => {
    const range = splitRangePercent(AVAILABLE_AT_MINIMUM);
    expect(splitPercentForKeyboard(50, "Home", AVAILABLE_AT_MINIMUM)).toBeCloseTo(range.min, 6);
    expect(splitPercentForKeyboard(50, "End", AVAILABLE_AT_MINIMUM)).toBeCloseTo(range.max, 6);
  });

  it("ignores unrelated keys", () => {
    expect(splitPercentForKeyboard(50, "Tab", AVAILABLE_AT_DEFAULT)).toBeNull();
    expect(splitPercentForKeyboard(50, "a", AVAILABLE_AT_DEFAULT)).toBeNull();
  });
});

describe("resizable file panes: persistence", () => {
  it("round-trips the preferred split through storage", () => {
    const storage = fakeStorage();
    saveSplitPercent(storage, 63.5);
    expect(storage.map.get(FILE_WORKSPACE_STORAGE_KEY)).toBe("63.5");
    expect(loadSplitPercent(storage)).toBe(63.5);
  });

  it("falls back to 50 for missing or corrupt stored values", () => {
    expect(loadSplitPercent(fakeStorage())).toBe(50);
    expect(loadSplitPercent(fakeStorage({ [FILE_WORKSPACE_STORAGE_KEY]: "wide" }))).toBe(50);
    expect(loadSplitPercent(fakeStorage({ [FILE_WORKSPACE_STORAGE_KEY]: "150" }))).toBe(50);
    expect(loadSplitPercent(null)).toBe(50);
    expect(() => saveSplitPercent(null, 40)).not.toThrow();
  });
});

describe("resizable file panes: wiring", () => {
  it("installs a focusable separator between the cloud and local panes", async () => {
    const source = await readFile(new URL("./panelResize.ts", import.meta.url), "utf8");
    expect(source).toMatch(/role",\s*"separator"|"role":\s*"separator"|role:\s*"separator"/);
    expect(source).toMatch(/aria-orientation/);
    expect(source).toMatch(/tabindex|tabIndex/);
    expect(source).toMatch(/ArrowRight/);
    expect(source).toMatch(/setPointerCapture/);
    expect(source).toMatch(/localStorage/);

    const main = await readFile(new URL("../main.ts", import.meta.url), "utf8");
    expect(main).toMatch(/host\.append\(renderMainWindow\(shell\)\)/);
    expect(main).toMatch(/enhanceFileWorkspace\(workspace\)/);
  });

  it("drives the workspace grid from the split ratio in base and compact rules", async () => {
    const css = await readFile(new URL("../styles.css", import.meta.url), "utf8");
    expect(css).toMatch(/--file-split-ratio/);
    expect(css).toMatch(/\.panel-separator\s*\{/);
    expect(css).toMatch(/\.panel-separator:focus-visible/);
    // Theme-aware: the separator follows the palette tokens in both themes
    // instead of hard-coding a colour.
    const separatorRule = css.slice(css.indexOf(".panel-separator {"));
    expect(separatorRule.slice(0, 900)).toMatch(/var\(--accent\)|var\(--frame-border\)|var\(--border\)/);
    expect(separatorRule.slice(0, 900)).not.toMatch(/#[0-9a-fA-F]{3,8}/);
  });

  it("adjusts metadata to the pane width even on a wide screen", async () => {
    const css = await readFile(new URL("../styles.css", import.meta.url), "utf8");
    expect(css).toContain("@container (min-width: 720px)");
    expect(css).toMatch(/@container \(max-width: 390px\)\s*\{[\s\S]*?:nth-child\(2\)[\s\S]*?display: none/);
  });
});
