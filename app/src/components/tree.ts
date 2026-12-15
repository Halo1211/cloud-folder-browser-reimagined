// Replica of Aga.Controls TreeViewAdv as used by the WinForms app:
// sortable columns Name/Created/Modified/Size (Size right-aligned), an
// optional leading NodeCheckBox column (tri-state), expand/collapse glyphs
// and per-tree context menus (Check all/none, Expand/Collapse all on the
// cloud tree; Refresh folder / Open in exporer on the local tree).

import { el, clear } from "../dom";
import { formatSize } from "../format";
import type { CheckState, FileNode } from "../types";

export interface TreeOptions {
  /** Show the NodeCheckBox column (cloud + sync-results trees only). */
  checkboxes: boolean;
  /** flatList_checkBox: render every node at depth 0, no expanders. */
  flat: boolean;
  /** filter_textBox content (already lower-cased by the caller). */
  filter: string;
  /** yyyy-MM-dd bounds from the From/To date pickers; "" = unbounded. */
  fromDate: string;
  toDate: string;
  /** Context menu kind: cloud tree, local tree, or none. */
  contextMenu: "cloud" | "local" | "none";
  onRefreshFolder?: () => void;
  /** Local tree "Open in exporer": opens the sync folder root (C# behaviour). */
  onOpenFolder?: () => void;
  onCheckChanged?: (checkedFiles: number, checkedBytes: number) => void;
}

const FOLDER_SVG =
  '<svg viewBox="0 0 16 16" width="15" height="15" aria-hidden="true"><path fill="currentColor" d="M1.5 3.5a1 1 0 0 1 1-1h3l1.5 2h6.5a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1v-9z"/></svg>';
const FILE_SVG =
  '<svg viewBox="0 0 16 16" width="15" height="15" aria-hidden="true"><path fill="currentColor" d="M4 1.5h5.5L13 5v9.5a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-12a1 1 0 0 1 1-1zm5 0v3h3.5L9 1.5z" opacity=".85"/></svg>';

// One shared formatter for every date cell: constructing an Intl formatter
// per row dominates large-tree renders. Options and the invalid-date
// fallback match formatShortDate in ../format exactly.
const SHORT_DATE_FORMATTER = new Intl.DateTimeFormat("en-GB", {
  day: "2-digit",
  month: "2-digit",
  year: "numeric",
});

function formatShortDate(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return SHORT_DATE_FORMATTER.format(date);
}

export function aggregateSize(node: FileNode): number {
  if (node.kind === "file") return node.sizeBytes;
  return (node.children ?? []).reduce((sum, child) => sum + aggregateSize(child), 0);
}

function walk(nodes: FileNode[], visit: (node: FileNode) => void): void {
  for (const node of nodes) {
    visit(node);
    if (node.children) walk(node.children, visit);
  }
}

function setCheckState(node: FileNode, state: CheckState): void {
  node.checkState = state;
  for (const child of node.children ?? []) setCheckState(child, state);
}

/** Recompute a folder's check state from its children (tri-state). */
function refreshCheckState(node: FileNode): void {
  if (node.kind === "file" || !node.children?.length) return;
  for (const child of node.children) refreshCheckState(child);
  const states = node.children.map((child) => child.checkState ?? "unchecked");
  if (states.every((state) => state === "checked")) node.checkState = "checked";
  else if (states.every((state) => state === "unchecked")) node.checkState = "unchecked";
  else node.checkState = "indeterminate";
}

function dateInRange(iso: string, fromDate: string, toDate: string): boolean {
  const date = iso.slice(0, 10);
  // Unknown or unparseable dates are treated as in range, like the C#
  // reference which ignores DateTime.MinValue/unparseable values.
  if (!/^\d{4}-\d{2}-\d{2}$/.test(date)) return true;
  if (fromDate !== "" && date < fromDate) return false;
  if (toDate !== "" && date > toDate) return false;
  return true;
}

