use std::{
    collections::HashMap,
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::Mutex;

use crate::{
    RemoteChecksumValidator,
    config::{format_rfc3339_utc, format_utc_compact},
};

#[derive(Debug, Error)]
pub enum ChecksumManifestError {
    #[error("checksum manifest path is invalid")]
    InvalidPath,
    #[error("checksum manifest file operation failed: {0}")]
    Io(#[from] std::io::Error),
}

impl PartialEq for ChecksumManifestError {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::InvalidPath, Self::InvalidPath) => true,
            (Self::Io(left), Self::Io(right)) => {
                left.kind() == right.kind() && left.to_string() == right.to_string()
            }
            _ => false,
        }
    }
}

/// One recorded file checksum (C# `ChecksumManifestEntry`). JSON field names
/// match the C# PascalCase serialization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecksumManifestEntry {
    #[serde(rename = "Path", default)]
    pub path: String,
    #[serde(rename = "Size", default)]
    pub size: u64,
    #[serde(rename = "Sha256", default)]
    pub sha256: String,
    #[serde(rename = "UpdatedUtc", default)]
    pub updated_utc: String,
}

impl ChecksumManifestEntry {
    fn clone_snapshot(&self) -> Self {
        Self {
            path: self.path.clone(),
            size: self.size,
            sha256: self.sha256.clone(),
            updated_utc: self.updated_utc.clone(),
        }
    }
}

/// JSON-backed store of file SHA-256 baselines (C# `ChecksumManifestStore`).
/// Corrupt files are preserved beside the original and treated as empty;
/// null entries and entries with unusable paths are skipped on load. Writes
/// go to a temporary file and are renamed into place, and the in-memory
/// state is only published after the write succeeds.
pub struct ChecksumManifestStore {
    file_path: PathBuf,
    gate: Mutex<()>,
    entries: Mutex<Option<HashMap<String, ChecksumManifestEntry>>>,
}

impl ChecksumManifestStore {
    pub fn new(file_path: impl AsRef<Path>) -> Self {
        Self {
            file_path: file_path.as_ref().to_path_buf(),
            gate: Mutex::new(()),
            entries: Mutex::new(None),
        }
    }

    pub async fn find(
        &self,
        path: impl AsRef<Path>,
    ) -> Result<Option<ChecksumManifestEntry>, ChecksumManifestError> {
        let _guard = self.gate.lock().await;
        self.ensure_loaded_locked().await?;
        let key = normalize_key(path.as_ref())?;
        let entries = self.entries.lock().await;
        Ok(entries
            .as_ref()
            .and_then(|map| map.get(&key))
            .map(ChecksumManifestEntry::clone_snapshot))
    }

    pub async fn record_file(
        &self,
        path: impl AsRef<Path>,
    ) -> Result<ChecksumManifestEntry, ChecksumManifestError> {
        let path = path.as_ref();
        let sha256 = RemoteChecksumValidator::calculate_sha256(path)
            .await
            .map_err(ChecksumManifestError::Io)?;
        let metadata = tokio::fs::metadata(path).await?;
        let normalized = normalize_path(path)?;
        let entry = ChecksumManifestEntry {
            path: normalized.to_string_lossy().into_owned(),
            size: metadata.len(),
            sha256,
            updated_utc: format_rfc3339_utc(SystemTime::now()),
        };
        let key = normalize_key(path)?;
        let _guard = self.gate.lock().await;
        self.ensure_loaded_locked().await?;
        let mut updated = self.entries.lock().await.clone().unwrap_or_default();
        updated.insert(key, entry.clone_snapshot());
        self.save(&updated).await?;
        *self.entries.lock().await = Some(updated);
        Ok(entry)
    }

