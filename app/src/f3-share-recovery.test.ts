import { describe, expect, it } from "vitest";
import { readFile } from "node:fs/promises";

import { createApi } from "./api";
import { describeShareLoadFailure } from "./views/mainWindow";

describe("F3 share recovery fixtures (offline)", () => {
  it("keeps the successfully loaded share active when a later load fails, then allows recovery", async () => {
    const api = createApi();
    const before = await api.getSnapshot();
    const broken = before.shares.find((share) => share.key.includes("expired"));
    const good = before.shares.find(
      (share) => !share.key.includes("expired") && share.id !== before.activeShareId,
    );
    expect(broken, "fixture needs an expired/broken share").toBeDefined();
    expect(good, "fixture needs an alternate good share").toBeDefined();

    // Start from a known good share.
    const loadedGood = await api.selectShare(good!.id);
    expect(loadedGood.activeShareId).toBe(good!.id);

    // A failed attempt must not replace the active loaded share.
    await expect(api.selectShare(broken!.id)).rejects.toThrow(/unavailable|expired/i);
    const afterFailure = await api.getSnapshot();
    expect(afterFailure.activeShareId).toBe(good!.id);
    expect(afterFailure.shares.find((s) => s.id === broken!.id)?.key).toBe(broken!.key);

    // The user can correct/select a working share afterwards.
    const recovered = await api.selectShare(before.activeShareId);
    expect(recovered.activeShareId).toBe(before.activeShareId);
  });

  it("imports a backup only when committed; cancelled preview/import leaves state unchanged", async () => {
    const api = createApi();
    const before = await api.getSnapshot();
    const bytes = await api.exportSettingsBackup("password123");

    // Mutate live state after the backup was taken.
    await api.saveSettings({ ...before.settings, maximumDownloads: 9 });
    await api.saveShare({
      id: "share-new-temp",
      name: "Temporary share",
      provider: "Mega",
      key: "https://mega.nz/folder/temp#key",
      createdUtc: new Date().toISOString(),
    });
    const mutated = await api.getSnapshot();
    expect(mutated.settings.maximumDownloads).toBe(9);
    expect(mutated.shares.some((s) => s.id === "share-new-temp")).toBe(true);

    // Preview reads backup but does not commit it.
    const preview = await api.previewSettingsBackup(bytes, "password123");
    expect(preview.accountCount).toBe(before.accounts.length);
    const afterPreview = await api.getSnapshot();
    expect(afterPreview.settings.maximumDownloads).toBe(9);
    expect(afterPreview.shares.some((s) => s.id === "share-new-temp")).toBe(true);

    // Cancelling means no import call; state remains mutated.
    const afterCancel = await api.getSnapshot();
    expect(afterCancel.settings.maximumDownloads).toBe(9);
    expect(afterCancel.shares.some((s) => s.id === "share-new-temp")).toBe(true);

    // An actual import commits the backup state.
    const imported = await api.importSettingsBackup(bytes, "password123");
    expect(imported.settings.maximumDownloads).toBe(before.settings.maximumDownloads);
    expect(imported.shares.some((s) => s.id === "share-new-temp")).toBe(false);
  });

  it("rejects bad/old backup input without mutating current settings", async () => {
    const api = createApi();
    const before = await api.getSnapshot();

    await expect(api.previewSettingsBackup([1, 2, 3], "password123")).rejects.toThrow(
      /backup file could not be read/i,
    );
    await expect(api.importSettingsBackup([1, 2, 3], "password123")).rejects.toThrow(
      /backup file could not be read/i,
    );

    const bytes = await api.exportSettingsBackup("password123");
    await expect(api.previewSettingsBackup(bytes, "wrong-password")).rejects.toThrow(
      /password is incorrect|damaged/i,
    );

    const after = await api.getSnapshot();
    expect(after.settings).toEqual(before.settings);
    expect(after.shares).toEqual(before.shares);
    expect(after.accounts).toEqual(before.accounts);
  });

  it("restores saved settings from backup as-is (stale locations remain reviewable after import)", async () => {
    const api = createApi();
    const snapshot = await api.getSnapshot();
    await api.saveSettings({
      ...snapshot.settings,
      fogLinkAddress: "https://old.example.invalid/",
      archiveToolPath: "Z:\\missing\\7z.exe",
    });
    const bytes = await api.exportSettingsBackup("password123");

    // Change current values away.
    await api.saveSettings({ ...snapshot.settings, fogLinkAddress: "", archiveToolPath: "" });
    const imported = await api.importSettingsBackup(bytes, "password123");
    expect(imported.settings.fogLinkAddress).toBe("https://old.example.invalid/");
    expect(imported.settings.archiveToolPath).toBe("Z:\\missing\\7z.exe");

    // Restart/read-after-import sees the same restored values.
    const afterRestart = await api.getSnapshot();
    expect(afterRestart.settings.fogLinkAddress).toBe("https://old.example.invalid/");
    expect(afterRestart.settings.archiveToolPath).toBe("Z:\\missing\\7z.exe");
  });
});

describe("F3 view contracts", () => {
  it("identifies the failed and active shares without echoing the link or raw error", () => {
    const link = "https://example.invalid/share?token=private-query#private-fragment";
    const attempted = { name: "Expired archive", key: link };
    const guidance = describeShareLoadFailure(attempted, new Error(`expired: ${link}`), "Photos");

    expect(guidance).toContain("Expired archive");
    expect(guidance).toContain('share "Photos" remains active');
    expect(guidance).toContain("Choose Fix link");
    expect(guidance).not.toContain("private-query");
    expect(guidance).not.toContain("private-fragment");
  });

  it("makes import preview concrete and keeps cancel as a non-commit action", async () => {
    const source = await readFile(new URL("./views/settings.ts", import.meta.url), "utf8");
    const importBlock = source.slice(
      source.indexOf("previewSettingsBackup"),
      source.indexOf("importInput.click()"),
    );

    expect(importBlock).toMatch(/Ready to import this backup/);
    expect(importBlock).toMatch(/replace current settings, saved shares, and provider proxy rules/);
    expect(importBlock).toMatch(/Local folder paths from the backup will be restored as saved/);
    expect(importBlock).toMatch(/Choose Cancel to keep your current setup unchanged/);
    expect(importBlock).toMatch(/button\("Cancel", "subtle", confirmClose\)/);
    expect(importBlock).toMatch(/button\("Import backup", "primary"/);

    // Import happens only inside the Import backup confirmation handler.
    const confirmIndex = importBlock.indexOf('button("Import backup", "primary"');
    const cancelIndex = importBlock.indexOf('button("Cancel", "subtle", confirmClose)');
    const importCallIndex = importBlock.indexOf("importSettingsBackup(data, password)");
    expect(confirmIndex).toBeGreaterThan(-1);
    expect(cancelIndex).toBeGreaterThan(-1);
    expect(importCallIndex).toBeGreaterThan(confirmIndex);
    expect(importCallIndex).toBeGreaterThan(cancelIndex);
  });
});