function nodeVisible(
  node: FileNode,
  filter: string,
  fromDate: string,
  toDate: string,
): boolean {
  const selfMatches = dateInRange(node.modifiedUtc, fromDate, toDate);
  const nameMatches = filter === "" || node.name.toLowerCase().includes(filter);
  if (node.kind === "file") return selfMatches && nameMatches;
  // A folder stays when it matches by itself or when any descendant is
  // visible; the date range applies to folders too.
  if (nameMatches && selfMatches) return true;
  return (node.children ?? []).some((child) =>
    nodeVisible(child, filter, fromDate, toDate),
  );
}

type SortKey = "name" | "createdUtc" | "modifiedUtc" | "size";

export class FileTreeView {
  readonly element: HTMLDivElement;
  private data: FileNode[] = [];
  private readonly expanded = new Set<string>();
  private sortKey: SortKey | null = null;
  private sortAscending = true;
  private options: TreeOptions;
  // Per-snapshot aggregate sizes, keyed by the cloned nodes in `data`.
  // Rebuilt in setData; check-state changes never affect sizes, so the
  // cache stays valid across re-renders, sorts, and selection changes.
  private readonly sizeCache = new Map<FileNode, number>();
  // User check-state by node id, kept across re-filtering of the same
  // snapshot (setData's preserveChecks option).
  private readonly rememberedChecks = new Map<string, CheckState>();

  constructor(options: TreeOptions) {
    this.options = options;
    this.element = el("div", { class: "tree" }) as HTMLDivElement;
    this.element.addEventListener("contextmenu", (event) => {
      if (this.options.contextMenu !== "none") {
        event.preventDefault();
        this.showContextMenu(event.clientX, event.clientY);
      }
    });
    this.render();
  }

  setOptions(options: Partial<TreeOptions>): void {
    this.options = { ...this.options, ...options };
    this.render();
  }

  setData(
    nodes: FileNode[],
    options: { preserveChecks?: boolean; preserveExpanded?: boolean } = {},
  ): void {
    if (!options.preserveChecks) this.rememberedChecks.clear();
    const previousExpanded = options.preserveExpanded
      ? new Set(this.expanded)
      : new Set<string>();
    this.data = structuredClone(nodes);
    this.expanded.clear();
    walk(this.data, (node) => {
      if (node.kind === "folder") this.expanded.add(node.id);
      if (node.checkState === undefined && this.options.checkboxes) {
        node.checkState = "unchecked";
      }
    });
    for (const id of previousExpanded) this.expanded.add(id);
    if (options.preserveChecks) {
      walk(this.data, (node) => {
        const remembered = this.rememberedChecks.get(node.id);
        if (remembered !== undefined) node.checkState = remembered;
      });
    }
    for (const root of this.data) refreshCheckState(root);
    // New snapshot: drop the previous totals and measure this one once,
    // instead of re-walking every subtree on each sort comparison / row.
    this.sizeCache.clear();
    for (const root of this.data) this.measureSize(root);
    this.render();
    this.emitCheckChanged();
  }

  /** Checked files + their aggregate size (checkedFiles_label content). */
  checkedTotals(): { files: number; bytes: number } {
    let files = 0;
    let bytes = 0;
    walk(this.data, (node) => {
      if (node.kind === "file" && node.checkState === "checked") {
        files += 1;
        bytes += node.sizeBytes;
      }
    });
    return { files, bytes };
  }

  checkedFilePaths(): string[] {
    const paths: string[] = [];
    walk(this.data, (node) => {
      if (node.kind === "file" && node.checkState === "checked") paths.push(node.id);
    });
    return paths;
  }

  private emitCheckChanged(): void {
    if (!this.options.onCheckChanged) return;
    const totals = this.checkedTotals();
    this.options.onCheckChanged(totals.files, totals.bytes);
  }

