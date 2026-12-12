// Packs the release executable into a portable ZIP (no installer needed).
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, rmSync, writeFileSync, copyFileSync, readFileSync } from "node:fs";
import { basename, join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const conf = JSON.parse(readFileSync(join(root, "src-tauri", "tauri.conf.json"), "utf8"));
const release = join(root, "src-tauri", "target", "release");
const outDir = join(release, "portable");
const stage = join(outDir, "CloudFolderBrowser-Reimagined");
const zip = join(outDir, `CloudFolderBrowser-Reimagined-${conf.version}-portable-x64.zip`);

rmSync(outDir, { recursive: true, force: true });
mkdirSync(stage, { recursive: true });
copyFileSync(join(release, "cloud-folder-browser.exe"), join(stage, "CloudFolderBrowser.exe"));
writeFileSync(join(stage, "portable"), "");
writeFileSync(join(stage, "README-portable.txt"), [
  `Cloud Folder Browser Reimagined ${conf.version} (portable)`,
  "",
  "1. Extract this whole folder into a writable location (e.g. Documents or a USB drive),",
  "   not into Program Files and not run from inside the ZIP preview.",
  "2. Start CloudFolderBrowser.exe.",
  "",
  "All settings, accounts, download history and caches are kept in the `data` folder",
  "next to the exe. Delete the `portable` file to use %LOCALAPPDATA% instead.",
  "Requires Microsoft Edge WebView2 Runtime (built into Windows 10 and 11).",
  "Saved account secrets are protected with the Windows Credential Manager of the",
  "current user; on another PC you must enter them again.",
  "",
].join("\r\n"));
// Pass the paths through the environment instead of interpolating them into
// the PowerShell command: a clone path containing an apostrophe (for example
// C:\Users\O'Brien\...) would otherwise terminate the single-quoted string
// and break Compress-Archive.
execFileSync("powershell", ["-NoProfile", "-Command",
  "Compress-Archive -LiteralPath $env:CFB_PORTABLE_STAGE -DestinationPath $env:CFB_PORTABLE_ZIP -Force"],
  { stdio: "inherit", env: { ...process.env, CFB_PORTABLE_STAGE: stage, CFB_PORTABLE_ZIP: zip } });
const digest = createHash("sha256").update(readFileSync(zip)).digest("hex");
writeFileSync(join(outDir, "SHA256SUMS.txt"), `${digest} *${basename(zip)}\n`);
console.log(zip);
