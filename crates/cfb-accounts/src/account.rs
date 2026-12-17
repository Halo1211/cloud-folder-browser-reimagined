//! Persistent cloud account profiles.
//!
//! Secrets are protected with [`SecretProtector`] before they are written to
//! disk. The on-disk JSON keeps the C# property names so existing
//! `accounts.json` files can still be read.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::provider::CloudAccountProvider;
use crate::secret::{
    ACCOUNT_SECRET_PURPOSE, REDACTED_SECRET, SecretError, SecretProtector, is_legacy_dpapi_blob,
};
use crate::serde_helpers::{null_to_default, null_to_secret_kind};

fn default_secret_kind() -> String {
    "token".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_file_replacement_overwrites_existing_file_atomically() -> std::io::Result<()> {
        let directory = tempfile::tempdir()?;
        let source = directory.path().join("accounts.json.tmp");
        let destination = directory.path().join("accounts.json");
        std::fs::write(&source, br#"{"accounts":"new"}"#)?;
        std::fs::write(&destination, br#"{"accounts":"old"}"#)?;

        replace_file_atomically(&source, &destination)?;

        assert_eq!(std::fs::read(&destination)?, br#"{"accounts":"new"}"#);
        assert!(!source.exists());
        Ok(())
    }

    #[test]
    fn prepare_upserts_json_rejects_corrupt_existing_store() -> Result<(), AccountError> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("accounts.json");
        std::fs::write(&path, "{not valid json")?;
        let store = CloudAccountStore::new(
            &path,
            Arc::new(crate::secret::AesGcmSecretProtector::new(&[7_u8; 32])?),
        )?;
        let profile = CloudAccountProfile {
            display_name: "New".to_owned(),
            ..CloudAccountProfile::default()
        };

        let result = store.prepare_upserts_json(&[profile]);
        assert!(
            result.is_err(),
            "corrupt existing store must not be silently replaced"
        );
        Ok(())
    }

    #[test]
    fn a_transient_read_error_does_not_look_like_an_empty_store() -> Result<(), AccountError> {
        let directory = tempfile::tempdir()?;
        // A directory at the store path makes the read fail with a
        // non-NotFound error.
        let path = directory.path().join("accounts.json");
        std::fs::create_dir(&path)?;
        let store = CloudAccountStore::new(
            &path,
            Arc::new(crate::secret::AesGcmSecretProtector::new(&[7_u8; 32])?),
        )?;

        assert!(
            store.get_all().is_err(),
            "an unreadable store must not be reported as empty"
        );
        Ok(())
    }
}

/// A user-visible cloud account.
///
/// JSON `null` fields are normalized the way the C# store does: strings
/// become empty, a `null` secret kind becomes `"token"`, and other fields
/// take their default (`Uuid::nil()`, the mega provider, inactive, the
/// default timestamp).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct CloudAccountProfile {
    #[serde(default = "Uuid::new_v4", deserialize_with = "null_to_default")]
    pub id: Uuid,
    #[serde(default, deserialize_with = "null_to_default")]
    pub provider: CloudAccountProvider,
    #[serde(default, deserialize_with = "null_to_default")]
    pub display_name: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub user_name: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub server_url: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub secret: String,
    #[serde(
        default = "default_secret_kind",
        deserialize_with = "null_to_secret_kind"
    )]
    pub secret_kind: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub is_active: bool,
    #[serde(default = "Utc::now", deserialize_with = "null_to_default")]
    pub updated_utc: DateTime<Utc>,
    /// `true` when the stored secret was written by the C# application using
    /// Windows DPAPI and therefore cannot be read by this build; `secret`
    /// is empty in that case and the user must re-enter it. Never persisted.
    #[serde(default, skip)]
    pub legacy_dpapi_secret: bool,
}

impl Default for CloudAccountProfile {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            provider: CloudAccountProvider::default(),
            display_name: String::new(),
            user_name: String::new(),
            server_url: String::new(),
            secret: String::new(),
            secret_kind: default_secret_kind(),
            is_active: false,
            updated_utc: Utc::now(),
            legacy_dpapi_secret: false,
        }
    }
}

impl fmt::Debug for CloudAccountProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CloudAccountProfile")
            .field("id", &self.id)
            .field("provider", &self.provider)
            .field("display_name", &self.display_name)
            .field("user_name", &self.user_name)
            .field("server_url", &self.server_url)
            .field("secret", &REDACTED_SECRET)
            .field("secret_kind", &self.secret_kind)
            .field("is_active", &self.is_active)
            .field("updated_utc", &self.updated_utc)
            .field("legacy_dpapi_secret", &self.legacy_dpapi_secret)
            .finish()
    }
}

