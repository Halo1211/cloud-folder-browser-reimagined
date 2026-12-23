//! Password-protected settings backups.
//!
//! The file format is byte-compatible with the C# implementation:
//! `"CFBACKUP" || version || salt || nonce || tag || cipher_length (i32 LE) || cipher`,
//! where the payload is AES-256-GCM encrypted with a PBKDF2-HMAC-SHA256 key
//! (210 000 iterations).

use std::fmt;
use std::num::NonZeroU32;

use chrono::{DateTime, Utc};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::pbkdf2;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Deserializer, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::account::{AccountError, CloudAccountProfile, CloudAccountStore};
use crate::network::{
    DnsProviderMode, DnsTransport, NetworkConfigError, ProviderProxyRule, ProxyMode, doh_uri,
    dot_endpoint, parse_dns_server_endpoint, validate_proxy_rule, validate_proxy_url,
};
use crate::secret::{
    PROXY_SECRET_PURPOSE, REDACTED_SECRET, SecretError, SecretProtector,
    contains_legacy_dpapi_secret, protect_to_base64, unprotect_or_empty,
};
use crate::serde_helpers::{null_list_dropping_null_entries, null_to_default};
use crate::share_credentials::{ShareCredentialCacheCodec, ShareCredentialError};

const MAGIC: &[u8] = b"CFBACKUP";
const FORMAT_VERSION: u8 = 1;
const SALT_SIZE: usize = 16;
const NONCE_SIZE: usize = ring::aead::NONCE_LEN;
const TAG_SIZE: usize = 16;
const KEY_SIZE: usize = 32;
const DERIVATION_ITERATIONS: u32 = 210_000;
/// `Magic || FormatVersion`, used as AES-GCM associated data.
const ASSOCIATED_DATA: &[u8] = b"CFBACKUP\x01";

/// The application settings carried inside a backup.
///
/// As in the C# document, `null` string and value fields in a payload are
/// normalized to empty/default instead of rejecting the whole backup. The
/// one exception is `check_file_size_error`: `null` is how serde_json
/// encodes a non-finite `f64`, and a non-finite tolerance must stay invalid,
/// so that field keeps strict deserialization.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SettingsBackupSnapshot {
    #[serde(deserialize_with = "null_to_default")]
    pub last_sync_folder_path: String,
    #[serde(deserialize_with = "null_to_default")]
    pub public_folders_json: String,
    #[serde(deserialize_with = "null_to_default")]
    pub logged_in_yandex: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub logged_in_mega: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub yandex_access_token: String,
    #[serde(deserialize_with = "null_to_default")]
    pub saved_passwords_json: String,
    #[serde(deserialize_with = "null_to_default")]
    pub mega_login_token: String,
    #[serde(deserialize_with = "null_to_default")]
    pub mega_login: String,
    #[serde(deserialize_with = "null_to_default")]
    pub mega_password: String,
    #[serde(deserialize_with = "null_to_default")]
    pub fog_link_address: String,
    #[serde(deserialize_with = "null_to_default")]
    pub use_progress_bar: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub overwrite_mode: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub maximum_downloads: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub maximum_segments_per_file: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub segmented_downloads_enabled: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub adaptive_segments_enabled: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub persistent_byte_map_enabled: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub portable_allsync_enabled: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub route_scoring_enabled: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub remote_checksum_validation_enabled: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub smart_scheduler_enabled: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub maximum_downloads_per_host: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub archive_post_processing_enabled: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub par2_repair_enabled: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub archive_tool_path: String,
    #[serde(deserialize_with = "null_to_default")]
    pub par2_tool_path: String,
    #[serde(deserialize_with = "null_to_default")]
    pub archive_password: String,
    #[serde(deserialize_with = "null_to_default")]
    pub retry_delay: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub retry_max: i32,
    pub check_file_size_error: f64,
    #[serde(deserialize_with = "null_to_default")]
    pub folder_new_files: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub check_downloaded_file_size: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub verify_sha256: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub flare_solverr_enabled: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub flare_solverr_url: String,
    #[serde(deserialize_with = "null_to_default")]
    pub flare_solverr_timeout_seconds: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub theme_mode: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub preferred_debrid_account_id: String,
    #[serde(deserialize_with = "null_to_default")]
    pub dns_provider: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub dns_transport: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub custom_dns_server: String,
    #[serde(deserialize_with = "null_to_default")]
    pub dns_fallback_to_system: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub prefer_ipv6: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub proxy_mode: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub proxy_url: String,
    #[serde(deserialize_with = "null_to_default")]
    pub proxy_username: String,
    #[serde(deserialize_with = "null_to_default")]
    pub proxy_password: String,
    #[serde(deserialize_with = "null_to_default")]
    pub proxy_bypass_local: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub connect_timeout_seconds: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub bandwidth_limit_kib_per_second: i32,
}

