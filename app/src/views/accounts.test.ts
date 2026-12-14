import { describe, expect, it } from "vitest";
import { readFile } from "node:fs/promises";

// The accounts grid is DOM-heavy and the unit test environment has no DOM,
// so the interaction contract is asserted on the rendered source. The bug
// this guards: double-click used to set the selection and then click the
// Activate button, whose `disabled` flag still reflected the *previous*
// selection, so double-clicking a row did nothing unless it had already
// been selected before.
async function accountsSource(): Promise<string> {
  return readFile(new URL("./accounts.ts", import.meta.url), "utf8");
}

describe("accounts dialog double-click", () => {
  it("activates the double-clicked account directly instead of a stale disabled button", async () => {
    const source = await accountsSource();
    const start = source.indexOf('tr.addEventListener("dblclick"');
    expect(start).toBeGreaterThan(-1);
    const handler = source.slice(start, source.indexOf("tbody.append(tr)", start));

    expect(handler).not.toMatch(/activateButton\.click\(\)/);
    expect(handler).toMatch(/activateSelected\(\)/);
  });

  it("shares one activation routine between the Activate button and double-click", async () => {
    const source = await accountsSource();

    expect(source).toMatch(/const activateSelected = \(\): void => \{[\s\S]*?activateAccount\(/);
    expect(source).toMatch(/button\("Activate", "primary", activateSelected\)/);
  });
});