impl CloudAccountProfile {
    /// Human readable provider name (the C# `ProviderName` property).
    #[must_use]
    pub fn provider_name(&self) -> String {
        self.provider.provider_name()
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct PersistedAccount {
    #[serde(deserialize_with = "null_to_default")]
    id: Uuid,
    #[serde(deserialize_with = "null_to_default")]
    provider: CloudAccountProvider,
    #[serde(deserialize_with = "null_to_default")]
    display_name: String,
    #[serde(deserialize_with = "null_to_default")]
    user_name: String,
    #[serde(deserialize_with = "null_to_default")]
    server_url: String,
    #[serde(deserialize_with = "null_to_default")]
    protected_secret: String,
    #[serde(deserialize_with = "null_to_secret_kind")]
    secret_kind: String,
    #[serde(deserialize_with = "null_to_default")]
    is_active: bool,
    #[serde(deserialize_with = "null_to_default")]
    updated_utc: DateTime<Utc>,
}

impl Default for PersistedAccount {
    fn default() -> Self {
        Self {
            id: Uuid::nil(),
            provider: CloudAccountProvider::default(),
            display_name: String::new(),
            user_name: String::new(),
            server_url: String::new(),
            protected_secret: String::new(),
            secret_kind: default_secret_kind(),
            is_active: false,
            updated_utc: DateTime::<Utc>::default(),
        }
    }
}

impl fmt::Debug for PersistedAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PersistedAccount")
            .field("id", &self.id)
            .field("provider", &self.provider)
            .field("display_name", &self.display_name)
            .field("user_name", &self.user_name)
            .field("server_url", &self.server_url)
            .field("protected_secret", &REDACTED_SECRET)
            .field("secret_kind", &self.secret_kind)
            .field("is_active", &self.is_active)
            .field("updated_utc", &self.updated_utc)
            .finish()
    }
}

#[derive(Default)]
struct StoreState {
    preserved_unreadable_file: bool,
}

/// File-backed account store.
///
/// Reads and writes are serialized by an internal mutex; the store can be
/// shared behind an `Arc` between threads.
pub struct CloudAccountStore {
    file_path: PathBuf,
    protector: Arc<dyn SecretProtector>,
    state: Mutex<StoreState>,
}

impl CloudAccountStore {
    /// Opens (or creates on first write) the store at `file_path`.
    pub fn new(
        file_path: impl AsRef<Path>,
        protector: Arc<dyn SecretProtector>,
    ) -> Result<Self, AccountError> {
        let file_path = file_path.as_ref();
        let file_path = if file_path.is_absolute() {
            file_path.to_path_buf()
        } else {
            std::env::current_dir()?.join(file_path)
        };
        Ok(Self {
            file_path,
            protector,
            state: Mutex::new(StoreState::default()),
        })
    }

    /// Opens the store in the per-user application data directory.
    pub fn open_default(protector: Arc<dyn SecretProtector>) -> Result<Self, AccountError> {
        let directory =
            application_data_directory().ok_or(AccountError::NoApplicationDataDirectory)?;
        Self::new(
            directory.join("CloudFolderBrowser").join("accounts.json"),
            protector,
        )
    }

    /// Returns the path of the backing JSON file.
    #[must_use]
    pub fn file_path(&self) -> &Path {
        &self.file_path
    }

    /// Returns every stored profile, in file order.
    pub fn get_all(&self) -> Result<Vec<CloudAccountProfile>, AccountError> {
        let mut state = self.lock()?;
        let persisted = self.load_persisted(&mut state)?;
        Ok(persisted
            .iter()
            .map(|account| self.to_profile(account))
            .collect())
    }

    /// Returns the first active profile for `provider`.
    pub fn get_active(
        &self,
        provider: CloudAccountProvider,
    ) -> Result<Option<CloudAccountProfile>, AccountError> {
        Ok(self
            .get_all()?
            .into_iter()
            .find(|profile| profile.provider == provider && profile.is_active))
    }

    /// Inserts or replaces `profile`.
    ///
    /// When `make_active` is set (or the profile is already active) every other
    /// account of the same provider is deactivated. The profile's `is_active`
    /// and `updated_utc` fields are refreshed from the persisted copy.
    pub fn upsert(
        &self,
        profile: &mut CloudAccountProfile,
        make_active: bool,
    ) -> Result<(), AccountError> {
        if profile.display_name.trim().is_empty() {
            return Err(AccountError::DisplayNameRequired);
        }

        let mut state = self.lock()?;
        let mut accounts = self.load_persisted(&mut state)?;
        if make_active || profile.is_active {
            for account in accounts
                .iter_mut()
                .filter(|account| account.provider == profile.provider)
            {
                account.is_active = false;
            }
        }

        let existing = accounts.iter().find(|account| account.id == profile.id);
        let mut persisted = self.persist_profile(
            profile,
            existing.map(|account| account.protected_secret.as_str()),
        )?;
        persisted.is_active = make_active || profile.is_active;
        persisted.updated_utc = Utc::now();
        match accounts.iter().position(|account| account.id == profile.id) {
            Some(index) => accounts[index] = persisted.clone(),
            None => accounts.push(persisted.clone()),
        }
        self.save_persisted(&accounts)?;

        profile.is_active = persisted.is_active;
        profile.updated_utc = persisted.updated_utc;
        Ok(())
    }

