use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use cfb_accounts::{KeyringSecretProtector, SecretProtector};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;
use tokio::sync::Mutex;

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

struct HistoryState {
    entries: Option<Vec<DownloadHistoryEntry>>,
}

/// JSON history using the same PascalCase properties and numeric enum values
/// as the C# `DownloadHistoryStore`.
pub struct DownloadHistoryStore {
    file_path: PathBuf,
    state: Mutex<HistoryState>,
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
            state: Mutex::new(HistoryState { entries: None }),
            secret_protector,
            redact_unprotected_source_url,
        }
    }

    pub async fn get_all(&self) -> Result<Vec<DownloadHistoryEntry>, DownloadHistoryError> {
        let mut state = self.state.lock().await;
        self.ensure_loaded(&mut state).await?;
        let mut entries = state.entries.clone().unwrap_or_default();
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.updated_utc));
        Ok(entries)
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
        let mut state = self.state.lock().await;
        self.ensure_loaded(&mut state).await?;
        let mut updated = state.entries.clone().unwrap_or_default();
        let mut normalized = Vec::with_capacity(entries.len());
        for entry in entries {
            let mut clone = entry.clone();
            clone.id = normalized_history_id(&clone.id);
            clone.updated_utc = Utc::now();
            match updated.iter_mut().find(|existing| existing.id == clone.id) {
                Some(existing) => {
                    // Status updates carry no digest; keep the one recorded
                    // by an earlier completed write (C# PrepareHistoryEntry).
                    if clone.sha256.is_empty() {
                        clone.sha256.clone_from(&existing.sha256);
                    }
                    *existing = clone.clone();
                }
                None => updated.push(clone.clone()),
            }
            normalized.push(clone);
        }
        self.save(&updated).await?;
        state.entries = Some(updated);
        Ok(normalized)
    }

    pub async fn remove_completed(&self) -> Result<(), DownloadHistoryError> {
        let mut state = self.state.lock().await;
        self.ensure_loaded(&mut state).await?;
        let retained: Vec<_> = state
            .entries
            .clone()
            .unwrap_or_default()
            .into_iter()
            .filter(|entry| {
                !matches!(
                    entry.status,
                    DownloadStatus::Completed | DownloadStatus::Skipped
                )
            })
            .collect();
        self.save(&retained).await?;
        state.entries = Some(retained);
        Ok(())
    }

    async fn ensure_loaded(&self, state: &mut HistoryState) -> Result<(), DownloadHistoryError> {
        if state.entries.is_some() {
            return Ok(());
        }
        let json = match tokio::fs::read_to_string(&self.file_path).await {
            Ok(json) => json,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                state.entries = Some(Vec::new());
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        let persisted = match serde_json::from_str::<Vec<Option<PersistedHistoryEntry>>>(&json) {
            Ok(entries) => entries,
            Err(_) => {
                self.preserve_corrupt_file().await;
                state.entries = Some(Vec::new());
                return Ok(());
            }
        };
        let mut entries: Vec<DownloadHistoryEntry> = Vec::new();
        let mut indices: HashMap<String, usize> = HashMap::new();
        for persisted in persisted.into_iter().flatten() {
            let mut entry = self.to_entry(persisted);
            if entry.status == DownloadStatus::Downloading {
                entry.status = DownloadStatus::Paused;
            }
            match indices.get(&entry.id) {
                Some(&index) if entries[index].updated_utc <= entry.updated_utc => {
                    entries[index] = entry;
                }
                Some(_) => {}
                None => {
                    indices.insert(entry.id.clone(), entries.len());
                    entries.push(entry);
                }
            }
        }
        state.entries = Some(entries);
        Ok(())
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
            id: normalized_history_id(&persisted.id),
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

    async fn save(&self, entries: &[DownloadHistoryEntry]) -> Result<(), DownloadHistoryError> {
        if let Some(parent) = self.file_path.parent()
            && !parent.as_os_str().is_empty()
        {
            tokio::fs::create_dir_all(parent).await?;
        }
        let mut persisted = Vec::with_capacity(entries.len());
        for entry in entries {
            let (protected_source_url, source_url) = match &self.secret_protector {
                Some(protector) if !entry.source_url.is_empty() => {
                    use base64::Engine as _;
                    let protected = protector
                        .protect(HISTORY_SECRET_PURPOSE, entry.source_url.as_bytes())
                        .map_err(|_| DownloadHistoryError::Secret)?;
                    (
                        base64::engine::general_purpose::STANDARD.encode(protected),
                        None,
                    )
                }
                _ if self.redact_unprotected_source_url => (String::new(), None),
                _ => (String::new(), Some(entry.source_url.clone())),
            };
            persisted.push(PersistedHistoryEntry {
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
            });
        }
        let json = serde_json::to_string_pretty(&persisted)?;
        let temporary = PathBuf::from(format!("{}.tmp", self.file_path.to_string_lossy()));
        tokio::fs::write(&temporary, json).await?;
        if let Err(error) = replace_file(&temporary, &self.file_path).await {
            let _ = tokio::fs::remove_file(&temporary).await;
            return Err(error.into());
        }
        Ok(())
    }

    async fn preserve_corrupt_file(&self) {
        let stamp = Utc::now().format("%Y%m%d%H%M%S%3f");
        let backup = PathBuf::from(format!(
            "{}.corrupt-{stamp}",
            self.file_path.to_string_lossy()
        ));
        if !backup.exists() {
            let _ = tokio::fs::copy(&self.file_path, backup).await;
        }
    }
}

async fn replace_file(source: &Path, destination: &Path) -> Result<(), std::io::Error> {
    tokio::fs::rename(source, destination).await
}

#[cfg(test)]
mod tests {
    use super::*;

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

        let result = replace_file(&source, &destination).await;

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
