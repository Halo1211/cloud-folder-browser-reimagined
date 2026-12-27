use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use cfb_accounts::{KeyringSecretProtector, SecretProtector};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;

const HISTORY_SECRET_PURPOSE: &[u8] = b"CloudFolderBrowser.DownloadHistory.v1";

/// C# `CloudServiceType.Mega` value persisted in `CloudService`.
const MEGA_CLOUD_SERVICE: i32 = 1;
const MEGA_NATIVE_ROUTE_NAME: &str = "MEGA native";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DownloadStatus {
    #[default]
    Queued,
    Downloading,
    Paused,
    Completed,
    Skipped,
    Failed,
}

impl DownloadStatus {
    fn as_csharp_number(self) -> i32 {
        match self {
            Self::Queued => 0,
            Self::Downloading => 1,
            Self::Paused => 2,
            Self::Completed => 3,
            Self::Skipped => 4,
            Self::Failed => 5,
        }
    }

    fn from_csharp_number(value: i32) -> Self {
        match value {
            0 => Self::Queued,
            1 => Self::Downloading,
            2 => Self::Paused,
            3 => Self::Completed,
            4 => Self::Skipped,
            5 => Self::Failed,
            _ => Self::Paused,
        }
    }
}

impl Serialize for DownloadStatus {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_i32(self.as_csharp_number())
    }
}

impl<'de> Deserialize<'de> for DownloadStatus {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = i32::deserialize(deserializer)?;
        Ok(Self::from_csharp_number(value))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct DownloadHistoryEntry {
    pub id: String,
    pub cloud_service: i32,
    pub file_name: String,
    pub cloud_path: String,
    #[serde(skip)]
    pub source_url: String,
    pub save_path: String,
    pub expected_size: i64,
    #[serde(default = "default_true")]
    pub has_known_size: bool,
    #[serde(default)]
    pub requires_link_resolver: bool,
    #[serde(default)]
    pub bytes_on_disk: u64,
    pub status: DownloadStatus,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default = "default_route_id")]
    pub requested_route_id: String,
    #[serde(default)]
    pub effective_route_id: String,
    #[serde(default)]
    pub effective_route_name: String,
    #[serde(default = "now_utc")]
    pub updated_utc: DateTime<Utc>,
}

impl DownloadHistoryEntry {
    pub fn new(file_name: impl Into<String>, save_path: impl Into<String>) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            cloud_service: 6,
            file_name: file_name.into(),
            cloud_path: String::new(),
            source_url: String::new(),
            save_path: save_path.into(),
            expected_size: 0,
            has_known_size: false,
            requires_link_resolver: false,
            bytes_on_disk: 0,
            status: DownloadStatus::Queued,
            error: String::new(),
            sha256: String::new(),
            requested_route_id: default_route_id(),
            effective_route_id: String::new(),
            effective_route_name: String::new(),
            updated_utc: now_utc(),
        }
    }

    /// Whether this entry came from a native MEGA download. Its persisted
    /// `source_url` is the CDN URL of the *encrypted* payload; the file
    /// key, IV and meta-MAC needed to decrypt it are not part of the
    /// history entry, so it can never be faithfully retried from history
    /// (mirrors the C# retry filter, which excludes every
    /// `CloudServiceType.Mega` entry). Any one of the markers written by
    /// the native MEGA path — the Mega cloud service (also the only
    /// marker on legacy entries predating the route fields) or the
    /// `mega-native` effective route — identifies such an entry.
    #[must_use]
    pub fn is_native_mega(&self) -> bool {
        self.cloud_service == MEGA_CLOUD_SERVICE
            || self
                .effective_route_id
                .trim()
                .eq_ignore_ascii_case(cfb_net::route_ids::MEGA_NATIVE)
            || self
                .effective_route_name
                .trim()
                .eq_ignore_ascii_case(MEGA_NATIVE_ROUTE_NAME)
    }

    pub fn to_retry_job(&self) -> Option<crate::DownloadJob> {
        if self.is_native_mega() {
            return None;
        }
        let url = reqwest::Url::parse(&self.source_url).ok()?;
        if !matches!(url.scheme(), "http" | "https")
            || self.expected_size < 0
            || self.save_path.trim().is_empty()
        {
            return None;
        }
        let save_path = Path::new(&self.save_path);
        if !save_path.is_absolute() || save_path.parent().is_none() {
            return None;
        }
        let file_name = if self.file_name.trim().is_empty() {
            save_path.file_name()?.to_string_lossy().into_owned()
        } else {
            self.file_name.clone()
        };
        if file_name.trim().is_empty() {
            return None;
        }
        let mut job = crate::DownloadJob::http(
            self.id.clone(),
            file_name,
            self.source_url.clone(),
            save_path,
            self.has_known_size
                .then(|| u64::try_from(self.expected_size).ok())
                .flatten(),
        );
        job.cloud_service = self.cloud_service;
        job.cloud_path.clone_from(&self.cloud_path);
        job.requires_link_resolver = self.requires_link_resolver;
        job.requested_route_id.clone_from(&self.requested_route_id);
        job.effective_route_id.clone_from(&self.effective_route_id);
        job.effective_route_name
            .clone_from(&self.effective_route_name);
        Some(job)
    }
}

