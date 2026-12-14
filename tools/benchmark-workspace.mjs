#!/usr/bin/env node
// O1 baseline benchmark for the cloud file workspace (tree render, filter
// typing, size sort, and the changed-only prune used by refreshTrees).
//
// Everything is offline and deterministic: the fixture is generated from a
// fixed seed, the frontend modules are bundled with the esbuild already
// installed in app/node_modules, and the tree runs against a tiny in-process
// DOM shim. No app or crate source is modified.
//
// Usage (from the repository root):
//   node tools/benchmark-workspace.mjs
//   node tools/benchmark-workspace.mjs --size 10000
//   node tools/benchmark-workspace.mjs --size 10000 --scenario filter
//   node tools/benchmark-workspace.mjs --reps 20 --warmup 5
//   node tools/benchmark-workspace.mjs --json
//
// Every (size, scenario) pair runs in a fresh child process, so the first
// sample really is a cold run and the remaining samples are warm.

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const SCRIPT_PATH = fileURLToPath(import.meta.url);
const SCRIPT_DIR = path.dirname(SCRIPT_PATH);
const REPO_ROOT = path.resolve(SCRIPT_DIR, "..");
const APP_DIR = path.join(REPO_ROOT, "app");
const APP_SRC = path.join(APP_DIR, "src");

const DEFAULT_SIZES = [1000, 10000, 50000];
const DEFAULT_SCENARIOS = ["open", "filter", "sort", "changed-only"];
const FIXTURE_SEED = 0x5eed1234;
const COMPARISON_SEED = 0xc0ffe2;
const MAX_DEPTH = 8;

// Working-copy files whose contents define the measured behaviour. They are
// hashed into the report because this repository is often a shared checkout.
const MEASURED_SOURCES = [
  path.join(APP_SRC, "components", "tree.ts"),
  path.join(APP_SRC, "changedOnly.ts"),
  path.join(APP_SRC, "dom.ts"),
  path.join(APP_SRC, "format.ts"),
];

// ---------------------------------------------------------------------------
// Deterministic fixture
// ---------------------------------------------------------------------------