impl fmt::Debug for SettingsBackupSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SettingsBackupSnapshot")
            .field("last_sync_folder_path", &self.last_sync_folder_path)
            .field("public_folders_json", &self.public_folders_json)
            .field("logged_in_yandex", &self.logged_in_yandex)
            .field("logged_in_mega", &self.logged_in_mega)
            .field("yandex_access_token", &REDACTED_SECRET)
            .field("saved_passwords_json", &REDACTED_SECRET)
            .field("mega_login_token", &REDACTED_SECRET)
            .field("mega_login", &self.mega_login)
            .field("mega_password", &REDACTED_SECRET)
            .field("fog_link_address", &self.fog_link_address)
            .field("use_progress_bar", &self.use_progress_bar)
            .field("overwrite_mode", &self.overwrite_mode)
            .field("maximum_downloads", &self.maximum_downloads)
            .field("maximum_segments_per_file", &self.maximum_segments_per_file)
            .field(
                "segmented_downloads_enabled",
                &self.segmented_downloads_enabled,
            )
            .field("adaptive_segments_enabled", &self.adaptive_segments_enabled)
            .field(
                "persistent_byte_map_enabled",
                &self.persistent_byte_map_enabled,
            )
            .field("portable_allsync_enabled", &self.portable_allsync_enabled)
            .field("route_scoring_enabled", &self.route_scoring_enabled)
            .field(
                "remote_checksum_validation_enabled",
                &self.remote_checksum_validation_enabled,
            )
            .field("smart_scheduler_enabled", &self.smart_scheduler_enabled)
            .field(
                "maximum_downloads_per_host",
                &self.maximum_downloads_per_host,
            )
            .field(
                "archive_post_processing_enabled",
                &self.archive_post_processing_enabled,
            )
            .field("par2_repair_enabled", &self.par2_repair_enabled)
            .field("archive_tool_path", &self.archive_tool_path)
            .field("par2_tool_path", &self.par2_tool_path)
            .field("archive_password", &REDACTED_SECRET)
            .field("retry_delay", &self.retry_delay)
            .field("retry_max", &self.retry_max)
            .field("check_file_size_error", &self.check_file_size_error)
            .field("folder_new_files", &self.folder_new_files)
            .field(
                "check_downloaded_file_size",
                &self.check_downloaded_file_size,
            )
            .field("verify_sha256", &self.verify_sha256)
            .field("flare_solverr_enabled", &self.flare_solverr_enabled)
            .field("flare_solverr_url", &self.flare_solverr_url)
            .field(
                "flare_solverr_timeout_seconds",
                &self.flare_solverr_timeout_seconds,
            )
            .field("theme_mode", &self.theme_mode)
            .field(
                "preferred_debrid_account_id",
                &self.preferred_debrid_account_id,
            )
            .field("dns_provider", &self.dns_provider)
            .field("dns_transport", &self.dns_transport)
            .field("custom_dns_server", &self.custom_dns_server)
            .field("dns_fallback_to_system", &self.dns_fallback_to_system)
            .field("prefer_ipv6", &self.prefer_ipv6)
            .field("proxy_mode", &self.proxy_mode)
            .field("proxy_url", &self.proxy_url)
            .field("proxy_username", &self.proxy_username)
            .field("proxy_password", &REDACTED_SECRET)
            .field("proxy_bypass_local", &self.proxy_bypass_local)
            .field("connect_timeout_seconds", &self.connect_timeout_seconds)
            .field(
                "bandwidth_limit_kib_per_second",
                &self.bandwidth_limit_kib_per_second,
            )
            .finish()
    }
}

