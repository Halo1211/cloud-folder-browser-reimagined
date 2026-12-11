import { describe, expect, it } from "vitest";
import { changedOnlyTree } from "./changedOnly";
import type { ComparisonRow, FileNode } from "./types";

describe("changedOnlyTree", () => {
  it("filters skipped files by full cloud path, not basename", () => {
    const nodes: FileNode[] = [
      { id: "/A/report.pdf", name: "report.pdf", kind: "file", createdUtc: "", modifiedUtc: "", sizeBytes: 1 },
      { id: "/B/report.pdf", name: "report.pdf", kind: "file", createdUtc: "", modifiedUtc: "", sizeBytes: 2 },
    ];
    const skipped: ComparisonRow = {
      id: "skip", fileName: "report.pdf", cloudPath: "/A/report.pdf", targetName: "report.pdf",
      action: "Skip", difference: "UpToDate", reason: "same", sizeBytes: 1, createdUtc: "", modifiedUtc: "",
    };

    expect(changedOnlyTree(nodes, [skipped], true).map((node) => node.id)).toEqual(["/B/report.pdf"]);
  });
});
