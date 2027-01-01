<div align="center">
  <img src="app/assets/icon-128.png" width="128" alt="Cloud Folder Browser Reimagined logo">
  <h1>Cloud Folder Browser Reimagined</h1>
  <p>Browse public cloud shares, compare them with a local folder, and download the files you need.</p>
  <p>
    <a href="https://github.com/Halo1211/cloud-folder-browser-reimagined/releases/latest"><img src="https://img.shields.io/badge/version-1.0.12-D6A15B" alt="Version 1.0.12"></a>
    <a href="https://github.com/Halo1211/cloud-folder-browser-reimagined/actions/workflows/rust.yml"><img src="https://github.com/Halo1211/cloud-folder-browser-reimagined/actions/workflows/rust.yml/badge.svg" alt="Rust build status"></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-20201D" alt="GPL-3.0 license"></a>
    <a href="#requirements"><img src="https://img.shields.io/badge/platform-Windows%20x64-20201D" alt="Windows x64"></a>
  </p>
</div>

Rust with a native egui desktop GUI is the primary application. The original C# WinForms solution is preserved under [old/](old/README.md) as a feature and test reference.

## Download

Use the standalone EXE, MSI, NSIS installer, or portable ZIP on the
[releases page](https://github.com/Halo1211/cloud-folder-browser-reimagined/releases).
Older releases may contain the WinForms edition. To run the portable
edition, extract the ZIP to a writable folder and keep the `portable` marker
beside the executable.

1. Open the application and add a cloud share.
2. Choose a local folder and select the remote folders to compare.
3. Select **Compare folders**.
4. Review the **Download**, **Overwrite**, **Skip**, or **Rename** actions.
5. Start the transfer. Use **Download history** to resume interrupted HTTP jobs.

The executable is unsigned. Check `SHA256SUMS.txt` from the release before running it.

## Features

- Public-share browsing and local folder comparison.
- Resumable HTTP transfers, validated byte ranges, optional segmented downloads,
  remote checksums, and local SHA-256 manifests.
- Download history, retries, per-host scheduling, priorities, bandwidth limits,
  speed, and estimated completion time.
- Encrypted accounts and share passwords, with automatic direct/debrid routing.
- DNS-over-HTTPS/TLS, custom DNS, HTTP(S)/SOCKS proxies, and per-provider routes.
- Password-encrypted settings backups, JDownloader exports, and optional archive
  extraction and PAR2 repair.
- Light, dark, and system themes.

See the [changelog](CHANGELOG.md) for the changes in v1.0.12.

## Supported sources

| Source | Public-share support | Notes |
| --- | --- | --- |
| MEGA | Files and folders | Native downloads and account imports; eligible debrid routes are optional |
| AllSync / Qloud | Files and folders | Password-protected shares and WebDAV transfers |
| Yandex Disk | Public resources | OAuth tokens support account imports |
| Dropbox | Files and folder ZIP downloads | Private account browsing is not implemented |
| Google Drive | Files and document exports | Docs, Sheets, and Slides exports; public folder browsing is not implemented |
| TeraBox | Share links | Requires an active debrid account that supports the source |
| Generic HTTP(S) | Direct files and hoster links | Some hosters require a configured resolver |
| h5ai / The Trove | Web indexes | Availability depends on the source site |

The account manager also stores and validates WebDAV, Dropbox, Google Drive,
AllDebrid, Real-Debrid, Debrid-Link, Premiumize.me, and TorBox credentials.
Adding an account does not provide private folder browsing for every provider.
Access depends on the provider, account plan, and supported host list.

## Requirements

- Windows 10 or Windows 11, x64.
- Source builds require Rust 1.92 or later and the Visual Studio C++ build tools with a Windows SDK.

Optional tools:

- [FlareSolverr](https://github.com/FlareSolverr/FlareSolverr) or [TRAWL](https://github.com/germondai/trawl) for supported browser challenges.
- JDownloader 2 for exported link packages.
- 7-Zip for RAR, 7z, and password-protected archive extraction.
- PAR2 command-line tools for archive repair.

To connect TRAWL, enable browser sessions under **Settings → Downloads → Cloudflare access**. The default server URL is `http://127.0.0.1:8191`. Change **Server URL** if your instance uses a different address, then select **Test connection** before saving. [TRAWL API compatibility](https://github.com/germondai/trawl/blob/dev/apps/docs/api-reference/flaresolvr-compat.md)

## Build from source

```powershell
git clone https://github.com/Halo1211/cloud-folder-browser-reimagined.git
cd cloud-folder-browser-reimagined
cargo test --locked --workspace
cargo run -p cfb-app
```

Create the Windows x64 release package:

```powershell
./tools/Build-Release.ps1
```

The script builds the standalone EXE, MSI, NSIS installer, portable ZIP, and
SHA-256 manifest under `release/`. The tag workflow publishes those assets. It needs WiX
Toolset 3.14 and NSIS 3: set `CFB_WIX_DIR` and `CFB_MAKENSIS` when they are not
in the default `%LOCALAPPDATA%\tauri` locations.

See [CONTRIBUTING.md](CONTRIBUTING.md) for development instructions and
[docs/testing.md](docs/testing.md) for test coverage and known limits.

## Data and privacy

Account data, download history, and checksum manifests are stored under
`%LOCALAPPDATA%\CloudFolderBrowser`. Portable mode uses a `data` directory
beside the executable. Saved secrets use Windows Credential Manager and can
require re-entry on a different PC. Exported `.cfbackup` files use
password-derived AES-GCM encryption.

Download destinations must use physical folders rather than junctions or
symbolic links.
See [SECURITY.md](SECURITY.md) before sharing logs or reporting a vulnerability.

## Provider extensions

The native app registers providers through [cfb-providers](crates/cfb-providers).
The WinForms DLL plug-in interface belongs to the legacy edition.

## Credits and license

Based on [ptrsuder/cloud-folder-browser](https://github.com/ptrsuder/cloud-folder-browser).
The repository includes adapted MEGA, WebDAV, Yandex Disk, and TreeViewAdv libraries.
Upstream attribution and license files are retained where the upstream provided
one (MEGA, Yandex Disk, TreeViewAdv); the WebDAV client is adapted from its
upstream project without a bundled license file.

Distributed under the GNU General Public License v3.0. See [LICENSE](LICENSE).
