import type { ComparisonRow, FileNode } from "./types";

/** Keep cloud tree files by their stable full remote path. */
export function changedOnlyTree(
  nodes: FileNode[],
  comparison: ComparisonRow[],
  onlyChanged: boolean,
): FileNode[] {
  if (!onlyChanged) return nodes;
  const unchanged = new Set(
    comparison
      .filter((row) => row.action === "Skip")
      .map((row) => row.cloudPath),
  );
  const prune = (items: FileNode[]): FileNode[] =>
    items
      .filter((node) => node.kind === "folder" || !unchanged.has(node.id))
      .map((node) =>
        node.kind === "folder"
          ? { ...node, children: prune(node.children ?? []) }
          : node,
      );
  return prune(nodes);
}
