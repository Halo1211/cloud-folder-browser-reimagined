//! Conversion of FogLink responses into folder trees.
//!
//! Two shapes are supported, exactly like `MainFormModel` in C#:
//! - [`build_tree_folder`] for a single nested root node
//!   (C# `MainFormModel.LoadMega(List<FogLinkFile>, string)`).
//! - [`build_flat_folder`] for a flat node list where children are linked by
//!   `ParentId` (C# `MainFormModel.LoadMega2`, the "old FogLink" format).
//!
//! Both are pure: they either return a complete [`CloudFolder`] or an
//! [`ExportError::InvalidData`] for an invalid response, so a caller never has
//! to undo a half-built tree.

use std::collections::{HashMap, HashSet};

use cfb_model::{CloudFile, CloudFolder};

use super::node::FogLinkNode;
use crate::error::ExportError;

const EMPTY_RESPONSE: &str = "The FogLink response did not contain any files.";
const MISSING_OR_DUPLICATE_ID: &str = "FogLink returned a missing or duplicate node ID.";
const SINGLE_ROOT: &str = "FogLink must return one root folder.";
const CYCLIC_TREE: &str = "FogLink returned a cyclic folder tree.";
const OUTSIDE_ROOT: &str = "FogLink returned nodes outside the root folder tree.";

/// Name of the synthetic root folder (C# `new CloudFolder("MEGA", ...)`).
pub const ROOT_FOLDER_NAME: &str = "MEGA";

/// Builds a folder tree from one root node with nested `Children`
/// (C# `MainFormModel.LoadMega(List<FogLinkFile>, string)`).
///
/// Only `nodes[0]` is used, like the C# original. Directories keep their raw
/// remote name in `Path` while `Name` is trimmed by the folder constructor, so
/// paths such as `/folder./file.bin` survive untouched. Reported folder sizes
/// are ignored and recomputed bottom-up, which prevents double counting.
///
/// # Errors
///
/// [`ExportError::InvalidData`] for an empty response.
pub fn build_tree_folder(
    nodes: &[FogLinkNode],
    original_string: &str,
) -> Result<CloudFolder, ExportError> {
    let root_node = nodes
        .first()
        .ok_or_else(|| ExportError::InvalidData(EMPTY_RESPONSE.to_owned()))?;

    let mut root = CloudFolder::new(
        ROOT_FOLDER_NAME,
        root_node.creation_date(),
        root_node.modification_date(),
        0,
    );
    root.path = "/".to_owned();
    root.original_string = Some(original_string.to_owned());

    if root_node.is_file {
        root.encrypted_url = None;
        add_file(&mut root, root_node);
    } else {
        root.encrypted_url = encrypted_url(root_node);
        build_folder_structure(&mut root, root_node);
    }

    root.calculate_folder_size();
    Ok(root)
}

/// Builds a folder tree from a flat node list linked by `ParentId`
/// (C# `MainFormModel.LoadMega2`).
///
/// Responses may arrive in any order. A missing/duplicate node ID, anything
/// other than exactly one root folder, or nodes that are not reachable from
/// that root are rejected.
///
/// # Errors
///
/// [`ExportError::InvalidData`] for an empty or malformed response.
pub fn build_flat_folder(
    nodes: &[FogLinkNode],
    original_string: &str,
) -> Result<CloudFolder, ExportError> {
    if nodes.is_empty() {
        return Err(ExportError::InvalidData(EMPTY_RESPONSE.to_owned()));
    }
    if nodes.len() == 1 && nodes[0].is_file {
        return build_tree_folder(nodes, original_string);
    }

    let mut by_id: HashMap<&str, &FogLinkNode> = HashMap::with_capacity(nodes.len());
    for node in nodes {
        if node.id.trim().is_empty() || by_id.insert(node.id.as_str(), node).is_some() {
            return Err(ExportError::InvalidData(MISSING_OR_DUPLICATE_ID.to_owned()));
        }
    }

    let mut roots = nodes.iter().filter(|node| {
        !node.is_file && (node.parent_id.is_empty() || !by_id.contains_key(node.parent_id.as_str()))
    });
    let root_node = roots
        .next()
        .ok_or_else(|| ExportError::InvalidData(SINGLE_ROOT.to_owned()))?;
    if roots.next().is_some() {
        return Err(ExportError::InvalidData(SINGLE_ROOT.to_owned()));
    }

    let mut children: HashMap<&str, Vec<&FogLinkNode>> = HashMap::new();
    for node in nodes {
        if !node.parent_id.is_empty() {
            children
                .entry(node.parent_id.as_str())
                .or_default()
                .push(node);
        }
    }

    let mut root = CloudFolder::new(
        root_node.name.clone(),
        root_node.creation_date(),
        root_node.modification_date(),
        0,
    );
    root.path = "/".to_owned();
    root.encrypted_url = encrypted_url(root_node);
    root.original_string = Some(original_string.to_owned());

    let mut visited: HashSet<&str> = HashSet::with_capacity(nodes.len());
    visited.insert(root_node.id.as_str());
    add_children(root_node, &mut root, &children, &mut visited)?;

    if visited.len() != nodes.len() {
        return Err(ExportError::InvalidData(OUTSIDE_ROOT.to_owned()));
    }

    root.calculate_folder_size();
    Ok(root)
}