impl Default for SettingsBackupSnapshot {
    fn default() -> Self {
        Self {
            last_sync_folder_path: String::new(),
            public_folders_json: String::new(),
            logged_in_yandex: false,
            logged_in_mega: false,
            yandex_access_token: String::new(),
            saved_passwords_json: String::new(),
            mega_login_token: String::new(),
            mega_login: String::new(),
            mega_password: String::new(),
            fog_link_address: String::new(),
            use_progress_bar: false,
            overwrite_mode: 0,
            maximum_downloads: 0,
            maximum_segments_per_file: 4,
            segmented_downloads_enabled: true,
            adaptive_segments_enabled: false,
            persistent_byte_map_enabled: false,
            portable_allsync_enabled: false,
            route_scoring_enabled: false,
            remote_checksum_validation_enabled: false,
            smart_scheduler_enabled: false,
            maximum_downloads_per_host: 2,
            archive_post_processing_enabled: false,
            par2_repair_enabled: false,
            archive_tool_path: String::new(),
            par2_tool_path: String::new(),
            archive_password: String::new(),
            retry_delay: 0,
            retry_max: 0,
            check_file_size_error: 0.0,
            folder_new_files: false,
            check_downloaded_file_size: false,
            verify_sha256: false,
            flare_solverr_enabled: false,
            flare_solverr_url: String::new(),
            flare_solverr_timeout_seconds: 0,
            theme_mode: 0,
            preferred_debrid_account_id: String::new(),
            dns_provider: 0,
            dns_transport: 0,
            custom_dns_server: String::new(),
            dns_fallback_to_system: false,
            prefer_ipv6: false,
            proxy_mode: 0,
            proxy_url: String::new(),
            proxy_username: String::new(),
            proxy_password: String::new(),
            proxy_bypass_local: false,
            connect_timeout_seconds: 0,
            bandwidth_limit_kib_per_second: 0,
        }
    }
}

/// A proxy override in its portable (plaintext password) form.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct PortableProxyRule {
    #[serde(deserialize_with = "null_to_default")]
    pub route_key: String,
    #[serde(deserialize_with = "null_to_default")]
    pub mode: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub proxy_url: String,
    #[serde(deserialize_with = "null_to_default")]
    pub username: String,
    #[serde(deserialize_with = "null_to_default")]
    pub password: String,
    #[serde(deserialize_with = "null_to_default")]
    pub bypass_local: bool,
}

impl fmt::Debug for PortableProxyRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PortableProxyRule")
            .field("route_key", &self.route_key)
            .field("mode", &self.mode)
            .field("proxy_url", &self.proxy_url)
            .field("username", &self.username)
            .field("password", &REDACTED_SECRET)
            .field("bypass_local", &self.bypass_local)
            .finish()
    }
}

impl PortableProxyRule {
    /// Validates the route, mode and (for custom proxies) the proxy URL.
    pub fn validate(&self) -> Result<(), NetworkConfigError> {
        validate_proxy_rule(&self.route_key, self.mode, &self.proxy_url)
    }
}

/// The complete backup payload.
///
/// Deserialization mirrors the C# document tolerance: a `null` accounts or
/// rules list becomes empty, `null` list entries are skipped, and `null`
/// fields inside entries normalize (see [`SettingsBackupSnapshot`]). The
/// one explicit rejection kept from C# is a present-but-`null` `Settings`
/// object ("The backup does not contain settings."); a missing `Settings`
/// key keeps the default snapshot, as the C# property initializer does.
#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct SettingsBackupDocument {
    pub schema_version: i32,
    pub created_utc: DateTime<Utc>,
    pub settings: SettingsBackupSnapshot,
    pub accounts: Vec<CloudAccountProfile>,
    pub provider_proxy_rules: Vec<PortableProxyRule>,
}

