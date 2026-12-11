import { readFile } from "node:fs/promises";
import { describe, expect, it } from "vitest";

describe("Tauri content security policy", () => {
  it("allows only the required app IPC, local assets, and inline styles", async () => {
    const config = JSON.parse(await readFile(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8"));
    const csp = config.app.security.csp;

    expect(csp.split(";").map((directive) => directive.trim())).toContain("default-src 'self'");
    expect(csp.split(";").map((directive) => directive.trim())).toContain("connect-src ipc: http://ipc.localhost");
    expect(csp.split(";").map((directive) => directive.trim())).toContain("img-src 'self' data: asset:");
    expect(csp).not.toContain("unsafe-eval");
  });
});
