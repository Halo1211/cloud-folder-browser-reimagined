# Performance baseline (O1)

> **Historical (Tauri era).** The commands below target the removed TypeScript
> frontend; the old `tools/benchmark-workspace.mjs` harness has been removed.
> The current stress coverage lives in the egui tests
> (`app/src/ui/main_window.rs`, `thousand_entries_keep_every_view_usable`).

Repeatable offline measurements for the workspace tree, recorded before the
O2/O3 optimizations. The fixture is deterministic, the harness only measures
existing application code, and no network or cloud account is involved.

## Reproduce

From the repository root:

```powershell
Push-Location app; npm ci; Pop-Location   # only when node_modules is missing
node tools/benchmark-workspace.mjs --rev HEAD
```

Useful variants:

```powershell
node tools/benchmark-workspace.mjs --rev HEAD --size 10000
node tools/benchmark-workspace.mjs --rev HEAD --scenario filter --reps 20
node tools/benchmark-workspace.mjs --rev HEAD --json
```

`--rev REF` extracts the measured sources from a git revision into a temporary
folder and bundles those, so the numbers do not drift with uncommitted edits in
this shared checkout. Without `--rev`, the working copy is measured.

## What is measured

The script bundles the real `app/src/components/tree.ts` and
`app/src/changedOnly.ts` with the esbuild already installed in
`app/node_modules`, then runs them against a minimal in-process DOM shim.

| Scenario | Application path |
| --- | --- |
| `open` | `FileTreeView.setData` on a fully expanded tree (clone, check-state refresh, full render). |
| `filter` | One keystroke sequence `i` → `im` → `img`, each doing `setOptions({ filter })` followed by `setData(changedOnlyTree(...))`, mirroring `refreshTrees` in `mainWindow.ts`. |
| `sort` | Click on the Size column header, which sorts every sibling list and renders again. |
| `changed-only` | Pure `changedOnlyTree(nodes, comparison, true)` prune with 60% of files marked `Skip`. |

The numbers cover JavaScript work only. There is no browser layout, paint, IPC,
or Rust work in them; use them to compare changes on the same machine, not as a
frame-time budget.

## Fixture

Generated in memory from fixed seeds: tree seed `0x5eed1234`, comparison seed
`0xc0ffe2`, folder depth cap 8. Folders branch 2–9 ways; roughly two thirds of
file names contain `IMG`, so the filter has a realistic match rate.

| Nodes | Folders | Files | Max depth | FNV hash |
| ---: | ---: | ---: | ---: | --- |
| 1,000 | 216 | 784 | 9 | `6bf418e8` |
| 10,000 | 1,532 | 8,468 | 9 | `7111ff21` |
| 50,000 | 7,041 | 42,959 | 9 | `60a26b2a` |

The hash is FNV-1a over `id|name|kind|size` in pre-order. A different hash means
the fixture changed and the numbers are not comparable.

## Protocol

- Every `(size, scenario)` pair runs in a fresh child process.
- **Cold** is the first sample in that process (includes V8 warm-up); it is a
  single sample and is noisy at small sizes.
- **Warm** samples run after 3 untimed warm-up runs; the default is 10 samples.
  The table reports the median and the worst (maximum) warm sample.
- `--reps` raises the sample count when a p95 is wanted.

## Recorded environment

- Date: 2026-12-12.
- Machine: `win32 10.0.22631 x64`, 13th Gen Intel Core i9-13900H, 20 logical
  cores, 31.7 GiB RAM.
- Runtime: Node v26.13.1 (V8 JIT), esbuild 0.25.12, unminified ESM bundle.
- Revision: `HEAD` = `a0c61b4` (`--rev HEAD`).
- Source hashes (sha256, first 12 hex): `tree.ts 122f0c1928a6`,
  `changedOnly.ts b7a3fbab54c6`, `dom.ts daea5e2bf61d`,
  `format.ts f926852d4c2c`.

## Baseline (HEAD a0c61b4, 10 warm samples)

| Size | Scenario | Measure | Rows | Cold (ms) | Median (ms) | Worst (ms) |
| ---: | --- | --- | ---: | ---: | ---: | ---: |
| 1,000 | open | render | 1,000 | 81.9 | 85.5 | 97.4 |
| 1,000 | filter | filter:i | 258 | 86.2 | 61.6 | 68.1 |
| 1,000 | filter | filter:im | 258 | 39.9 | 39.2 | 45.1 |
| 1,000 | filter | filter:img | 258 | 42.9 | 50.3 | 56.1 |
| 1,000 | filter | total | 258 | 168.9 | 151.4 | 162.5 |
| 1,000 | sort | sort-size | 1,000 | 68.0 | 67.7 | 80.3 |
| 1,000 | changed-only | prune | 532 | 0.4 | 0.1 | 0.4 |
| 10,000 | open | render | 10,000 | 753.6 | 753.9 | 803.8 |
| 10,000 | filter | filter:i | 2,382 | 931.3 | 571.1 | 617.0 |
| 10,000 | filter | filter:im | 2,382 | 384.7 | 390.4 | 427.6 |
| 10,000 | filter | filter:img | 2,382 | 391.4 | 363.1 | 393.3 |
| 10,000 | filter | total | 2,382 | 1,707.5 | 1,309.8 | 1,384.0 |
| 10,000 | sort | sort-size | 10,000 | 817.1 | 758.9 | 784.3 |
| 10,000 | changed-only | prune | 4,922 | 2.3 | 0.8 | 1.3 |
| 50,000 | open | render | 50,000 | 4,131.0 | 3,662.7 | 3,943.4 |
| 50,000 | filter | filter:i | 11,452 | 3,658.7 | 2,233.4 | 2,351.1 |
| 50,000 | filter | filter:im | 11,452 | 1,633.2 | 1,421.5 | 1,527.0 |
| 50,000 | filter | filter:img | 11,452 | 1,560.4 | 1,434.4 | 1,502.8 |
| 50,000 | filter | total | 11,452 | 6,852.2 | 5,091.1 | 5,278.9 |
| 50,000 | sort | sort-size | 50,000 | 3,809.3 | 3,646.5 | 3,818.1 |
| 50,000 | changed-only | prune | 24,246 | 12.7 | 4.3 | 5.0 |

