# Migration decisions

- 2026-12-23: The desktop UI is native egui/eframe; the Tauri shell and web
  frontend were removed in 1.0.9. Tauri mentions in older entries below are
  historical.

- 2026-12-12: The Rust workspace moved to the repository root, the desktop app
  to `app/`, and the original WinForms projects and tools to `old/`. The
  primary release workflow packages the desktop app.

- 2026-12-11: The planned `cfb-core` responsibilities were split into small crates so workers could work in parallel:
  `cfb-model` (Folder/ + Sync/: folder tree, comparison/sync plan, checksum manifest) and
  `cfb-accounts` (Accounts/ + ShareCredentialCacheCodec + SettingsBackupService).
  The desktop app backend depends on the service crates directly.
- DPAPI (ProtectedData) is replaced by a key in the OS keyring (crate `keyring`) + AES-GCM.
- 2026-12-11: networking lives in its own crate `cfb-net` (parallel work). Clients must support streaming + byte ranges + progress/cancellation; add these where missing in phase 2.
- 2026-12-11: OpenCode Go weekly quota exhausted -> porter switched to muse-ember-1.1-free, reviewer to deepseek-v4.1-flash-free (switch back to Luna / deepseek-v4-pro when the quota returns).
- 2026-12-11: export (JDownloader/, FogLink/) goes to its own crate `cfb-export`.
- 2026-12-11: DPAPI migration is explicit, never silently lossy. Values the C# app wrote with
  `ProtectedData.Protect` (detected by the DPAPI blob header signature in `cfb-accounts::is_legacy_dpapi_blob`)
  cannot be decrypted by the Rust build. Account profiles return an empty secret with
  `CloudAccountProfile.legacy_dpapi_secret = true` so the UI can prompt for re-entry while the
  account itself still loads; the saved-share-password cache and backup capture fail with the
  distinct `SecretError::LegacyDpapiSecret` instead of a generic decryption error or an empty
  password. Backups therefore do not preserve DPAPI-protected secrets: users upgrading from the
  C# app must re-enter account/share/proxy passwords (or export an encrypted backup from the C#
  app first, which carries the plaintext secrets inside the password-protected envelope).
  `accounts.json` entries with `null` fields are normalized to empty/default values like C#,
  so a `null` `ProtectedSecret` loads as an empty (non-legacy) secret rather than discarding
  every account.
- 2026-12-11: free quota for deepseek-v4.1-flash-free and big-pickle used up -> reviewer = subq-savant-1.4-free plus reviews by the lead (Claude).
- 2026-12-11: Go quota available again -> porter back to gpt-6-luna, reviewer back to deepseek-v4-pro; Ember/Savant stay as extra workers.
- 2026-12-11: user request -> use free models only: porter=muse-ember-1.1-free, reviewer=deepseek-v4.1-flash-free, extras: savant, big-pickle, deepseek flash. Go is only a fallback.
- 2026-12-11: C# provider plugin loading (`CloudProviderRegistry.LoadPlugins`: external
  .NET DLL discovery via collectible `AssemblyLoadContext`, unload-on-failure) is **not
  ported**. Rust has no equivalent in-process .NET assembly loading, and loading native
  plugin libraries across the provider ABI would be unsafe and out of scope. The Rust
  equivalent is compile-time registration: providers are linked into the host binary and
  registered through `CloudProviderRegistry::register_v1_folder` /
  `register_v2_folder` / `register_v2` / `register_descriptor(s)` /
  `create_default_with_allsync_password_store`. Add a provider by implementing the
  `cfb-providers` traits and registering it at startup; there is no directory scan and
  no runtime unload. (Fixes review finding #8 for `cfb-providers`.)
- 2026-12-11 (final bug pass, lead decision): all 21 bug-hunt findings get fixed. #13: package folder uses `\` on Windows (C# parity). #21: ProviderProxyRule/RouteCatalog consolidated in cfb-net; cfb-accounts reuses them. Atomic file replacement: write temp + `MoveFileEx(REPLACE_EXISTING|WRITE_THROUGH)` (std::fs::rename on Windows) without a delete step.
- 2026-12-11: portable mode = a `portable` marker next to the exe -> data in `.\data` (incl. WebView2). Secrets stay in Windows Credential Manager (per user/PC), noted in README-portable.
- 2026-12-12: per user, fixes go to Luna via the Codex CLI (tools/agents/codex-dispatch.sh); Claude stays lead/verifier and does not write fixes itself.