    /// Builds the account store contents produced by upserting these profiles,
    /// without writing them to disk. Secrets are protected in memory as part
    /// of preparing the import transaction.
    pub fn prepare_upserts_json(
        &self,
        profiles: &[CloudAccountProfile],
    ) -> Result<Vec<u8>, AccountError> {
        let _state = self.lock()?;
        let mut accounts = self.read_persisted_without_recovery()?;
        for profile in profiles {
            if profile.display_name.trim().is_empty() {
                return Err(AccountError::DisplayNameRequired);
            }
            if profile.is_active {
                for account in accounts
                    .iter_mut()
                    .filter(|account| account.provider == profile.provider)
                {
                    account.is_active = false;
                }
            }
            let existing = accounts.iter().find(|account| account.id == profile.id);
            let mut persisted = self.persist_profile(
                profile,
                existing.map(|account| account.protected_secret.as_str()),
            )?;
            persisted.is_active = profile.is_active;
            persisted.updated_utc = Utc::now();
            match accounts.iter().position(|account| account.id == profile.id) {
                Some(index) => accounts[index] = persisted,
                None => accounts.push(persisted),
            }
        }
        serde_json::to_vec_pretty(&accounts).map_err(AccountError::from)
    }

    fn read_persisted_without_recovery(&self) -> Result<Vec<PersistedAccount>, AccountError> {
        if !self.file_path.exists() {
            return Ok(Vec::new());
        }
        let json = std::fs::read_to_string(&self.file_path)?;
        let accounts = serde_json::from_str::<Vec<Option<PersistedAccount>>>(&json)?;
        Ok(accounts.into_iter().flatten().collect())
    }

    /// Activates the account `id` for `provider`.
    pub fn set_active(&self, provider: CloudAccountProvider, id: Uuid) -> Result<(), AccountError> {
        let mut state = self.lock()?;
        let mut accounts = self.load_persisted(&mut state)?;
        if !accounts
            .iter()
            .any(|account| account.provider == provider && account.id == id)
        {
            return Err(AccountError::NotFound);
        }
        for account in accounts
            .iter_mut()
            .filter(|account| account.provider == provider)
        {
            account.is_active = account.id == id;
        }
        self.save_persisted(&accounts)
    }

