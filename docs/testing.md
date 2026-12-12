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

## Realistic regression scenarios

Use the local browser preview for the first three scenarios. It uses mock
shares and accounts, so it never needs live credentials. Run the remaining
scenarios with the Tauri and Rust suites, using local HTTP fixtures or
temporary files.

| Scenario | Steps | Expected result |
| --- | --- | --- |
| Recover after an expired share | Select **MEGA / Expired link (demo)**, then connect to the original share again. | The failed selection shows an error and restores the previous share. Connecting again restores the tree and completes the progress bar. |
| Compare and queue a subset | Search for `IMG`, clear the search, select a nested folder, then open **Compare folders**. Review the results, start selected downloads, and pause a job. | Search narrows the visible rows, comparison stays within the selection, and the queue reflects the pause. |
| Cancel or save settings | Change **Concurrent downloads**, press Escape, and reopen Settings. Change it again, select **Done**, and reopen. | Escape leaves the previous value intact. Done keeps the change. |
| Change folders during comparison | Start comparing a large tree, then switch the local folder or loaded share before the scan returns. | The previous scan cannot populate the new folder's comparison or download plan. |
| Resume an interrupted segmented transfer | Start a multi-segment HTTP download, cancel after partial data is written, then queue the same destination again. | The partial segments remain available. The next run reuses valid bytes and verifies the completed file. |
| Browse a pasted web index | Open an h5ai index link without its trailing slash, then load a nested folder. | Both the root and nested files resolve under the index. |
| Preserve checksum baselines | Run two download batches against the same checksum manifest, then open a fresh store to verify both sets of files. | Baselines from both batches remain available, including when their writes overlap. |

For layout checks, resize the browser preview to 900 × 560, 1024 × 600,
1040 × 650, 1280 × 720, 1366 × 768, 1600 × 900, and 2560 × 1080. In each
viewport, check that both file panes are visible, the Name column has room for
filenames, date and size headings align, and Settings, Accounts, Download
history, and comparison results stay within the viewport.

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
