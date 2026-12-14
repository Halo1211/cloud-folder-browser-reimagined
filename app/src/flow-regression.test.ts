import { describe, expect, it } from "vitest";
import { readFile } from "node:fs/promises";

describe("transfer and connection flows", () => {
  it("starts transfers through the API and refreshes the queue", async () => {
    const source = await readFile(new URL("./views/syncResults.ts", import.meta.url), "utf8");
    expect(source).toMatch(/shell\.api\.startTransfers\(\)/);
    expect(source).toMatch(/shell\.api\.listQueue\(\)/);
    expect(source).toMatch(/catch\s*\(error\)/);
  });

  it("Connect loads the selected share and guards concurrent requests", async () => {
    const source = await readFile(new URL("./views/mainWindow.ts", import.meta.url), "utf8");
    const connect = source.slice(source.indexOf('connectButton = button("Connect"'));
    expect(connect).toMatch(/shell\.api\.selectShare\(shareSelect\.value\)/);
    expect(connect).toMatch(/shareLoadRequests\.begin\(\)/);
    expect(connect).toMatch(/connectButton\.disabled = true/);
  });

  it("share switch restores the loaded share on failure and completes progress on success", async () => {
    const source = await readFile(new URL("./views/mainWindow.ts", import.meta.url), "utf8");
    const handler = source.slice(
      source.indexOf('shareSelect.addEventListener("change"'),
      source.indexOf("const openShareEditor"),
    );
    expect(handler).toMatch(/catch \(error\) \{[\s\S]*?restoreAfterShareFailure\(attempted, error\)/);
    expect(source).toMatch(/pendingShareEdit = attempted;\s*fillShares\(\)/);
    expect(source).toMatch(/openShareEditor\(pendingShareEdit/);
    // Success announces a completed connection, so the compare bar must
    // finish at 100% (as the Connect button does), not spin indeterminate.
    expect(handler).toMatch(/setCompareStatus\(`Connected to [^`]*`,\s*100\)/);
  });

  it("Compare ignores empty selections and disables duplicate requests", async () => {
    const source = await readFile(new URL("./views/mainWindow.ts", import.meta.url), "utf8");
    expect(source).toMatch(/selectedPaths\.length === 0/);
    expect(source).toMatch(/setCompareStatus\("No files selected"/);
    expect(source).toMatch(/compareButton\.disabled = true/);
    expect(source).toMatch(/comparisonRequests\.isCurrent\(generation\)/);
  });

  it("Connect failure allows the failed link to be corrected", async () => {
    const source = await readFile(new URL("./views/mainWindow.ts", import.meta.url), "utf8");
    const connect = source.slice(
      source.indexOf('connectButton = button("Connect"'),
      source.indexOf('const cloudSection = el("section"'),
    );
    expect(connect).toMatch(/const attempted = shell\.snapshot\.shares\.find/);
    expect(connect).toMatch(/catch \(error\) \{[\s\S]*?restoreAfterShareFailure\(attempted, error\)/);
    expect(source).toContain('pendingShareEdit ? "Fix link" : "Edit"');
  });
});
