import { describe, expect, it } from "vitest";
import { createApi } from "./api";
import { changedOnlyTree } from "./changedOnly";
import mockJson from "../mock-data.json";
import type { ComparisonRow, FileNode, Snapshot } from "./types";

function walk(nodes: FileNode[]): FileNode[] {
  return nodes.flatMap((node) => [node, ...(node.children ? walk(node.children) : [])]);
}

describe("browser preview mock scenarios", () => {
  it("keeps cloud node ids aligned with comparison cloud paths so Only changed files works", () => {
    const snapshot = mockJson as unknown as Snapshot;
    const fileIds = new Set(
      walk(snapshot.cloudTree).filter((node) => node.kind === "file").map((node) => node.id),
    );
    for (const row of snapshot.comparison) {
      expect(fileIds.has(row.cloudPath)).toBe(true);
    }

    const filtered = walk(changedOnlyTree(snapshot.cloudTree, snapshot.comparison, true))
      .filter((node) => node.kind === "file")
      .map((node) => node.id);
    const skipped = snapshot.comparison
      .filter((row) => row.action === "Skip")
      .map((row) => row.cloudPath);
    for (const path of skipped) {
      expect(filtered).not.toContain(path);
    }
    // Sanity: a changed file remains visible.
    expect(filtered).toContain("/Photos/IMG_2043.HEIC");
  });

  it("preserves stored secrets when settings are saved with blank password fields", async () => {
    const api = createApi();
    const settings = await api.getSettings();
    const updated = await api.saveSettings({
      ...settings,
      maximumDownloads: settings.maximumDownloads + 1,
      proxyPassword: "",
      archivePassword: "",
    });
    expect(updated.maximumDownloads).toBe(settings.maximumDownloads + 1);
    expect(updated.proxyPassword).toBe(settings.proxyPassword);
    expect(updated.archivePassword).toBe(settings.archivePassword);
  });

  it("surfaces failed share load then allows a successful load", async () => {
    const api = createApi();
    const before = await api.getSnapshot();
    const broken = before.shares.find((share) => share.key.includes("expired"));
    const good = before.shares.find((share) => !share.key.includes("expired") && share.id !== before.activeShareId);
    expect(broken).toBeDefined();
    expect(good).toBeDefined();

    await expect(api.selectShare(broken!.id)).rejects.toThrow(/unavailable|expired/i);
    const afterFailure = await api.getSnapshot();
    expect(afterFailure.activeShareId).toBe(before.activeShareId);

    const afterSuccess = await api.selectShare(good!.id);
    expect(afterSuccess.activeShareId).toBe(good!.id);
  });
});
