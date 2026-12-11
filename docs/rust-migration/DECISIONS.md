# Migration decisions

- 2026-12-11: `cfb-core` is split into small crates so workers can run in parallel without conflicts:
  `cfb-model` (Folder/ + Sync/: folder tree, comparison/sync plan, checksum manifest) and
  `cfb-accounts` (Accounts/ + ShareCredentialCacheCodec + SettingsBackupService).
  `cfb-core` re-exports these crates.
- DPAPI (ProtectedData) is replaced by a key in the OS keyring (crate `keyring`) + AES-GCM.