/** Small deterministic PRNG (mulberry32). */
function mulberry32(seed) {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const FILE_NAMES = [
  (n) => `IMG_${String(n).padStart(5, "0")}.JPG`,
  (n) => `IMG_${String(n).padStart(5, "0")}_thumb.jpg`,
  (n) => `report_${n}.pdf`,
  (n) => `notes_${n}.txt`,
  (n) => `video_${n}.mp4`,
  (n) => `data_${n}.bin`,
];

const FOLDER_NAMES = [
  (n) => `Folder_${n}`,
  (n) => `Album_${n}`,
  (n) => `IMG_set_${n}`,
];

function isoFor(index) {
  return new Date(Date.UTC(2020, 0, 1) + index * 3_600_000).toISOString();
}

/**
 * Build a tree with exactly `target` nodes (folders + files), varied depth and
 * a realistic share of names that match the `img` filter.
 */
function buildFixture(target, options = {}) {
  const seed = options.seed ?? FIXTURE_SEED;
  const maxDepth = options.maxDepth ?? MAX_DEPTH;
  const rand = mulberry32(seed);
  const folders = [];
  let id = 0;

  const makeFolder = (depth) => {
    const n = id++;
    const node = {
      id: `n${n}`,
      name: FOLDER_NAMES[Math.floor(rand() * FOLDER_NAMES.length)](n),
      kind: "folder",
      createdUtc: isoFor(n),
      modifiedUtc: isoFor(n + 17),
      sizeBytes: 0,
      children: [],
    };
    folders.push({ node, depth });
    return node;
  };

  const makeFile = () => {
    const n = id++;
    return {
      id: `n${n}`,
      name: FILE_NAMES[Math.floor(rand() * FILE_NAMES.length)](n),
      kind: "file",
      createdUtc: isoFor(n),
      modifiedUtc: isoFor(n + 5),
      sizeBytes: 1024 * (1 + Math.floor(rand() * 20000)),
    };
  };

  const root = makeFolder(0);
  let total = 1;
  let cursor = 0;

  while (total < target) {
    // Breadth-first while folders remain, then keep filling random folders so
    // shallow trees still reach the requested size.
    const entry =
      cursor < folders.length
        ? folders[cursor++]
        : folders[Math.floor(rand() * folders.length)];
    const slots = Math.min(target - total, 2 + Math.floor(rand() * 8));
    for (let i = 0; i < slots; i++) {
      const canAddFolder = entry.depth < maxDepth && rand() < 0.3;
      entry.node.children.push(
        canAddFolder ? makeFolder(entry.depth + 1) : makeFile(),
      );
      total++;
    }
  }

  const roots = [root];
  return { roots, ...summarizeFixture(roots), hash: hashFixture(roots) };
}

function summarizeFixture(roots) {
  let folders = 0;
  let files = 0;
  let maxDepth = 0;
  let bytes = 0;
  const visit = (nodes, depth) => {
    for (const node of nodes) {
      maxDepth = Math.max(maxDepth, depth);
      if (node.kind === "folder") {
        folders++;
        visit(node.children ?? [], depth + 1);
      } else {
        files++;
        bytes += node.sizeBytes;
      }
    }
  };
  visit(roots, 0);
  return { nodes: folders + files, folders, files, maxDepth, bytes };
}

/** FNV-1a over id/name/kind/size in pre-order; proves the fixture is stable. */
function hashFixture(roots) {
  let hash = 0x811c9dc5;
  const mix = (text) => {
    for (let i = 0; i < text.length; i++) {
      hash ^= text.charCodeAt(i);
      hash = Math.imul(hash, 0x01000193);
    }
  };
  const visit = (nodes) => {
    for (const node of nodes) {
      mix(`${node.id}|${node.name}|${node.kind}|${node.sizeBytes};`);
      if (node.children) visit(node.children);
    }
  };
  visit(roots);
  return (hash >>> 0).toString(16).padStart(8, "0");
}

/** Comparison rows for the changed-only prune: 60% of files are unchanged. */
function buildComparison(fixture) {
  const rand = mulberry32(COMPARISON_SEED);
  const rows = [];
  const visit = (nodes) => {
    for (const node of nodes) {
      if (node.kind === "folder") {
        visit(node.children ?? []);
        continue;
      }
      rows.push({
        id: `row-${node.id}`,
        fileName: node.name,
        cloudPath: node.id,
        targetName: node.name,
        action: rand() < 0.6 ? "Skip" : "Download",
        difference: "UpToDate",
        reason: "benchmark fixture",
        sizeBytes: node.sizeBytes,
        createdUtc: node.createdUtc,
        modifiedUtc: node.modifiedUtc,
      });
    }
  };
  visit(fixture.roots);
  return rows;
}

// ---------------------------------------------------------------------------
// Minimal DOM shim: only what app/src/dom.ts and app/src/components/tree.ts use
// ---------------------------------------------------------------------------

function installDomShim() {
  if (globalThis.document) return;

  class Element {
    constructor(tag) {
      this.tagName = String(tag).toUpperCase();
      this.children = [];
      this.className = "";
      this.checked = false;
      this.indeterminate = false;
      this._attributes = null;
      this._listeners = null;
      this._classList = null;
      this._style = null;
      this._innerHTML = "";
    }

    get style() {
      return (this._style ??= {});
    }

    get classList() {
      if (!this._classList) {
        const names = () => this.className.split(/\s+/).filter(Boolean);
        this._classList = {
          add: (...added) => {
            this.className = [...new Set([...names(), ...added])].join(" ");
          },
          remove: (...removed) => {
            const drop = new Set(removed);
            this.className = names()
              .filter((name) => !drop.has(name))
              .join(" ");
          },
          contains: (name) => names().includes(name),
        };
      }
      return this._classList;
    }

    setAttribute(name, value) {
      (this._attributes ??= {})[name] = String(value);
    }

    getAttribute(name) {
      return (this._attributes ?? {})[name] ?? null;
    }

    append(...nodes) {
      for (const node of nodes) this.children.push(node);
    }

    appendChild(node) {
      this.children.push(node);
      return node;
    }

    get firstChild() {
      return this.children.length > 0 ? this.children[0] : null;
    }

    removeChild(node) {
      const index = this.children.indexOf(node);
      if (index >= 0) this.children.splice(index, 1);
      return node;
    }

    remove() {}

    addEventListener(type, listener) {
      ((this._listeners ??= {})[type] ??= []).push(listener);
    }

    removeEventListener(type, listener) {
      const list = this._listeners?.[type];
      if (!list) return;
      const index = list.indexOf(listener);
      if (index >= 0) list.splice(index, 1);
    }

    dispatch(type, event = {}) {
      for (const listener of this._listeners?.[type] ?? []) {
        listener({ target: this, ...event });
      }
    }

    contains() {
      return false;
    }

    querySelectorAll() {
      return [];
    }

    set innerHTML(value) {
      this._innerHTML = String(value);
    }

    get innerHTML() {
      return this._innerHTML;
    }
  }

  globalThis.document = {
    createElement: (tag) => new Element(tag),
    createTextNode: (data) => ({ nodeType: 3, data }),
    body: new Element("body"),
    querySelectorAll: () => [],
    addEventListener() {},
    removeEventListener() {},
  };
}

// ---------------------------------------------------------------------------
// Loading the real app modules
// ---------------------------------------------------------------------------

const requireFromApp = createRequire(path.join(APP_DIR, "package.json"));

function relativeSource(file) {
  return path.relative(REPO_ROOT, file).split(path.sep).join("/");
}

/**
 * Materialize the measured sources at a git revision in a temporary folder so
 * concurrent edits in a shared checkout cannot change the baseline.
 */
function snapshotSources(rev) {
  const root = mkdtempSync(path.join(os.tmpdir(), "cfb-benchmark-"));
  for (const file of MEASURED_SOURCES) {
    const target = path.join(root, path.relative(APP_SRC, file));
    mkdirSync(path.dirname(target), { recursive: true });
    writeFileSync(
      target,
      execFileSync("git", ["show", `${rev}:${relativeSource(file)}`], {
        cwd: REPO_ROOT,
        encoding: "utf8",
      }),
    );
  }
  return root;
}

async function loadAppModules(rev) {
  let esbuild;
  try {
    esbuild = requireFromApp("esbuild");
  } catch {
    throw new Error(
      "esbuild is not installed. Run `npm ci` in app/ first (existing toolchain).",
    );
  }

  const snapshot = rev ? snapshotSources(rev) : null;
  const resolveDir = snapshot ?? APP_SRC;
  const entry = [
    'export { FileTreeView } from "./components/tree.ts";',
    'export { changedOnlyTree } from "./changedOnly.ts";',
  ].join("\n");

  try {
    const result = await esbuild.build({
      stdin: {
        contents: entry,
        resolveDir,
        sourcefile: "benchmark-entry.ts",
        loader: "ts",
      },
      bundle: true,
      write: false,
      format: "esm",
      platform: "neutral",
      target: "es2022",
      logLevel: "silent",
    });
    const code = result.outputFiles[0].text;
    const url = `data:text/javascript;base64,${Buffer.from(code).toString("base64")}`;
    return import(url);
  } finally {
    if (snapshot) rmSync(snapshot, { recursive: true, force: true });
  }
}

// ---------------------------------------------------------------------------
// Measurement helpers
// ---------------------------------------------------------------------------

function timeOperation(operation) {
  const start = process.hrtime.bigint();
  const rows = operation();
  const ms = Number(process.hrtime.bigint() - start) / 1e6;
  return { ms, rows };
}

function summarize(samples) {
  const sorted = [...samples].sort((a, b) => a - b);
  const middle = Math.floor(sorted.length / 2);
  const median =
    sorted.length % 2 === 1
      ? sorted[middle]
      : (sorted[middle - 1] + sorted[middle]) / 2;
  return { median, worst: sorted.at(-1), best: sorted[0] };
}

function rowCount(tree) {
  const body = tree.element.children[1];
  if (!body) return 0;
  return body.children.filter(
    (child) =>
      typeof child !== "string" &&
      child.className.split(/\s+/).includes("tree-row"),
  ).length;
}

function countNodes(roots) {
  let count = 0;
  const visit = (nodes) => {
    for (const node of nodes) {
      count++;
      if (node.children) visit(node.children);
    }
  };
  visit(roots);
  return count;
}

/** Build the measured operation for one scenario. */
function buildRunner(scenario, modules, fixture, comparison) {
  const { FileTreeView, changedOnlyTree } = modules;
  const treeOptions = {
    checkboxes: true,
    flat: false,
    filter: "",
    fromDate: "",
    toDate: "",
    contextMenu: "none",
  };

  if (scenario === "open") {
    const tree = new FileTreeView(treeOptions);
    return {
      labels: ["render"],
      run: () => {
        const sample = timeOperation(() => {
          tree.setData(fixture.roots);
          return rowCount(tree);
        });
        return { values: [sample.ms], rows: sample.rows };
      },
    };
  }

  if (scenario === "filter") {
    // Mirrors mainWindow.refreshTrees: re-render with the new filter, then
    // prune unchanged files and hand the result to setData (another render).
    const tree = new FileTreeView(treeOptions);
    tree.setData(fixture.roots);
    const filters = ["i", "im", "img"];
    return {
      labels: filters.map((filter) => `filter:${filter}`),
      run: () => {
        const values = [];
        let rows = 0;
        for (const filter of filters) {
          const sample = timeOperation(() => {
            tree.setOptions({ filter });
            tree.setData(changedOnlyTree(fixture.roots, comparison, true));
            return rowCount(tree);
          });
          values.push(sample.ms);
          rows = sample.rows;
        }
        return { values, rows };
      },
    };
  }

  if (scenario === "sort") {
    const tree = new FileTreeView(treeOptions);
    tree.setData(fixture.roots);
    return {
      labels: ["sort-size"],
      run: () => {
        const sample = timeOperation(() => {
          const header = tree.element.children[0];
          header.children[3].dispatch("click");
          return rowCount(tree);
        });
        return { values: [sample.ms], rows: sample.rows };
      },
    };
  }

  if (scenario === "changed-only") {
    return {
      labels: ["prune"],
      run: () => {
        const sample = timeOperation(() =>
          countNodes(changedOnlyTree(fixture.roots, comparison, true)),
        );
        return { values: [sample.ms], rows: sample.rows };
      },
    };
  }

  throw new Error(`Unknown scenario: ${scenario}`);
}

function measureScenario(runner, options) {
  const cold = runner.run();
  for (let i = 0; i < options.warmup; i++) runner.run();
  const samples = Array.from({ length: options.reps }, () => runner.run());

  const perLabel = runner.labels.map((label, index) => ({
    label,
    cold: cold.values[index],
    ...summarize(samples.map((sample) => sample.values[index])),
  }));
  const totalCold = cold.values.reduce((sum, value) => sum + value, 0);
  const total = summarize(
    samples.map((sample) => sample.values.reduce((sum, value) => sum + value, 0)),
  );

  return { perLabel, totalCold, total, rows: cold.rows };
}

// ---------------------------------------------------------------------------
// Worker / orchestrator
// ---------------------------------------------------------------------------

function machineInfo() {
  const cpus = os.cpus();
  return {
    platform: `${os.platform()} ${os.release()}`,
    arch: os.arch(),
    cpu: cpus[0]?.model ?? "unknown",
    cores: cpus.length,
    memoryGiB: Number((os.totalmem() / 2 ** 30).toFixed(1)),
    node: process.version,
  };
}

function buildInfo(rev) {
  let esbuildVersion = "unknown";
  try {
    esbuildVersion = requireFromApp("esbuild").version;
  } catch {
    // Reported as unknown; loadAppModules gives the actionable error.
  }
  let git = "unknown";
  try {
    git = execFileSync("git", ["rev-parse", "--short", "HEAD"], {
      cwd: REPO_ROOT,
      encoding: "utf8",
    }).trim();
    const dirty = execFileSync("git", ["status", "--porcelain"], {
      cwd: REPO_ROOT,
      encoding: "utf8",
    }).trim();
    if (dirty !== "") git += "+dirty";
  } catch {
    // Git metadata is optional.
  }
  return {
    bundler: `esbuild ${esbuildVersion}`,
    runtime: `V8 JIT via Node ${process.version}, unminified ESM bundle, no browser paint`,
    revision: rev ?? "working copy",
    git,
    sources: sourceHashes(rev),
  };
}

function sourceHashes(rev) {
  return Object.fromEntries(
    MEASURED_SOURCES.map((file) => {
      const content = rev
        ? execFileSync("git", ["show", `${rev}:${relativeSource(file)}`], {
            cwd: REPO_ROOT,
          })
        : readFileSync(file);
      const digest = createHash("sha256")
        .update(content)
        .digest("hex")
        .slice(0, 12);
      return [relativeSource(file), digest];
    }),
  );
}

async function runWorker(options) {
  installDomShim();
  const modules = await loadAppModules(options.rev);
  const fixture = buildFixture(options.size);
  const comparison = buildComparison(fixture);
  const runner = buildRunner(
    options.scenario,
    modules,
    fixture,
    comparison,
  );
  const measured = measureScenario(runner, options);
  return {
    size: options.size,
    scenario: options.scenario,
    fixture: {
      nodes: fixture.nodes,
      folders: fixture.folders,
      files: fixture.files,
      maxDepth: fixture.maxDepth,
      hash: fixture.hash,
    },
    machine: machineInfo(),
    build: buildInfo(options.rev),
    ...measured,
  };
}

function parseArgs(argv) {
  const options = {
    sizes: DEFAULT_SIZES,
    scenarios: DEFAULT_SCENARIOS,
    reps: 10,
    warmup: 3,
    worker: false,
    size: null,
    scenario: null,
    rev: null,
    json: false,
    help: false,
  };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    const next = () => {
      i++;
      if (i >= argv.length) throw new Error(`${arg} needs a value`);
      return argv[i];
    };
    switch (arg) {
      case "--worker":
        options.worker = true;
        break;
      case "--size":
        options.size = Number(next());
        break;
      case "--scenario":
        options.scenario = next();
        break;
      case "--rev":
        options.rev = next();
        break;
      case "--reps":
        options.reps = Number(next());
        break;
      case "--warmup":
        options.warmup = Number(next());
        break;
      case "--json":
        options.json = true;
        break;
      case "--help":
      case "-h":
        options.help = true;
        break;
      default:
        throw new Error(`Unknown argument: ${arg}`);
    }
  }
  if (!Number.isInteger(options.reps) || options.reps < 1) {
    throw new Error("--reps must be a positive integer");
  }
  if (!Number.isInteger(options.warmup) || options.warmup < 0) {
    throw new Error("--warmup must be a non-negative integer");
  }
  if (options.size !== null) {
    if (!Number.isInteger(options.size) || options.size < 1) {
      throw new Error("--size must be a positive integer");
    }
    options.sizes = [options.size];
  }
  if (options.scenario !== null) {
    if (!DEFAULT_SCENARIOS.includes(options.scenario)) {
      throw new Error(
        `--scenario must be one of: ${DEFAULT_SCENARIOS.join(", ")}`,
      );
    }
    options.scenarios = [options.scenario];
  }
  return options;
}