  /** Aggregate size of a snapshot node, memoized in `sizeCache`. */
  private measureSize(node: FileNode): number {
    const cached = this.sizeCache.get(node);
    if (cached !== undefined) return cached;
    const total =
      node.kind === "file"
        ? node.sizeBytes
        : (node.children ?? []).reduce((sum, child) => sum + this.measureSize(child), 0);
    this.sizeCache.set(node, total);
    return total;
  }

  private sorted(nodes: FileNode[]): FileNode[] {
    if (!this.sortKey) return nodes;
    const key = this.sortKey;
    const copy = [...nodes];
    copy.sort((a, b) => {
      let cmp = 0;
      if (key === "size") cmp = this.measureSize(a) - this.measureSize(b);
      else if (key === "name") cmp = a.name.localeCompare(b.name);
      else cmp = a[key].localeCompare(b[key]);
      return this.sortAscending ? cmp : -cmp;
    });
    return copy;
  }

  private render(): void {
    clear(this.element);
    this.element.append(this.buildHeader());
    const body = el("div", { class: "tree-body" });
    const visible = this.flatten();
    if (visible.length === 0) {
      body.append(el("div", { class: "tree-empty" }, [""]));
    }
    for (const { node, depth } of visible) body.append(this.buildRow(node, depth));
    this.element.append(body);
  }

  private buildHeader(): HTMLElement {
    const columns: Array<{ label: string; key: SortKey; className: string }> = [
      { label: "Name", key: "name", className: "col-name" },
      { label: "Created", key: "createdUtc", className: "col-date" },
      { label: "Modified", key: "modifiedUtc", className: "col-date" },
      { label: "Size", key: "size", className: "col-size" },
    ];
    const header = el("div", { class: "tree-header" });
    for (const column of columns) {
      const cell = el("button", {
        type: "button",
        class: `tree-col ${column.className}`,
        title: `Sort by ${column.label.toLowerCase()}`,
      }, [column.label]);
      cell.addEventListener("click", () => {
        if (this.sortKey === column.key) {
          this.sortAscending = !this.sortAscending;
        } else {
          this.sortKey = column.key;
          this.sortAscending = true;
        }
        this.render();
      });
      header.append(cell);
    }
    return header;
  }

  private flatten(): Array<{ node: FileNode; depth: number }> {
    const { filter, fromDate, toDate, flat } = this.options;
    const rows: Array<{ node: FileNode; depth: number }> = [];
    const visit = (nodes: FileNode[], depth: number, forceOpen: boolean): void => {
      for (const node of this.sorted(nodes)) {
        if (!nodeVisible(node, filter, fromDate, toDate)) continue;
        rows.push({ node, depth: flat ? 0 : depth });
        const open = flat || forceOpen || this.expanded.has(node.id);
        if (open && node.children) visit(node.children, depth + 1, forceOpen && flat);
      }
    };
    visit(this.data, 0, false);
    return rows;
  }

  private buildRow(node: FileNode, depth: number): HTMLElement {
    const row = el("div", { class: "tree-row", role: "row" });
    const nameCell = el("div", { class: "col-name tree-name" });
    nameCell.style.paddingLeft = `${depth * 18 + 6}px`;

    if (node.kind === "folder" && !this.options.flat && (node.children?.length ?? 0) > 0) {
      const glyph = el("button", {
        type: "button",
        class: "tree-expander",
        "aria-label": this.expanded.has(node.id) ? "Collapse" : "Expand",
      }, [this.expanded.has(node.id) ? "▾" : "▸"]);
      glyph.addEventListener("click", () => {
        if (this.expanded.has(node.id)) this.expanded.delete(node.id);
        else this.expanded.add(node.id);
        this.render();
      });
      nameCell.append(glyph);
    } else {
      nameCell.append(el("span", { class: "tree-expander-spacer" }));
    }

    if (this.options.checkboxes) {
      const checkbox = el("input", {
        type: "checkbox",
        class: "tree-checkbox",
      }) as HTMLInputElement;
      const state = node.checkState ?? "unchecked";
      checkbox.checked = state === "checked";
      checkbox.indeterminate = state === "indeterminate";
      checkbox.addEventListener("change", () => {
        const next: CheckState = checkbox.checked ? "checked" : "unchecked";
        this.applyCheck(node.id, next);
      });
      nameCell.append(checkbox);
    }

    const icon = el("span", { class: `tree-icon kind-${node.kind}` });
    icon.innerHTML = node.kind === "folder" ? FOLDER_SVG : FILE_SVG;
    nameCell.append(icon, el("span", { class: "tree-label", title: node.name }, [node.name]));

    row.append(
      nameCell,
      el("div", { class: "col-date" }, [formatShortDate(node.createdUtc)]),
      el("div", { class: "col-date" }, [formatShortDate(node.modifiedUtc)]),
      el("div", { class: "col-size" }, [formatSize(this.measureSize(node))]),
    );
    row.addEventListener("click", () => {
      this.element.querySelectorAll(".tree-row.selected").forEach((item) =>
        item.classList.remove("selected"),
      );
      row.classList.add("selected");
    });
    row.addEventListener("dblclick", () => {
      if (node.kind === "folder") {
        if (this.expanded.has(node.id)) this.expanded.delete(node.id);
        else this.expanded.add(node.id);
        this.render();
      }
    });
    return row;
  }

