//! SHA-256 checksum manifest ported from
//! `CloudFolderBrowser/Sync/ChecksumManifestStore.cs`.
//!
//! The C# store is async and serializes access with a semaphore; this
//! port is synchronous (callers may wrap it in `spawn_blocking`) and
//! guards its lazily loaded cache with a `Mutex`. Behaviour is kept:
//! entries are snapshots, a failed write never publishes an unstored
//! baseline, corrupt manifests are preserved aside and treated as
//! empty, and invalid stored paths never hide valid entries.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::ModelError;

static MANIFEST_WRITE_LOCK: Mutex<()> = Mutex::new(());

/// One recorded file checksum (C# `ChecksumManifestEntry`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ChecksumManifestEntry {
    #[serde(default)]
    pub path: String,

    #[serde(default)]
    pub size: i64,

    #[serde(default)]
    pub sha256: String,

    #[serde(
        default = "crate::folder::min_datetime",
        deserialize_with = "crate::folder::deserialize_datetime"
    )]
    pub updated_utc: DateTime<Utc>,
}

impl Default for ChecksumManifestEntry {
    fn default() -> Self {
        Self {
            path: String::new(),
            size: 0,
            sha256: String::new(),
            updated_utc: crate::folder::min_datetime(),
        }
    }
}

/// Streams a file through SHA-256 and returns upper-case hex
/// (C# `ChecksumManifestStore.ComputeSha256Async`).
pub fn compute_sha256_file(path: &Path) -> Result<String, ModelError> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 128 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    let mut text = String::with_capacity(digest.len() * 2);
    for byte in digest {
        text.push_str(&format!("{byte:02X}"));
    }
    Ok(text)
}

/// Persistent `path -> SHA-256` baseline store backed by one JSON file.
pub struct ChecksumManifestStore {
    file_path: PathBuf,
    entries: Mutex<Option<HashMap<String, ChecksumManifestEntry>>>,
}

impl ChecksumManifestStore {
    pub fn new(file_path: impl Into<PathBuf>) -> Self {
        Self {
            file_path: file_path.into(),
            entries: Mutex::new(None),
        }
    }

    /// The default manifest location under the user's local application
    /// data (`%LOCALAPPDATA%/CloudFolderBrowser/checksums.json` on
    /// Windows), mirroring `ChecksumManifestStore.Default`. The parent
    /// directory is created by the first successful save, as upstream.
    #[must_use]
    pub fn default_path() -> PathBuf {
        Self::path_with_local_app_data(std::env::var_os("LOCALAPPDATA"))
    }

    fn path_with_local_app_data(local_app_data: Option<std::ffi::OsString>) -> PathBuf {
        let base = local_app_data
            .filter(|value| !value.is_empty())
            .map_or_else(|| PathBuf::from("."), PathBuf::from);
        base.join("CloudFolderBrowser").join("checksums.json")
    }

    pub fn default_store() -> Self {
        Self::new(Self::default_path())
    }

    /// Finds the baseline for `path`, returning an independent snapshot.
    pub fn find(&self, path: &Path) -> Result<Option<ChecksumManifestEntry>, ModelError> {
        let key = normalize_key(path)?;
        let mut guard = self.lock_entries()?;
        let entries = self.ensure_loaded(&mut guard)?;
        Ok(entries.get(&key).cloned())
    }

    /// Hashes `path`, records the baseline and persists it. The new
    /// baseline is only published in memory after the write succeeds.
    pub fn record_file(&self, path: &Path) -> Result<ChecksumManifestEntry, ModelError> {
        let hash = compute_sha256_file(path)?;
        let metadata = std::fs::metadata(path)?;
        let full_path = std::path::absolute(path)?;
        let entry = ChecksumManifestEntry {
            path: full_path.to_string_lossy().into_owned(),
            size: i64::try_from(metadata.len()).unwrap_or(i64::MAX),
            sha256: hash,
            updated_utc: Utc::now(),
        };

        // Multiple download runs can hold separate stores for the same file.
        // Keep the read, merge and atomic write together across those stores.
        let _writer = MANIFEST_WRITE_LOCK.lock().map_err(|_| {
            ModelError::InvalidInput("checksum manifest write lock poisoned".to_owned())
        })?;
        let mut guard = self.lock_entries()?;
        let mut updated = self.load_from_disk()?;
        updated.insert(normalize_key(path)?, entry.clone());
        self.save(&updated)?;
        *guard = Some(updated);
        Ok(entry)
    }

    /// Verifies a file against its baseline: `None` when there is no
    /// baseline or the file is gone, `Some(false)` on size/hash
    /// mismatch and `Some(true)` when the file matches.
    pub fn verify_file(&self, path: &Path) -> Result<Option<bool>, ModelError> {
        let Some(entry) = self.find(path)? else {
            return Ok(None);
        };
        if !path.is_file() {
            return Ok(None);
        }
        let metadata = std::fs::metadata(path)?;
        if i64::try_from(metadata.len()).unwrap_or(i64::MAX) != entry.size {
            return Ok(Some(false));
        }
        let current = compute_sha256_file(path)?;
        Ok(Some(current.eq_ignore_ascii_case(&entry.sha256)))
    }

