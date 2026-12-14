import { describe, expect, it } from "vitest";
import { readFile } from "node:fs/promises";

import { FileTreeView } from "./tree";
import { formatShortDate } from "../format";
import type { FileNode } from "../types";

// Minimal DOM shim (same shape as tools/benchmark-workspace.mjs): vitest runs
// in Node without a DOM, and FileTreeView only needs createElement/append/
// classList/listeners. Installed before any FileTreeView is constructed.
type ShimListener = (event: Record<string, unknown>) => void;

class ShimElement {
  tagName: string;
  children: unknown[] = [];
  className = "";
  checked = false;
  indeterminate = false;
  private readonly attributes: Record<string, string> = {};
  private readonly listeners: Record<string, ShimListener[]> = {};
  private readonly styleObject: Record<string, string> = {};
  private html = "";

  constructor(tag: string) {
    this.tagName = String(tag).toUpperCase();
  }

  get style(): Record<string, string> {
    return this.styleObject;
  }

  get classList() {
    const names = (): string[] => this.className.split(/\s+/).filter(Boolean);
    return {
      add: (...added: string[]): void => {
        this.className = [...new Set([...names(), ...added])].join(" ");
      },
      remove: (...removed: string[]): void => {
        const drop = new Set(removed);
        this.className = names()
          .filter((name) => !drop.has(name))
          .join(" ");
      },
      contains: (name: string): boolean => names().includes(name),
    };
  }

  setAttribute(name: string, value: string): void {
    this.attributes[name] = String(value);
  }

  getAttribute(name: string): string | null {
    return this.attributes[name] ?? null;
  }

  append(...nodes: unknown[]): void {
    for (const node of nodes) this.children.push(node);
  }

  appendChild(node: unknown): unknown {
    this.children.push(node);
    return node;
  }

  get firstChild(): unknown {
    return this.children.length > 0 ? this.children[0] : null;
  }

  removeChild(node: unknown): unknown {
    const index = this.children.indexOf(node);
    if (index >= 0) this.children.splice(index, 1);
    return node;
  }

  remove(): void {}

  addEventListener(type: string, listener: ShimListener): void {
    ((this.listeners[type] ??= []) as ShimListener[]).push(listener);
  }

  removeEventListener(type: string, listener: ShimListener): void {
    const list = this.listeners[type];
    if (!list) return;
    const index = list.indexOf(listener);
    if (index >= 0) list.splice(index, 1);
  }

  dispatch(type: string): void {
    for (const listener of this.listeners[type] ?? []) {
      listener({ target: this, preventDefault: () => {}, clientX: 0, clientY: 0 });
    }
  }

  querySelectorAll(selector: string): ShimElement[] {
    const wanted = selector.split(".").filter(Boolean);
    const found: ShimElement[] = [];
    const visit = (node: ShimElement): void => {
      for (const child of node.children) {
        if (child instanceof ShimElement) {
          const classes = child.className.split(/\s+/).filter(Boolean);
          if (wanted.every((name) => classes.includes(name))) found.push(child);
          visit(child);
        }
      }
    };
    visit(this);
    return found;
  }

  set innerHTML(value: string) {
    this.html = String(value);
  }

  get innerHTML(): string {
    return this.html;
  }
}

if (typeof document === "undefined") {
  globalThis.document = {
    createElement: (tag: string) => new ShimElement(tag),
    createTextNode: (data: string) => ({ nodeType: 3, data }),
    body: new ShimElement("body"),
    querySelectorAll: () => [],
    addEventListener: () => {},
    removeEventListener: () => {},
  } as unknown as Document;
}

// ---------------------------------------------------------------------------
// Fixtures + row inspection helpers (structure mirrors the benchmark runner)
// ---------------------------------------------------------------------------

const DATE = "2024-01-15T12:00:00.000Z";

function file(id: string, name: string, sizeBytes: number): FileNode {
  return { id, name, kind: "file", createdUtc: DATE, modifiedUtc: DATE, sizeBytes };
}

