import { describe, expect, it } from "vitest";
import { readFile } from "node:fs/promises";

async function mainWindowSource(): Promise<string> {
  return readFile(new URL("./mainWindow.ts", import.meta.url), "utf8");
}

describe("local folder refresh", () => {
  it("repaints the cloud tree from the refreshed comparison snapshot", async () => {
    const source = await mainWindowSource();
    const handlerStart = source.indexOf("onRefreshFolder: () => {");
    const handlerEnd = source.indexOf("}).catch((cause: unknown)", handlerStart);
    const refreshHandler = source.slice(handlerStart, handlerEnd);

    expect(refreshHandler).toMatch(
      /shell\.setSnapshot\(next\);\s*refreshTrees\(\);/,
    );
  });
});
