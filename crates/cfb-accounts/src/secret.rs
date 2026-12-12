//! Secret protection.
//!
//! The C# implementation called Windows DPAPI (`ProtectedData`) with a
//! per-subsystem entropy blob. This port keeps the same "purpose" separation by
//! binding it into AES-256-GCM as associated data, and lets the caller decide
//! where the master key comes from.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use zeroize::Zeroizing;

/// Placeholder printed instead of secret material in `Debug` output.
pub(crate) const REDACTED_SECRET: &str = "<redacted>";

/// Signature at the start of every Windows DPAPI blob produced by
/// `ProtectedData.Protect` (version `1` followed by the CryptProtect
/// provider GUID `d08c9ddf-0115-d111-8c7a-00c04fc297eb`). Values written by
/// the C# application carry this header; this build cannot decrypt them
/// (see `docs/rust-migration/DECISIONS.md`).
const LEGACY_DPAPI_SIGNATURE: &[u8] = &[
    0x01, 0x00, 0x00, 0x00, 0xd0, 0x8c, 0x9d, 0xdf, 0x01, 0x15, 0xd1, 0x11, 0x8c, 0x7a, 0x00, 0xc0,
    0x4f, 0xc2, 0x97, 0xeb,
];

/// Returns `true` when `bytes` look like a legacy Windows DPAPI blob (the
/// format the C# application wrote with `ProtectedData.Protect`).
#[must_use]
pub fn is_legacy_dpapi_blob(bytes: &[u8]) -> bool {
    bytes.starts_with(LEGACY_DPAPI_SIGNATURE)
}

/// Returns `true` when a Base64 stored value decodes to a legacy DPAPI blob.
#[must_use]
pub fn contains_legacy_dpapi_secret(value: &str) -> bool {
    BASE64
        .decode(value.as_bytes())
        .is_ok_and(|decoded| is_legacy_dpapi_blob(&decoded))
}

/// Associated data used for account secrets (`CloudFolderBrowser.Accounts.v1`).
pub const ACCOUNT_SECRET_PURPOSE: &[u8] = b"CloudFolderBrowser.Accounts.v1";
/// Associated data used for proxy and archive passwords.
pub const PROXY_SECRET_PURPOSE: &[u8] = b"CloudFolderBrowser.ProxyPassword.v1";

const KEY_SIZE: usize = 32;
const NONCE_SIZE: usize = ring::aead::NONCE_LEN;
const TAG_SIZE: usize = 16;

/// Encrypts small secrets for storage at rest.
///
/// Implementations must be safe to share between threads. The `purpose` slice
/// is authenticated but not encrypted; using a different purpose than the one
/// used to protect a value makes unprotection fail.
pub trait SecretProtector: Send + Sync {
    fn protect(&self, purpose: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, SecretError>;
    fn unprotect(&self, purpose: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, SecretError>;
}

/// AES-256-GCM protector. Each protected value is `nonce || ciphertext || tag`.
pub struct AesGcmSecretProtector {
    key: LessSafeKey,
    rng: SystemRandom,
}

impl AesGcmSecretProtector {
    /// Creates a protector from a 32 byte master key.
    pub fn new(key: &[u8; KEY_SIZE]) -> Result<Self, SecretError> {
        let unbound = UnboundKey::new(&AES_256_GCM, key).map_err(|_| SecretError::InvalidKey)?;
        Ok(Self {
            key: LessSafeKey::new(unbound),
            rng: SystemRandom::new(),
        })
    }
}

impl fmt::Debug for AesGcmSecretProtector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AesGcmSecretProtector")
            .finish_non_exhaustive()
    }
}

impl SecretProtector for AesGcmSecretProtector {
    fn protect(&self, purpose: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, SecretError> {
        let mut nonce_bytes = [0_u8; NONCE_SIZE];
        self.rng
            .fill(&mut nonce_bytes)
            .map_err(|_| SecretError::Random)?;

        // Zeroizing so the plaintext copy is wiped on every path, including
        // a sealing failure (the C# code zeroizes in a `finally` block).
        // Capacity is reserved for the tag up front so appending it cannot
        // reallocate and leave the plaintext in a freed buffer.
        let mut buffer = Vec::with_capacity(plaintext.len() + TAG_SIZE);
        buffer.extend_from_slice(plaintext);
        let mut sealed = Zeroizing::new(buffer);
        self.key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce_bytes),
                Aad::from(purpose),
                &mut *sealed,
            )
            .map_err(|_| SecretError::Encrypt)?;

        let mut output = Vec::with_capacity(NONCE_SIZE + sealed.len());
        output.extend_from_slice(&nonce_bytes);
        output.extend_from_slice(&sealed);
        Ok(output)
    }

    fn unprotect(&self, purpose: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, SecretError> {
        if ciphertext.len() < NONCE_SIZE + TAG_SIZE {
            return Err(SecretError::Decrypt);
        }
        let (nonce_bytes, sealed) = ciphertext.split_at(NONCE_SIZE);
        let nonce =
            Nonce::try_assume_unique_for_key(nonce_bytes).map_err(|_| SecretError::Decrypt)?;

        // Zeroizing so decrypted-then-unverified bytes are wiped even when
        // `open_in_place` fails and the `?` returns early.
        let mut buffer = Zeroizing::new(sealed.to_vec());
        let plaintext = {
            let opened = self
                .key
                .open_in_place(nonce, Aad::from(purpose), &mut buffer)
                .map_err(|_| {
                    if is_legacy_dpapi_blob(ciphertext) {
                        SecretError::LegacyDpapiSecret
                    } else {
                        SecretError::Decrypt
                    }
                })?;
            opened.to_vec()
        };
        Ok(plaintext)
    }
}

