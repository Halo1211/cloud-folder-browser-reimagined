use std::{path::Path, pin::Pin};

use md5::{Digest, Md5};
use reqwest::header::HeaderMap;
use sha2::Sha256;
use thiserror::Error;
use tokio::{
    fs::File,
    io::{AsyncRead, AsyncReadExt},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChecksumAlgorithm {
    Sha256,
    Md5,
}

impl ChecksumAlgorithm {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sha256 => "SHA256",
            Self::Md5 => "MD5",
        }
    }

    fn expected_len(self) -> usize {
        match self {
            Self::Sha256 => 32,
            Self::Md5 => 16,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteChecksum {
    pub algorithm: ChecksumAlgorithm,
    pub expected: Vec<u8>,
}

#[derive(Debug, Error)]
pub enum RemoteChecksumMismatch {
    #[error("remote {} checksum mismatch", .algorithm.as_str())]
    Mismatch { algorithm: ChecksumAlgorithm },
    #[error("checksum file operation failed: {0}")]
    Io(#[from] std::io::Error),
}

pub struct RemoteChecksumValidator;

enum Hasher {
    Sha256(Sha256),
    Md5(Md5),
}

impl Hasher {
    fn new(algorithm: ChecksumAlgorithm) -> Self {
        match algorithm {
            ChecksumAlgorithm::Sha256 => Self::Sha256(Sha256::new()),
            ChecksumAlgorithm::Md5 => Self::Md5(Md5::new()),
        }
    }

    fn update(&mut self, data: &[u8]) {
        match self {
            Self::Sha256(hasher) => hasher.update(data),
            Self::Md5(hasher) => hasher.update(data),
        }
    }

    fn finalize(self) -> Vec<u8> {
        match self {
            Self::Sha256(hasher) => hasher.finalize().to_vec(),
            Self::Md5(hasher) => hasher.finalize().to_vec(),
        }
    }
}

impl RemoteChecksumValidator {
    /// Reads a remote checksum from response headers (C#
    /// `RemoteChecksumValidator.Read`). reqwest merges response and content
    /// headers into one map, so both C# header sets are scanned here.
    /// Precedence: a valid `Digest` SHA-256 anywhere wins, then any valid
    /// `Digest` MD5, then `x-goog-hash` MD5, then `Content-MD5`.
    pub fn read(headers: &HeaderMap) -> Option<RemoteChecksum> {
        Self::read_with_content_md5(headers, true)
    }

    /// Reads checksums that describe an entire representation. A `Content-MD5`
    /// on a 206 response may describe only the selected range and is excluded.
    pub fn read_for_partial_response(headers: &HeaderMap) -> Option<RemoteChecksum> {
        Self::read_with_content_md5(headers, false)
    }

    fn read_with_content_md5(
        headers: &HeaderMap,
        include_content_md5: bool,
    ) -> Option<RemoteChecksum> {
        let digest = read_digest_header(headers);
        if digest
            .as_ref()
            .is_some_and(|checksum| checksum.algorithm == ChecksumAlgorithm::Sha256)
        {
            return digest;
        }
        if let Some(google) = read_google_hash(headers) {
            // C# returns the google hash before falling back to a non-SHA256
            // Digest entry only when no Digest entry exists at all; with a
            // Digest MD5 present it returns the digest. Mirror that order:
            // digest (any) was already taken above, so google wins here when
            // a digest existed without SHA-256 would have returned it.
            if digest.is_none() {
                return Some(google);
            }
        }
        if digest.is_some() {
            return digest;
        }
        include_content_md5
            .then(|| read_header_digest(headers, "content-md5", ChecksumAlgorithm::Md5))
            .flatten()
    }

    pub async fn validate_file(
        path: impl AsRef<Path>,
        checksum: &RemoteChecksum,
    ) -> Result<(), RemoteChecksumMismatch> {
        let file = File::open(path).await?;
        Self::validate_stream(Box::pin(file), checksum).await
    }

    pub async fn calculate_sha256(path: impl AsRef<Path>) -> Result<String, std::io::Error> {
        let mut file = File::open(path).await?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0_u8; 128 * 1024];
        loop {
            let count = file.read(&mut buffer).await?;
            if count == 0 {
                break;
            }
            hasher.update(&buffer[..count]);
        }
        Ok(to_hex(&hasher.finalize()))
    }

    pub async fn validate_stream(
        mut reader: Pin<Box<dyn AsyncRead + Send>>,
        checksum: &RemoteChecksum,
    ) -> Result<(), RemoteChecksumMismatch> {
        let mut hasher = Hasher::new(checksum.algorithm);
        let mut buffer = vec![0_u8; 256 * 1024];
        loop {
            let count = reader.read(&mut buffer).await?;
            if count == 0 {
                break;
            }
            hasher.update(&buffer[..count]);
        }
        let actual = hasher.finalize();
        let matched = actual.len() == checksum.expected.len()
            && actual
                .iter()
                .zip(&checksum.expected)
                .fold(0_u8, |acc, (left, right)| acc | (left ^ right))
                == 0;
        if matched {
            Ok(())
        } else {
            Err(RemoteChecksumMismatch::Mismatch {
                algorithm: checksum.algorithm,
            })
        }
    }
}

fn read_digest_header(headers: &HeaderMap) -> Option<RemoteChecksum> {
    let mut md5_candidate: Option<RemoteChecksum> = None;
    for value in headers.get_all("digest").iter() {
        let Ok(text) = value.to_str() else {
            continue;
        };
        for entry in text.split(',') {
            let Some((algorithm, encoded)) = entry.trim().split_once('=') else {
                continue;
            };
            let algorithm = algorithm.trim().to_ascii_lowercase();
            let kind = if matches!(algorithm.as_str(), "sha-256" | "sha256") {
                ChecksumAlgorithm::Sha256
            } else if algorithm == "md5" {
                ChecksumAlgorithm::Md5
            } else {
                continue;
            };
            let Ok(expected) = decode_digest(encoded) else {
                continue;
            };
            if expected.len() != kind.expected_len() {
                continue;
            }
            let checksum = RemoteChecksum {
                algorithm: kind,
                expected,
            };
            if kind == ChecksumAlgorithm::Sha256 {
                return Some(checksum);
            }
            md5_candidate.get_or_insert(checksum);
        }
    }
    md5_candidate
}

fn read_google_hash(headers: &HeaderMap) -> Option<RemoteChecksum> {
    for value in headers.get_all("x-goog-hash").iter() {
        let Ok(text) = value.to_str() else {
            continue;
        };
        for entry in text.split(',') {
            let Some((algorithm, encoded)) = entry.trim().split_once('=') else {
                continue;
            };
            if !algorithm.trim().eq_ignore_ascii_case("md5") {
                continue;
            }
            if let Ok(expected) = decode_digest(encoded)
                && expected.len() == ChecksumAlgorithm::Md5.expected_len()
            {
                return Some(RemoteChecksum {
                    algorithm: ChecksumAlgorithm::Md5,
                    expected,
                });
            }
        }
    }
    None
}

fn read_header_digest(
    headers: &HeaderMap,
    name: &str,
    algorithm: ChecksumAlgorithm,
) -> Option<RemoteChecksum> {
    let value = headers.get(name)?.to_str().ok()?;
    let expected = decode_digest(value).ok()?;
    if expected.len() == algorithm.expected_len() {
        Some(RemoteChecksum {
            algorithm,
            expected,
        })
    } else {
        None
    }
}

fn decode_digest(value: &str) -> Result<Vec<u8>, base64::DecodeError> {
    let value = value.trim().trim_matches('"');
    let value = value.strip_prefix(':').unwrap_or(value);
    let value = value.strip_suffix(':').unwrap_or(value);
    base64::Engine::decode(&base64::engine::general_purpose::STANDARD, value)
}

fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(DIGITS[(byte >> 4) as usize] as char);
        output.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    output
}

#[cfg(test)]
mod tests {
    use reqwest::header::{HeaderMap, HeaderValue};

    use super::*;

    fn headers(pairs: &[(&'static str, String)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            if let Ok(parsed) = HeaderValue::from_str(value) {
                map.insert(*name, parsed);
            }
        }
        map
    }

    fn b64(bytes: &[u8]) -> String {
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes)
    }

    #[test]
    fn remote_checksum_recognizes_content_md5() {
        let map = headers(&[("content-md5", b64(&[7_u8; 16]))]);
        let checksum = RemoteChecksumValidator::read(&map);
        assert_eq!(
            checksum,
            Some(RemoteChecksum {
                algorithm: ChecksumAlgorithm::Md5,
                expected: vec![7_u8; 16],
            })
        );
    }

    #[test]
    fn remote_checksum_can_exclude_content_md5_for_partial_ranges() {
        let map = headers(&[("content-md5", b64(&[7_u8; 16]))]);
        assert_eq!(
            RemoteChecksumValidator::read(&map).map(|c| c.algorithm),
            Some(ChecksumAlgorithm::Md5)
        );
        assert_eq!(
            RemoteChecksumValidator::read_for_partial_response(&map),
            None
        );
    }

    #[tokio::test]
    async fn whole_representation_digest_is_still_validated_after_range_download() {
        let payload = vec![7_u8; 64];
        let digest = Md5::digest(&payload);
        let map = headers(&[("digest", format!("md5={}", b64(&digest)))]);
        let checksum = RemoteChecksumValidator::read_for_partial_response(&map);
        assert!(checksum.is_some());
        let temp = std::env::temp_dir().join(format!(
            "cfb-net-whole-digest-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        assert!(tokio::fs::write(&temp, &payload).await.is_ok());
        if let Some(checksum) = checksum {
            assert!(
                RemoteChecksumValidator::validate_file(&temp, &checksum)
                    .await
                    .is_ok()
            );
        }
        assert!(tokio::fs::remove_file(temp).await.is_ok());
    }

    #[test]
    fn remote_checksum_ignores_hashes_with_invalid_byte_length() {
        let invalid = b64(&[1_u8]);
        assert_eq!(
            RemoteChecksumValidator::read(&headers(&[("digest", format!("md5={invalid}"))])),
            None
        );
        assert_eq!(
            RemoteChecksumValidator::read(&headers(&[("x-goog-hash", format!("md5={invalid}"))])),
            None
        );
        assert_eq!(
            RemoteChecksumValidator::read(&headers(&[("content-md5", invalid)])),
            None
        );
    }

    #[test]
    fn remote_checksum_prefers_valid_sha256_regardless_of_header_order() {
        let md5 = format!("md5={}", b64(&[0_u8; 16]));
        let sha = format!("sha-256={}", b64(&[0_u8; 32]));
        for digest_value in [format!("{md5}, {sha}"), format!("{sha}, {md5}")] {
            let checksum = RemoteChecksumValidator::read(&headers(&[("digest", digest_value)]));
            assert_eq!(
                checksum.map(|value| value.algorithm),
                Some(ChecksumAlgorithm::Sha256)
            );
        }
    }

    #[tokio::test]
    async fn remote_checksum_rejects_mismatched_file() {
        let temp = std::env::temp_dir().join(format!(
            "cfb-net-md5-mismatch-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        assert!(tokio::fs::write(&temp, [1_u8, 2, 3, 4]).await.is_ok());
        let checksum = RemoteChecksum {
            algorithm: ChecksumAlgorithm::Md5,
            expected: vec![0_u8; 16],
        };
        let result = RemoteChecksumValidator::validate_file(&temp, &checksum).await;
        assert!(matches!(
            result,
            Err(RemoteChecksumMismatch::Mismatch {
                algorithm: ChecksumAlgorithm::Md5
            })
        ));
        assert!(tokio::fs::remove_file(temp).await.is_ok());
    }

    #[tokio::test]
    async fn remote_checksum_reads_x_goog_hash_and_rejects_mismatched_file() {
        // CompletePartialFile_IsStillCheckedAgainstRemoteChecksum (net core):
        // a 1024-byte zero file does not match the all-zero MD5 provider hash.
        let map = headers(&[("x-goog-hash", format!("md5={}", b64(&[0_u8; 16])))]);
        let checksum = RemoteChecksumValidator::read(&map);
        assert_eq!(
            checksum.as_ref().map(|value| value.algorithm),
            Some(ChecksumAlgorithm::Md5)
        );
        let temp = std::env::temp_dir().join(format!(
            "cfb-net-goog-md5-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        assert!(tokio::fs::write(&temp, vec![0_u8; 1024]).await.is_ok());
        let result = match checksum.as_ref() {
            Some(value) => RemoteChecksumValidator::validate_file(&temp, value).await,
            None => Ok(()),
        };
        assert!(result.is_err());
        assert!(tokio::fs::remove_file(temp).await.is_ok());
    }
}
