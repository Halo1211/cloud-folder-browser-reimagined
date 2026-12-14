import { describe, expect, it } from "vitest";
import { readFile } from "node:fs/promises";

import type { ComparisonRow } from "../types";
import { validatePreviewRows } from "./syncPreview";

function row(overrides: Partial<ComparisonRow> = {}): ComparisonRow {
  return {
    id: "/Photos/IMG_2041.jpg",
    fileName: "IMG_2041.jpg",
    cloudPath: "/Photos/IMG_2041.jpg",
    targetName: "IMG_2041.jpg",
    action: "Download",
    difference: "Missing",
    reason: "File is missing locally",
    sizeBytes: 1024,
    createdUtc: "2024-05-18T09:12:00Z",
    modifiedUtc: "2024-05-18T09:12:00Z",
    ...overrides,
  };
}

describe("validatePreviewRows", () => {
  it("accepts a plan whose transfer targets are unique", () => {
    expect(
      validatePreviewRows([
        row(),
        row({
          id: "/Videos/walk.mp4",
          fileName: "walk.mp4",
          cloudPath: "/Videos/walk.mp4",
          targetName: "walk.mp4",
        }),
      ]),
    ).toBeNull();
  });

  it("rejects a rename whose target name is blank", () => {
    expect(
      validatePreviewRows([row({ action: "Rename", targetName: "   " })]),
    ).toBe("A renamed file must have a target name.");
  });

  it("rejects two transfers that would write the same file in one folder", () => {
    expect(
      validatePreviewRows([
        row(),
        row({
          id: "/Photos/IMG_2041-copy.jpg",
          fileName: "IMG_2041-copy.jpg",
          cloudPath: "/Photos/IMG_2041-copy.jpg",
          action: "Rename",
          targetName: "img_2041.JPG",
        }),
      ]),
    ).toBe("Multiple files map to the same download target: img_2041.JPG");
  });

  it("rejects distinct source names that sanitize to the same Windows path", () => {
    expect(
      validatePreviewRows([
        row({
          id: "/Photos/report?.bin",
          fileName: "report?.bin",
          cloudPath: "/Photos/report?.bin",
          targetName: "report?.bin",
        }),
        row({
          id: "/Photos/report_.bin",
          fileName: "report_.bin",
          cloudPath: "/Photos/report_.bin",
          targetName: "report_.bin",
        }),
      ]),
    ).toBe("Multiple files map to the same download target: report_.bin");
  });

  it("matches the backend's partial percent decoding for malformed UTF-8 escapes", () => {
    expect(
      validatePreviewRows([
        row({
          id: "/Photos/%41%FF.bin",
          fileName: "%41%FF.bin",
          cloudPath: "/Photos/%41%FF.bin",
          targetName: "%41%FF.bin",
        }),
        row({
          id: "/Photos/A%FF.bin",
          fileName: "A%FF.bin",
          cloudPath: "/Photos/A%FF.bin",
          targetName: "A%FF.bin",
        }),
      ]),
    ).toBe("Multiple files map to the same download target: A%FF.bin");
  });

  it("allows the same target name in different cloud folders", () => {
    expect(
      validatePreviewRows([
        row(),
        row({
          id: "/Videos/IMG_2041.jpg",
          fileName: "IMG_2041.jpg",
          cloudPath: "/Videos/IMG_2041.jpg",
        }),
      ]),
    ).toBeNull();
  });

  it("ignores skipped rows when checking collisions", () => {
    expect(
      validatePreviewRows([
        row(),
        row({
          id: "/Photos/skipped.jpg",
          fileName: "skipped.jpg",
          cloudPath: "/Photos/skipped.jpg",
          action: "Skip",
          targetName: "IMG_2041.jpg",
        }),
      ]),
    ).toBeNull();
  });

  it("disables Continue while the plan is being saved and recovers on failure", async () => {
    const source = await readFile(new URL("./syncPreview.ts", import.meta.url), "utf8");

    expect(source).toMatch(/continueButton\.disabled = true;/);
    expect(source).toMatch(/catch \(error\) \{\s*continueButton\.disabled = false;/);
  });
});
