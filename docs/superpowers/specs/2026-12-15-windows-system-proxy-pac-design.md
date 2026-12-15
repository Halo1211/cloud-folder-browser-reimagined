# Windows System Proxy and PAC Parity

## Intent

Match the existing C# System proxy behavior for the Rust app: use Windows
per-target system proxy selection, including PAC/WPAD, instead of treating
Windows registry proxy settings as static values only.

## Goals and non-goals

- Resolve Windows System proxy settings for each request target, including
  auto-detection and configured PAC URLs.
- Preserve explicit Direct and Custom behavior.
- Preserve non-Windows proxy behavior.
- Fail closed when Windows proxy resolution fails; a PAC `DIRECT` result remains
  an intentional direct route.
- Do not edit `old/` or replace reqwest as the HTTP client.

PAC script authoring, proxy credential changes, and broader HTTP-client
refactoring are out of scope.

## Approaches

- Rely on reqwest's `system-proxy` feature: small, but its Windows matcher reads
  static proxy registry values and does not execute PAC/WPAD.
- Parse and interpret PAC files in Rust: duplicates platform discovery and PAC
  JavaScript compatibility.
- Use WinHTTP's current-user proxy configuration and per-URL auto-proxy APIs
  behind a narrow resolver crate; chosen because Windows resolves PAC/WPAD and
  the rest of the app remains on reqwest.

## Architecture

`cfb-winproxy` owns the Windows API boundary and returns the resolved proxy for a
target URL. `cfb-net` exposes a builder hook and uses a fail-closed proxy
sentinel if resolution fails. The Tauri backend uses the same hook. Explicit
Direct/Custom modes bypass this hook; non-Windows builders are left unchanged.

## Constraints and open implementation calls

Use the existing reqwest version and Windows APIs; avoid new PAC interpreters.
Keep WinHTTP resource cleanup local to the resolver. Unit-test routing and
failure decisions without depending on the machine's mutable proxy settings.
No open product questions.