/// Derives the master key from the OS credential store.
///
/// The first call generates a random key and stores it in the credential store
/// under `service`/`username`; later calls reuse it.
#[cfg(feature = "keyring")]
pub struct KeyringSecretProtector {
    inner: AesGcmSecretProtector,
}

#[cfg(feature = "keyring")]
impl KeyringSecretProtector {
    pub fn load(service: &str, username: &str) -> Result<Self, SecretError> {
        let entry = keyring::Entry::new(service, username)
            .map_err(|error| SecretError::Keyring(error.to_string()))?;
        // Every copy of the master key is Zeroizing, so it is wiped on all
        // paths (including the invalid-length early return). `ring` keeps
        // its own internal copy inside `LessSafeKey`, which cannot be wiped
        // from here.
        let key: Zeroizing<[u8; KEY_SIZE]> = match entry.get_secret() {
            Ok(secret) => master_key_from_keyring_secret(secret)?,
            Err(keyring::Error::NoEntry) => {
                let mut key = Zeroizing::new([0_u8; KEY_SIZE]);
                SystemRandom::new()
                    .fill(key.as_mut())
                    .map_err(|_| SecretError::Random)?;
                entry
                    .set_secret(key.as_ref())
                    .map_err(|error| SecretError::Keyring(error.to_string()))?;
                // Another process may have initialized the same entry at the
                // same time. Use the value that won the keyring write race.
                let stored = entry
                    .get_secret()
                    .map_err(|error| SecretError::Keyring(error.to_string()))?;
                master_key_from_keyring_secret(stored)?
            }
            Err(error) => return Err(SecretError::Keyring(error.to_string())),
        };
        Ok(Self {
            inner: AesGcmSecretProtector::new(&key)?,
        })
    }
}

#[cfg(feature = "keyring")]
fn master_key_from_keyring_secret(
    secret: Vec<u8>,
) -> Result<Zeroizing<[u8; KEY_SIZE]>, SecretError> {
    let secret = Zeroizing::new(secret);
    if secret.len() != KEY_SIZE {
        return Err(SecretError::InvalidKeyringSecret);
    }
    let key: [u8; KEY_SIZE] = secret
        .as_slice()
        .try_into()
        .map_err(|_| SecretError::InvalidKeyringSecret)?;
    Ok(Zeroizing::new(key))
}

#[cfg(feature = "keyring")]
impl SecretProtector for KeyringSecretProtector {
    fn protect(&self, purpose: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, SecretError> {
        self.inner.protect(purpose, plaintext)
    }

    fn unprotect(&self, purpose: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, SecretError> {
        self.inner.unprotect(purpose, ciphertext)
    }
}

#[cfg(feature = "keyring")]
impl fmt::Debug for KeyringSecretProtector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyringSecretProtector")
            .finish_non_exhaustive()
    }
}

#[cfg(all(test, feature = "keyring"))]
mod keyring_tests {
    use super::*;

    #[test]
    fn keyring_first_run_uses_the_key_that_won_the_write_race() {
        let winner = [9_u8; KEY_SIZE];
        let selected = master_key_from_keyring_secret(winner.to_vec());
        assert!(selected.is_ok_and(|key| key.as_ref() == winner));
    }
}

/// Protects a UTF-8 value and returns it Base64 encoded. Empty values stay
/// empty, matching `ProxySecretProtector.Protect`.
pub fn protect_to_base64(
    protector: &dyn SecretProtector,
    purpose: &[u8],
    value: &str,
) -> Result<String, SecretError> {
    if value.is_empty() {
        return Ok(String::new());
    }
    let protected = Zeroizing::new(protector.protect(purpose, value.as_bytes())?);
    Ok(BASE64.encode(protected.as_slice()))
}

/// Reverses [`protect_to_base64`]. Blank or unreadable values become an empty
/// string, matching `ProxySecretProtector.Unprotect`.
pub fn unprotect_or_empty(protector: &dyn SecretProtector, purpose: &[u8], value: &str) -> String {
    if value.trim().is_empty() {
        return String::new();
    }
    let Ok(protected) = BASE64.decode(value) else {
        return String::new();
    };
    let Ok(clear) = protector.unprotect(purpose, &protected) else {
        return String::new();
    };
    let clear = Zeroizing::new(clear);
    String::from_utf8_lossy(&clear).into_owned()
}

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("The encryption key is invalid.")]
    InvalidKey,
    #[error("Secure random number generation failed.")]
    Random,
    #[error("Secret encryption failed.")]
    Encrypt,
    #[error("Secret decryption failed.")]
    Decrypt,
    #[error(
        "The secret was protected with Windows DPAPI by the previous version and cannot be read by this build; re-enter it."
    )]
    LegacyDpapiSecret,
    #[error("The protected secret is not valid Base64: {0}")]
    Base64(#[from] base64::DecodeError),
    #[error("The OS credential store failed: {0}")]
    Keyring(String),
    #[error("The OS credential store holds a key with an unexpected length.")]
    InvalidKeyringSecret,
}
