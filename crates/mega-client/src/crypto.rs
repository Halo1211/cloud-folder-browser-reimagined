use aes::{
    Aes128,
    cipher::{Block, BlockDecrypt, BlockEncrypt, KeyInit},
};
use serde::{Deserialize, Serialize};

use crate::{
    encoding::{decode_base64_url, encode_base64_url},
    error::{MegaError, Result},
};

const INITIAL_PASSWORD_KEY: [u8; 16] = [
    0x93, 0xC4, 0x67, 0xE3, 0x7D, 0xB0, 0xC7, 0xA4, 0xD1, 0xBE, 0x3F, 0x81, 0x01, 0x52, 0xCB, 0x56,
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attributes {
    #[serde(rename = "n")]
    pub name: String,
    #[serde(rename = "c", skip_serializing_if = "Option::is_none", default)]
    pub fingerprint: Option<String>,
    /// Modification time in seconds since the Unix epoch, decoded from
    /// `fingerprint` the way C# `Attributes.ModificationDate` is: the four
    /// CRC32 values are skipped and the remaining bytes are read with
    /// `DeserializeToLong`. `None` when the attributes carry no fingerprint.
    /// Like the C# `[JsonIgnore]` property it is never serialized.
    #[serde(skip)]
    pub modification_time: Option<i64>,
}

impl Attributes {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            fingerprint: None,
            modification_time: None,
        }
    }
}

pub fn aes_cbc_encrypt(data: &[u8], key: &[u8], iv: &[u8]) -> Result<Vec<u8>> {
    validate_aes_inputs(data, key, iv)?;
    let cipher = Aes128::new_from_slice(key)
        .map_err(|error| MegaError::new(format!("invalid AES key: {error}")))?;
    let mut previous = iv.to_vec();
    let mut output = Vec::with_capacity(data.len());

    for source in data.as_chunks::<16>().0 {
        let mut block = [0_u8; 16];
        for index in 0..16 {
            block[index] = source[index] ^ previous[index];
        }
        let mut block = Block::<Aes128>::clone_from_slice(&block);
        cipher.encrypt_block(&mut block);
        output.extend_from_slice(&block);
        previous.copy_from_slice(&block);
    }

    Ok(output)
}

pub fn aes_cbc_decrypt(data: &[u8], key: &[u8], iv: &[u8]) -> Result<Vec<u8>> {
    validate_aes_inputs(data, key, iv)?;
    let cipher = Aes128::new_from_slice(key)
        .map_err(|error| MegaError::new(format!("invalid AES key: {error}")))?;
    let mut previous = iv.to_vec();
    let mut output = Vec::with_capacity(data.len());

    for source in data.as_chunks::<16>().0 {
        let mut block = Block::<Aes128>::clone_from_slice(source);
        cipher.decrypt_block(&mut block);
        output.extend(
            block
                .iter()
                .zip(&previous)
                .map(|(byte, iv_byte)| byte ^ iv_byte),
        );
        previous.copy_from_slice(source);
    }

    Ok(output)
}

/// Encrypts each 16-byte key block independently using AES-CBC with a zero IV,
/// as used for MEGA file and node keys.
pub fn encrypt_key(data: &[u8], key: &[u8]) -> Result<Vec<u8>> {
    transform_key(data, key, false)
}

/// Decrypts each 16-byte key block independently using AES-CBC with a zero IV.
pub fn decrypt_key(data: &[u8], key: &[u8]) -> Result<Vec<u8>> {
    transform_key(data, key, true)
}

pub fn extract_file_key_parts(full_key: &[u8]) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    if full_key.len() != 32 {
        return Err(MegaError::invalid_data(
            "MEGA file keys must contain exactly 32 bytes",
        ));
    }
    let file_key = full_key[..16]
        .iter()
        .zip(&full_key[16..])
        .map(|(left, right)| left ^ right)
        .collect();
    Ok((
        file_key,
        full_key[16..24].to_vec(),
        full_key[24..32].to_vec(),
    ))
}

pub fn encrypt_attributes(name: &str, key: &[u8]) -> Result<Vec<u8>> {
    encrypt_attributes_with(name, None, key)
}

