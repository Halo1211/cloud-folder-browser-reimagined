# Bugs for the final bug-fix pass

All found bugs (21 bug-hunt findings + review leftovers) were fixed in the final pass on 2026-12-11; each has a test. See the `fix(...)` commits.

## Comprehensive pass 3 (2026-12-15)

Four parallel Muse Free audits covered the client crates, `cfb-net`/`cfb-providers`,
`cfb-download`/the Tauri backend, and the TypeScript frontend. Every finding was
re-verified against the code before fixing; roughly 50 were fixed in v1.0.6
(see CHANGELOG.md). Findings that need design work rather than a patch were
recorded but deferred: an overwrite prompt for the Ask mode, the one-manager-per-job
transfer design, WebDAV streaming listings, whole-file MEGA buffering, proxy
password protection in the provider load context, and per-request timeouts for
injected HTTP clients. The flaky `cfb-net` segmented test found at baseline was
fixed as well (shared circuit-breaker state between tests with recycled ports).