impl Default for SettingsBackupDocument {
    fn default() -> Self {
        Self {
            schema_version: 1,
            created_utc: Utc::now(),
            settings: SettingsBackupSnapshot::default(),
            accounts: Vec::new(),
            provider_proxy_rules: Vec::new(),
        }
    }
}

impl fmt::Debug for SettingsBackupDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SettingsBackupDocument")
            .field("schema_version", &self.schema_version)
            .field("created_utc", &self.created_utc)
            .field("settings", &self.settings)
            .field("accounts", &self.accounts)
            .field("provider_proxy_rules", &self.provider_proxy_rules)
            .finish()
    }
}

/// Tri-state of the document `Settings` field during deserialization:
/// a present `null` is kept distinct from a missing key.
enum SettingsField {
    Null,
    Present(Box<SettingsBackupSnapshot>),
}

fn default_settings_field() -> SettingsField {
    SettingsField::Present(Box::default())
}

fn deserialize_settings_field<'de, D>(deserializer: D) -> Result<SettingsField, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(
        match Option::<SettingsBackupSnapshot>::deserialize(deserializer)? {
            Some(settings) => SettingsField::Present(Box::new(settings)),
            None => SettingsField::Null,
        },
    )
}

impl<'de> Deserialize<'de> for SettingsBackupDocument {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        // The tri-state field distinguishes a missing `Settings` key
        // (field default: keeping the C# property-initializer snapshot)
        // from an explicit `"Settings": null` (`Null`, rejected below).
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase", default)]
        struct Shadow {
            #[serde(deserialize_with = "null_to_default")]
            schema_version: i32,
            #[serde(deserialize_with = "null_to_default")]
            created_utc: DateTime<Utc>,
            #[serde(
                default = "default_settings_field",
                deserialize_with = "deserialize_settings_field"
            )]
            settings: SettingsField,
            #[serde(deserialize_with = "null_list_dropping_null_entries")]
            accounts: Vec<CloudAccountProfile>,
            #[serde(deserialize_with = "null_list_dropping_null_entries")]
            provider_proxy_rules: Vec<PortableProxyRule>,
        }

        impl Default for Shadow {
            fn default() -> Self {
                Self {
                    schema_version: 1,
                    created_utc: Utc::now(),
                    settings: default_settings_field(),
                    accounts: Vec::new(),
                    provider_proxy_rules: Vec::new(),
                }
            }
        }

        let shadow = Shadow::deserialize(deserializer)?;
        let settings = match shadow.settings {
            SettingsField::Present(settings) => *settings,
            SettingsField::Null => {
                return Err(serde::de::Error::custom(
                    "The backup does not contain settings.",
                ));
            }
        };
        Ok(Self {
            schema_version: shadow.schema_version,
            created_utc: shadow.created_utc,
            settings,
            accounts: shadow.accounts,
            provider_proxy_rules: shadow.provider_proxy_rules,
        })
    }
}

/// Runtime settings as persisted by the application.
///
/// `values.saved_passwords_json` holds the *protected* share-credential cache,
/// and `values.archive_password`/`values.proxy_password` stay empty: the
/// protected counterparts live in `protected_archive_password` and
/// `protected_proxy_password`. Capture and apply move between those forms.
#[derive(Clone, Default)]
pub struct AppSettings {
    pub values: SettingsBackupSnapshot,
    pub protected_archive_password: String,
    pub protected_proxy_password: String,
    pub provider_proxy_rules: Vec<ProviderProxyRule>,
}

impl fmt::Debug for AppSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppSettings")
            .field("values", &self.values)
            .field("protected_archive_password", &REDACTED_SECRET)
            .field("protected_proxy_password", &REDACTED_SECRET)
            .field("provider_proxy_rules", &self.provider_proxy_rules)
            .finish()
    }
}

