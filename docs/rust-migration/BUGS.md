# Bugs for the final bug-fix pass

Bugs that also exist in the C# source. They were copied faithfully during the port and get fixed at the end.

- yandex-disk `get_operation_status`: wrong endpoint (`trash/resources/restore`); it should be `GET /v1/disk/operations/{id}`. (C# RestClient.cs:842)
- yandex-disk: `OperationStatus` default/unknown diverges from C#; decide on the correct behaviour.
- cfb-export `directory_name`: C# `Path.GetDirectoryName` on Windows normalises `/` to `\`; Rust keeps `/`. Decide which form JDownloader expects for the package folder.
- GUI: the font is still slightly smaller than the original WinForms (final pass).
- cfb-download #19. `replace_download_file` still uses backup→rename→delete (`manager.rs:1743-1761`); error path now restores the backup, but the crash-between-renames window (kill leaves no destination + orphan `.download-backup`) remains vs C#'s single `File.Move(overwrite:true)`.
- cfb-download #20. JoinError still skipped via `if let Some(Ok((job, result))) = joined` (`manager.rs:274`, `:304`), so a panicked task leaks its host slot (no decrement); the `tasks.is_empty()` select (`manager.rs:257-268`) still has no timeout, and `host_key` still includes the port (`manager.rs:
- cfb-download #21. `history_entry` still yields `expected_size=0` with `has_known_size=true` for `Some(size) > i64::MAX` (`job.rs:197-201`).
- cfb-download #22. 206 validation still only checks `from==expected_from || to<from || total<=to` (`manager.rs:1279-1283`); missing `to==total-1` and `Content-Length==to-from+1`.
- cfb-download #23. `DownloadStatus` deserializes strictly (`history.rs:59-67`), so one unknown `Status` number still quarantines the whole file; `upsert_many` still doesn't write `UpdatedUtc` back to the caller's entry (`history.rs:302-323`).
- cfb-download #24. `process_download` never consults `archive_post_processing_enabled` and runs PAR2 regardless (`post_process.rs:37-57`); safe only because `manager.rs:794` gates the call.
- cfb-download #25. `emit` still `try_send` and discards the error (`manager.rs:1687-1689`).
- Duplication: ProviderProxyRule/ProviderRouteCatalog exist in both cfb-net and cfb-accounts/src/network.rs; unify them on cfb-net.
