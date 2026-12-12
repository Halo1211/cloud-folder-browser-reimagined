# Testing and known limits

## Run the checks

Run on Windows from the repository root:

```powershell
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
Push-Location app
npm ci
npm test
npm run build
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --manifest-path src-tauri/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --locked
Pop-Location
```

The [Rust workflow](../.github/workflows/rust.yml) runs those checks on
Windows. To exercise the UI with local fixture data, run `npm run dev` in
`app/` and open the URL printed by Vite. For desktop smoke testing, run
`npm run tauri -- dev` from the same directory or extract the portable ZIP
into a fresh writable folder. Check the main panes, compare action, and
dialogs at the default and minimum window sizes.

## Legacy WinForms checks

Run in `old/` with the SDK selected by `old/global.json`:

```powershell
dotnet restore CloudFolderBrowser.sln
dotnet build CloudFolderBrowser.sln -c Release --no-restore -p:TreatWarningsAsErrors=true
dotnet test CloudFolderBrowser.Tests/CloudFolderBrowser.Tests.csproj -c Release --no-build --no-restore
```

The v1.0.4 suite contains 469 test cases. Tests use temporary files, local HTTP
servers, Windows data protection, and STA WinForms fixtures. Cloud credentials
are not required.

The suite covers transfers and resume, segment assembly, checksums, routing,
provider parsing, Windows path validation, synchronization, persisted data,
encrypted backups, DNS/proxy configuration, UI workflows, and archive exports.

Generate reference WinForms UI snapshots from `old/` with:

```powershell
dotnet run --project tools/UiSnapshots/UiSnapshots.csproj -c Release -- artifacts/ui-snapshots
```

## Known limits

- Live OAuth, MEGA sessions, every cloud endpoint, real proxies, browser
  challenges, and external tools are not all tested end-to-end.
- UI fixtures do not cover every display scale, resolution, or interaction.
- Single-stream resume cannot prove representation identity across sessions
  when no remote version validator has been retained.
- Filesystem checks reject existing junctions and symbolic links; they do not
  provide an OS-enforced defense against another process racing to change paths.
- The legacy WinForms DLL plug-in interface executes providers in-process.