/// Stateless port of the C# `SettingsBackupService`.
pub struct SettingsBackupService;

impl SettingsBackupService {
    /// Builds a backup document from the current runtime settings.
    pub fn capture(
        settings: &AppSettings,
        accounts: &CloudAccountStore,
        codec: &ShareCredentialCacheCodec,
        protector: &dyn SecretProtector,
    ) -> Result<SettingsBackupDocument, SettingsBackupError> {
        // Legacy DPAPI protected passwords cannot be read by this build.
        // Fail explicitly instead of silently capturing empty passwords
        // (see DECISIONS.md); the user must re-enter them first.
        let mut legacy_values = std::iter::once(&settings.protected_archive_password)
            .chain(std::iter::once(&settings.protected_proxy_password))
            .chain(
                settings
                    .provider_proxy_rules
                    .iter()
                    .map(|rule| &rule.protected_password),
            );
        if legacy_values.any(|value| contains_legacy_dpapi_secret(value)) {
            return Err(SettingsBackupError::Secret(SecretError::LegacyDpapiSecret));
        }

        let mut snapshot = settings.values.clone();
        snapshot.saved_passwords_json =
            codec.to_portable_json(Some(&settings.values.saved_passwords_json))?;
        snapshot.archive_password = unprotect_or_empty(
            protector,
            PROXY_SECRET_PURPOSE,
            &settings.protected_archive_password,
        );
        snapshot.proxy_password = unprotect_or_empty(
            protector,
            PROXY_SECRET_PURPOSE,
            &settings.protected_proxy_password,
        );

        let provider_proxy_rules = settings
            .provider_proxy_rules
            .iter()
            .map(|rule| PortableProxyRule {
                route_key: rule.route_key.clone(),
                mode: rule.mode,
                proxy_url: rule.proxy_url.clone(),
                username: rule.username.clone(),
                password: rule.password(protector),
                bypass_local: rule.bypass_local,
            })
            .collect();

        let accounts = accounts.get_all()?;
        if accounts.iter().any(|account| account.legacy_dpapi_secret) {
            // Same rule as the legacy proxy/archive secrets: fail explicitly
            // instead of capturing an empty account secret.
            return Err(SettingsBackupError::Secret(SecretError::LegacyDpapiSecret));
        }

        Ok(SettingsBackupDocument {
            schema_version: 1,
            created_utc: Utc::now(),
            settings: snapshot,
            accounts,
            provider_proxy_rules,
        })
    }

    /// Validates `document` and applies it to `settings` and the account store.
    ///
    /// Validation happens before anything is mutated. Accounts with an empty
    /// id, an unknown provider or a blank display name are skipped.
    pub fn apply(
        document: &SettingsBackupDocument,
        settings: &mut AppSettings,
        accounts: &CloudAccountStore,
        codec: &ShareCredentialCacheCodec,
        protector: &dyn SecretProtector,
    ) -> Result<(), SettingsBackupError> {
        let prepared = Self::prepare_settings(document, codec, protector)?;
        *settings = prepared;

        for account in &document.accounts {
            if account.id == Uuid::nil()
                || !account.provider.is_known()
                || account.display_name.trim().is_empty()
            {
                continue;
            }
            let mut account = account.clone();
            let make_active = account.is_active;
            accounts.upsert(&mut account, make_active)?;
        }
        Ok(())
    }

