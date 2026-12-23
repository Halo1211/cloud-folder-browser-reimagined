# Migration status: C# WinForms → Rust + egui (2026-12-23)

**Done**, except the visual verification against the reference screenshots that needs the user's eyes.

| Crate | Contents |
|---|---|
| mega-client, webdav-client, yandex-disk | Cloud clients (MEGA crypto verified against independent known-answer vectors) |
| cfb-net | HTTP factory, proxy, DNS/DoH/DoT, segmented resume, checksums, debrid, FlareSolverr |
| cfb-providers | Provider registry + MEGA/Allsync/Yandex/WebDAV/public files/web index |
| cfb-download | Queue, per-host scheduling, resume, MEGA, history, extract/PAR2 |
| cfb-model, cfb-accounts, cfb-export | Folder tree + sync plan, encrypted accounts/backup, JDownloader/FogLink |
| app | Native egui/eframe GUI matching the original WinForms |

- Local Windows verification (2026-12-23): the full Rust workspace suite passes in debug and release, together with `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings`.
- The Windows CI workflow checks the Rust workspace.
- Bug passes: 21 findings (pass 1) + 35 findings from the comprehensive hunt (pass 2, fixed by Luna via Codex) + about 50 verified findings from the 2026-12-15 Muse Free audit (pass 3), plus the 2026-12-17 and 2026-12-23 passes recorded in `CHANGELOG.md`, each with a test where the crate allows it.
- GUI pass (2026-12-15): typography rescaled to logical desktop sizes, every dialog header gained a close button, and long settings dialogs pin their footer. A second pass reduced the base text to 13px and tightened control heights after visual feedback.
- `tools/Build-Release.ps1` puts the MSI, NSIS installer, portable ZIP, and their SHA-256 manifest in `release/`.

## Known limitations
- DPAPI secrets from the C# version cannot be read; they are flagged as `legacy_dpapi_secret` and must be entered again.
- Plugin loading (`CloudProviderRegistry.LoadPlugins`) is not ported (see DECISIONS.md).
- The installer is unsigned.
