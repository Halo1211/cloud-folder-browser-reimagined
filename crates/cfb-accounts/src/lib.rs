//! Account storage, share-credential caching and password-protected settings
//! backups for Cloud Folder Browser.
//!
//! The crate replaces the Windows DPAPI based C# implementation with a
//! [`SecretProtector`] abstraction plus AES-256-GCM. The production protector
//! (`KeyringSecretProtector`, behind the `keyring` feature) keeps its master key
//! in the operating system credential store.

mod account;
mod network;
mod provider;
mod secret;
mod serde_helpers;
mod settings_backup;
mod share_credentials;

pub use account::{AccountError, CloudAccountProfile, CloudAccountStore};
pub use network::{
    DnsProviderMode, DnsTlsEndpoint, DnsTransport, NetworkConfigError, ProviderProxyRule,
    ProviderRouteCatalog, ProxyMode, dot_endpoint, parse_dns_server_endpoint, validate_proxy_url,
};
pub use provider::CloudAccountProvider;
pub use secret::{
    ACCOUNT_SECRET_PURPOSE, AesGcmSecretProtector, PROXY_SECRET_PURPOSE, SecretError,
    SecretProtector, contains_legacy_dpapi_secret, is_legacy_dpapi_blob, protect_to_base64,
    unprotect_or_empty,
};
pub use settings_backup::{
    AppSettings, PortableProxyRule, SettingsBackupDocument, SettingsBackupError,
    SettingsBackupService, SettingsBackupSnapshot,
};
pub use share_credentials::{
    SHARE_CREDENTIAL_PREFIX, SHARE_CREDENTIAL_PURPOSE, ShareCredentialCache,
    ShareCredentialCacheCodec, ShareCredentialError,
};

#[cfg(feature = "keyring")]
pub use secret::KeyringSecretProtector;
