//! Keeps cloud tree files that are not up to date (`Only changed files`).

use std::collections::HashSet;

use crate::model::{ComparisonRow, FileNode, NodeKind, Snapshot, SyncDifference};

/// Cloud paths may mix separators, but their case is part of their identity.
fn normalize_path(value: &str) -> String {
    let mut collapsed = String::with_capacity(value.len());
    for character in value.replace('\\', "/").chars() {
        if character == '/' && collapsed.ends_with('/') {
            continue;
        }
        collapsed.push(character);
    }
    if collapsed.len() > 1 {
        collapsed.trim_end_matches('/').to_owned()
    } else {
        collapsed
    }
}

fn join_path(prefix: &str, name: &str) -> String {
    normalize_path(&format!("{prefix}/{name}"))
}

/// Keeps cloud tree files that are not up to date.
///
/// A skipped file is matched by its full remote path: first by `node.id`
/// (the desktop snapshot stores the remote path there), then by the path
/// rebuilt from the tree itself (the browser fixture uses synthetic ids).
/// The top-level folder is the share root, so its own name is not part of
/// the file paths stored in comparison rows.
pub fn changed_only_tree(
    nodes: &[FileNode],
    comparison: &[ComparisonRow],
    only_changed: bool,
) -> Vec<FileNode> {
    filter_tree(nodes, confirmed_matches(comparison), only_changed)
}

pub(crate) fn changed_only_snapshot_tree(snapshot: &Snapshot, only_changed: bool) -> Vec<FileNode> {
    let matches = confirmed_matches(&snapshot.comparison)
        .chain(snapshot.unchanged_cloud_paths.iter().map(String::as_str));
    filter_tree(&snapshot.cloud_tree, matches, only_changed)
}

fn confirmed_matches(comparison: &[ComparisonRow]) -> impl Iterator<Item = &str> {
    comparison
        .iter()
        .filter(|row| row.difference == SyncDifference::UpToDate)
        .map(|row| row.cloud_path.as_str())
}

fn filter_tree<'a>(
    nodes: &[FileNode],
    matches: impl Iterator<Item = &'a str>,
    only_changed: bool,
) -> Vec<FileNode> {
    if !only_changed {
        return nodes.to_vec();
    }
    let unchanged: HashSet<String> = matches.map(normalize_path).collect();
    if unchanged.is_empty() {
        return nodes.to_vec();
    }
    prune(nodes, "", true, &unchanged)
}

