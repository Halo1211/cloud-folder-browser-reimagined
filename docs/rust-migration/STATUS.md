# Migration status: C# WinForms → Rust + Tauri (2026-12-11)

**Done.** All phases in `PLAN.md` are checked off.

| Crate | Contents |
|---|---|
| mega-client, webdav-client, yandex-disk | Cloud clients (MEGA crypto verified against independent known-answer vectors) |
| cfb-net | HTTP factory, proxy, DNS/DoH/DoT, segmented resume, checksums, debrid, FlareSolverr |
| cfb-providers | Provider registry + MEGA/Allsync/Yandex/WebDAV/public files/web index |
| cfb-download | Queue, per-host scheduling, resume, MEGA, history, extract/PAR2 |
| cfb-model, cfb-accounts, cfb-export | Folder tree + sync plan, encrypted accounts/backup, JDownloader/FogLink |
| rust/app | Tauri v2 GUI matching the original WinForms + custom title bar |

- Tests: 500 workspace + 30 app (Rust) + 9 frontend (vitest), all green; `fmt` + `clippy -D warnings` clean.
- Bug passes: 21 findings (pass 1) + 35 findings from the comprehensive hunt (pass 2, fixed by Luna via Codex), each with a test.
- Release: `rust/app/src-tauri/target/release/bundle/` (MSI + NSIS + SHA256SUMS.txt) and portable ZIP in `target/release/portable/` (`npm run portable`).

## Known limitations
- DPAPI secrets from the C# version cannot be read; they are flagged as `legacy_dpapi_secret` and must be entered again.
- Plugin loading (`CloudProviderRegistry.LoadPlugins`) is not ported (see DECISIONS.md).
- The installer is unsigned.