  private applyCheck(id: string, state: CheckState): void {
    const find = (nodes: FileNode[]): FileNode | null => {
      for (const node of nodes) {
        if (node.id === id) return node;
        if (node.children) {
          const found = find(node.children);
          if (found) return found;
        }
      }
      return null;
    };
    const target = find(this.data);
    if (!target) return;
    setCheckState(target, state);
    for (const root of this.data) refreshCheckState(root);
    this.rememberChecks();
    this.render();
    this.emitCheckChanged();
  }

  private rememberChecks(): void {
    walk(this.data, (node) => {
      if (node.kind === "file") {
        this.rememberedChecks.set(node.id, node.checkState ?? "unchecked");
      }
    });
  }

  private setAllChecked(state: CheckState): void {
    for (const root of this.data) setCheckState(root, state);
    this.rememberChecks();
    this.render();
    this.emitCheckChanged();
  }

  private setAllExpanded(expanded: boolean): void {
    this.expanded.clear();
    if (expanded) {
      walk(this.data, (node) => {
        if (node.kind === "folder") this.expanded.add(node.id);
      });
    }
    this.render();
  }

  private showContextMenu(x: number, y: number): void {
    document.querySelectorAll(".context-menu").forEach((item) => item.remove());
    const menu = el("div", { class: "context-menu", role: "menu" });
    const closeMenu = (): void => {
      menu.remove();
      document.removeEventListener("mousedown", dismiss);
    };
    const dismiss = (event: MouseEvent): void => {
      if (!menu.contains(event.target as Node)) closeMenu();
    };
    const addItem = (label: string, handler: () => void): void => {
      const item = el("button", { type: "button", class: "context-menu-item" }, [label]);
      item.addEventListener("click", () => {
        closeMenu();
        handler();
      });
      menu.append(item);
    };
    if (this.options.contextMenu === "cloud") {
      addItem("Check all", () => this.setAllChecked("checked"));
      addItem("Check none", () => this.setAllChecked("unchecked"));
      addItem("Expand all", () => this.setAllExpanded(true));
      addItem("Collapse all", () => this.setAllExpanded(false));
    } else {
      // "Open in exporer" keeps the designer's spelling.
      addItem("Refresh folder", () => this.options.onRefreshFolder?.());
      addItem("Open in exporer", () =>
        (this.options.onOpenFolder ?? this.options.onRefreshFolder)?.(),
      );
    }
    menu.style.left = `${x}px`;
    menu.style.top = `${y}px`;
    // Inside a modal dialog the menu must be a child of that dialog,
    // otherwise it is painted under the dialog and clicks hit the backdrop.
    const menuHost = this.element.closest("dialog[open]") ?? document.body;
    menuHost.append(menu);
    document.addEventListener("mousedown", dismiss);
  }
}