`Rows` is the visible row count after the last step of the scenario; for
`filter` it is the count after `img`.

## Reading the baseline

- Render cost grows with the number of visible rows: 10,000 → 50,000 nodes is
  about 4.9× on `open` for 5× the nodes.
- The `i` keystroke is the most expensive filter step because it keeps the most
  rows visible; `im` and `img` narrow the tree and cost less.
- `changed-only` is 4.3 ms median at 50,000 nodes, well under 1% of the filter
  sequence. The prune is not the filter hotspot; the tree render is.
- `sort-size` costs about as much as a full render at HEAD because aggregate
  sizes are recomputed during every comparison. Memoizing them per snapshot is
  an obvious O2 candidate, next to per-row date formatting.

## Shared checkout note

This repository is often edited by several agents at once. During this run the
working copy already contained an in-progress O2 change to `tree.ts` (a shared
`Intl.DateTimeFormat` and a per-snapshot size cache) that made local reruns much
faster than the table above. The baseline uses `--rev HEAD`, so it is
independent of that edit. The script prints the sha256 of every measured source
so any result can be attributed to exact file contents.

## B4 — Filter benchmark comparison

Ran the requested deterministic filter scenario with 10 warm samples and the
default 3 untimed warm-ups. Each size/revision pair ran in its own child
process. The fixture hashes matched the baseline values.

Environment: `win32 10.0.22631 x64`, 13th Gen Intel Core i9-13900H, 20 logical
cores, 31.7 GiB RAM; Node v26.13.1; esbuild 0.25.12.

| Size | Source | Measure | Rows | Median (ms) | Worst (ms) |
| ---: | --- | --- | ---: | ---: | ---: |
| 10,000 | `a0c61b4` | filter:i | 2,382 | 579.208 | 653.847 |
| 10,000 | `a0c61b4` | filter:im | 2,382 | 412.500 | 430.387 |
| 10,000 | `a0c61b4` | filter:img | 2,382 | 380.731 | 396.601 |
| 10,000 | `a0c61b4` | total | 2,382 | 1,378.892 | 1,424.311 |
| 10,000 | working copy | filter:i | 2,339 | 40.844 | 44.091 |
| 10,000 | working copy | filter:im | 2,339 | 31.688 | 35.038 |
| 10,000 | working copy | filter:img | 2,339 | 30.619 | 33.568 |
| 10,000 | working copy | total | 2,339 | 103.460 | 107.323 |
| 1,000 | `a0c61b4` | filter:i | 258 | 65.073 | 101.353 |
| 1,000 | `a0c61b4` | filter:im | 258 | 39.316 | 66.583 |
| 1,000 | `a0c61b4` | filter:img | 258 | 51.285 | 80.455 |
| 1,000 | `a0c61b4` | total | 258 | 159.471 | 243.960 |
| 1,000 | working copy | filter:i | 255 | 4.042 | 5.397 |
| 1,000 | working copy | filter:im | 255 | 2.766 | 3.890 |
| 1,000 | working copy | filter:img | 255 | 3.150 | 3.639 |
| 1,000 | working copy | total | 255 | 10.035 | 10.901 |

The total median fell by 92.5% at 10,000 nodes and 93.7% at 1,000 nodes, both
well above the 20% threshold. No additional `tree.ts` optimization was made.
The working copy was already dirty and included changes in `tree.ts`,
`changedOnly.ts`, and `format.ts`; the comparison measures that exact source
set, not an isolated `tree.ts` change:

| Source | `a0c61b4` SHA-256 | Working-copy SHA-256 |
| --- | --- | --- |
| `tree.ts` | `122f0c1928a6` | `ffa023492250` |
| `changedOnly.ts` | `b7a3fbab54c6` | `14f913c578e7` |
| `dom.ts` | `daea5e2bf61d` | `daea5e2bf61d` |
| `format.ts` | `f926852d4c2c` | `8a8846bcb325` |

## Not covered here

- **Compare completion, queue-event processing, download throughput.** These
  paths live in the Rust crates and the Tauri bridge. This task must not modify
  `app/` or `crates/`, and the existing test binaries do not expose per-test
  timing, so a defensible number cannot be produced from this script. O2/O3
  should add criterion benches (or instrumented tests) in the owning crates and
  reuse the fixture shape below.
- **Controlled HTTP transfers (full response, Range, fixed latency,
  interruption).** A Node loopback server would measure Node's fetch, not the
  Rust transfer stack. O3 already owns `cfb-net`/`cfb-download` fixtures for
  that; extend them there.

To reuse the fixture, copy `mulberry32`, `buildFixture`, and `buildComparison`
from `tools/benchmark-workspace.mjs` into the new harness. Keep the seeds and
report the FNV hash so results stay comparable.
