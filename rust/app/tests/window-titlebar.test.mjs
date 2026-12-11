import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

const appRoot = new URL("../", import.meta.url);

async function readAppFile(path) {
  return readFile(new URL(path, appRoot), "utf8");
}

test("Tauri window is undecorated, shadowed, and remains resizable", async () => {
  const config = JSON.parse(await readAppFile("src-tauri/tauri.conf.json"));
  const [mainWindow] = config.app.windows;

  assert.equal(mainWindow.decorations, false);
  assert.equal(mainWindow.shadow, true);
  assert.equal(mainWindow.resizable, true);
});

test("default capability grants the custom titlebar window actions", async () => {
  const capability = JSON.parse(
    await readAppFile("src-tauri/capabilities/default.json"),
  );

  for (const permission of [
    "core:window:allow-minimize",
    "core:window:allow-toggle-maximize",
    "core:window:allow-close",
    "core:window:allow-start-dragging",
  ]) {
    assert.ok(capability.permissions.includes(permission), permission);
  }
});

test("custom titlebar includes the app identity and drag region", async () => {
  const source = await readAppFile("src/views/windowTitlebar.ts");

  assert.match(source, /Cloud Folder Browser Reimagined/);
  assert.match(source, /data-tauri-drag-region/);
  assert.match(source, /cloud-browser-icon\.png/);
});

test("browser preview renders inert controls while Tauri uses window APIs", async () => {
  const source = await readAppFile("src/views/windowTitlebar.ts");

  assert.match(source, /getCurrentWindow/);
  assert.match(source, /isTauri\(\)/);
  assert.match(source, /toggleMaximize/);
  assert.match(source, /\.minimize\(/);
  assert.match(source, /\.close\(/);
});
