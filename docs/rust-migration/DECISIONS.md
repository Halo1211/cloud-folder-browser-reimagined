# Migration decisions

- 2026-12-11: `cfb-core` is split into small crates so workers can run in parallel without conflicts:
  `cfb-model` (Folder/ + Sync/: folder tree, comparison/sync plan, checksum manifest) and
  `cfb-accounts` (Accounts/ + ShareCredentialCacheCodec + SettingsBackupService).
  `cfb-core` re-exports these crates.
- DPAPI (ProtectedData) is replaced by a key in the OS keyring (crate `keyring`) + AES-GCM.
- 2026-12-11: networking lives in its own crate `cfb-net` (parallel work). Clients must support streaming + byte ranges + progress/cancellation; add these where missing in phase 2.
- 2026-12-11: OpenCode Go weekly quota exhausted -> porter switched to muse-ember-1.1-free, reviewer to deepseek-v4.1-flash-free (switch back to Luna / deepseek-v4-pro when the quota returns).
- 2026-12-11: export (JDownloader/, FogLink/) goes to its own crate `cfb-export`.
