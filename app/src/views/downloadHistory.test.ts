import { describe, expect, it } from "vitest";

import type { HistoryEntry } from "../types";
import {
  filterHistoryEntries,
  historyEntryAction,
  historySelectionHint,
  partitionHistorySelection,
} from "./downloadHistory";

function entry(overrides: Partial<HistoryEntry> = {}): HistoryEntry {
  return {
    id: "entry-1",
    status: "Paused",
    provider: "WebDAV",
    routeName: "Direct",
    fileName: "report.pdf",
    savePath: "C:\\downloads\\report.pdf",
    bytesOnDisk: 512,
    updatedUtc: "2026-12-12T00:00:00Z",
    error: "",
    ...overrides,
  };
}

describe("filterHistoryEntries", () => {
  const entries = [
    entry({ id: "a", fileName: "Alpha Movie.mkv", status: "Failed" }),
    entry({ id: "b", fileName: "beta report.pdf", status: "Completed" }),
    entry({ id: "c", fileName: "Gamma Report.xlsx", status: "Paused" }),
  ];

  it("filters by exact status", () => {
    expect(
      filterHistoryEntries(entries, { status: "Failed", query: "" }).map((item) => item.id),
    ).toEqual(["a"]);
  });

  it("searches file names case-insensitively with surrounding spaces trimmed", () => {
    expect(
      filterHistoryEntries(entries, { status: "All", query: "  REPORT " }).map((item) => item.id),
    ).toEqual(["b", "c"]);
  });

  it("combines status and filename search", () => {
    expect(
      filterHistoryEntries(entries, { status: "Paused", query: "report" }).map((item) => item.id),
    ).toEqual(["c"]);
    expect(filterHistoryEntries(entries, { status: "Completed", query: "alpha" })).toEqual([]);
  });
});

describe("historyEntryAction", () => {
  it("offers Resume for a paused entry with bytes already on disk", () => {
    const action = historyEntryAction(entry({ status: "Paused", bytesOnDisk: 512 }));
    expect(action.kind).toBe("resume");
    expect(action.label).toBe("Resume");
  });

  it("offers Retry for a paused entry with nothing on disk yet", () => {
    const action = historyEntryAction(entry({ status: "Paused", bytesOnDisk: 0 }));
    expect(action.kind).toBe("retry");
    expect(action.label).toBe("Retry");
  });

  it("offers Retry for a failed entry", () => {
    const action = historyEntryAction(entry({ status: "Failed", bytesOnDisk: 10 }));
    expect(action.kind).toBe("retry");
    expect(action.label).toBe("Retry");
  });

  it("offers no retry for terminal or already-running entries", () => {
    for (const status of ["Completed", "Skipped", "Downloading"] as const) {
      const action = historyEntryAction(entry({ status }));
      expect(action.kind).toBe("none");
      expect(action.label).toBe("—");
    }
  });

  it("directs native MEGA history to the original share instead of retrying", () => {
    const byProvider = historyEntryAction(
      entry({ status: "Failed", provider: "MEGA", routeName: "Automatic" }),
    );
    expect(byProvider.kind).toBe("open-share");
    expect(byProvider.label).toBe("Open original share");

    const byRoute = historyEntryAction(
      entry({ status: "Paused", provider: "HTTP", routeName: "mega native" }),
    );
    expect(byRoute.kind).toBe("open-share");
  });
});

describe("partitionHistorySelection", () => {
  it("keeps only resumable non-MEGA entries eligible in a mixed selection", () => {
    const entries = [
      entry({ id: "paused", status: "Paused" }),
      entry({
        id: "failed",
        status: "Failed",
        savePath: "C:\\downloads\\failed.pdf",
      }),
      entry({ id: "done", status: "Completed" }),
      entry({ id: "mega", status: "Paused", provider: "MEGA" }),
    ];

    const partition = partitionHistorySelection(entries, ["paused", "failed", "done", "mega", "gone"]);

    expect(partition.eligibleIds).toEqual(["paused", "failed"]);
    expect(partition.blocked.map((item) => item.id)).toEqual(["done", "mega"]);
  });

  it("deduplicates selected retries by case-insensitive Windows destination", () => {
    const entries = [
      entry({
        id: "first",
        status: "Paused",
        savePath: "C:\\downloads\\Report.pdf",
      }),
      entry({
        id: "duplicate",
        status: "Failed",
        savePath: "c:/DOWNLOADS/report.PDF",
      }),
    ];

    const partition = partitionHistorySelection(entries, ["first", "duplicate"]);

    expect(partition.eligibleIds).toEqual(["first"]);
    expect(partition.resumeIds).toEqual(["first"]);
    expect(partition.retryIds).toEqual([]);
    expect(partition.duplicateDestinationIds).toEqual(["duplicate"]);
  });

  it("deduplicates paths that Windows resolves through dot segments", () => {
    const entries = [
      entry({
        id: "with-parent",
        savePath: "C:\\downloads\\folder\\..\\report.pdf",
      }),
      entry({
        id: "normalized",
        savePath: "c:/downloads/report.pdf",
      }),
    ];

    const partition = partitionHistorySelection(entries, ["with-parent", "normalized"]);

    expect(partition.eligibleIds).toEqual(["with-parent"]);
    expect(partition.duplicateDestinationIds).toEqual(["normalized"]);
  });

  it("returns no eligible ids for an empty selection", () => {
    const partition = partitionHistorySelection([entry()], []);
    expect(partition.eligibleIds).toEqual([]);
    expect(partition.blocked).toEqual([]);
  });
});

describe("historySelectionHint", () => {
  it("explains a mixed selection instead of silently dropping blocked rows", () => {
    const entries = [
      entry({ id: "paused", status: "Paused" }),
      entry({ id: "mega", status: "Failed", provider: "MEGA" }),
    ];
    const partition = partitionHistorySelection(entries, ["paused", "mega"]);

    expect(historySelectionHint(partition)).toContain("1 can resume");
    expect(historySelectionHint(partition)).toContain("1 cannot");
    expect(historySelectionHint(partition)).toContain("original share");
  });

  it("is empty when nothing is selected", () => {
    expect(historySelectionHint(partitionHistorySelection([entry()], []))).toBe("");
  });
});
