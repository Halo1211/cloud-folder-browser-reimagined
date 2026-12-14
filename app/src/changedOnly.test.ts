import { describe, expect, it } from "vitest";
import { changedOnlyTree } from "./changedOnly";
import type { ComparisonRow, FileNode } from "./types";

function file(id: string, name: string): FileNode {
  return {
    id,
    name,
    kind: "file",
    createdUtc: "",
    modifiedUtc: "",
    sizeBytes: 1,
  };
}

function folder(id: string, name: string, children: FileNode[]): FileNode {
  return {
    id,
    name,
    kind: "folder",
    createdUtc: "",
    modifiedUtc: "",
    sizeBytes: 0,
    children,
  };
}

function planRow(cloudPath: string, action: ComparisonRow["action"] = "Skip"): ComparisonRow {
  return {
    id: `plan:${cloudPath}`,
    fileName: cloudPath.split("/").pop() ?? cloudPath,
    cloudPath,
    targetName: cloudPath.split("/").pop() ?? cloudPath,
    action,
    difference: action === "Skip" ? "UpToDate" : "Missing",
    reason: "",
    sizeBytes: 1,
    createdUtc: "",
    modifiedUtc: "",
  };
}

const ids = (nodes: FileNode[]): string[] => {
  const out: string[] = [];
  const walk = (items: FileNode[]): void => {
    for (const node of items) {
      out.push(node.id);
      walk(node.children ?? []);
    }
  };
  walk(nodes);
  return out;
};

describe("changedOnlyTree", () => {
  it("filters skipped files by full cloud path, not basename", () => {
    const nodes: FileNode[] = [
      file("/A/report.pdf", "report.pdf"),
      file("/B/report.pdf", "report.pdf"),
    ];

    expect(
      changedOnlyTree(nodes, [planRow("/A/report.pdf")], true).map((node) => node.id),
    ).toEqual(["/B/report.pdf"]);
  });

  it("rebuilds share-relative paths for synthetic preview ids", () => {
    const nodes = [
      folder("cloud-root", "Family archive 2024", [
        folder("cloud-photos", "Photos", [
          file("cloud-img-2041", "IMG_2041.jpg"),
          file("cloud-img-2042", "IMG_2042.jpg"),
        ]),
      ]),
    ];

    const result = changedOnlyTree(nodes, [planRow("/Photos/IMG_2041.jpg")], true);

    expect(ids(result)).toEqual(["cloud-root", "cloud-photos", "cloud-img-2042"]);
  });

  it("matches paths case-insensitively like the Windows filesystem", () => {
    const nodes = [
      folder("cloud-root", "Share", [
        folder("cloud-photos", "Photos", [
          file("cloud-img", "IMG_2041.jpg"),
          file("cloud-other", "other.jpg"),
        ]),
      ]),
    ];

    expect(
      ids(changedOnlyTree(nodes, [planRow("/photos/IMG_2041.JPG")], true)),
    ).toEqual(["cloud-root", "cloud-photos", "cloud-other"]);
  });

  it("drops folders emptied by the filter but keeps the share root and empty folders", () => {
    const nodes = [
      folder("cloud-root", "Share", [
        folder("cloud-photos", "Photos", [file("cloud-img", "IMG_2041.jpg")]),
        folder("cloud-empty", "Empty", []),
      ]),
    ];

    const result = changedOnlyTree(nodes, [planRow("/Photos/IMG_2041.jpg")], true);

    expect(ids(result)).toEqual(["cloud-root", "cloud-empty"]);
  });

  it("returns the tree untouched when only-changed is off or nothing is skipped", () => {
    const nodes = [file("/A/report.pdf", "report.pdf")];

    expect(changedOnlyTree(nodes, [planRow("/A/report.pdf")], false)).toBe(nodes);
    expect(changedOnlyTree(nodes, [planRow("/A/report.pdf", "Download")], true)).toBe(nodes);
  });
});