/// Like [`encrypt_attributes`], but keeps the node's original serialized
/// `fingerprint` (the C# `EncryptAttributes(Attributes, key)`), so an imported
/// node keeps its modification time and CRC metadata.
pub fn encrypt_attributes_with(
    name: &str,
    fingerprint: Option<&str>,
    key: &[u8],
) -> Result<Vec<u8>> {
    if name.is_empty() {
        return Err(MegaError::invalid_data("MEGA node name cannot be empty"));
    }
    let mut node_attributes = Attributes::new(name);
    node_attributes.fingerprint = fingerprint.map(str::to_owned);
    let attributes = serde_json::to_vec(&node_attributes)
        .map_err(|error| MegaError::new(format!("could not serialize node attributes: {error}")))?;
    let mut plaintext = Vec::with_capacity(4 + attributes.len() + 16);
    plaintext.extend_from_slice(b"MEGA");
    plaintext.extend_from_slice(&attributes);
    plaintext.resize(((plaintext.len() / 16) + 1) * 16, 0);
    aes_cbc_encrypt(&plaintext, key, &[0; 16])
}

pub fn decrypt_attributes(data: &[u8], key: &[u8]) -> Result<Attributes> {
    let plaintext = aes_cbc_decrypt(data, key, &[0; 16])?;
    if !plaintext.starts_with(b"MEGA") {
        return Err(MegaError::invalid_data(
            "MEGA node attributes could not be decrypted with this key.",
        ));
    }
    let json = plaintext[4..]
        .split(|byte| *byte == 0)
        .next()
        .unwrap_or_default();
    let mut attributes: Attributes = serde_json::from_slice(json)
        .map_err(|error| MegaError::invalid_data(format!("invalid MEGA attributes: {error}")))?;
    // C# Attributes.OnDeserialized derives ModificationDate from the
    // serialized fingerprint; a malformed fingerprint fails decryption.
    if let Some(fingerprint) = &attributes.fingerprint {
        attributes.modification_time = Some(decode_fingerprint_modification_time(fingerprint)?);
    }
    if attributes.name.is_empty() {
        return Err(MegaError::invalid_data(
            "MEGA node attributes do not contain a file name.",
        ));
    }
    Ok(attributes)
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthInfos {
    #[serde(rename = "Email")]
    pub email: String,
    #[serde(rename = "Hash")]
    pub password_hash: String,
    #[serde(rename = "PasswordAesKey")]
    pub password_aes_key: Vec<u8>,
}

impl std::fmt::Debug for AuthInfos {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AuthInfos")
            .field("email", &self.email)
            .field("password_hash", &"<redacted>")
            .field("password_aes_key", &"<redacted>")
            .finish()
    }
}

/// Derives the legacy MEGA password key and password hash used by the API.
pub fn generate_auth_infos(email: &str, password: &str) -> Result<AuthInfos> {
    if email.is_empty() || password.is_empty() {
        return Err(MegaError::invalid_data(
            "email and password must not be empty",
        ));
    }
    let password_bytes = legacy_password_bytes(password);
    let password_aes_key = prepare_password_key(&password_bytes)?;
    let mut hash = [0_u8; 16];
    for (index, byte) in email.to_lowercase().as_bytes().iter().enumerate() {
        hash[index % 16] ^= byte;
    }
    for _ in 0..16_384 {
        let next = aes_cbc_encrypt(&hash, &password_aes_key, &[0; 16])?;
        hash.copy_from_slice(&next);
    }
    let mut hash_bytes = Vec::with_capacity(8);
    hash_bytes.extend_from_slice(&hash[..4]);
    hash_bytes.extend_from_slice(&hash[8..12]);

    Ok(AuthInfos {
        email: email.to_owned(),
        password_hash: encode_base64_url(&hash_bytes),
        password_aes_key,
    })
}

fn validate_aes_inputs(data: &[u8], key: &[u8], iv: &[u8]) -> Result<()> {
    if key.len() != 16 {
        return Err(MegaError::invalid_data(
            "AES-128 keys must contain exactly 16 bytes",
        ));
    }
    if iv.len() != 16 {
        return Err(MegaError::invalid_data(
            "AES-CBC initialization vectors must contain exactly 16 bytes",
        ));
    }
    if !data.len().is_multiple_of(16) {
        return Err(MegaError::invalid_data(
            "AES-CBC data length must be a multiple of 16 bytes",
        ));
    }
    Ok(())
}

