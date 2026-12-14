import type { ComparisonRow, FileNode } from "./types";

/** Windows paths compare case-insensitively and may mix separators. */
function normalizePath(value: string): string {
  const slashed = value.replace(/\\/g, "/").replace(/\/{2,}/g, "/");
  return (slashed.length > 1 ? slashed.replace(/\/+$/, "") : slashed).toLowerCase();
}

function joinPath(prefix: string, name: string): string {
  return normalizePath(`${prefix}/${name}`);
}

/**
 * Keep cloud tree files that are not up to date.
 *
 * A skipped file is matched by its full remote path: first by `node.id`
 * (the desktop snapshot stores the remote path there), then by the path
 * rebuilt from the tree itself (the browser fixture uses synthetic ids).
 * The top-level folder is the share root, so its own name is not part of
 * the file paths stored in comparison rows.
 */
export function changedOnlyTree(
  nodes: FileNode[],
  comparison: ComparisonRow[],
  onlyChanged: boolean,
): FileNode[] {
  if (!onlyChanged) return nodes;
  const unchanged = new Set(
    comparison
      .filter((row) => row.action === "Skip")
      .map((row) => normalizePath(row.cloudPath)),
  );
  if (unchanged.size === 0) return nodes;

  const prune = (items: FileNode[], prefix: string, rootLevel: boolean): FileNode[] =>
    items.flatMap((node) => {
      if (node.kind === "file") {
        const byId = normalizePath(node.id);
        const byPath = joinPath(prefix, node.name);
        return unchanged.has(byId) || unchanged.has(byPath) ? [] : [node];
      }
      const childPrefix = rootLevel ? prefix : joinPath(prefix, node.name);
      const children = prune(node.children ?? [], childPrefix, false);
      const hadChildren = (node.children?.length ?? 0) > 0;
      // Drop folders emptied by the filter, but keep the share root and
      // folders that were empty in the cloud tree to begin with.
      if (!rootLevel && hadChildren && children.length === 0) return [];
      return [{ ...node, children }];
    });

  return prune(nodes, "", true);
}
