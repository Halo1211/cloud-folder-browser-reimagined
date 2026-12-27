//! Path helpers ported from the `Utility` methods that `Folder`/`Sync`
//! depend on (`GetSafePathName`, `GetSafeDownloadPath`,
//! `ApplyFileNameOverride`, `GetHashString`). The remaining `Utility`
//! members (HTTP redirect probing, cloud-service detection, download
//! target validation) belong to the networking/download crates.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::ModelError;

const RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9", "COM¹", "COM²",
    "COM³", "LPT¹", "LPT²", "LPT³",
];

/// Replaces characters that are invalid in Windows file names with `_`,
/// trims trailing spaces/dots, maps empty results to `"_"` and prefixes
/// reserved device names (CON, COM1, ...) with `_`.
///
/// Mirrors `Utility.GetSafePathName`.
#[must_use]
pub fn get_safe_path_name(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|ch| {
            if matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                || (ch as u32) < 0x20
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let trimmed = replaced.trim_end_matches([' ', '.']);

    if trimmed.trim().is_empty() {
        return "_".to_owned();
    }

    let base_name = trimmed.split('.').next().unwrap_or_default();
    if RESERVED_NAMES
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(base_name))
    {
        format!("_{trimmed}")
    } else {
        trimmed.to_owned()
    }
}

/// Percent-decodes a string the way .NET `Uri.UnescapeDataString` does:
/// valid `%XX` sequences decode as UTF-8 and `+` stays a literal plus,
/// while escapes that do not form valid UTF-8 (e.g. `%FF`, overlong or
/// truncated sequences) stay literal, with their original case kept.
#[must_use]
pub fn percent_decode(input: &str) -> String {
    fn escape_byte(bytes: &[u8], index: usize) -> Option<u8> {
        if bytes.get(index) != Some(&b'%') {
            return None;
        }
        let high = (*bytes.get(index + 1)? as char).to_digit(16)?;
        let low = (*bytes.get(index + 2)? as char).to_digit(16)?;
        Some(((high << 4) | low) as u8)
    }

    /// Decodes one strictly valid UTF-8 scalar (RFC 3629: no overlong
    /// forms, no surrogates, nothing above U+10FFFF), returning the
    /// scalar and its byte length.
    fn decode_scalar(bytes: &[u8]) -> Option<(char, usize)> {
        let first = *bytes.first()?;
        let (length, low, high) = match first {
            0x00..=0x7F => (1, 0x00, 0x00),
            0xC2..=0xDF => (2, 0x80, 0xBF),
            0xE0 => (3, 0xA0, 0xBF),
            0xE1..=0xEC | 0xEE..=0xEF => (3, 0x80, 0xBF),
            0xED => (3, 0x80, 0x9F),
            0xF0 => (4, 0x90, 0xBF),
            0xF1..=0xF3 => (4, 0x80, 0xBF),
            0xF4 => (4, 0x80, 0x8F),
            _ => return None,
        };
        if bytes.len() < length {
            return None;
        }
        if length > 1 && !(low..=high).contains(&bytes[1]) {
            return None;
        }
        if length > 2
            && bytes[2..length]
                .iter()
                .any(|byte| !(0x80..=0xBF).contains(byte))
        {
            return None;
        }
        std::str::from_utf8(&bytes[..length])
            .ok()
            .and_then(|text| text.chars().next().map(|ch| (ch, length)))
    }

    let bytes = input.as_bytes();
    let mut decoded = String::with_capacity(input.len());
    let mut index = 0;
    while index < bytes.len() {
        if let Some(first) = escape_byte(bytes, index) {
            // Collect the maximal run of consecutive %XX escapes. Each
            // escape keeps its original text so undecodable bytes can
            // be re-emitted literally, exactly as .NET leaves them.
            let mut run: Vec<u8> = vec![first];
            let mut escapes: Vec<&str> = vec![&input[index..index + 3]];
            let mut next = index + 3;
            while let Some(byte) = escape_byte(bytes, next) {
                run.push(byte);
                escapes.push(&input[next..next + 3]);
                next += 3;
            }
            let mut offset = 0;
            while offset < run.len() {
                match decode_scalar(&run[offset..]) {
                    Some((ch, length)) => {
                        decoded.push(ch);
                        offset += length;
                    }
                    None => {
                        decoded.push_str(escapes[offset]);
                        offset += 1;
                    }
                }
            }
            index = next;
            continue;
        }
        // Literal character (the input is valid UTF-8).
        let ch = input[index..].chars().next().unwrap_or('\u{FFFD}');
        decoded.push(ch);
        index += ch.len_utf8();
    }
    decoded
}

/// Normalizes a cloud path's separators to `/` (remote identity only;
/// no decoding or trimming, matching `MainFormModel.NormalizeCloudPath`).
#[must_use]
pub fn normalize_cloud_path(path: &str) -> String {
    path.replace('\\', "/")
}

/// Compares local download destinations using the platform's path spelling.
pub fn destination_key(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(path.to_string_lossy().replace('/', "\\").to_lowercase())
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

/// Joins a cloud file path onto a local download root, sanitizing every
/// segment and guaranteeing the result stays under the root.
///
/// Mirrors `Utility.GetSafeDownloadPath`.
pub fn get_safe_download_path(root_path: &Path, cloud_path: &str) -> Result<PathBuf, ModelError> {
    if root_path.to_string_lossy().trim().is_empty() {
        return Err(ModelError::InvalidInput(
            "A download root folder is required.".to_owned(),
        ));
    }
    if cloud_path.trim().is_empty() {
        return Err(ModelError::InvalidInput(
            "A cloud file path is required.".to_owned(),
        ));
    }

    let normalized = cloud_path.replace('\\', "/");
    let segments: Vec<&str> = normalized
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    if segments.is_empty()
        || segments
            .iter()
            .any(|segment| *segment == "." || *segment == "..")
    {
        return Err(ModelError::UnsafeCloudPath(format!(
            "Unsafe cloud file path: {cloud_path}"
        )));
    }

    let mut relative = PathBuf::new();
    for segment in &segments {
        relative.push(get_safe_path_name(&percent_decode(segment)));
    }

    let root_full_path = std::path::absolute(root_path)?;
    let destination = std::path::absolute(root_full_path.join(&relative))?;

    if !destination.starts_with(&root_full_path) {
        return Err(ModelError::UnsafeCloudPath(format!(
            "Cloud file path escapes the download folder: {cloud_path}"
        )));
    }

    Ok(destination)
}

/// Replaces the file-name part of a cloud path, preserving its
/// directory. Returns the path unchanged for an empty override.
///
/// Mirrors `Utility.ApplyFileNameOverride`.
#[must_use]
pub fn apply_file_name_override(cloud_path: &str, file_name_override: &str) -> String {
    if file_name_override.trim().is_empty() {
        return cloud_path.to_owned();
    }
    let normalized = cloud_path.replace('\\', "/");
    match normalized.rfind('/') {
        Some(separator) => format!(
            "{}{}",
            &normalized[..=separator],
            get_safe_path_name(file_name_override)
        ),
        None => get_safe_path_name(file_name_override),
    }
}

/// Upper-case hex SHA-256 of the UTF-8 bytes of `input`.
///
/// Mirrors `Utility.GetHashString` (used for saved-folder cache names).
#[must_use]
pub fn get_hash_string(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    let mut text = String::with_capacity(digest.len() * 2);
    for byte in digest {
        text.push_str(&format!("{byte:02X}"));
    }
    text
}