    pub async fn verify_file(
        &self,
        path: impl AsRef<Path>,
    ) -> Result<Option<bool>, ChecksumManifestError> {
        let Some(entry) = self.find(path.as_ref()).await? else {
            return Ok(None);
        };
        let metadata = match tokio::fs::metadata(path.as_ref()).await {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if metadata.len() != entry.size {
            return Ok(Some(false));
        }
        let current = RemoteChecksumValidator::calculate_sha256(path.as_ref()).await?;
        Ok(Some(current.eq_ignore_ascii_case(&entry.sha256)))
    }

    async fn ensure_loaded_locked(&self) -> Result<(), ChecksumManifestError> {
        if self.entries.lock().await.is_some() {
            return Ok(());
        }
        let loaded = match tokio::fs::read_to_string(&self.file_path).await {
            Ok(json) => match serde_json::from_str::<Vec<Option<ChecksumManifestEntry>>>(&json) {
                Ok(values) => {
                    let mut map: HashMap<String, ChecksumManifestEntry> = HashMap::new();
                    for value in values.into_iter().flatten() {
                        let Ok(key) = normalize_key(Path::new(&value.path)) else {
                            continue;
                        };
                        match map.get(&key) {
                            Some(existing) if existing.updated_utc >= value.updated_utc => {}
                            _ => {
                                map.insert(key, value);
                            }
                        }
                    }
                    map
                }
                Err(_) => {
                    self.preserve_unreadable_file().await;
                    HashMap::new()
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
            Err(error) => return Err(error.into()),
        };
        *self.entries.lock().await = Some(loaded);
        Ok(())
    }

    async fn save(
        &self,
        entries: &HashMap<String, ChecksumManifestEntry>,
    ) -> Result<(), ChecksumManifestError> {
        if let Some(directory) = self.file_path.parent()
            && !directory.as_os_str().is_empty()
        {
            tokio::fs::create_dir_all(directory).await?;
        }
        let mut values: Vec<ChecksumManifestEntry> = entries
            .values()
            .map(ChecksumManifestEntry::clone_snapshot)
            .collect();
        values.sort_by(|left, right| left.path.cmp(&right.path));
        let json = serde_json::to_string_pretty(&values)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        let temporary = temp_path(&self.file_path);
        let write_result = async {
            tokio::fs::write(&temporary, json).await?;
            tokio::fs::rename(&temporary, &self.file_path).await
        }
        .await;
        if write_result.is_err() {
            let _ = tokio::fs::remove_file(&temporary).await;
        }
        write_result?;
        Ok(())
    }

    async fn preserve_unreadable_file(&self) {
        let backup = PathBuf::from(format!(
            "{}.corrupt-{}",
            self.file_path.to_string_lossy(),
            format_utc_compact(SystemTime::now())
        ));
        if !backup.exists() {
            let _ = tokio::fs::copy(&self.file_path, &backup).await;
        }
    }
}

fn temp_path(file_path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.tmp", file_path.to_string_lossy()))
}

/// Absolute, lexically normalized path (C# `Path.GetFullPath` + trailing
/// separator trim). Paths containing a NUL byte have no filesystem meaning
/// and are rejected, mirroring `IsUsablePath`.
fn normalize_path(path: &Path) -> Result<PathBuf, ChecksumManifestError> {
    if path.as_os_str().is_empty()
        || path.to_string_lossy().contains('\0')
        || path.to_string_lossy().trim().is_empty()
    {
        return Err(ChecksumManifestError::InvalidPath);
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(ChecksumManifestError::Io)?
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    if normalized.as_os_str().is_empty() {
        return Err(ChecksumManifestError::InvalidPath);
    }
    Ok(normalized)
}

fn normalize_key(path: &Path) -> Result<String, ChecksumManifestError> {
    // C# dictionary keys use OrdinalIgnoreCase; Windows paths are
    // case-insensitive, so fold ASCII case (plus Unicode lower-casing for
    // the remaining non-ASCII path characters).
    Ok(normalize_path(path)?.to_string_lossy().to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "cfb-net-manifest-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        if let Err(error) = std::fs::create_dir_all(&root) {
            panic!("test directory should be created: {error}");
        }
        root
    }

    async fn write_payload(root: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = root.join(name);
        assert!(tokio::fs::write(&path, bytes).await.is_ok());
        path
    }

    #[tokio::test]
    async fn checksum_manifest_detects_same_length_corruption() {
        let root = unique_root("corruption");
        let source = write_payload(&root, "payload.txt", b"hello").await;
        let store = ChecksumManifestStore::new(root.join("checksums.json"));
        let entry = match store.record_file(&source).await {
            Ok(entry) => entry,
            Err(error) => panic!("record should succeed: {error}"),
        };
        assert_eq!(
            entry.sha256,
            "2CF24DBA5FB0A30E26E83B2AC5B9E29E1B161E5C1FA7425E73043362938B9824"
        );
        assert_eq!(store.verify_file(&source).await, Ok(Some(true)));
        assert!(tokio::fs::write(&source, b"jello").await.is_ok());
        assert_eq!(store.verify_file(&source).await, Ok(Some(false)));
        let _ = tokio::fs::remove_dir_all(root).await;
    }

    #[tokio::test]
    async fn checksum_manifest_find_returns_an_independent_snapshot() {
        let root = unique_root("find-snapshot");
        let payload = write_payload(&root, "payload.bin", &[1, 2, 3]).await;
        let store = ChecksumManifestStore::new(root.join("checksums.json"));
        assert!(store.record_file(&payload).await.is_ok());
        let mut first = match store.find(&payload).await {
            Ok(Some(entry)) => entry,
            other => panic!("entry should exist: {other:?}"),
        };
        let original = first.sha256.clone();
        first.sha256 = "changed-outside-the-store".into();
        let second = store.find(&payload).await;
        assert_eq!(
            second.map(|entry| entry.map(|value| value.sha256)),
            Ok(Some(original))
        );
        let _ = tokio::fs::remove_dir_all(root).await;
    }

    #[tokio::test]
    async fn checksum_manifest_record_returns_independent_snapshot() {
        let root = unique_root("record-snapshot");
        let path = write_payload(&root, "file.bin", &[1, 2, 3]).await;
        let store = ChecksumManifestStore::new(root.join("checksums.json"));
        let mut entry = match store.record_file(&path).await {
            Ok(entry) => entry,
            Err(error) => panic!("record should succeed: {error}"),
        };
        entry.sha256 = "external mutation".into();
        assert_eq!(store.verify_file(&path).await, Ok(Some(true)));
        let _ = tokio::fs::remove_dir_all(root).await;
    }

    #[tokio::test]
    async fn checksum_manifest_ignores_null_entries() {
        let root = unique_root("null-entries");
        let state = root.join("checksums.json");
        assert!(tokio::fs::write(&state, "[null]").await.is_ok());
        let store = ChecksumManifestStore::new(&state);
        assert_eq!(store.find(root.join("file.bin")).await, Ok(None));
        let _ = tokio::fs::remove_dir_all(root).await;
    }

    #[tokio::test]
    async fn checksum_manifest_invalid_path_does_not_hide_valid_entries() {
        let root = unique_root("invalid-path");
        let file = write_payload(&root, "payload.bin", &[1, 2, 3]).await;
        let state = root.join("checksums.json");
        let store = ChecksumManifestStore::new(&state);
        let valid = match store.record_file(&file).await {
            Ok(entry) => entry,
            Err(error) => panic!("record should succeed: {error}"),
        };
        let poisoned = serde_json::json!([
            {"Path": "bad\u{0}path", "Size": 0, "Sha256": "bad", "UpdatedUtc": "2999-01-01T00:00:00.000Z"},
            {
                "Path": valid.path,
                "Size": valid.size,
                "Sha256": valid.sha256,
                "UpdatedUtc": valid.updated_utc,
            }
        ]);
        assert!(tokio::fs::write(&state, poisoned.to_string()).await.is_ok());
        let reloaded = ChecksumManifestStore::new(&state);
        assert_eq!(reloaded.verify_file(&file).await, Ok(Some(true)));
        let _ = tokio::fs::remove_dir_all(root).await;
    }

    #[tokio::test]
    async fn checksum_manifest_preserves_corrupt_file_and_treats_it_as_empty() {
        let root = unique_root("corrupt-file");
        let state = root.join("checksums.json");
        assert!(tokio::fs::write(&state, "{not-json").await.is_ok());
        let store = ChecksumManifestStore::new(&state);
        assert_eq!(store.find(root.join("file.bin")).await, Ok(None));
        let preserved = std::fs::read_dir(&root)
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|entry| {
                        entry
                            .file_name()
                            .to_string_lossy()
                            .starts_with("checksums.json.corrupt-")
                    })
                    .count()
            })
            .unwrap_or(0);
        assert_eq!(preserved, 1);
        let _ = tokio::fs::remove_dir_all(root).await;
    }
}
