# Contributing

Thank you for improving Cloud Folder Browser Reimagined. Bug fixes, provider compatibility updates, tests, and focused interface improvements are welcome.

## Development setup

Install stable Rust and the Windows prerequisites in [README.md](README.md),
then run:

```powershell
cargo test --locked --workspace
cargo run -p cfb-app
```

The main Cargo workspace is at the repository root. The native desktop app
lives in `app/` (egui UI in `app/src/ui/`, backend adapter in
`app/src/backend.rs`). See the [test guide](docs/testing.md) for the full
Windows checks and the legacy suite.

## Pull requests

- Keep each pull request focused on one problem.
- Add or update tests when changing transfer, provider, account, sync, or network behavior.
- Do not commit access tokens, passwords, `portable.config`, crash dumps, download logs, or build output.
- Preserve compatibility with saved settings and download history unless the change includes a documented migration.
- Run the full test suite before opening the pull request.

## Providers

Implement new Rust providers in `crates/cfb-providers/` and register them in
the default registry. Keep provider logic independent of the UI.

## Branding assets

App icons live in `app/assets/` and `tools/installer/app.ico`. The WinForms
asset generator lives in `old/tools/GenerateBrandAssets.ps1` and uses `ffmpeg`
for GIF generation.
