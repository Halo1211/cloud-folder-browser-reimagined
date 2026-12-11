// Application version shown in the header ("v 1.0.4").
//
// Source of truth is the WinForms product version:
// CloudFolderBrowser/CloudFolderBrowser.csproj <Version>1.0.4</Version>
// (README badge and CHANGELOG agree; MainForm.GetApplicationVersion()
// reads the assembly Major.Minor.Build). The Tauri port mirrors that
// single value in package.json (read here, so the label never comes
// from mock fixture data), tauri.conf.json, src-tauri/Cargo.toml and
// mock-data.json — keep all four in sync when the version bumps.
import packageJson from "../package.json";

export const APP_VERSION: string = packageJson.version;
