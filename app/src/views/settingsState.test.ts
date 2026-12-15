import { describe, expect, it } from "vitest";
import { readFile } from "node:fs/promises";

// The settings dialog is DOM-heavy and the unit environment has no DOM, so
// these contracts are asserted on the source. Two state bugs are guarded:
// password boxes that started blank silently dropped the saved proxy /
// archive passwords, and a backup import updated the shell snapshot without
// repainting the main window behind the dialog.
async function settingsSource(): Promise<string> {
  return readFile(new URL("./settings.ts", import.meta.url), "utf8");
}

describe("settings dialog state", () => {
  it("loads saved proxy and archive passwords so diagnostics can authenticate", async () => {
    const source = await settingsSource();

    expect(source).toMatch(/textInput\(current\.proxyPassword, \{ type: "password" \}\)/);
    expect(source).toMatch(/textInput\(current\.archivePassword, \{ type: "password" \}\)/);
  });

  it("repaints the main window after a backup import", async () => {
    const source = await settingsSource();
    const start = source.indexOf("const next = await shell.api.importSettingsBackup");
    expect(start).toBeGreaterThan(-1);
    const commit = source.slice(start, source.indexOf("openSettingsDialog(shell);", start));

    expect(commit).toMatch(/await shell\.refreshMain\(\)/);
  });

  it("keeps remote checksum validation separate from downloaded-size checking", async () => {
    const source = await settingsSource();

    expect(source).toMatch(
      /"Validate remote checksums when provided"[\s\S]*?current\.remoteChecksumValidationEnabled/,
    );
    expect(source).toMatch(
      /remoteChecksumValidationEnabled:\s*checked\(validateRemoteChecksums\)/,
    );
    expect(source).toMatch(
      /checkDownloadedFileSize:\s*checked\(checkSize\)/,
    );
  });
});