function folder(id: string, name: string, children: FileNode[]): FileNode {
  return { id, name, kind: "folder", createdUtc: DATE, modifiedUtc: DATE, sizeBytes: 0, children };
}

/**
 * root
 * |- big (b1+b2)  |- mid  |- small (s1+s2)  |- tie
 * Defaults: big=1000, mid=500, small=200, tie=500 (mid/tie and s1/s2 tie).
 */
function sizeFixture(
  sizes: { big?: [number, number]; mid?: number; small?: [number, number]; tie?: number } = {},
): FileNode[] {
  const big = sizes.big ?? [600, 400];
  const small = sizes.small ?? [100, 100];
  return [
    folder("root", "root", [
      folder("big", "big", [file("b1", "b1", big[0]), file("b2", "b2", big[1])]),
      file("mid", "mid", sizes.mid ?? 500),
      folder("small", "small", [file("s1", "s1", small[0]), file("s2", "s2", small[1])]),
      file("tie", "tie", sizes.tie ?? 500),
    ]),
  ];
}

function makeTree(overrides: Record<string, unknown> = {}): FileTreeView {
  return new FileTreeView({
    checkboxes: false,
    flat: false,
    filter: "",
    fromDate: "",
    toDate: "",
    contextMenu: "none",
    ...overrides,
  } as ConstructorParameters<typeof FileTreeView>[0]);
}

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type AnyElement = any;

function treeRows(tree: FileTreeView): AnyElement[] {
  const body = (tree.element as unknown as AnyElement).children[1];
  return body?.children ?? [];
}

function textOf(node: unknown): string {
  if (typeof node === "string") return node;
  if (!node || typeof node !== "object") return "";
  const children = (node as AnyElement).children as unknown[] | undefined;
  return (children ?? []).map(textOf).join("");
}

function rowLabels(tree: FileTreeView): string[] {
  return treeRows(tree).map((row: AnyElement) => {
    const label = row.children[0].children.find(
      (child: unknown) =>
        typeof child === "object" &&
        child !== null &&
        ((child as AnyElement).className as string).split(/\s+/).includes("tree-label"),
    );
    return label ? textOf(label) : "";
  });
}

function rowSizeTexts(tree: FileTreeView): string[] {
  return treeRows(tree).map((row: AnyElement) => textOf(row.children[3]));
}

function rowDateTexts(tree: FileTreeView): string[] {
  return treeRows(tree).map((row: AnyElement) => textOf(row.children[1]));
}

function clickSizeHeader(tree: FileTreeView): void {
  const header = (tree.element as unknown as AnyElement).children[0];
  header.children[3].dispatch("click");
}

