# Bugs for the final bug-fix pass

Bugs that also exist in the C# source. They were copied faithfully during the port and get fixed at the end.

- yandex-disk `get_operation_status`: wrong endpoint (`trash/resources/restore`); it should be `GET /v1/disk/operations/{id}`. (C# RestClient.cs:842)
- yandex-disk: `OperationStatus` default/unknown diverges from C#; decide on the correct behaviour.
- cfb-export `directory_name`: C# `Path.GetDirectoryName` on Windows normalises `/` to `\`; Rust keeps `/`. Decide which form JDownloader expects for the package folder.
- GUI: the font is still slightly smaller than the original WinForms (final pass).
