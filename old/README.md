# Legacy C# WinForms edition

This directory preserves the original Windows application, its libraries, and
its tests as the reference for the [Rust/Tauri application](../README.md).

Open `CloudFolderBrowser.sln` from this directory with the .NET SDK selected
by `global.json`. Run the legacy build and tests from here:

```powershell
dotnet restore CloudFolderBrowser.sln
dotnet build CloudFolderBrowser.sln -c Release --no-restore -p:TreatWarningsAsErrors=true
dotnet test CloudFolderBrowser.Tests/CloudFolderBrowser.Tests.csproj -c Release --no-build --no-restore
```

The original release, branding, and snapshot tools live in `tools/`.
The legacy release script writes its packages to `old/release/` relative to
the repository root. The [repo test guide](../docs/testing.md) lists checks
for both editions.