    fn lock_entries(
        &self,
    ) -> Result<MutexGuard<'_, Option<HashMap<String, ChecksumManifestEntry>>>, ModelError> {
        self.entries
            .lock()
            .map_err(|_| ModelError::InvalidInput("checksum manifest lock poisoned".to_owned()))
    }

    fn ensure_loaded<'a>(
        &self,
        guard: &'a mut MutexGuard<'_, Option<HashMap<String, ChecksumManifestEntry>>>,
    ) -> Result<&'a mut HashMap<String, ChecksumManifestEntry>, ModelError> {
        if guard.is_none() {
            **guard = Some(self.load_from_disk()?);
        }
        match guard.as_mut() {
            Some(entries) => Ok(entries),
            None => Err(ModelError::InvalidInput(
                "checksum manifest failed to load".to_owned(),
            )),
        }
    }

    fn load_from_disk(&self) -> Result<HashMap<String, ChecksumManifestEntry>, ModelError> {
        if !self.file_path.is_file() {
            return Ok(HashMap::new());
        }
        let text = match std::fs::read_to_string(&self.file_path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(HashMap::new());
            }
            // A transient read error must not be mistaken for an empty
            // manifest: the next save would wipe every existing baseline.
            Err(error) => return Err(ModelError::Io(error)),
        };
        let values: Vec<Option<ChecksumManifestEntry>> = match serde_json::from_str(&text) {
            Ok(values) => values,
            Err(_) => {
                self.preserve_unreadable_file();
                return Ok(HashMap::new());
            }
        };

        // Group by normalized path (case-insensitive), keeping the
        // newest entry per path; unusable paths are skipped.
        let mut entries: HashMap<String, ChecksumManifestEntry> = HashMap::new();
        for value in values.into_iter().flatten() {
            if !is_usable_path(&value.path) {
                continue;
            }
            let Ok(key) = normalize_key(Path::new(&value.path)) else {
                continue;
            };
            match entries.get(&key) {
                Some(existing) if existing.updated_utc >= value.updated_utc => {}
                _ => {
                    entries.insert(key, value);
                }
            }
        }
        Ok(entries)
    }

    fn save(&self, entries: &HashMap<String, ChecksumManifestEntry>) -> Result<(), ModelError> {
        if let Some(directory) = self
            .file_path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(directory)?;
        }
        let mut sorted: Vec<&ChecksumManifestEntry> = entries.values().collect();
        sorted.sort_by(|left, right| left.path.cmp(&right.path));
        let json = serde_json::to_string_pretty(&sorted)?;
        let temporary_path = temporary_path_for(&self.file_path);
        let result = std::fs::write(&temporary_path, json)
            .and_then(|()| std::fs::rename(&temporary_path, &self.file_path));
        if result.is_err() {
            remove_file_quietly(&temporary_path);
        }
        result?;
        Ok(())
    }

    fn preserve_unreadable_file(&self) {
        let stamp = Utc::now().format("%Y%m%d%H%M%S%3f");
        let backup = PathBuf::from(format!(
            "{}.corrupt-{stamp}",
            self.file_path.to_string_lossy()
        ));
        let _ = std::fs::copy(&self.file_path, &backup);
    }
}

pub(crate) fn temporary_path_for(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.tmp", path.to_string_lossy()))
}

pub(crate) fn remove_file_quietly(path: &Path) {
    if path.is_file() {
        let _ = std::fs::remove_file(path);
    }
}

/// Absolute path with trailing separators trimmed (except for a root),
/// lower-cased for the case-insensitive dictionary semantics upstream.
fn normalize_key(path: &Path) -> Result<String, ModelError> {
    if path.to_string_lossy().contains('\0') {
        return Err(ModelError::InvalidInput(format!(
            "invalid path: {}",
            path.display()
        )));
    }
    let full_path = std::path::absolute(path)?;
    let text = full_path.to_string_lossy().into_owned();
    let trimmed = if full_path.parent().is_some() {
        text.trim_end_matches(['\\', '/']).to_owned()
    } else {
        text
    };
    Ok(trimmed.to_lowercase())
}

fn is_usable_path(path: &str) -> bool {
    !path.trim().is_empty() && !path.contains('\0') && normalize_key(Path::new(path)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::ChecksumManifestStore;

    #[test]
    fn default_path_uses_local_app_data_when_set() {
        let base = std::path::PathBuf::from(r"C:\Users\example\AppData\Local");
        let path =
            ChecksumManifestStore::path_with_local_app_data(Some(base.clone().into_os_string()));
        assert_eq!(path, base.join("CloudFolderBrowser").join("checksums.json"));
    }

    #[test]
    fn default_path_falls_back_to_current_directory_when_unset_or_empty() {
        for value in [None, Some(std::ffi::OsString::new())] {
            let path = ChecksumManifestStore::path_with_local_app_data(value);
            assert_eq!(
                path,
                std::path::PathBuf::from(".")
                    .join("CloudFolderBrowser")
                    .join("checksums.json")
            );
        }
    }
}
