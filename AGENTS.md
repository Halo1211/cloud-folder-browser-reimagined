# AGENTS.md — Porting Cloud Folder Browser to Rust + egui

## Goal
Port the C#/.NET WinForms application (`old/CloudFolderBrowser.sln`, ~47 thousand lines) to
**Rust (backend) + egui/eframe (native UI)** in the workspace root (`crates/` and `app/`), with
equivalent features. The existing C# code is the **reference specification**. Do not change or
delete it.

## Mandatory rules
1. **Start with a skill.** Use the `using-superpowers` skill at the start of a session. Follow
   `brainstorming`, then `writing-plans`, `test-driven-development`, and
   `verification-before-completion`. For porting rules, use the `csharp-to-rust-port` skill.
2. **Crate documentation through Context7 MCP.** Check it before using the API of any crate
   (egui, tokio, reqwest, serde, etc.). Do not rely on memory.
3. **Follow the phase order** in `docs/rust-migration/PLAN.md`. Finish one phase, then tick its
   progress in that file.
4. **Every module has tests.** Port the tests from `old/CloudFolderBrowser.Tests` into
   `#[cfg(test)]` or `tests/` too. Before declaring work done, run:
   `cargo fmt --all && cargo clippy --workspace -- -D warnings && cargo test --workspace`
5. Do not use `unwrap()`/`expect()` in production code. Use `thiserror` in libraries and
   `anyhow` in the application.
6. Small commits per task, with messages in English (`feat(core): ...`).

## Source project map
| C# | Contents | Rust target |
|---|---|---|
| `old/MegaApiClient/` | MEGA API client (AES crypto, nodes) | `mega-client` crate |
| `old/WebDAVClient/` | WebDAV client | `webdav-client` crate |
| `old/YandexDiskSharp/` | Yandex Disk client | `yandex-disk` crate |
| `old/CloudFolderBrowser/Providers` | Provider contracts + registry | `crates/cfb-providers` |
| `old/CloudFolderBrowser/Networking` | HTTP, DoH/DoT DNS, proxy, debrid, checksum, bandwidth | `crates/cfb-net` |
| `old/CloudFolderBrowser/Download` | Queue, resume, segmented downloads, history | `crates/cfb-download` |
| `old/CloudFolderBrowser/Sync`, `Folder` | Local vs remote folder comparison | `crates/cfb-model` |
| `old/CloudFolderBrowser/Accounts` | Encrypted accounts | `crates/cfb-accounts` |
| `old/CloudFolderBrowser/JDownloader`, `old/CloudFolderBrowser/FogLink` | Export/integration | `crates/cfb-export` |
| `old/CloudFolderBrowser/` (forms, theme, tree view), `old/Aga.Controls` | WinForms UI | `app/` (egui/eframe native UI) |
