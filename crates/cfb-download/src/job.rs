use std::{path::Path, time::Duration};

use cfb_net::CloudflareSession;
use chrono::{DateTime, Utc};
use reqwest::header::HeaderMap;
use serde::{Deserialize, Serialize};

use crate::DownloadStatus;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MegaDownloadSource {
    pub url: String,
    pub file_key: Vec<u8>,
    pub iv: Vec<u8>,
    pub meta_mac: Vec<u8>,
    pub expected_cipher_size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadSource {
    Http { url: String },
    Mega(MegaDownloadSource),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OverwriteMode {
    Never,
    #[default]
    Always,
    IfRemoteNewer,
    Ask,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadJob {
    pub id: String,
    history_id: String,
    pub file_name: String,
    pub source: DownloadSource,
    pub save_path: String,
    pub expected_size: Option<u64>,
    pub remote_modified_utc: Option<DateTime<Utc>>,
    pub priority: i32,
    pub overwrite_existing: bool,
    pub overwrite_mode: OverwriteMode,
    pub cloud_service: i32,
    pub cloud_path: String,
    pub requires_link_resolver: bool,
    pub requested_route_id: String,
    pub effective_route_id: String,
    pub effective_route_name: String,
    pub expected_sha256: Option<String>,
    pub request_headers: HeaderMap,
    /// Runtime-only browser session scoped to the provider URL's origin.
    pub cloudflare_session: Option<CloudflareSession>,
}

impl DownloadJob {
    pub fn from_cloud_file(
        file: &cfb_model::CloudFile,
        save_path: impl AsRef<Path>,
    ) -> Result<Self, String> {
        let url = file
            .public_url
            .as_deref()
            .ok_or_else(|| "cloud file has no public URL".to_owned())?;
        reqwest::Url::parse(url).map_err(|_| "cloud file URL is invalid".to_owned())?;
        if file.size < 0 {
            return Err("cloud file size must not be negative".to_owned());
        }
        let file_name = if file.local_name_override.trim().is_empty() {
            file.name.clone()
        } else {
            file.local_name_override.clone()
        };
        let id = file
            .download_history_id
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let mut job = Self::http(
            id,
            file_name,
            url,
            save_path,
            if file.has_known_size {
                u64::try_from(file.size).ok()
            } else {
                None
            },
        );
        job.remote_modified_utc = Some(file.modified);
        job.cloud_path.clone_from(&file.path);
        job.requires_link_resolver = file.requires_link_resolver;
        job.priority = file.download_priority;
        Ok(job)
    }

    pub fn http(
        id: impl Into<String>,
        file_name: impl Into<String>,
        url: impl Into<String>,
        save_path: impl AsRef<Path>,
        expected_size: Option<u64>,
    ) -> Self {
        Self::new(
            id,
            file_name,
            DownloadSource::Http { url: url.into() },
            save_path,
            expected_size,
        )
    }

    pub fn mega(
        id: impl Into<String>,
        file_name: impl Into<String>,
        source: MegaDownloadSource,
        save_path: impl AsRef<Path>,
        expected_size: Option<u64>,
    ) -> Self {
        Self::new(
            id,
            file_name,
            DownloadSource::Mega(source),
            save_path,
            expected_size,
        )
    }

    fn new(
        id: impl Into<String>,
        file_name: impl Into<String>,
        source: DownloadSource,
        save_path: impl AsRef<Path>,
        expected_size: Option<u64>,
    ) -> Self {
        let id = id.into();
        let history_id = if uuid::Uuid::parse_str(&id).is_ok() {
            id.clone()
        } else {
            uuid::Uuid::new_v4().to_string()
        };
        let (cloud_service, effective_route_id, effective_route_name) =
            if matches!(&source, DownloadSource::Mega(_)) {
                (1, "mega-native".to_owned(), "MEGA native".to_owned())
            } else {
                (6, "direct".to_owned(), "Direct".to_owned())
            };
        Self {
            id,
            history_id,
            file_name: file_name.into(),
            source,
            save_path: save_path.as_ref().to_string_lossy().into_owned(),
            expected_size,
            remote_modified_utc: None,
            priority: 0,
            overwrite_existing: true,
            overwrite_mode: OverwriteMode::Always,
            cloud_service,
            cloud_path: String::new(),
            requires_link_resolver: false,
            requested_route_id: "auto".to_owned(),
            effective_route_id,
            effective_route_name,
            expected_sha256: None,
            request_headers: HeaderMap::new(),
            cloudflare_session: None,
        }
    }

    pub fn with_overwrite_mode(mut self, overwrite_mode: OverwriteMode) -> Self {
        self.overwrite_mode = overwrite_mode;
        self
    }

    pub fn with_remote_modified_utc(mut self, modified: DateTime<Utc>) -> Self {
        self.remote_modified_utc = Some(modified);
        self
    }

    pub fn with_request_headers(mut self, headers: HeaderMap) -> Self {
        self.request_headers = headers;
        self
    }

    pub fn with_cloudflare_session(mut self, session: CloudflareSession) -> Self {
        self.cloudflare_session = Some(match reqwest::Url::parse(self.source_url()) {
            Ok(url) => session.scoped_to_origin(&url),
            Err(_) => session,
        });
        self
    }

    /// Stable history identity of this job (a UUID even when `id` is not).
    pub fn history_id(&self) -> &str {
        &self.history_id
    }

    pub fn source_url(&self) -> &str {
        match &self.source {
            DownloadSource::Http { url } => url,
            DownloadSource::Mega(source) => &source.url,
        }
    }

    pub(crate) fn history_entry(&self) -> crate::DownloadHistoryEntry {
        let mut entry =
            crate::DownloadHistoryEntry::new(self.file_name.clone(), self.save_path.clone());
        entry.id.clone_from(&self.history_id);
        entry.cloud_service = self.cloud_service;
        entry.cloud_path.clone_from(&self.cloud_path);
        entry.source_url = self.source_url().to_owned();
        entry.expected_size = self
            .expected_size
            .map(|size| i64::try_from(size).unwrap_or(i64::MAX))
            .unwrap_or_default();
        entry.has_known_size = self.expected_size.is_some();
        entry.requires_link_resolver = self.requires_link_resolver;
        entry.status = DownloadStatus::Queued;
        entry
            .requested_route_id
            .clone_from(&self.requested_route_id);
        if self.requires_link_resolver
            && matches!(&self.source, DownloadSource::Http { .. })
            && self.effective_route_id == "direct"
            && self.effective_route_name == "Direct"
        {
            entry.effective_route_id.clear();
            entry.effective_route_name.clear();
        } else {
            entry
                .effective_route_id
                .clone_from(&self.effective_route_id);
            entry
                .effective_route_name
                .clone_from(&self.effective_route_name);
        }
        entry
    }
}

#[derive(Debug, Clone)]
pub struct DownloadConfig {
    pub max_concurrent: usize,
    pub max_concurrent_per_host: usize,
    pub max_retries: u32,
    pub retry_delay: Duration,
    pub bandwidth_limit_kib_per_second: u64,
    /// Minimum accepted size ratio for a finished MEGA download (the legacy
    /// `CheckFileSizeError`): `0.999` means the sizes must match within 0.1%.
    /// Clamped to `0.0..=1.0`; `0.0` disables the guard.
    pub check_file_size_error: f64,
    /// Applies the legacy minimum-size tolerance to native MEGA downloads.
    pub check_downloaded_file_size: bool,
    pub validate_remote_checksums: bool,
    pub record_sha256: bool,
    pub segmented_downloads_enabled: bool,
    pub persistent_byte_map_enabled: bool,
    pub maximum_segments_per_file: usize,
    pub archive_post_processing_enabled: bool,
    pub par2_repair_enabled: bool,
    pub archive_tool: Option<String>,
    pub archive_password: Option<String>,
    pub par2_tool: Option<String>,
}

impl Default for DownloadConfig {
    fn default() -> Self {
        Self {
            max_concurrent: 2,
            max_concurrent_per_host: 2,
            max_retries: 4,
            retry_delay: Duration::from_secs(1),
            bandwidth_limit_kib_per_second: 0,
            // The C# default: sizes must match within 0.1%.
            check_file_size_error: 0.999,
            check_downloaded_file_size: true,
            validate_remote_checksums: true,
            record_sha256: true,
            segmented_downloads_enabled: true,
            persistent_byte_map_enabled: true,
            maximum_segments_per_file: 4,
            archive_post_processing_enabled: false,
            par2_repair_enabled: false,
            archive_tool: None,
            archive_password: None,
            par2_tool: None,
        }
    }
}

impl DownloadConfig {
    /// Whether a completed MEGA transfer is at least as large as the C#
    /// `Node.Size * CheckFileSizeError` guard (a strict double comparison,
    /// not a rounded byte count).
    pub fn mega_file_size_is_acceptable(&self, expected: u64, actual: u64) -> bool {
        let tolerance = if self.check_file_size_error.is_finite() {
            self.check_file_size_error.clamp(0.0, 1.0)
        } else {
            0.999
        };
        actual as f64 >= expected as f64 * tolerance
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_entry_saturates_expected_size_outside_signed_range() {
        let job = DownloadJob::http(
            "large",
            "large.bin",
            "https://files.example/large.bin",
            std::env::temp_dir().join("large.bin"),
            Some(u64::MAX),
        );

        let entry = job.history_entry();

        assert_eq!(entry.expected_size, i64::MAX);
        assert!(entry.has_known_size);
    }

    #[test]
    fn mega_file_size_tolerance_sets_minimum_accepted_size() {
        let config = DownloadConfig {
            check_file_size_error: 0.999,
            ..DownloadConfig::default()
        };
        assert!(config.mega_file_size_is_acceptable(10_000, 9_990));
        // The C# guard is `actual < expected * tolerance` in floating point:
        // 999 < 999.999, so a file one byte below the rounded threshold fails.
        assert!(!config.mega_file_size_is_acceptable(1001, 999));
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DownloadEvent {
    Queued {
        id: String,
    },
    Started {
        id: String,
    },
    Progress {
        id: String,
        bytes_transferred: u64,
        total_bytes: Option<u64>,
        percent: Option<f64>,
        bytes_per_second: f64,
        eta: Option<Duration>,
    },
    Retry {
        id: String,
        attempt: u32,
        error: String,
    },
    StatusChanged {
        id: String,
        status: DownloadStatus,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadFailure {
    pub id: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DownloadReport {
    pub completed: usize,
    pub skipped: usize,
    pub failed: usize,
    pub paused: usize,
    pub failures: Vec<DownloadFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadProgressSnapshot {
    pub job_id: String,
    pub bytes_transferred: u64,
    pub total_bytes: Option<u64>,
    pub percent: Option<u8>,
    pub bytes_per_second: u64,
    pub eta_seconds: Option<u64>,
}