    /// Decrypts and validates the complete payload into memory without
    /// changing the account store. The caller can stage the returned settings
    /// and account JSON in a coordinated file transaction.
    pub fn prepare_settings(
        document: &SettingsBackupDocument,
        codec: &ShareCredentialCacheCodec,
        protector: &dyn SecretProtector,
    ) -> Result<AppSettings, SettingsBackupError> {
        validate_document(document, codec)?;

        let source = &document.settings;
        let protected_share_credentials =
            codec.serialize(&codec.deserialize(Some(&source.saved_passwords_json))?)?;
        let mut values = source.clone();
        values.saved_passwords_json = protected_share_credentials;
        values.overwrite_mode = source.overwrite_mode.clamp(0, 3);
        values.maximum_downloads = source.maximum_downloads.clamp(1, 128);
        values.maximum_segments_per_file = source.maximum_segments_per_file.clamp(1, 8);
        values.maximum_downloads_per_host = source.maximum_downloads_per_host.clamp(1, 32);
        values.retry_delay = source.retry_delay.clamp(0, 600_000);
        values.retry_max = source.retry_max.clamp(0, 100);
        values.check_file_size_error = source.check_file_size_error.clamp(0.0, 1.0);
        values.flare_solverr_timeout_seconds = source.flare_solverr_timeout_seconds.clamp(5, 600);
        values.connect_timeout_seconds = source.connect_timeout_seconds.clamp(5, 120);
        values.bandwidth_limit_kib_per_second =
            source.bandwidth_limit_kib_per_second.clamp(0, 1_000_000);
        values.theme_mode = if (0..=2).contains(&source.theme_mode) {
            source.theme_mode
        } else {
            0
        };
        values.dns_provider =
            DnsProviderMode::from_i32(source.dns_provider).map_or(0, |mode| mode as i32);
        values.dns_transport =
            DnsTransport::from_i32(source.dns_transport).map_or(0, |mode| mode as i32);
        values.proxy_mode = ProxyMode::from_i32(source.proxy_mode)
            .unwrap_or(ProxyMode::System)
            .raw();
        values.archive_password.clear();
        values.proxy_password.clear();

        let mut deduped: Vec<&PortableProxyRule> =
            Vec::with_capacity(document.provider_proxy_rules.len());
        for source_rule in &document.provider_proxy_rules {
            match deduped.iter_mut().find(|existing| {
                existing
                    .route_key
                    .eq_ignore_ascii_case(&source_rule.route_key)
            }) {
                Some(existing) => *existing = source_rule,
                None => deduped.push(source_rule),
            }
        }
        deduped.sort_by(|left, right| {
            left.route_key
                .to_lowercase()
                .cmp(&right.route_key.to_lowercase())
        });
        let mut rules = Vec::with_capacity(deduped.len());
        for source_rule in deduped {
            let mut rule = ProviderProxyRule {
                route_key: source_rule.route_key.clone(),
                mode: source_rule.mode,
                proxy_url: source_rule.proxy_url.clone(),
                username: source_rule.username.clone(),
                protected_password: String::new(),
                bypass_local: source_rule.bypass_local,
            };
            rule.set_password(&source_rule.password, protector)?;
            rules.push(rule);
        }
        let protected_archive_password =
            protect_to_base64(protector, PROXY_SECRET_PURPOSE, &source.archive_password)?;
        let protected_proxy_password =
            protect_to_base64(protector, PROXY_SECRET_PURPOSE, &source.proxy_password)?;

        Ok(AppSettings {
            values,
            protected_archive_password,
            protected_proxy_password,
            provider_proxy_rules: rules,
        })
    }

    /// Encrypts `document` into the portable backup envelope.
    pub fn encrypt(
        document: &SettingsBackupDocument,
        password: &str,
    ) -> Result<Vec<u8>, SettingsBackupError> {
        validate_password(password)?;

        let clear = Zeroizing::new(serde_json::to_vec(document)?);
        let rng = SystemRandom::new();
        let mut salt = [0_u8; SALT_SIZE];
        rng.fill(&mut salt)
            .map_err(|_| SettingsBackupError::Crypto)?;
        let mut nonce_bytes = [0_u8; NONCE_SIZE];
        rng.fill(&mut nonce_bytes)
            .map_err(|_| SettingsBackupError::Crypto)?;

        let mut key = Zeroizing::new([0_u8; KEY_SIZE]);
        let iterations =
            NonZeroU32::new(DERIVATION_ITERATIONS).ok_or(SettingsBackupError::Crypto)?;
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            iterations,
            &salt,
            password.as_bytes(),
            key.as_mut(),
        );

