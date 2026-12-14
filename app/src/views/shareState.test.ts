import { describe, expect, it } from "vitest";
import { readFile } from "node:fs/promises";
import { finishShareLoad } from "./mainWindow";

// The share editor/delete flows are DOM-heavy and the unit environment has
// no DOM, so the shell contract is asserted on the rendered source: the
// backend clears the loaded remote folder, comparison and plan whenever a
// share is saved or deleted, so the main window must repaint from a fresh
// snapshot instead of only updating the share dropdown.
async function mainWindowSource(): Promise<string> {
  return readFile(new URL("./mainWindow.ts", import.meta.url), "utf8");
}

describe("share edits repaint dependent state", () => {
  it("refreshes the main window after saving a share", async () => {
    const source = await mainWindowSource();
    const editor = source.slice(
      source.indexOf("const openShareEditor"),
      source.indexOf("deleteShareButton = button"),
    );

    expect(editor).toMatch(/await shell\.refreshMain\(\)/);
    expect(editor).not.toMatch(/fillShares\(\);\s*close\(\)/);
  });

  it("refreshes the main window after deleting a share", async () => {
    const source = await mainWindowSource();
    const deletion = source.slice(
      source.indexOf("deleteShareButton = button"),
      source.indexOf("connectButton = button"),
    );

    expect(deletion).toMatch(/await shell\.refreshMain\(\)/);
  });

  it("invalidates pending comparisons when a share load starts", async () => {
    const source = await mainWindowSource();
    const selection = source.slice(
      source.indexOf('shareSelect.addEventListener("change"'),
      source.indexOf("const openShareEditor"),
    );
    const connect = source.slice(
      source.indexOf('connectButton = button("Connect"'),
      source.indexOf('editShareButton = button("Edit"'),
    );

    expect(selection).toMatch(/comparisonRequests\.begin\(\)/);
    expect(connect).toMatch(/comparisonRequests\.begin\(\)/);
  });

  it("restores controls and clears busy state after a share load", () => {
    const shareSelect = { disabled: true };
    const connectButton = { disabled: true };
    const compareButton = { disabled: true };
    let busy = true;

    finishShareLoad(
      shareSelect,
      connectButton,
      compareButton,
      (active) => {
        busy = active;
      },
    );

    expect(shareSelect.disabled).toBe(false);
    expect(connectButton.disabled).toBe(false);
    expect(compareButton.disabled).toBe(false);
    expect(busy).toBe(false);
  });
});