    /// Removes `id`. If it was active, the most recently updated remaining
    /// account of the same provider becomes active.
    pub fn remove(&self, id: Uuid) -> Result<(), AccountError> {
        let mut state = self.lock()?;
        let mut accounts = self.load_persisted(&mut state)?;
        let Some(index) = accounts.iter().position(|account| account.id == id) else {
            return Ok(());
        };
        let removed = accounts.remove(index);
        if removed.is_active {
            let mut replacement = None;
            for (index, account) in accounts.iter().enumerate() {
                if account.provider != removed.provider {
                    continue;
                }
                match replacement {
                    None => replacement = Some(index),
                    Some(best) if account.updated_utc > accounts[best].updated_utc => {
                        replacement = Some(index);
                    }
                    Some(_) => {}
                }
            }
            if let Some(index) = replacement {
                accounts[index].is_active = true;
            }
        }
        self.save_persisted(&accounts)
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, StoreState>, AccountError> {
        self.state.lock().map_err(|_| AccountError::LockPoisoned)
    }

    fn load_persisted(
        &self,
        state: &mut StoreState,
    ) -> Result<Vec<PersistedAccount>, AccountError> {
        let json = match std::fs::read_to_string(&self.file_path) {
            Ok(json) => json,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            // A transient read error (sharing violation, permissions) must not
            // look like an empty store: the next save would drop every account.
            Err(error) => return Err(AccountError::Io(error)),
        };
        match serde_json::from_str::<Vec<Option<PersistedAccount>>>(&json) {
            Ok(accounts) => Ok(accounts.into_iter().flatten().collect()),
            Err(_) => {
                // Corrupt JSON is preserved aside and treated as empty.
                self.preserve_unreadable_file(state);
                Ok(Vec::new())
            }
        }
    }

    fn preserve_unreadable_file(&self, state: &mut StoreState) {
        if state.preserved_unreadable_file {
            return;
        }
        let mut name = self.file_path.as_os_str().to_os_string();
        name.push(format!(".corrupt-{}", Utc::now().format("%Y%m%d%H%M%S%3f")));
        let backup_path = PathBuf::from(name);
        if std::fs::copy(&self.file_path, &backup_path).is_ok() {
            state.preserved_unreadable_file = true;
        }
    }

    fn save_persisted(&self, accounts: &[PersistedAccount]) -> Result<(), AccountError> {
        let directory = self
            .file_path
            .parent()
            .filter(|directory| !directory.as_os_str().is_empty())
            .ok_or(AccountError::NoDirectory)?;
        std::fs::create_dir_all(directory)?;

        let mut temporary = self.file_path.as_os_str().to_os_string();
        temporary.push(".tmp");
        let temporary_path = PathBuf::from(temporary);
        let json = serde_json::to_string_pretty(accounts)?;

        let result = (|| -> std::io::Result<()> {
            let mut temporary_file = std::fs::File::create(&temporary_path)?;
            std::io::Write::write_all(&mut temporary_file, json.as_bytes())?;
            temporary_file.sync_all()?;
            drop(temporary_file);
            replace_file_atomically(&temporary_path, &self.file_path)
        })();

        if temporary_path.exists() {
            let _ = std::fs::remove_file(&temporary_path);
        }
        result.map_err(AccountError::from)
    }

    fn persist_profile(
        &self,
        profile: &CloudAccountProfile,
        existing_protected_secret: Option<&str>,
    ) -> Result<PersistedAccount, AccountError> {
        let protected_secret = if profile.secret.is_empty() {
            existing_protected_secret.map_or_else(String::new, str::to_owned)
        } else {
            let protected = Zeroizing::new(
                self.protector
                    .protect(ACCOUNT_SECRET_PURPOSE, profile.secret.as_bytes())?,
            );
            BASE64.encode(protected.as_slice())
        };
        Ok(PersistedAccount {
            id: profile.id,
            provider: profile.provider,
            display_name: profile.display_name.trim().to_owned(),
            user_name: profile.user_name.trim().to_owned(),
            server_url: profile.server_url.trim().to_owned(),
            protected_secret,
            secret_kind: profile.secret_kind.clone(),
            is_active: profile.is_active,
            updated_utc: profile.updated_utc,
        })
    }

    fn to_profile(&self, account: &PersistedAccount) -> CloudAccountProfile {
        // A secret that cannot be unprotected stays empty (the C# behaviour
        // for unreadable values), but a legacy DPAPI blob is flagged instead
        // of being indistinguishable from "no secret stored": such secrets
        // must be re-entered. Empty stored values are not flagged.
        let decoded = BASE64.decode(account.protected_secret.as_bytes());
        let mut legacy_dpapi_secret = false;
        let secret = decoded
            .as_ref()
            .ok()
            .and_then(|protected| {
                match self.protector.unprotect(ACCOUNT_SECRET_PURPOSE, protected) {
                    Ok(clear) => Some(clear),
                    Err(SecretError::LegacyDpapiSecret) => {
                        legacy_dpapi_secret = true;
                        None
                    }
                    Err(_) => {
                        legacy_dpapi_secret = is_legacy_dpapi_blob(protected);
                        None
                    }
                }
            })
            .map(|clear| {
                let clear = Zeroizing::new(clear);
                String::from_utf8_lossy(&clear).into_owned()
            })
            .unwrap_or_default();

        CloudAccountProfile {
            id: account.id,
            provider: account.provider,
            display_name: account.display_name.clone(),
            user_name: account.user_name.clone(),
            server_url: account.server_url.clone(),
            secret,
            secret_kind: account.secret_kind.clone(),
            is_active: account.is_active,
            updated_utc: account.updated_utc,
            legacy_dpapi_secret,
        }
    }
}

fn replace_file_atomically(source: &Path, destination: &Path) -> std::io::Result<()> {
    std::fs::rename(source, destination)
}

/// Returns `%LOCALAPPDATA%` on Windows (the C# `LocalApplicationData` folder),
/// with XDG/HOME fallbacks for other platforms.
fn application_data_directory() -> Option<PathBuf> {
    if let Some(directory) = std::env::var_os("LOCALAPPDATA") {
        return Some(PathBuf::from(directory));
    }
    if let Some(directory) = std::env::var_os("XDG_DATA_HOME") {
        return Some(PathBuf::from(directory));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share"))
}

#[derive(Debug, thiserror::Error)]
pub enum AccountError {
    #[error("An account display name is required.")]
    DisplayNameRequired,
    #[error("The selected account no longer exists.")]
    NotFound,
    #[error("The account store path has no directory.")]
    NoDirectory,
    #[error("Unable to determine the application data directory.")]
    NoApplicationDataDirectory,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("The account store could not be serialized: {0}")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Secret(#[from] SecretError),
    #[error("The account store lock was poisoned.")]
    LockPoisoned,
}