function printHelp() {
  console.log(`Usage: node tools/benchmark-workspace.mjs [options]

Options:
  --size N        Fixture size (default: 1000, 10000 and 50000)
  --scenario S    open | filter | sort | changed-only (default: all)
  --rev REF       Measure the sources at a git revision (default: working copy)
  --reps N        Warm samples per scenario (default: 10)
  --warmup N      Untimed warm-up runs (default: 3)
  --json          Print the raw result objects as JSON
  -h, --help      Show this help

Each (size, scenario) pair runs in a fresh child process so the first
sample is cold and the rest are warm.`);
}

function formatMs(value) {
  return value.toFixed(3);
}

function printResults(results) {
  const first = results[0];
  if (!first) return;
  const machine = first.machine;
  const build = first.build;
  console.log("Cloud Folder Browser workspace benchmark (O1 baseline)");
  console.log(
    `Machine: ${machine.platform} ${machine.arch} | ${machine.cpu} | ${machine.cores} cores | ${machine.memoryGiB} GiB RAM | Node ${machine.node}`,
  );
  console.log(
    `Build:   ${build.bundler} | ${build.runtime} | revision ${build.revision} | checkout ${build.git}`,
  );
  console.log(
    `Sources: ${Object.entries(build.sources)
      .map(([file, hash]) => `${file} ${hash}`)
      .join(" | ")}`,
  );
  console.log(
    `Fixture: deterministic seed 0x${FIXTURE_SEED.toString(16)}, folder depth cap ${MAX_DEPTH}, comparison seed 0x${COMPARISON_SEED.toString(16)}`,
  );
  console.log("");
  console.log(
    "| Size | Scenario | Measure | Rows | Cold (ms) | Median (ms) | Worst (ms) |",
  );
  console.log(
    "| ---: | --- | --- | ---: | ---: | ---: | ---: |",
  );
  for (const result of results) {
    for (const label of result.perLabel) {
      console.log(
        `| ${result.size} | ${result.scenario} | ${label.label} | ${result.rows} | ${formatMs(label.cold)} | ${formatMs(label.median)} | ${formatMs(label.worst)} |`,
      );
    }
    if (result.perLabel.length > 1) {
      console.log(
        `| ${result.size} | ${result.scenario} | total | ${result.rows} | ${formatMs(result.totalCold)} | ${formatMs(result.total.median)} | ${formatMs(result.total.worst)} |`,
      );
    }
  }
  console.log("");
  const fixtures = new Map(
    results.map((result) => [
      result.size,
      `${result.fixture.nodes} nodes (${result.fixture.folders} folders, ${result.fixture.files} files), max depth ${result.fixture.maxDepth}, hash ${result.fixture.hash}`,
    ]),
  );
  for (const [size, description] of fixtures) {
    console.log(`Fixture ${size}: ${description}`);
  }
}

async function runAll(options) {
  if (options.help) {
    printHelp();
    return;
  }
  const results = [];
  for (const size of options.sizes) {
    for (const scenario of options.scenarios) {
      const args = [
        SCRIPT_PATH,
        "--worker",
        "--size",
        String(size),
        "--scenario",
        scenario,
        "--reps",
        String(options.reps),
        "--warmup",
        String(options.warmup),
      ];
      if (options.rev) args.push("--rev", options.rev);
      const stdout = execFileSync(process.execPath, args, {
        encoding: "utf8",
        maxBuffer: 16 * 1024 * 1024,
      });
      const lines = stdout.trim().split("\n");
      results.push(JSON.parse(lines.at(-1)));
    }
  }
  if (options.json) console.log(JSON.stringify(results, null, 2));
  else printResults(results);
}

const options = parseArgs(process.argv.slice(2));
if (options.worker) {
  const result = await runWorker(options);
  process.stdout.write(`${JSON.stringify(result)}\n`);
} else {
  await runAll(options);
}