fn default_true() -> bool {
    true
}

fn default_route_id() -> String {
    "auto".to_owned()
}

fn now_utc() -> DateTime<Utc> {
    Utc::now()
}

pub(crate) fn normalized_history_id(id: &str) -> String {
    uuid::Uuid::parse_str(id)
        .unwrap_or_else(|_| uuid::Uuid::new_v4())
        .to_string()
}

#[derive(Debug, Error)]
pub enum DownloadHistoryError {
    #[error("download history file operation failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("download history JSON is invalid: {0}")]
    Json(#[from] serde_json::Error),
    #[error("download history secret protection failed")]
    Secret,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PersistedHistoryEntry {
    #[serde(default)]
    id: String,
    #[serde(default)]
    cloud_service: i32,
    #[serde(default)]
    file_name: String,
    #[serde(default)]
    cloud_path: String,
    #[serde(default)]
    protected_source_url: String,
    // C# reads this only as a migration field for histories created before
    // protected URL storage was introduced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_url: Option<String>,
    #[serde(default)]
    save_path: String,
    #[serde(default)]
    expected_size: i64,
    #[serde(default)]
    has_known_size: Option<bool>,
    #[serde(default)]
    requires_link_resolver: Option<bool>,
    #[serde(default)]
    bytes_on_disk: u64,
    #[serde(default)]
    status: DownloadStatus,
    #[serde(default)]
    error: String,
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    requested_route_id: String,
    #[serde(default)]
    effective_route_id: String,
    #[serde(default)]
    effective_route_name: String,
    #[serde(default = "now_utc", deserialize_with = "deserialize_timestamp")]
    updated_utc: DateTime<Utc>,
}

/// Reads what Json.NET wrote for `DateTime`: RFC 3339 with an offset, but
/// also naïve timestamps for `Unspecified`/`MinValue` kinds. One odd value
/// must not make the whole history file unreadable.
fn deserialize_timestamp<'de, D>(deserializer: D) -> Result<DateTime<Utc>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<String>::deserialize(deserializer)?;
    Ok(value
        .as_deref()
        .and_then(parse_timestamp)
        .unwrap_or_else(now_utc))
}

fn parse_timestamp(text: &str) -> Option<DateTime<Utc>> {
    if let Ok(date) = DateTime::parse_from_rfc3339(text) {
        return Some(date.with_timezone(&Utc));
    }
    chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f")
        .ok()
        .map(|date| date.and_utc())
}

/// JSON history using the same PascalCase properties and numeric enum values
/// as the C# `DownloadHistoryStore`.
#[derive(Clone)]
pub struct DownloadHistoryStore {
    file_path: PathBuf,
    local_downloads: Arc<Mutex<HashSet<String>>>,
    secret_protector: Option<Arc<dyn SecretProtector>>,
    redact_unprotected_source_url: bool,
}

impl DownloadHistoryStore {
    pub fn default_path() -> PathBuf {
        let base = std::env::var_os("LOCALAPPDATA")
            .filter(|value| !value.is_empty())
            .map_or_else(|| PathBuf::from("."), PathBuf::from);
        base.join("CloudFolderBrowser")
            .join("download-history.json")
    }

