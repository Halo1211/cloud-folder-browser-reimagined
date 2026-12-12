# Migration status: C# WinForms → Rust + Tauri (2026-12-12)

**Done.** All phases in `PLAN.md` are checked off.

| Crate | Contents |
|---|---|
| mega-client, webdav-client, yandex-disk | Cloud clients (MEGA crypto verified against independent known-answer vectors) |
| cfb-net | HTTP factory, proxy, DNS/DoH/DoT, segmented resume, checksums, debrid, FlareSolverr |
| cfb-providers | Provider registry + MEGA/Allsync/Yandex/WebDAV/public files/web index |
| cfb-download | Queue, per-host scheduling, resume, MEGA, history, extract/PAR2 |
| cfb-model, cfb-accounts, cfb-export | Folder tree + sync plan, encrypted accounts/backup, JDownloader/FogLink |
| rust/app | Tauri v2 GUI matching the original WinForms + custom title bar |

- Local Windows verification: 500 workspace tests, 39 Tauri backend tests, and 12 frontend tests passed. Rust formatting, Clippy, and the frontend production build passed.
- The Windows CI workflow checks the Rust workspace and the separate Tauri backend and frontend.
- Bug passes: 21 findings (pass 1) + 35 findings from the comprehensive hunt (pass 2, fixed by Luna via Codex), each with a test.
- Windows build outputs under `rust/app/src-tauri/target/release/`: MSI and NSIS with installer checksums in `bundle/`, and the portable ZIP with its own SHA-256 manifest in `portable/` (`npm run portable`).

## Known limitations
- DPAPI secrets from the C# version cannot be read; they are flagged as `legacy_dpapi_secret` and must be entered again.
- Plugin loading (`CloudProviderRegistry.LoadPlugins`) is not ported (see DECISIONS.md).
- The installer is unsigned.
