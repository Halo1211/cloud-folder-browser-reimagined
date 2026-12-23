# Local Tree Snapshot Cache Design

## Intent

Avoid recursively rescanning the selected local folder for unrelated, repeated UI snapshots while keeping the local tree current when the user explicitly refreshes it or a relevant local change occurs.

## Goals and non-goals

- Reuse a cached local tree for snapshots of an unchanged selected folder.
- Keep comparison correctness by continuing to compare against live filesystem metadata.
- Invalidate stale comparison previews when local-folder selection, explicit refresh, or a terminal transfer changes files under the selected folder.
- Prevent a scan started for an older folder or generation from replacing newer cached state.
- Do not add a filesystem watcher or change C# reference files.

## Approaches

- **Generation-checked cache (chosen):** Cache the rendered tree, serialize scans, and publish only when the selected path and generation still match. This preserves explicit refresh and avoids repeated scans.
- **Filesystem watcher:** Automatically update the cache for external changes, at the cost of a new lifecycle and watcher edge cases not required by the explicit-refresh workflow.
- **Uncached snapshots:** Keep rescanning or merely throttle it; neither avoids repeated full walks reliably.

## Design and constraints

`AppState::snapshot` will reuse a per-folder cached local tree. Startup uses a lazy first scan; selecting a folder invalidates the cache and causes that scan. A dedicated refresh command invalidates and reloads the same folder. Terminal transfers that can leave or finalize files under the selected folder invalidate the tree and stale comparison state. Compare operations continue to use the selected path and read file metadata directly, rather than trusting the display cache.

Scans run off the async executor and are serialized. Each scan captures the selected path and generation; after scanning, it may publish only if both still match. A superseded scan retries against current state instead of returning or storing stale data.

## Scope

Change only the Rust/Tauri backend and its local-tree refresh frontend bridge, with targeted tests. Keep all `old/` files untouched.
