# Contributing

Thank you for improving Cloud Folder Browser Reimagined. Bug fixes, provider compatibility updates, tests, and focused interface improvements are welcome.

## Development setup

Install stable Rust, Node.js 22 with npm, and the Windows prerequisites in
[README.md](README.md), then run:

```powershell
cargo test --locked --workspace
Push-Location app
npm ci
npm run tauri -- dev
Pop-Location
```

The main Cargo workspace is at the repository root. The Tauri backend lives
in `app/src-tauri/` and the frontend in `app/src/`. See the
[test guide](docs/testing.md) for the full Windows checks and the legacy suite.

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

Tauri icons live in `app/src-tauri/icons/`. The WinForms asset generator
lives in `old/tools/GenerateBrandAssets.ps1` and uses `ffmpeg` for GIF generation.