function rowIndexByLabel(tree: FileTreeView, label: string): number {
  return rowLabels(tree).indexOf(label);
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

describe("FileTreeView size sort (tree-performance)", () => {
  it("sorts siblings by aggregate folder size ascending, keeping ties stable", () => {
    const tree = makeTree();
    tree.setData(sizeFixture());
    // Unsorted: input order, folders expanded by setData.
    expect(rowLabels(tree)).toEqual([
      "root", "big", "b1", "b2", "mid", "small", "s1", "s2", "tie",
    ]);

    clickSizeHeader(tree);

    // big=1000, mid=500, small=200, tie=500: ascending with mid before tie
    // (input order) and s1 before s2 (equal sizes), folder totals recursive.
    expect(rowLabels(tree)).toEqual([
      "root", "small", "s1", "s2", "mid", "tie", "big", "b2", "b1",
    ]);
    const sizes = rowSizeTexts(tree);
    expect(sizes[rowIndexByLabel(tree, "root")]).toBe("2.15 KiB"); // 2200 B
    expect(sizes[rowIndexByLabel(tree, "big")]).toBe("1000 B");
    expect(sizes[rowIndexByLabel(tree, "small")]).toBe("200 B");
  });

  it("toggling the Size header reverses magnitude but keeps tie order stable", () => {
    const tree = makeTree();
    tree.setData(sizeFixture());
    clickSizeHeader(tree);
    clickSizeHeader(tree);

    expect(rowLabels(tree)).toEqual([
      "root", "big", "b1", "b2", "mid", "tie", "small", "s1", "s2",
    ]);
  });

  it("invalidates memoized totals on setData instead of reusing the old snapshot", () => {
    const tree = makeTree();
    tree.setData(sizeFixture());
    clickSizeHeader(tree);
    expect(rowLabels(tree)).toContain("small");
    expect(rowLabels(tree).indexOf("small")).toBeLessThan(rowLabels(tree).indexOf("big"));

    // Same ids/names/structure, different sizes: big=20, tie=500, mid=5000,
    // small=6000. A stale per-id cache would keep the previous order/totals.
    tree.setData(sizeFixture({ big: [10, 10], mid: 5000, small: [3000, 3000], tie: 500 }));

    expect(rowLabels(tree)).toEqual([
      "root", "big", "b1", "b2", "tie", "mid", "small", "s1", "s2",
    ]);
    const sizes = rowSizeTexts(tree);
    expect(sizes[rowIndexByLabel(tree, "root")]).toBe("11.25 KiB"); // 11520 B
    expect(sizes[rowIndexByLabel(tree, "big")]).toBe("20 B");
    expect(sizes[rowIndexByLabel(tree, "mid")]).toBe("4.88 KiB");
    expect(sizes[rowIndexByLabel(tree, "small")]).toBe("5.86 KiB");
  });

  it("does not recompute recursive aggregates per comparison or row (memoized per snapshot)", async () => {
    const source = await readFile(new URL("./tree.ts", import.meta.url), "utf8");
    const classBody = source.slice(source.indexOf("export class FileTreeView"));
    // The exported aggregateSize() helper stays for API compatibility; the
    // class itself must resolve sizes through its per-snapshot cache, which
    // is cleared/rebuilt when setData installs a new snapshot.
    expect(classBody).not.toMatch(/aggregateSize\s*\(/);
    expect(classBody).toMatch(/Map<FileNode,\s*number>/);
    expect(classBody).toMatch(/sizeCache\.clear\(\)/);
  });

  it("formats date cells identically to the shared formatShortDate", () => {
    const tree = makeTree();
    tree.setData(sizeFixture());
    const expected = formatShortDate(DATE);
    expect(rowDateTexts(tree).length).toBeGreaterThan(0);
    expect(rowDateTexts(tree).every((text) => text === expected)).toBe(true);
  });

  it("reuses one short-date formatter instead of constructing one per row", async () => {
    const source = await readFile(new URL("./tree.ts", import.meta.url), "utf8");
    expect(source).toMatch(/new Intl\.DateTimeFormat\("en-GB"/);
    expect(source).not.toMatch(/toLocaleDateString/);
  });

  it("preserves filter behaviour after the size optimization", () => {
    const tree = makeTree();
    tree.setData([
      folder("root", "root", [
        folder("photos", "photos", [
          file("img1", "IMG_1.jpg", 10),
          file("notes", "notes.txt", 10),
        ]),
        file("video", "video.mp4", 10),
      ]),
    ]);
    tree.setOptions({ filter: "img" });
    expect(rowLabels(tree)).toEqual(["root", "photos", "IMG_1.jpg"]);
  });

  it("preserves row selection behaviour", () => {
    const tree = makeTree();
    tree.setData(sizeFixture());

    const first = treeRows(tree)[rowIndexByLabel(tree, "mid")];
    first.dispatch("click");
    expect(first.className.split(/\s+/)).toContain("selected");

    const second = treeRows(tree)[rowIndexByLabel(tree, "tie")];
    second.dispatch("click");
    const selected = treeRows(tree).filter((row: AnyElement) =>
      row.className.split(/\s+/).includes("selected"),
    );
    expect(selected).toHaveLength(1);
    expect(selected[0]).toBe(second);
  });
});