    pub fn default_store() -> Self {
        let protector: Option<Arc<dyn SecretProtector>> =
            KeyringSecretProtector::load("CloudFolderBrowser", "DownloadHistory")
                .ok()
                .map(|protector| Arc::new(protector) as Arc<dyn SecretProtector>);
        Self::with_storage_policy(Self::default_path(), protector, true)
    }

    pub fn new(file_path: impl AsRef<Path>) -> Self {
        Self::with_optional_secret_protector(file_path, None)
    }

    pub fn with_secret_protector(
        file_path: impl AsRef<Path>,
        secret_protector: Arc<dyn SecretProtector>,
    ) -> Self {
        Self::with_optional_secret_protector(file_path, Some(secret_protector))
    }

    fn with_optional_secret_protector(
        file_path: impl AsRef<Path>,
        secret_protector: Option<Arc<dyn SecretProtector>>,
    ) -> Self {
        Self::with_storage_policy(file_path, secret_protector, false)
    }

    fn with_storage_policy(
        file_path: impl AsRef<Path>,
        secret_protector: Option<Arc<dyn SecretProtector>>,
        redact_unprotected_source_url: bool,
    ) -> Self {
        Self {
            file_path: file_path.as_ref().to_path_buf(),
            local_downloads: Arc::new(Mutex::new(HashSet::new())),
            secret_protector,
            redact_unprotected_source_url,
        }
    }

    pub async fn get_all(&self) -> Result<Vec<DownloadHistoryEntry>, DownloadHistoryError> {
        let store = self.clone();
        tokio::task::spawn_blocking(move || {
            let persisted = store.load()?;
            let own_downloads = store
                .local_downloads
                .lock()
                .map_err(|_| std::io::Error::other("history status lock poisoned"))?;
            let mut entries: Vec<_> = persisted
                .into_iter()
                .map(|persisted| {
                    let mut entry = store.to_entry(persisted);
                    if entry.status == DownloadStatus::Downloading
                        && !own_downloads.contains(&entry.id)
                    {
                        entry.status = DownloadStatus::Paused;
                    }
                    entry
                })
                .collect();
            entries.sort_by_key(|entry| std::cmp::Reverse(entry.updated_utc));
            Ok(entries)
        })
        .await
        .map_err(std::io::Error::other)?
    }

    pub async fn upsert(
        &self,
        entry: &DownloadHistoryEntry,
    ) -> Result<DownloadHistoryEntry, DownloadHistoryError> {
        let mut normalized = self.upsert_many(std::slice::from_ref(entry)).await?;
        match normalized.pop() {
            Some(entry) => Ok(entry),
            None => Ok(entry.clone()),
        }
    }

    pub async fn upsert_many(
        &self,
        entries: &[DownloadHistoryEntry],
    ) -> Result<Vec<DownloadHistoryEntry>, DownloadHistoryError> {
        let store = self.clone();
        let entries = entries.to_vec();
        tokio::task::spawn_blocking(move || {
            let _writer = cfb_model::persistence::lock_for_write(&store.file_path)?;
            let mut updated = store.load()?;
            let mut normalized = Vec::with_capacity(entries.len());
            for mut entry in entries {
                entry.id = normalized_history_id(&entry.id);
                entry.updated_utc = Utc::now();
                let old = updated.iter_mut().find(|existing| existing.id == entry.id);
                if let Some(existing) = &old
                    && entry.sha256.is_empty()
                {
                    entry.sha256.clone_from(&existing.sha256);
                }
                let persisted = store.to_persisted(&entry, old.as_deref())?;
                match old {
                    Some(existing) => *existing = persisted,
                    None => updated.push(persisted),
                }
                normalized.push(entry);
            }
            store.save(&mut updated)?;
            let mut local_downloads = store
                .local_downloads
                .lock()
                .map_err(|_| std::io::Error::other("history status lock poisoned"))?;
            for entry in &normalized {
                if entry.status == DownloadStatus::Downloading {
                    local_downloads.insert(entry.id.clone());
                } else {
                    local_downloads.remove(&entry.id);
                }
            }
            Ok(normalized)
        })
        .await
        .map_err(std::io::Error::other)?
    }

