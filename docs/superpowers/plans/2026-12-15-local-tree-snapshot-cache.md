# Local Tree Snapshot Cache Implementation Plan

> **For agentic workers:** Execute this plan task-by-task in the current session. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Avoid full local-folder rescans on unrelated repeated snapshots without weakening refresh, comparison, or stale-result behavior.

**Architecture:** Cache the rendered local tree in backend state, serialize cache misses/refreshes, and guard cache publication with selected path plus generation. Keep compare planning against live filesystem metadata; explicitly invalidate local/comparison caches for relevant changes.

**Tech Stack:** Rust, Tokio, Tauri v2, existing `cfb-model::LocalFolder`, TypeScript frontend.

**Spec:** `docs/superpowers/specs/2026-12-15-local-tree-snapshot-cache-design.md`

## Global Constraints

- Never edit C# files under `old/`.
- No `unwrap()` or `expect()` in production code.
- Use existing dependencies; do not add a crate.
- Verify with `cargo fmt --all && cargo clippy --workspace -- -D warnings && cargo test --workspace`.
- Commit only this issue's implementation, tests, and design/plan.

## Review Focus

- Unrelated snapshots must reuse the cached tree: test that a filesystem addition is not reflected until explicit refresh.
- Explicit refresh must update the visible tree and invalidate an old comparison preview: test both effects.
- Compare must read the live filesystem even when the displayed tree cache is stale: test a newly created matching file.
- A scan for an older selected folder/generation must not overwrite a newer cache: test stale cache publication rejection.
- A terminal transfer under the selected folder must invalidate the tree and comparison, while unrelated destinations do not.
- Initial selection/startup must still populate the local tree: retain and run existing restoration/selection tests.

---

### Task 1: Cache local tree snapshots and retain explicit refresh

**Files:**
- Modify: `app/src-tauri/src/backend.rs`
- Modify: `app/src-tauri/src/commands.rs`
- Modify: `app/src-tauri/src/lib.rs`
- Modify: `app/src-tauri/src/backend_tests.rs`
- Modify: `app/src/api.ts`
- Modify: `app/src/views/mainWindow.ts`
- Test: backend tests in `app/src-tauri/src/backend_tests.rs` and private cache-publication tests in `app/src-tauri/src/backend.rs`

**Interfaces:**
- Add `AppState::refresh_local_folder() -> Result<Snapshot, AppError>`.
- Add Tauri `refresh_local_folder` command with no payload and register it.
- Add `Api::refreshLocalFolder(): Promise<Snapshot>` and use it from the local tree's “Refresh folder” context action.

- [ ] **Step 1: Add regression tests first**
  - Verify repeated `snapshot()` calls keep the cached tree after an external file addition.
  - Verify `refresh_local_folder()` exposes that file and invalidates a prior comparison preview.
  - Verify compare sees a new matching local file even if the cached display tree has not refreshed.
  - Verify publication rejects a tree captured for an old path/generation.
- [ ] **Step 2: Run focused tests and confirm they fail for the missing caching/refresh behavior**
  - Run: `cargo test --manifest-path app/src-tauri/Cargo.toml --lib backend_tests::`
  - Run the focused private backend cache test by its test name.
- [ ] **Step 3: Implement generation-checked local-tree caching**
  - Serialize scans with an async mutex.
  - Cache the rendered tree by path and generation.
  - Lazily scan on first snapshot; invalidate on folder selection, explicit refresh, path-changing backup import, and filesystem-changing transfer outcomes under the selected root.
  - Clear/invalidate comparison state for relevant local changes.
  - Do not publish or return superseded scan results.
- [ ] **Step 4: Add and wire the explicit refresh command and frontend action**
- [ ] **Step 5: Run focused tests, then full workspace verification**
  - Run: `cargo fmt --all && cargo clippy --workspace -- -D warnings && cargo test --workspace`
- [ ] **Step 6: Review the diff for scope and commit**
  - Confirm no `old/` files changed.
  - Commit with a scoped English message.