/// This folder followed by every descendant folder in pre-order; the C#
/// `MainFormModel.AllFolders` list.
#[must_use]
pub fn flatten_folders(root: &CloudFolder) -> Vec<&CloudFolder> {
    fn collect<'a>(folder: &'a CloudFolder, folders: &mut Vec<&'a CloudFolder>) {
        folders.push(folder);
        for subfolder in &folder.subfolders {
            collect(subfolder, folders);
        }
    }

    let mut folders = Vec::new();
    collect(root, &mut folders);
    folders
}

fn build_folder_structure(parent_folder: &mut CloudFolder, parent_node: &FogLinkNode) {
    let parent_path = parent_folder.path.clone();
    for node in &parent_node.children {
        if node.is_file {
            let file = create_file(node, &parent_path);
            parent_folder.size_top_directory_only = parent_folder
                .size_top_directory_only
                .saturating_add(file.size);
            parent_folder.add_file(file);
        } else {
            let mut subfolder = CloudFolder::new(
                node.name.clone(),
                node.creation_date(),
                node.modification_date(),
                0,
            );
            subfolder.path = format!("{parent_path}{}/", node.name);
            subfolder.encrypted_url = encrypted_url(node);
            build_folder_structure(&mut subfolder, node);
            parent_folder.add_subfolder(subfolder);
        }
    }
}

fn add_children<'a>(
    parent_node: &'a FogLinkNode,
    parent_folder: &mut CloudFolder,
    children: &HashMap<&'a str, Vec<&'a FogLinkNode>>,
    visited: &mut HashSet<&'a str>,
) -> Result<(), ExportError> {
    let parent_path = parent_folder.path.clone();
    let empty: &[&FogLinkNode] = &[];
    for node in children
        .get(parent_node.id.as_str())
        .map_or(empty, Vec::as_slice)
    {
        if !visited.insert(node.id.as_str()) {
            return Err(ExportError::InvalidData(CYCLIC_TREE.to_owned()));
        }
        if node.is_file {
            let file = create_file(node, &parent_path);
            parent_folder.size_top_directory_only = parent_folder
                .size_top_directory_only
                .saturating_add(file.size);
            parent_folder.add_file(file);
        } else {
            let mut folder = CloudFolder::new(
                node.name.clone(),
                node.creation_date(),
                node.modification_date(),
                0,
            );
            folder.path = format!("{parent_path}{}/", node.name);
            folder.encrypted_url = encrypted_url(node);
            add_children(node, &mut folder, children, visited)?;
            parent_folder.add_subfolder(folder);
        }
    }
    Ok(())
}

fn add_file(folder: &mut CloudFolder, node: &FogLinkNode) {
    let file = create_file(node, &folder.path);
    folder.size_top_directory_only = folder.size_top_directory_only.saturating_add(file.size);
    folder.add_file(file);
}

fn create_file(node: &FogLinkNode, parent_path: &str) -> CloudFile {
    let mut file = CloudFile::new(
        node.name.clone(),
        node.creation_date(),
        node.modification_date(),
        node.size_or_zero(),
    );
    file.path = format!("{parent_path}{}", node.name);
    file.encrypted_url = encrypted_url(node);
    file.has_known_size = node.size.is_some();
    file
}

fn encrypted_url(node: &FogLinkNode) -> Option<String> {
    (!node.encrypted_link.is_empty()).then(|| node.encrypted_link.clone())
}