    pub async fn remove_completed(&self) -> Result<(), DownloadHistoryError> {
        let store = self.clone();
        tokio::task::spawn_blocking(move || {
            let _writer = cfb_model::persistence::lock_for_write(&store.file_path)?;
            let mut retained = store.load()?;
            retained.retain(|entry| {
                !matches!(
                    entry.status,
                    DownloadStatus::Completed | DownloadStatus::Skipped
                )
            });
            store.save(&mut retained)
        })
        .await
        .map_err(std::io::Error::other)?
    }

    fn load(&self) -> Result<Vec<PersistedHistoryEntry>, DownloadHistoryError> {
        let json = match fs::read_to_string(&self.file_path) {
            Ok(json) => json,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let persisted = match serde_json::from_str::<Vec<Option<PersistedHistoryEntry>>>(&json) {
            Ok(entries) => entries,
            Err(_) => {
                self.preserve_corrupt_file(&json)?;
                return Ok(Vec::new());
            }
        };
        let mut entries: Vec<PersistedHistoryEntry> = Vec::new();
        let mut indices: HashMap<String, usize> = HashMap::new();
        for mut entry in persisted.into_iter().flatten() {
            entry.id = match uuid::Uuid::parse_str(&entry.id) {
                Ok(id) => id.to_string(),
                Err(_) => {
                    // Use the same replacement ID on every read until the next write migrates it.
                    let text = format!(
                        "{}\0{}\0{}\0{}",
                        entry.id, entry.save_path, entry.cloud_path, entry.file_name
                    );
                    let digest = cfb_model::paths::get_hash_string(&text);
                    normalized_history_id(&digest[..32])
                }
            };
            match indices.get(&entry.id) {
                Some(&index) if entries[index].updated_utc <= entry.updated_utc => {
                    entries[index] = entry
                }
                Some(_) => {}
                None => {
                    indices.insert(entry.id.clone(), entries.len());
                    entries.push(entry);
                }
            }
        }
        Ok(entries)
    }

    fn to_entry(&self, persisted: PersistedHistoryEntry) -> DownloadHistoryEntry {
        let source_url = if !persisted.protected_source_url.trim().is_empty() {
            self.secret_protector
                .as_ref()
                .and_then(|protector| {
                    use base64::Engine as _;
                    let ciphertext = base64::engine::general_purpose::STANDARD
                        .decode(&persisted.protected_source_url)
                        .ok()?;
                    let clear = protector
                        .unprotect(HISTORY_SECRET_PURPOSE, &ciphertext)
                        .ok()?;
                    String::from_utf8(clear).ok()
                })
                .unwrap_or_default()
        } else {
            persisted.source_url.unwrap_or_default()
        };
        let has_known_size = persisted.has_known_size.unwrap_or(
            persisted.expected_size > 0
                || matches!(
                    persisted.status,
                    DownloadStatus::Completed | DownloadStatus::Skipped
                ),
        );
        DownloadHistoryEntry {
            id: persisted.id,
            cloud_service: persisted.cloud_service,
            file_name: persisted.file_name,
            cloud_path: persisted.cloud_path,
            source_url,
            save_path: persisted.save_path,
            expected_size: persisted.expected_size,
            has_known_size,
            requires_link_resolver: persisted
                .requires_link_resolver
                .unwrap_or(persisted.cloud_service == 9),
            bytes_on_disk: persisted.bytes_on_disk,
            status: persisted.status,
            error: persisted.error,
            sha256: persisted.sha256,
            requested_route_id: if persisted.requested_route_id.trim().is_empty() {
                default_route_id()
            } else {
                persisted.requested_route_id
            },
            effective_route_id: persisted.effective_route_id,
            effective_route_name: persisted.effective_route_name,
            updated_utc: persisted.updated_utc,
        }
    }

    fn to_persisted(
        &self,
        entry: &DownloadHistoryEntry,
        old: Option<&PersistedHistoryEntry>,
    ) -> Result<PersistedHistoryEntry, DownloadHistoryError> {
        let (protected_source_url, source_url) = match &self.secret_protector {
            _ if (entry.source_url.is_empty() || self.secret_protector.is_none())
                && old.is_some_and(|row| !row.protected_source_url.is_empty()) =>
            {
                (
                    old.map(|row| row.protected_source_url.clone())
                        .unwrap_or_default(),
                    None,
                )
            }
            Some(protector) if !entry.source_url.is_empty() => {
                (protect_url(protector.as_ref(), &entry.source_url)?, None)
            }
            _ if self.redact_unprotected_source_url => (String::new(), None),
            _ => (String::new(), Some(entry.source_url.clone())),
        };
        Ok(PersistedHistoryEntry {
            id: entry.id.clone(),
            cloud_service: entry.cloud_service,
            file_name: entry.file_name.clone(),
            cloud_path: entry.cloud_path.clone(),
            protected_source_url,
            source_url,
            save_path: entry.save_path.clone(),
            expected_size: entry.expected_size,
            has_known_size: Some(entry.has_known_size),
            requires_link_resolver: Some(entry.requires_link_resolver),
            bytes_on_disk: entry.bytes_on_disk,
            status: entry.status,
            error: entry.error.clone(),
            sha256: entry.sha256.clone(),
            requested_route_id: entry.requested_route_id.clone(),
            effective_route_id: entry.effective_route_id.clone(),
            effective_route_name: entry.effective_route_name.clone(),
            updated_utc: entry.updated_utc,
        })
    }

    fn save(&self, entries: &mut [PersistedHistoryEntry]) -> Result<(), DownloadHistoryError> {
        // Upgrade legacy plaintext fields without opening or replacing encrypted rows.
        for entry in entries.iter_mut() {
            if let Some(url) = entry.source_url.as_deref().filter(|url| !url.is_empty())
                && let Some(protector) = &self.secret_protector
            {
                if entry.protected_source_url.is_empty() {
                    entry.protected_source_url = protect_url(protector.as_ref(), url)?;
                }
                entry.source_url = None;
            } else if self.redact_unprotected_source_url {
                entry.source_url = None;
            }
        }
        let json = serde_json::to_string_pretty(entries)?;
        let mut temporary = self.file_path.as_os_str().to_os_string();
        temporary.push(".tmp");
        let result =
            fs::write(&temporary, json).and_then(|()| fs::rename(&temporary, &self.file_path));
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        Ok(result?)
    }

    fn preserve_corrupt_file(&self, json: &str) -> std::io::Result<()> {
        use std::io::Write as _;
        let stamp = Utc::now().format("%Y%m%d%H%M%S%3f");
        let mut backup = self.file_path.as_os_str().to_os_string();
        backup.push(format!(".corrupt-{stamp}-{}", uuid::Uuid::new_v4()));
        fs::File::options()
            .write(true)
            .create_new(true)
            .open(backup)?
            .write_all(json.as_bytes())
    }
}

fn protect_url(protector: &dyn SecretProtector, url: &str) -> Result<String, DownloadHistoryError> {
    use base64::Engine as _;
    let protected = protector
        .protect(HISTORY_SECRET_PURPOSE, url.as_bytes())
        .map_err(|_| DownloadHistoryError::Secret)?;
    Ok(base64::engine::general_purpose::STANDARD.encode(protected))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn subprocess_history_writer() -> Result<(), Box<dyn std::error::Error>> {
        let Some(path) = std::env::var_os("CFB_HISTORY_LOCK_TEST_FILE") else {
            return Ok(());
        };
        let path = PathBuf::from(path);
        fs::write(path.with_extension("ready"), [])?;
        DownloadHistoryStore::new(path)
            .upsert(&DownloadHistoryEntry::new("child.bin", "child.bin"))
            .await?;
        Ok(())
    }

    #[tokio::test]
    async fn history_subprocess_waits_for_transaction_and_merges_its_row()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("history.json");
        let lock = cfb_model::persistence::lock_for_write(&path)?;
        let mut child = tokio::process::Command::new(std::env::current_exe()?)
            .args(["--exact", "history::tests::subprocess_history_writer"])
            .env("CFB_HISTORY_LOCK_TEST_FILE", &path)
            .kill_on_drop(true)
            .spawn()?;
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while !path.with_extension("ready").exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await?;
        assert!(child.try_wait()?.is_none());
        let store = DownloadHistoryStore::new(&path);
        let entry = DownloadHistoryEntry::new("parent.bin", "parent.bin");
        store.save(&mut [store.to_persisted(&entry, None)?])?;
        drop(lock);
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(5), child.wait())
                .await??
                .success()
        );
        let entries = store.get_all().await?;
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().any(|entry| entry.file_name == "child.bin"));
        Ok(())
    }

    #[tokio::test]
    async fn a_writer_without_the_key_preserves_existing_protected_rows()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("history.json");
        let protector = Arc::new(cfb_accounts::AesGcmSecretProtector::new(&[42; 32])?);
        let secure = DownloadHistoryStore::with_secret_protector(&path, protector);
        let mut protected = DownloadHistoryEntry::new("private.bin", "private.bin");
        protected.source_url = "https://fixture.example/private.bin".into();
        secure.upsert(&protected).await?;

        let other = DownloadHistoryStore::with_storage_policy(&path, None, true);
        other
            .upsert(&DownloadHistoryEntry::new("other.bin", "other.bin"))
            .await?;
        let restored = secure
            .get_all()
            .await?
            .into_iter()
            .find(|entry| entry.id == protected.id)
            .ok_or("missing history entry")?;
        assert_eq!(restored.source_url, protected.source_url);
        Ok(())
    }

    #[tokio::test]
    async fn independent_history_stores_merge_using_the_latest_file()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("history.json");
        let first = DownloadHistoryStore::new(&path);
        let second = DownloadHistoryStore::new(&path);
        assert!(first.get_all().await?.is_empty());
        second
            .upsert(&DownloadHistoryEntry::new("second.bin", "second.bin"))
            .await?;
        first
            .upsert(&DownloadHistoryEntry::new("first.bin", "first.bin"))
            .await?;
        assert_eq!(second.get_all().await?.len(), 2);
        assert_eq!(DownloadHistoryStore::new(path).get_all().await?.len(), 2);
        Ok(())
    }

    #[tokio::test]
    async fn equivalent_guid_spellings_update_the_same_history_row()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("history.json");
        let id = "abcdef12-3456-7890-abcd-ef1234567890";
        tokio::fs::write(
            &path,
            serde_json::json!([{"Id": id.to_uppercase(), "FileName": "old.bin"}]).to_string(),
        )
        .await?;
        let store = DownloadHistoryStore::new(path);
        let mut updated = DownloadHistoryEntry::new("new.bin", "new.bin");
        updated.id = id.to_owned();
        store.upsert(&updated).await?;
        let entries = store.get_all().await?;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, id);
        assert_eq!(entries[0].file_name, "new.bin");
        Ok(())
    }

    #[tokio::test]
    async fn unknown_status_does_not_discard_other_history_entries() {
        let directory = tempfile::tempdir()
            .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
        let path = directory.path().join("history.json");
        std::fs::write(
            &path,
            r#"[{"Id":"00000000-0000-4000-8000-000000000001","FileName":"future.bin","Status":6},{"Id":"00000000-0000-4000-8000-000000000002","FileName":"known.bin","Status":3}]"#,
        )
        .unwrap_or_else(|error| panic!("history fixture should be written: {error}"));

        let entries = DownloadHistoryStore::new(&path)
            .get_all()
            .await
            .unwrap_or_else(|error| panic!("history should be loaded: {error}"));

        assert_eq!(entries.len(), 2);
        assert!(entries.iter().any(|entry| {
            entry.file_name == "future.bin" && entry.status == DownloadStatus::Paused
        }));
        assert!(entries.iter().any(|entry| {
            entry.file_name == "known.bin" && entry.status == DownloadStatus::Completed
        }));
    }

    #[tokio::test]
    async fn upsert_many_returns_normalized_ids_for_retrying_callers() {
        let directory = tempfile::tempdir()
            .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
        let path = directory.path().join("history.json");
        let store = DownloadHistoryStore::new(path);
        let mut entries = [DownloadHistoryEntry::new("bad-id.bin", "bad-id.bin")];
        entries[0].id = "not-a-guid".to_owned();
        entries[0].updated_utc = DateTime::from_timestamp(0, 0)
            .unwrap_or_else(|| panic!("epoch timestamp should be representable"));

        let normalized = store
            .upsert_many(&entries)
            .await
            .unwrap_or_else(|error| panic!("history should be saved: {error}"));

        assert!(uuid::Uuid::parse_str(&normalized[0].id).is_ok());
        assert!(normalized[0].updated_utc > entries[0].updated_utc);
        store
            .upsert_many(&normalized)
            .await
            .unwrap_or_else(|error| panic!("normalized entry should upsert: {error}"));
        assert_eq!(
            store
                .get_all()
                .await
                .unwrap_or_else(|error| panic!("history should be loaded: {error}"))
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn history_replace_does_not_depend_on_a_stale_old_backup() {
        let directory = tempfile::tempdir()
            .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
        let source = directory.path().join("history.json.tmp");
        let destination = directory.path().join("history.json");
        let stale_backup = PathBuf::from(format!("{}.old", destination.to_string_lossy()));
        std::fs::write(&source, b"new history")
            .unwrap_or_else(|error| panic!("temporary history should be written: {error}"));
        std::fs::write(&destination, b"old history")
            .unwrap_or_else(|error| panic!("existing history should be written: {error}"));
        std::fs::create_dir(&stale_backup)
            .unwrap_or_else(|error| panic!("stale backup directory should be created: {error}"));

        let result = fs::rename(&source, &destination);

        assert!(result.is_ok(), "{result:?}");
        assert_eq!(
            std::fs::read(&destination)
                .unwrap_or_else(|error| panic!("replaced history should be readable: {error}")),
            b"new history"
        );
    }

    #[tokio::test]
    async fn history_without_a_protector_can_be_configured_to_redact_urls() {
        let directory = tempfile::tempdir()
            .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
        let path = directory.path().join("history.json");
        let store = DownloadHistoryStore::with_storage_policy(&path, None, true);
        let mut entry = DownloadHistoryEntry::new("secret.zip", "secret.zip");
        entry.source_url = "https://mega.example/share#file-key".to_owned();

        assert!(store.upsert(&entry).await.is_ok());

        let json = std::fs::read_to_string(path)
            .unwrap_or_else(|error| panic!("history file should be readable: {error}"));
        assert!(!json.contains("file-key"));
        assert!(json.contains("\"ProtectedSourceUrl\": \"\""));
        assert!(!json.contains("\"SourceUrl\""));
    }

    #[test]
    fn blank_route_id_defaults_to_auto() {
        assert_eq!(default_route_id(), "auto");
    }

    #[tokio::test]
    async fn malformed_history_ids_are_replaced_with_guid_compatible_values() {
        let directory = tempfile::tempdir()
            .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
        let path = directory.path().join("history.json");
        std::fs::write(
            &path,
            r#"[{"Id":"not-a-guid","FileName":"legacy.bin","SavePath":"legacy.bin","Status":3}]"#,
        )
        .unwrap_or_else(|error| panic!("fixture history should be written: {error}"));

        let entries = DownloadHistoryStore::new(path)
            .get_all()
            .await
            .unwrap_or_else(|error| panic!("history should be loaded: {error}"));

        assert_eq!(entries.len(), 1);
        assert!(uuid::Uuid::parse_str(&entries[0].id).is_ok());
    }
}
