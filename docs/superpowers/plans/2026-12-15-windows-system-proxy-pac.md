# Windows System Proxy and PAC Parity Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Resolve Windows system proxy and PAC/WPAD routes per target URL from both the app and `cfb-net`.

**Architecture:** Add a narrow Windows WinHTTP resolver crate, then route System-mode reqwest builders through one shared `cfb-net` hook. Resolver errors produce a non-routable proxy URI; intentional PAC `DIRECT` results remain direct.

**Tech Stack:** Rust workspace, reqwest 0.12, WinHTTP, windows-sys.

**Spec:** `docs/superpowers/specs/2026-12-15-windows-system-proxy-pac-design.md`

## Global Constraints

- Do not edit `old/`.
- Preserve explicit Direct/Custom and all non-Windows behavior.
- Do not use `unwrap()` or `expect()` in production code.
- Run `cargo fmt --all && cargo clippy --workspace -- -D warnings && cargo test --workspace`.

## Review Focus

- Scheme-specific PAC choices: test that HTTPS selects the HTTPS proxy when the result contains both HTTP and HTTPS routes.
- PAC `DIRECT`: test that it remains an intentional direct result.
- Malformed/empty PAC output: test that it errors rather than becoming an implicit direct route.
- System proxy resolution failure: test that the reqwest policy selects a fail-closed proxy sentinel.
- Direct/Custom modes: retain and run existing direct/custom route integration tests.

---

### Task 1: Resolve Windows System Proxy for app and network clients

**Files:**
- Create: `crates/cfb-winproxy/Cargo.toml`
- Create: `crates/cfb-winproxy/src/lib.rs`
- Modify: `Cargo.toml`
- Modify: `crates/cfb-net/Cargo.toml`
- Modify: `crates/cfb-net/src/config.rs`
- Modify: `crates/cfb-net/src/lib.rs`
- Modify: `app/src-tauri/src/backend.rs`
- Test: `crates/cfb-winproxy/src/lib.rs`
- Test: `crates/cfb-net/src/config.rs`

**Interfaces:**
- Produces `cfb_winproxy::resolve_proxy_for_url(&str) -> Result<Option<String>, _>`.
- Produces a public `cfb_net` builder hook used for Windows System mode in both client factories; non-Windows returns the builder unchanged.

- [x] Write failing tests for PAC scheme selection, direct directives, invalid output, and fail-closed resolver errors.
- [x] Run those focused tests and confirm they fail because the proxy resolver/policy is absent.
- [x] Implement the WinHTTP resolver and shared reqwest integration, retaining existing Direct/Custom branches.
- [x] Run focused tests, then `cargo fmt --all && cargo clippy --workspace -- -D warnings && cargo test --workspace`.
- [x] Commit scoped changes with an English `fix(net): ...` message.