fn prune(
    items: &[FileNode],
    prefix: &str,
    root_level: bool,
    unchanged: &HashSet<String>,
) -> Vec<FileNode> {
    let mut out = Vec::new();
    for node in items {
        if node.kind == NodeKind::File {
            let by_id = normalize_path(&node.id);
            let by_path = join_path(prefix, &node.name);
            if unchanged.contains(&by_id) || unchanged.contains(&by_path) {
                continue;
            }
            out.push(node.clone());
            continue;
        }
        let child_prefix = if root_level {
            prefix.to_owned()
        } else {
            join_path(prefix, &node.name)
        };
        let children = prune(&node.children, &child_prefix, false, unchanged);
        let had_children = !node.children.is_empty();
        // Drop folders emptied by the filter, but keep the share root and
        // folders that were empty in the cloud tree to begin with.
        if !root_level && had_children && children.is_empty() {
            continue;
        }
        let mut cloned = node.clone();
        cloned.children = children;
        out.push(cloned);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::changed_only_tree;
    use crate::model::{ComparisonRow, FileNode, NodeKind, SyncDifference, SyncPlanAction};

    fn file(id: &str, name: &str) -> FileNode {
        FileNode {
            id: id.into(),
            name: name.into(),
            kind: NodeKind::File,
            created_utc: String::new(),
            modified_utc: String::new(),
            size_bytes: 1,
            check_state: None,
            children: Vec::new(),
        }
    }

    fn folder(id: &str, name: &str, children: Vec<FileNode>) -> FileNode {
        FileNode {
            id: id.into(),
            name: name.into(),
            kind: NodeKind::Folder,
            created_utc: String::new(),
            modified_utc: String::new(),
            size_bytes: 0,
            check_state: None,
            children,
        }
    }

    fn plan_row(
        cloud_path: &str,
        action: SyncPlanAction,
        difference: SyncDifference,
    ) -> ComparisonRow {
        ComparisonRow {
            id: format!("plan:{cloud_path}"),
            file_name: cloud_path.rsplit('/').next().unwrap_or(cloud_path).into(),
            cloud_path: cloud_path.into(),
            target_name: cloud_path.rsplit('/').next().unwrap_or(cloud_path).into(),
            action,
            difference,
            reason: String::new(),
            size_bytes: 1,
            created_utc: String::new(),
            modified_utc: String::new(),
        }
    }

    fn ids(nodes: &[FileNode]) -> Vec<String> {
        let mut out = Vec::new();
        fn walk(items: &[FileNode], out: &mut Vec<String>) {
            for node in items {
                out.push(node.id.clone());
                walk(&node.children, out);
            }
        }
        walk(nodes, &mut out);
        out
    }

    #[test]
    fn filters_skipped_files_by_full_cloud_path_not_basename() {
        let nodes = [
            file("/A/report.pdf", "report.pdf"),
            file("/B/report.pdf", "report.pdf"),
        ];
        let result = changed_only_tree(
            &nodes,
            &[plan_row(
                "/A/report.pdf",
                SyncPlanAction::Overwrite,
                SyncDifference::UpToDate,
            )],
            true,
        );
        assert_eq!(ids(&result), ["/B/report.pdf"]);
    }

    #[test]
    fn keeps_changed_files_with_a_distinct_cloud_path_case() {
        let nodes = [
            file("/Reports/Item.txt", "Item.txt"),
            file("/Reports/item.txt", "item.txt"),
        ];
        let result = changed_only_tree(
            &nodes,
            &[plan_row(
                "/Reports/Item.txt",
                SyncPlanAction::Overwrite,
                SyncDifference::UpToDate,
            )],
            true,
        );
        assert_eq!(ids(&result), ["/Reports/item.txt"]);
    }

    #[test]
    fn rebuilds_share_relative_paths_for_synthetic_preview_ids() {
        let nodes = [folder(
            "cloud-root",
            "Family archive 2024",
            vec![folder(
                "cloud-photos",
                "Photos",
                vec![
                    file("cloud-img-2041", "IMG_2041.jpg"),
                    file("cloud-img-2042", "IMG_2042.jpg"),
                ],
            )],
        )];
        let result = changed_only_tree(
            &nodes,
            &[plan_row(
                "/Photos/IMG_2041.jpg",
                SyncPlanAction::Overwrite,
                SyncDifference::UpToDate,
            )],
            true,
        );
        assert_eq!(
            ids(&result),
            ["cloud-root", "cloud-photos", "cloud-img-2042"]
        );
    }

    #[test]
    fn matches_mixed_separators_in_cloud_paths() {
        let nodes = [folder(
            "cloud-root",
            "Share",
            vec![folder(
                "cloud-photos",
                "Photos",
                vec![
                    file("cloud-img", "IMG_2041.jpg"),
                    file("cloud-other", "other.jpg"),
                ],
            )],
        )];
        let result = changed_only_tree(
            &nodes,
            &[plan_row(
                "/Photos\\IMG_2041.jpg",
                SyncPlanAction::Overwrite,
                SyncDifference::UpToDate,
            )],
            true,
        );
        assert_eq!(ids(&result), ["cloud-root", "cloud-photos", "cloud-other"]);
    }

    #[test]
    fn drops_folders_emptied_by_the_filter_but_keeps_the_root_and_empty_folders() {
        let nodes = [folder(
            "cloud-root",
            "Share",
            vec![
                folder(
                    "cloud-photos",
                    "Photos",
                    vec![file("cloud-img", "IMG_2041.jpg")],
                ),
                folder("cloud-empty", "Empty", Vec::new()),
            ],
        )];
        let result = changed_only_tree(
            &nodes,
            &[plan_row(
                "/Photos/IMG_2041.jpg",
                SyncPlanAction::Overwrite,
                SyncDifference::UpToDate,
            )],
            true,
        );
        assert_eq!(ids(&result), ["cloud-root", "cloud-empty"]);
    }

    #[test]
    fn returns_the_tree_untouched_when_only_changed_is_off_or_nothing_is_skipped() {
        let nodes = [file("/A/report.pdf", "report.pdf")];
        let skipped = [plan_row(
            "/A/report.pdf",
            SyncPlanAction::Overwrite,
            SyncDifference::UpToDate,
        )];
        assert_eq!(changed_only_tree(&nodes, &skipped, false), nodes.to_vec());
        let downloaded = [plan_row(
            "/A/report.pdf",
            SyncPlanAction::Download,
            SyncDifference::Missing,
        )];
        assert_eq!(changed_only_tree(&nodes, &downloaded, true), nodes.to_vec());
    }

    #[test]
    fn keeps_rows_that_are_not_confirmed_up_to_date() {
        let nodes = [file("/A/report.pdf", "report.pdf")];
        let unverified = [plan_row(
            "/A/report.pdf",
            SyncPlanAction::Overwrite,
            SyncDifference::Unverified,
        )];
        assert_eq!(changed_only_tree(&nodes, &unverified, true), nodes.to_vec());
    }
}