fn transform_key(data: &[u8], key: &[u8], decrypt: bool) -> Result<Vec<u8>> {
    if !data.len().is_multiple_of(16) {
        return Err(MegaError::invalid_data(
            "encrypted MEGA keys must be a multiple of 16 bytes",
        ));
    }
    let mut result = Vec::with_capacity(data.len());
    for block in data.as_chunks::<16>().0 {
        let transformed = if decrypt {
            aes_cbc_decrypt(block, key, &[0; 16])?
        } else {
            aes_cbc_encrypt(block, key, &[0; 16])?
        };
        result.extend_from_slice(&transformed);
    }
    Ok(result)
}

fn legacy_password_bytes(password: &str) -> Vec<u8> {
    // C# `ToBytesPassword` packs the UTF-16 chars into big-endian 32-bit
    // words with the full char value shifted in, so bits 8-15 of a char land
    // in the previous byte (for backwards compatibility). Keeping only the
    // low byte would differ for any character above U+00FF.
    let characters: Vec<u16> = password.encode_utf16().collect();
    let mut bytes = Vec::with_capacity(characters.len().div_ceil(4) * 4);
    for group in characters.chunks(4) {
        let word = group
            .iter()
            .enumerate()
            .fold(0_u32, |word, (index, character)| {
                word | (u32::from(*character) << (24 - index * 8))
            });
        bytes.extend_from_slice(&word.to_be_bytes());
    }
    bytes
}

/// Number of leading CRC32 bytes in a serialized MEGA fingerprint
/// (`CrcSize` in the C# `Attributes` class).
const FINGERPRINT_CRC_SIZE: usize = 16;

/// Decodes the modification time stored after the CRC32 array of a
/// fingerprint, mirroring C# `Attributes.OnDeserialized`.
fn decode_fingerprint_modification_time(fingerprint: &str) -> Result<i64> {
    let fingerprint_bytes = decode_base64_url(fingerprint)?;
    let length = fingerprint_bytes
        .len()
        .checked_sub(FINGERPRINT_CRC_SIZE)
        .filter(|length| *length > 0)
        .ok_or_else(|| MegaError::invalid_data("invalid MEGA attributes fingerprint"))?;
    deserialize_to_long(&fingerprint_bytes, FINGERPRINT_CRC_SIZE, length)
}

/// Mirrors C# `Extensions.DeserializeToLong`: the byte at `index` is the
/// number of big-endian value bytes that follow it.
fn deserialize_to_long(data: &[u8], index: usize, length: usize) -> Result<i64> {
    let mut p = *data
        .get(index)
        .ok_or_else(|| MegaError::invalid_data("invalid MEGA attributes fingerprint"))?
        as usize;
    if p > size_of::<u64>() || p >= length {
        return Err(MegaError::invalid_data(
            "invalid MEGA attributes fingerprint",
        ));
    }
    let mut result: i64 = 0;
    while p > 0 {
        let byte = *data
            .get(index + p)
            .ok_or_else(|| MegaError::invalid_data("invalid MEGA attributes fingerprint"))?
            as i64;
        // C# arithmetic here is unchecked; keep the wrapping behaviour.
        result = result.wrapping_shl(8).wrapping_add(byte);
        p -= 1;
    }
    Ok(result)
}

fn prepare_password_key(data: &[u8]) -> Result<Vec<u8>> {
    let padded_blocks: Vec<[u8; 16]> = data
        .chunks(16)
        .map(|chunk| {
            let mut block = [0_u8; 16];
            block[..chunk.len()].copy_from_slice(chunk);
            block
        })
        .collect();
    let mut key = INITIAL_PASSWORD_KEY;
    for _ in 0..65_536 {
        for block in &padded_blocks {
            let next = aes_cbc_encrypt(&key, block, &[0; 16])?;
            key.copy_from_slice(&next);
        }
    }
    Ok(key.to_vec())
}

#[cfg(test)]
mod password_tests {
    use super::legacy_password_bytes;

    #[test]
    fn password_bytes_match_the_csharp_word_packing() {
        // C# packs UTF-16 chars into big-endian 32-bit words; a char above
        // U+00FF spills into the previous byte instead of being truncated.
        assert_eq!(
            legacy_password_bytes("ab\u{100}d"),
            vec![0x61, 0x63, 0x00, 0x64]
        );
        assert_eq!(legacy_password_bytes("abc"), vec![0x61, 0x62, 0x63, 0x00]);
    }
}
