import { describe, expect, it } from "vitest";
import { readFile } from "node:fs/promises";

const appRoot = new URL("../", import.meta.url);

async function readAppFile(path) {
  return readFile(new URL(path, appRoot), "utf8");
}

describe("Tauri window titlebar", () => {
it("opens at a compact size and can fit a short desktop work area", async () => {
  const config = JSON.parse(await readAppFile("src-tauri/tauri.conf.json"));
  const [mainWindow] = config.app.windows;

  expect(mainWindow.width / mainWindow.height).toBeCloseTo(16 / 10);
  // 1000x625 fits a 1024-wide screen outright, and its height leaves the
  // Windows taskbar (~48px) clear of the 1280x720 work area (672px).
  expect(mainWindow.width).toBeLessThanOrEqual(1024);
  expect(mainWindow.height).toBeLessThanOrEqual(650);
  expect(mainWindow.minWidth).toBeLessThanOrEqual(900);
  expect(mainWindow.minHeight).toBeLessThanOrEqual(600);
});

it("is undecorated, shadowed, and remains resizable", async () => {
  const config = JSON.parse(await readAppFile("src-tauri/tauri.conf.json"));
  const [mainWindow] = config.app.windows;

  expect(mainWindow.decorations).toBe(false);
  expect(mainWindow.shadow).toBe(true);
  expect(mainWindow.resizable).toBe(true);
});

it("grants the custom titlebar window actions", async () => {
  const capability = JSON.parse(
    await readAppFile("src-tauri/capabilities/default.json"),
  );

  for (const permission of [
    "core:window:allow-minimize",
    "core:window:allow-toggle-maximize",
    "core:window:allow-close",
    "core:window:allow-start-dragging",
  ]) {
    expect(capability.permissions, permission).toContain(permission);
  }
});

it("includes the app identity and drag region", async () => {
  const source = await readAppFile("src/views/windowTitlebar.ts");

  expect(source).toMatch(/Cloud Folder Browser Reimagined/);
  expect(source).toMatch(/data-tauri-drag-region/);
  expect(source).toMatch(/cloud-browser-icon\.png/);
});

it("keeps browser preview inert while Tauri uses window APIs", async () => {
  const source = await readAppFile("src/views/windowTitlebar.ts");

  expect(source).toMatch(/getCurrentWindow/);
  expect(source).toMatch(/isTauri\(\)/);
  expect(source).toMatch(/toggleMaximize/);
  expect(source).toMatch(/\.minimize\(/);
  expect(source).toMatch(/\.close\(/);
});
});
