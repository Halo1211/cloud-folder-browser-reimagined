//! Cache of share passwords ("saved passwords") used by public-folder browsing.
//!
//! Values are AES-GCM protected at rest. The cache is scoped by the share
//! authority and the share key, mirroring `ShareCredentialCacheCodec` and
//! `MainFormModel.GetSavedSharePassword`/`RememberSharePassword`.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use url::Url;
use zeroize::Zeroizing;

use crate::secret::{REDACTED_SECRET, SecretError, SecretProtector, is_legacy_dpapi_blob};

/// Prefix marking a value as protected.
pub const SHARE_CREDENTIAL_PREFIX: &str = "cfb-share-credentials:v1:";

/// Associated data used for the cached share credentials
/// (`CloudFolderBrowser.ShareCredentials.v1`).
pub const SHARE_CREDENTIAL_PURPOSE: &[u8] = b"CloudFolderBrowser.ShareCredentials.v1";

/// Characters escaped by `.NET`'s `Uri.EscapeDataString` (everything outside
/// the RFC 3986 unreserved set).
const URI_COMPONENT: AsciiSet = CONTROLS
    .add(b' ')
    .add(b'!')
    .add(b'"')
    .add(b'#')
    .add(b'$')
    .add(b'%')
    .add(b'&')
    .add(b'\'')
    .add(b'(')
    .add(b')')
    .add(b'*')
    .add(b'+')
    .add(b',')
    .add(b'/')
    .add(b':')
    .add(b';')
    .add(b'<')
    .add(b'=')
    .add(b'>')
    .add(b'?')
    .add(b'@')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

/// Serializes and deserializes the share-credential cache.
#[derive(Clone)]
pub struct ShareCredentialCacheCodec {
    protector: Arc<dyn SecretProtector>,
}

impl fmt::Debug for ShareCredentialCacheCodec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShareCredentialCacheCodec")
            .finish_non_exhaustive()
    }
}

impl ShareCredentialCacheCodec {
    pub fn new(protector: Arc<dyn SecretProtector>) -> Self {
        Self { protector }
    }

    /// Returns `true` when `value` carries the protected prefix.
    #[must_use]
    pub fn is_protected(value: &str) -> bool {
        value.starts_with(SHARE_CREDENTIAL_PREFIX)
    }

    /// Protects the cache and returns `cfb-share-credentials:v1:<base64>`.
    pub fn serialize(
        &self,
        values: &BTreeMap<String, String>,
    ) -> Result<String, ShareCredentialError> {
        let json = Zeroizing::new(serde_json::to_vec(values)?);
        let protected = self
            .protector
            .protect(SHARE_CREDENTIAL_PURPOSE, json.as_slice())?;
        Ok(format!(
            "{SHARE_CREDENTIAL_PREFIX}{}",
            BASE64.encode(protected)
        ))
    }

    /// Reads either a protected value or legacy plain JSON.
    ///
    /// Entries with a `null` value are dropped, matching the C# codec.
    pub fn deserialize(
        &self,
        value: Option<&str>,
    ) -> Result<BTreeMap<String, String>, ShareCredentialError> {
        let Some(value) = value else {
            return Ok(BTreeMap::new());
        };
        if value.trim().is_empty() {
            return Ok(BTreeMap::new());
        }

        // A cache written by the C# application holds a DPAPI blob under
        // the same prefix. That is not a decoding failure of this build's
        // cryptography: report it distinctly so callers can ask the user
        // to re-enter the saved share passwords instead of treating the
        // backup as corrupt.
        let parsed: Option<BTreeMap<String, Option<String>>> = if Self::is_protected(value) {
            let encoded = value.strip_prefix(SHARE_CREDENTIAL_PREFIX).unwrap_or(value);
            let protected = BASE64.decode(encoded)?;
            if is_legacy_dpapi_blob(&protected) {
                return Err(SecretError::LegacyDpapiSecret.into());
            }
            let clear = Zeroizing::new(
                self.protector
                    .unprotect(SHARE_CREDENTIAL_PURPOSE, &protected)?,
            );
            let json = Zeroizing::new(String::from_utf8_lossy(&clear).into_owned());
            serde_json::from_str(&json)?
        } else {
            serde_json::from_str(value)?
        };
        Ok(parsed
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(key, value)| value.map(|value| (key, value)))
            .collect())
    }

    /// Returns the cache as plain JSON so another user can restore it inside a
    /// password-encrypted backup and re-protect it under their own key.
    pub fn to_portable_json(&self, value: Option<&str>) -> Result<String, ShareCredentialError> {
        Ok(serde_json::to_string(&self.deserialize(value)?)?)
    }

    /// Builds the lookup key: lower-cased authority + `/s/` + escaped share key.
    #[must_use]
    pub fn scope_key(source: &Url, share_key: &str) -> String {
        let mut authority = format!("{}://{}", source.scheme(), source.host_str().unwrap_or(""));
        if let Some(port) = source.port() {
            authority.push(':');
            authority.push_str(&port.to_string());
        }
        format!(
            "{}/s/{}",
            authority.to_lowercase(),
            utf8_percent_encode(share_key, &URI_COMPONENT)
        )
    }
}

/// In-memory share password cache, equivalent to `MainFormModel.savedPasswords`.
#[derive(Clone, Default)]
pub struct ShareCredentialCache {
    values: BTreeMap<String, String>,
}

impl fmt::Debug for ShareCredentialCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted: BTreeMap<&String, &str> = self
            .values
            .keys()
            .map(|key| (key, REDACTED_SECRET))
            .collect();
        f.debug_struct("ShareCredentialCache")
            .field("values", &redacted)
            .finish()
    }
}

impl ShareCredentialCache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn from_values(values: BTreeMap<String, String>) -> Self {
        Self { values }
    }

    #[must_use]
    pub fn values(&self) -> &BTreeMap<String, String> {
        &self.values
    }

    /// Returns the password for the share, or an empty string.
    #[must_use]
    pub fn get(&self, source: &Url, share_key: &str) -> String {
        self.values
            .get(&ShareCredentialCacheCodec::scope_key(source, share_key))
            .cloned()
            .unwrap_or_default()
    }

    /// Remembers (or replaces) the password for the share.
    pub fn remember(&mut self, source: &Url, share_key: &str, value: impl Into<String>) {
        self.values.insert(
            ShareCredentialCacheCodec::scope_key(source, share_key),
            value.into(),
        );
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ShareCredentialError {
    #[error(transparent)]
    Secret(#[from] SecretError),
    #[error("The share-credential cache is not valid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("The share-credential cache is not valid Base64: {0}")]
    Base64(#[from] base64::DecodeError),
}