        let unbound =
            UnboundKey::new(&AES_256_GCM, key.as_ref()).map_err(|_| SettingsBackupError::Crypto)?;
        let sealing = LessSafeKey::new(unbound);
        let nonce = Nonce::assume_unique_for_key(nonce_bytes);
        // Zeroizing so the plaintext copy is wiped even if sealing fails.
        // Capacity is reserved for the tag up front so appending it cannot
        // reallocate and leave the plaintext in a freed buffer.
        let mut buffer = Vec::with_capacity(clear.len() + TAG_SIZE);
        buffer.extend_from_slice(&clear);
        let mut cipher_with_tag = Zeroizing::new(buffer);
        sealing
            .seal_in_place_append_tag(nonce, Aad::from(ASSOCIATED_DATA), &mut *cipher_with_tag)
            .map_err(|_| SettingsBackupError::Crypto)?;

        let split_at = cipher_with_tag.len() - TAG_SIZE;
        let tag = cipher_with_tag.split_off(split_at);
        let cipher = cipher_with_tag;
        let mut output = Vec::with_capacity(
            MAGIC.len() + 1 + SALT_SIZE + NONCE_SIZE + TAG_SIZE + 4 + cipher.len(),
        );
        output.extend_from_slice(MAGIC);
        output.push(FORMAT_VERSION);
        output.extend_from_slice(&salt);
        output.extend_from_slice(&nonce_bytes);
        output.extend_from_slice(&tag);
        // The envelope stores a 32-bit length; fail loudly instead of
        // writing a wrapped length that no reader could parse.
        let length = i32::try_from(cipher.len()).map_err(|_| SettingsBackupError::Crypto)?;
        output.extend_from_slice(&length.to_le_bytes());
        output.extend_from_slice(&cipher);
        Ok(output)
    }

    /// Decrypts and validates a backup produced by [`Self::encrypt`].
    pub fn decrypt(
        data: &[u8],
        password: &str,
        codec: &ShareCredentialCacheCodec,
    ) -> Result<SettingsBackupDocument, SettingsBackupError> {
        validate_password(password)?;

        let minimum_length = MAGIC.len() + 1 + SALT_SIZE + NONCE_SIZE + TAG_SIZE + 4 + 1;
        if data.len() < minimum_length || !data.starts_with(MAGIC) {
            return Err(SettingsBackupError::NotABackup);
        }
        let mut offset = MAGIC.len();
        let version = data[offset];
        offset += 1;
        if version != FORMAT_VERSION {
            return Err(SettingsBackupError::UnsupportedFormatVersion(version));
        }
        let salt = &data[offset..offset + SALT_SIZE];
        offset += SALT_SIZE;
        let nonce_bytes: [u8; NONCE_SIZE] = data[offset..offset + NONCE_SIZE]
            .try_into()
            .map_err(|_| SettingsBackupError::TruncatedOrMalformed)?;
        offset += NONCE_SIZE;
        let tag = &data[offset..offset + TAG_SIZE];
        offset += TAG_SIZE;
        let cipher_length = i32::from_le_bytes(
            data[offset..offset + 4]
                .try_into()
                .map_err(|_| SettingsBackupError::TruncatedOrMalformed)?,
        );
        offset += 4;
        if cipher_length < 1 || cipher_length as usize != data.len() - offset {
            return Err(SettingsBackupError::TruncatedOrMalformed);
        }

        let mut key = Zeroizing::new([0_u8; KEY_SIZE]);
        let iterations =
            NonZeroU32::new(DERIVATION_ITERATIONS).ok_or(SettingsBackupError::Crypto)?;
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            iterations,
            salt,
            password.as_bytes(),
            key.as_mut(),
        );

        let unbound =
            UnboundKey::new(&AES_256_GCM, key.as_ref()).map_err(|_| SettingsBackupError::Crypto)?;
        let opening = LessSafeKey::new(unbound);
        // Zeroizing so the buffer (decrypted bytes before verification) is
        // wiped on the IncorrectPassword path too, where `?` returns early.
        let mut buffer = Zeroizing::new(data[offset..].to_vec());
        buffer.extend_from_slice(tag);
        let clear = {
            let opened = opening
                .open_in_place(
                    Nonce::assume_unique_for_key(nonce_bytes),
                    Aad::from(ASSOCIATED_DATA),
                    &mut buffer,
                )
                .map_err(|_| SettingsBackupError::IncorrectPassword)?;
            Zeroizing::new(opened.to_vec())
        };

        let document: SettingsBackupDocument =
            serde_json::from_slice(&clear).map_err(|_| SettingsBackupError::InvalidPayload)?;
        validate_document(&document, codec)?;
        Ok(document)
    }
}

