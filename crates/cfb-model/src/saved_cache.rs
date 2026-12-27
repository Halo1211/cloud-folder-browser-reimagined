//! Saved-folder cache ported from `SavedFolderCache` and the
//! `SaveToJson`/`LoadFromJson` members of `CloudFolder`.
//!
//! The cache JSON keeps the C# (Newtonsoft) PascalCase property names
//! so existing `jsons/*.json` caches remain readable. Deserialization
//! validates the whole tree before constructing it: collections must be
//! present arrays (not null), no child may be null, folder paths must
//! be non-blank, sizes must be non-negative, file names/paths must be
//! non-blank, and an injected `$type` naming anything but a cloud
//! folder is rejected.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::checksum::{remove_file_quietly, temporary_path_for};
use crate::error::ModelError;
use crate::folder::CloudFolder;
use crate::paths::get_hash_string;

/// Serializes a folder tree (C# `SavedFolderCache.Serialize`).
pub fn serialize(folder: &CloudFolder) -> Result<String, ModelError> {
    Ok(serde_json::to_string(folder)?)
}

/// Deserializes and validates a saved tree; a JSON `null` document
/// yields `None` (C# `SavedFolderCache.Deserialize`).
pub fn deserialize(json: &str) -> Result<Option<CloudFolder>, ModelError> {
    let value: Value = serde_json::from_str(json)?;
    if value.is_null() {
        return Ok(None);
    }
    reject_unsupported_types(&value)?;
    validate_folder(&value)?;
    let mut value = value;
    fill_missing_top_directory_sizes(&mut value);
    Ok(Some(serde_json::from_value(value)?))
}

/// The C# JSON constructor initializes `SizeTopDirectoryOnly` from `Size`;
/// older caches omit it. Only folder objects are touched (files share the
/// `Size` field name).
fn fill_missing_top_directory_sizes(value: &mut Value) {
    let Some(object) = value.as_object_mut() else {
        return;
    };
    if !object.contains_key("SizeTopDirectoryOnly")
        && let Some(size) = object.get("Size").cloned()
    {
        object.insert("SizeTopDirectoryOnly".to_owned(), size);
    }
    if let Some(subfolders) = object.get_mut("Subfolders").and_then(Value::as_array_mut) {
        for child in subfolders {
            fill_missing_top_directory_sizes(child);
        }
    }
}

/// The cache file for a source URL inside `cache_directory`.
#[must_use]
pub fn cache_file_path(cache_directory: &Path, original_string: &str) -> PathBuf {
    cache_directory.join(format!("{}.json", get_hash_string(original_string)))
}

/// Atomically writes `folder` into `cache_directory`, named by the hash
/// of its `original_string` (C# `CloudFolder.SaveToJson`; the caller
/// supplies the `<cwd>/jsons` directory the C# code derives).
pub fn save(folder: &CloudFolder, cache_directory: &Path) -> Result<PathBuf, ModelError> {
    let original = folder
        .original_string
        .as_deref()
        .filter(|text| !text.trim().is_empty())
        .ok_or(ModelError::MissingSourceUrl)?;
    std::fs::create_dir_all(cache_directory)?;
    let cache_path = cache_file_path(cache_directory, original);
    let temporary_path = temporary_path_for(&cache_path);
    let result = std::fs::write(&temporary_path, serialize(folder)?)
        .and_then(|()| std::fs::rename(&temporary_path, &cache_path));
    if result.is_err() {
        remove_file_quietly(&temporary_path);
    }
    result?;
    Ok(cache_path)
}

/// Loads the saved tree for `original_string` from `cache_directory`,
/// or `None` when no cache file exists (C# `CloudFolder.LoadFromJson`).
/// An existing cache file containing a `null` document yields an empty
/// folder (`CloudFolder::default()`, `Path = "/"`), mirroring
/// `SavedFolderCache.Deserialize(json) ?? new CloudFolder()` upstream —
/// use [`deserialize`] directly to see the raw `None` for `null`.
pub fn load(
    cache_directory: &Path,
    original_string: &str,
) -> Result<Option<CloudFolder>, ModelError> {
    let cache_path = cache_file_path(cache_directory, original_string);
    match std::fs::metadata(&cache_path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => {
            return Err(
                std::io::Error::other("saved folder cache path is not a regular file").into(),
            );
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    let json = match std::fs::read_to_string(&cache_path) {
        Ok(json) => json,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if json.trim().is_empty() {
        // C# `JsonConvert.DeserializeObject("")` is null, which the caller
        // maps to an empty folder; a truncated cache file must not block.
        return Ok(Some(CloudFolder::default()));
    }
    Ok(deserialize(&json)?.or_else(|| Some(CloudFolder::default())))
}

fn reject_unsupported_types(value: &Value) -> Result<(), ModelError> {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                if key == "$type" {
                    let type_name = child.as_str().unwrap_or_default();
                    let base = type_name.split(',').next().unwrap_or_default().trim();
                    // The C# binder requires exactly the cloud folder type
                    // (optionally followed by the assembly name).
                    if base != "CloudFolderBrowser.CloudFolder" {
                        return Err(ModelError::UnsupportedSavedType);
                    }
                }
                reject_unsupported_types(child)?;
            }
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                reject_unsupported_types(item)?;
            }
            Ok(())
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => Ok(()),
    }
}

fn validate_folder(value: &Value) -> Result<(), ModelError> {
    let object = value.as_object().ok_or(ModelError::InvalidSavedFolder)?;

    // Name may be empty (C# only rejects null) but must be a string when present.
    if object.get("Name").is_some_and(|name| !name.is_string()) {
        return Err(ModelError::InvalidSavedFolder);
    }
    if object
        .get("Path")
        .and_then(Value::as_str)
        .filter(|path| !path.trim().is_empty())
        .is_none()
    {
        return Err(ModelError::InvalidSavedFolder);
    }

    for field in ["Size", "SizeTopDirectoryOnly", "FilesNumber"] {
        if let Some(number) = object.get(field)
            && !is_non_negative_integer(number)
        {
            return Err(ModelError::InvalidSavedFolder);
        }
    }

    // Missing collections are empty (the C# JSON constructor initializes
    // them); an explicit null or wrong type is rejected.
    match object.get("Subfolders") {
        None => {}
        Some(Value::Array(subfolders)) => {
            for child in subfolders {
                validate_folder(child)?;
            }
        }
        Some(_) => return Err(ModelError::InvalidSavedFolder),
    }

    match object.get("Files") {
        None => {}
        Some(Value::Array(files)) => {
            for file in files {
                validate_file(file)?;
            }
        }
        Some(_) => return Err(ModelError::InvalidSavedFolder),
    }
    Ok(())
}

fn validate_file(file: &Value) -> Result<(), ModelError> {
    let file_object = file.as_object().ok_or(ModelError::InvalidSavedFolder)?;
    let name_ok = file_object
        .get("Name")
        .and_then(Value::as_str)
        .is_some_and(|name| !name.trim().is_empty());
    let path_ok = file_object
        .get("Path")
        .and_then(Value::as_str)
        .is_some_and(|path| !path.trim().is_empty());
    let size_ok = file_object.get("Size").is_none_or(is_non_negative_integer);
    if !name_ok || !path_ok || !size_ok {
        return Err(ModelError::InvalidSavedFolder);
    }
    Ok(())
}

fn is_non_negative_integer(value: &Value) -> bool {
    value.as_u64().is_some() || value.as_i64().is_some_and(|number| number >= 0)
}