fn validate_document(
    document: &SettingsBackupDocument,
    codec: &ShareCredentialCacheCodec,
) -> Result<(), SettingsBackupError> {
    if document.schema_version != 1 {
        return Err(SettingsBackupError::UnsupportedSchemaVersion(
            document.schema_version,
        ));
    }
    if !document.settings.check_file_size_error.is_finite() {
        return Err(SettingsBackupError::InvalidFileSizeTolerance);
    }

    codec
        .deserialize(Some(&document.settings.saved_passwords_json))
        .map_err(|error| SettingsBackupError::InvalidShareCredentialCache(error.to_string()))?;

    let dns_provider = DnsProviderMode::from_i32(document.settings.dns_provider)
        .unwrap_or(DnsProviderMode::System);
    let dns_transport =
        DnsTransport::from_i32(document.settings.dns_transport).unwrap_or(DnsTransport::Udp);
    if dns_provider == DnsProviderMode::Custom {
        match dns_transport {
            DnsTransport::Udp => {
                parse_dns_server_endpoint(&document.settings.custom_dns_server)?;
            }
            DnsTransport::Https => {
                doh_uri(dns_provider, &document.settings.custom_dns_server)?;
            }
            DnsTransport::Tls => {
                dot_endpoint(dns_provider, &document.settings.custom_dns_server)?;
            }
        }
    }

    let proxy_mode = ProxyMode::from_i32(document.settings.proxy_mode).unwrap_or(ProxyMode::System);
    if proxy_mode == ProxyMode::Custom {
        validate_proxy_url(&document.settings.proxy_url)?;
    }

    for rule in &document.provider_proxy_rules {
        rule.validate()?;
    }
    Ok(())
}

fn validate_password(password: &str) -> Result<(), SettingsBackupError> {
    // C# `password.Length` counts UTF-16 code units, not scalar values:
    // four emoji already satisfy the minimum length there.
    if password.trim().is_empty() || password.encode_utf16().count() < 8 {
        return Err(SettingsBackupError::PasswordTooShort);
    }
    Ok(())
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsBackupError {
    #[error("Use a backup password with at least 8 characters.")]
    PasswordTooShort,
    #[error("This is not a Cloud Folder Browser encrypted backup.")]
    NotABackup,
    #[error("Unsupported backup format version {0}.")]
    UnsupportedFormatVersion(u8),
    #[error("The backup is truncated or malformed.")]
    TruncatedOrMalformed,
    #[error("The backup password is incorrect or the file has been modified.")]
    IncorrectPassword,
    #[error("The backup payload is invalid.")]
    InvalidPayload,
    #[error("Unsupported backup schema version {0}.")]
    UnsupportedSchemaVersion(i32),
    #[error("The backup contains an invalid file-size tolerance.")]
    InvalidFileSizeTolerance,
    #[error("The backup contains an invalid share-credential cache: {0}")]
    InvalidShareCredentialCache(String),
    #[error("The backup cryptography failed.")]
    Crypto,
    #[error(transparent)]
    Network(#[from] NetworkConfigError),
    #[error(transparent)]
    ShareCredential(#[from] ShareCredentialError),
    #[error(transparent)]
    Secret(#[from] SecretError),
    #[error(transparent)]
    Account(#[from] AccountError),
    #[error("The backup could not be serialized: {0}")]
    Json(#[from] serde_json::Error),
}
