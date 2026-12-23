use std::{
    collections::HashMap,
    fs as std_fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use reqwest::{
    StatusCode,
    header::{
        ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_RANGE, CONTENT_TYPE, ETAG, HeaderMap, IF_RANGE,
        LAST_MODIFIED, RANGE,
    },
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::{
    fs::{self, File, OpenOptions},
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt, SeekFrom},
    sync::Semaphore,
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::{
    BandwidthLimiter, ChecksumAlgorithm, RemoteChecksum, RemoteChecksumMismatch,
    RemoteChecksumValidator,
};

const MINIMUM_FILE_SIZE: u64 = 16 * 1024 * 1024;
const MINIMUM_SEGMENT_SIZE: u64 = 8 * 1024 * 1024;
const MAX_HOST_PROFILES: usize = 1024;
const MAX_RANGE_DISABLED_HOSTS: usize = 1024;
static HOST_PROFILES: OnceLock<Mutex<HashMap<String, HostProfile>>> = OnceLock::new();
static RANGE_DISABLED_UNTIL: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentedDownloadResult {
    pub completed: bool,
    pub segment_count: usize,
}

impl SegmentedDownloadResult {
    pub const NOT_ATTEMPTED: Self = Self {
        completed: false,
        segment_count: 1,
    };
}

#[derive(Debug, Error)]
pub enum SegmentedDownloadError {
    #[error("request failed: {0}")]
    Request(String),
    #[error("range downloads are not supported: {0}")]
    RangeUnsupported(String),
    #[error("response range or body was invalid: {0}")]
    InvalidResponse(String),
    #[error("download was cancelled")]
    Cancelled,
    #[error("file operation failed: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Checksum(#[from] RemoteChecksumMismatch),
    #[error("download worker failed")]
    Worker,
}

/// Everything one segmented download needs besides cancellation and progress
/// reporting (previously nine positional arguments).
#[derive(Debug, Clone)]
pub struct SegmentedDownloadRequest {
    pub download_url: Url,
    pub stable_identity: String,
    pub output_file: PathBuf,
    pub expected_length: u64,
    pub maximum_segments: usize,
    pub validate_remote_checksum: bool,
    pub persistent_byte_map: bool,
    pub adaptive_workers: bool,
    /// Provider authorization, cookies, and user-agent headers applied to
    /// both the range probe and every range request.
    pub request_headers: HeaderMap,
}

#[derive(Clone)]
pub struct AdaptiveSegmentedDownloader {
    client: reqwest::Client,
    bandwidth: BandwidthLimiter,
    header_timeout: std::time::Duration,
    read_stall_timeout: std::time::Duration,
    buffer_size: usize,
}

impl AdaptiveSegmentedDownloader {
    pub fn new(
        client: reqwest::Client,
        bandwidth: BandwidthLimiter,
        header_timeout: std::time::Duration,
        read_stall_timeout: std::time::Duration,
        buffer_size: usize,
    ) -> Self {
        Self {
            client,
            bandwidth,
            header_timeout,
            read_stall_timeout,
            buffer_size: buffer_size.max(16 * 1024),
        }
    }

    pub fn calculate_segment_count(file_length: u64, maximum_segments: usize) -> usize {
        if file_length < MINIMUM_FILE_SIZE || maximum_segments < 2 {
            return 1;
        }
        let by_size = (file_length / MINIMUM_SEGMENT_SIZE).max(1) as usize;
        by_size.min(maximum_segments.clamp(1, 8))
    }

    pub async fn try_download<F>(
        &self,
        request: &SegmentedDownloadRequest,
        cancellation: &CancellationToken,
        progress: F,
    ) -> Result<SegmentedDownloadResult, SegmentedDownloadError>
    where
        F: Fn(u64, u64) + Send + Sync + 'static,
    {
        let download_url = &request.download_url;
        let stable_identity = request.stable_identity.as_str();
        let expected_length = request.expected_length;
        let maximum_segments = request.maximum_segments;
        let validate_remote_checksum = request.validate_remote_checksum;
        if cancellation.is_cancelled() {
            return Err(SegmentedDownloadError::Cancelled);
        }
        if !matches!(download_url.scheme(), "http" | "https") || stable_identity.trim().is_empty() {
            return Err(SegmentedDownloadError::InvalidResponse(
                "invalid URL, identity, or expected size".into(),
            ));
        }
        let output = request.output_file.clone();
        if expected_length == 0 {
            return Ok(SegmentedDownloadResult::NOT_ATTEMPTED);
        }
        if has_nonempty_output(&output).await? {
            return Ok(SegmentedDownloadResult::NOT_ATTEMPTED);
        }
        let authority = format!(
            "{}://{}:{}",
            download_url.scheme(),
            download_url.host_str().unwrap_or_default(),
            download_url.port_or_known_default().unwrap_or_default()
        );
        if range_disabled(&authority) {
            return Ok(SegmentedDownloadResult::NOT_ATTEMPTED);
        }
        let segment_count = if request.persistent_byte_map {
            expected_length.div_ceil(MINIMUM_SEGMENT_SIZE) as usize
        } else {
            Self::calculate_segment_count(expected_length, maximum_segments)
        };
        if segment_count < 2 {
            return Ok(SegmentedDownloadResult::NOT_ATTEMPTED);
        }
        let worker_count = select_worker_count(
            &authority,
            maximum_segments.min(segment_count),
            request.adaptive_workers,
        );
        let probe = match self
            .probe(
                download_url,
                expected_length,
                validate_remote_checksum,
                &request.request_headers,
                cancellation,
            )
            .await
        {
            Ok(probe) => probe,
            Err(SegmentedDownloadError::RangeUnsupported(_)) => {
                disable_range(&authority);
                remove_segment_artifacts(&output).await?;
                return Ok(SegmentedDownloadResult::NOT_ATTEMPTED);
            }
            Err(error) => return Err(error),
        };
        let validator =
            representation_validator(probe.etag.as_deref(), probe.last_modified.as_deref());
        let representation_identity =
            representation_identity(stable_identity, expected_length, validator.as_deref());
        let identity = stable_hash(&representation_identity);
        let segments = make_segments(&output, expected_length, segment_count, &identity);
        let manifest_path = append_path(&output, ".segments.json");
        let expected_layout =
            SegmentLayout::for_segments(&representation_identity, expected_length, &segments);
        let mut layout = prepare_layout(&output, &manifest_path, expected_layout).await?;
        discard_unvalidated_segments(&output, validator.as_deref(), &mut layout).await?;
        remove_unexpected_segment_artifacts(&output, &segments).await?;
        if request.persistent_byte_map {
            for (index, segment) in segments.iter().enumerate() {
                // Hashing a large resumed file must stop when cancelled.
                if cancellation.is_cancelled() {
                    return Err(SegmentedDownloadError::Cancelled);
                }
                let verified = match layout.sha256.get(index).and_then(Option::as_ref) {
                    Some(expected_hash) => segment_matches_checksum(segment, expected_hash).await?,
                    // No persisted digest: a same-length file cannot be
                    // distinguished from a corrupted one, so redownload it.
                    None => false,
                };
                if verified {
                    continue;
                }
                if fs::metadata(&segment.path).await.is_ok() {
                    remove_if_present(&segment.path).await?;
                }
                if let Some(hash) = layout.sha256.get_mut(index) {
                    *hash = None;
                }
            }
        } else {
            // Without a persisted digest there is no way to distinguish a
            // same-length corrupt segment from a completed one. Redownload
            // those segments instead of trusting their length.
            discard_unverified_segments(&segments).await?;
        }
        write_layout(&manifest_path, &layout).await?;
        let mut existing_bytes = 0_u64;
        for segment in &segments {
            if let Ok(metadata) = fs::metadata(&segment.path).await {
                if metadata.len() > segment.length {
                    remove_if_present(&segment.path).await?;
                } else {
                    existing_bytes = existing_bytes.saturating_add(metadata.len());
                }
            }
        }
        let completed = Arc::new(AtomicU64::new(existing_bytes));
        let transfer_started = Instant::now();
        let progress = Arc::new(progress);
        progress(existing_bytes, expected_length);
        let sibling_cancellation = cancellation.child_token();
        let mut tasks = JoinSet::new();
        let semaphore = Arc::new(Semaphore::new(worker_count));
        let shared_layout = Arc::new(tokio::sync::Mutex::new(layout));
        for segment in segments.iter().cloned() {
            let downloader = self.clone();
            let url = download_url.clone();
            let probe = probe.clone();
            let completed = Arc::clone(&completed);
            let progress = Arc::clone(&progress);
            let cancellation = sibling_cancellation.clone();
            let validator = validator.clone();
            let request_headers = request.request_headers.clone();
            let semaphore = Arc::clone(&semaphore);
            tasks.spawn(async move {
                let _permit = semaphore
                    .acquire_owned()
                    .await
                    .map_err(|_| SegmentedDownloadError::Worker)?;
                let task = SegmentTask {
                    url: &url,
                    segment: segment.clone(),
                    probe: &probe,
                    validator: validator.as_deref(),
                    request_headers,
                    completed,
                    progress,
                };
                downloader.download_segment(task, &cancellation).await?;
                Ok::<_, SegmentedDownloadError>(segment)
            });
        }
        while let Some(joined) = tasks.join_next().await {
            match joined {
                Ok(Ok(segment)) => {
                    if request.persistent_byte_map {
                        let hash = tokio::select! {
                            _ = cancellation.cancelled() => {
                                sibling_cancellation.cancel();
                                tasks.abort_all();
                                return Err(SegmentedDownloadError::Cancelled);
                            }
                            hash = hash_file(&segment.path) => hash?,
                        };
                        let mut layout = shared_layout.lock().await;
                        if let Some(index) = segments
                            .iter()
                            .position(|item| item.from == segment.from && item.to == segment.to)
                            && let Some(hash_slot) = layout.sha256.get_mut(index)
                        {
                            *hash_slot = Some(hash);
                        }
                        write_layout(&manifest_path, &layout).await?;
                    }
                }
                Ok(Err(error)) => {
                    sibling_cancellation.cancel();
                    tasks.abort_all();
                    // Aborted workers may still hold segment files open on
                    // Windows; drain them before touching the artifacts, as the
                    // C# implementation does with its second Task.WhenAll.
                    while tasks.join_next().await.is_some() {}
                    if matches!(error, SegmentedDownloadError::RangeUnsupported(_)) {
                        disable_range(&authority);
                        remove_segment_artifacts(&output).await?;
                        return Ok(SegmentedDownloadResult::NOT_ATTEMPTED);
                    }
                    // A user cancellation says nothing about the host's health.
                    if !matches!(error, SegmentedDownloadError::Cancelled) {
                        record_host_failure(&authority);
                    }
                    return Err(error);
                }
                Err(_) => {
                    sibling_cancellation.cancel();
                    tasks.abort_all();
                    // Aborted workers may still hold segment files open on
                    // Windows; drain them like the sibling arm does.
                    while tasks.join_next().await.is_some() {}
                    return Err(SegmentedDownloadError::Worker);
                }
            }
        }

        if cancellation.is_cancelled() {
            return Err(SegmentedDownloadError::Cancelled);
        }
        let assembly = append_path(&output, ".assembling");
        remove_if_present(&assembly).await?;
        let _assembly_cleanup = AssemblyCleanup(assembly.clone());
        let mut destination = File::create(&assembly).await?;
        for segment in &segments {
            if cancellation.is_cancelled() {
                return Err(SegmentedDownloadError::Cancelled);
            }
            let mut source = File::open(&segment.path).await?;
            tokio::select! {
                _ = cancellation.cancelled() => return Err(SegmentedDownloadError::Cancelled),
                result = tokio::io::copy(&mut source, &mut destination) => {
                    result?;
                }
            }
        }
        tokio::select! {
            _ = cancellation.cancelled() => return Err(SegmentedDownloadError::Cancelled),
            result = destination.flush() => result?,
        }
        drop(destination);
        if cancellation.is_cancelled() {
            return Err(SegmentedDownloadError::Cancelled);
        }
        if fs::metadata(&assembly).await?.len() != expected_length {
            remove_if_present(&assembly).await?;
            return Err(SegmentedDownloadError::InvalidResponse(
                "assembled file length did not match".into(),
            ));
        }
        if validate_remote_checksum && let Some(checksum) = probe.checksum.as_ref() {
            tokio::select! {
                _ = cancellation.cancelled() => return Err(SegmentedDownloadError::Cancelled),
                result = RemoteChecksumValidator::validate_file(&assembly, checksum) => result?,
            }
        }
        tokio::select! {
            _ = cancellation.cancelled() => return Err(SegmentedDownloadError::Cancelled),
            result = fs::rename(&assembly, &output) => result?,
        }
        // The output is complete: a locked sidecar (antivirus, indexer) must
        // not turn a finished download into an error.
        let _ = remove_if_present(&manifest_path).await;
        for segment in &segments {
            let _ = remove_if_present(&segment.path).await;
        }
        progress(expected_length, expected_length);
        record_host_success(&authority, expected_length, transfer_started.elapsed());
        Ok(SegmentedDownloadResult {
            completed: true,
            segment_count: worker_count,
        })
    }

    async fn probe(
        &self,
        url: &Url,
        expected_length: u64,
        validate_remote_checksum: bool,
        request_headers: &HeaderMap,
        cancellation: &CancellationToken,
    ) -> Result<RangeProbe, SegmentedDownloadError> {
        let response = self
            .send_range(url, 0, 0, None, request_headers, cancellation)
            .await?;
        if response.status() != StatusCode::PARTIAL_CONTENT {
            return Err(SegmentedDownloadError::RangeUnsupported(format!(
                "range probe returned HTTP {}",
                response.status()
            )));
        }
        reject_html(response.headers())?;
        if response
            .headers()
            .get(CONTENT_ENCODING)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| !value.eq_ignore_ascii_case("identity"))
        {
            return Err(SegmentedDownloadError::RangeUnsupported(
                "encoded representation".into(),
            ));
        }
        let (from, to, total) = parse_content_range(
            response
                .headers()
                .get(CONTENT_RANGE)
                .and_then(|header| header.to_str().ok())
                .unwrap_or_default(),
        )?;
        if from != 0 || to != 0 {
            // The C# probe throws RangeDownloadNotSupportedException here so
            // the caller falls back to a single stream.
            return Err(SegmentedDownloadError::RangeUnsupported(
                "probe returned an unexpected content range".into(),
            ));
        }
        if total != expected_length {
            return Err(SegmentedDownloadError::InvalidResponse(
                "probe returned a different total length".into(),
            ));
        }
        if response.content_length().is_some_and(|length| length != 1) {
            return Err(SegmentedDownloadError::RangeUnsupported(
                "range probe Content-Length was not one byte".into(),
            ));
        }
        let checksum = if validate_remote_checksum {
            RemoteChecksumValidator::read_for_partial_response(response.headers())
        } else {
            None
        };
        Ok(RangeProbe {
            total_length: total,
            etag: response
                .headers()
                .get(ETAG)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
            last_modified: response
                .headers()
                .get(LAST_MODIFIED)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
            checksum,
        })
    }

    async fn send_range(
        &self,
        url: &Url,
        from: u64,
        to: u64,
        validator: Option<&str>,
        request_headers: &HeaderMap,
        cancellation: &CancellationToken,
    ) -> Result<reqwest::Response, SegmentedDownloadError> {
        let request = self
            .client
            .get(url.clone())
            .headers(request_headers.clone())
            .header(RANGE, format!("bytes={from}-{to}"))
            .header(ACCEPT_ENCODING, "identity");
        let request = if let Some(validator) = validator {
            request.header(IF_RANGE, validator)
        } else {
            request
        };
        tokio::select! {
            _ = cancellation.cancelled() => Err(SegmentedDownloadError::Cancelled),
            response = tokio::time::timeout(self.header_timeout, request.send()) => {
                match response {
                    Err(_) => Err(SegmentedDownloadError::Request("response header timeout".into())),
                    Ok(Err(error)) => Err(SegmentedDownloadError::Request(error.to_string())),
                    Ok(Ok(response)) => Ok(response),
                }
            }
        }
    }

    async fn download_segment<F>(
        &self,
        task: SegmentTask<'_, F>,
        cancellation: &CancellationToken,
    ) -> Result<(), SegmentedDownloadError>
    where
        F: Fn(u64, u64) + Send + Sync + 'static,
    {
        let SegmentTask {
            url,
            segment,
            probe,
            validator,
            request_headers,
            completed,
            progress,
        } = task;
        let existing = fs::metadata(&segment.path)
            .await
            .map(|metadata| metadata.len())
            .unwrap_or_default();
        if existing == segment.length {
            return Ok(());
        }
        let mut existing = existing;
        if existing > segment.length {
            remove_if_present(&segment.path).await?;
            existing = 0;
        }
        let offset = existing;
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&segment.path)
            .await?;
        file.seek(SeekFrom::Start(offset)).await?;
        let mut received = offset;
        while received < segment.length {
            let from = segment.from + received;
            let response = self
                .send_range(
                    url,
                    from,
                    segment.to,
                    validator,
                    &request_headers,
                    cancellation,
                )
                .await?;
            if response.status() != StatusCode::PARTIAL_CONTENT {
                return Err(SegmentedDownloadError::RangeUnsupported(format!(
                    "segment returned HTTP {}",
                    response.status()
                )));
            }
            reject_html(response.headers())?;
            let (response_from, response_to, total) = parse_content_range(
                response
                    .headers()
                    .get(CONTENT_RANGE)
                    .and_then(|header| header.to_str().ok())
                    .unwrap_or_default(),
            )?;
            if response_from != from || response_to > segment.to || total != probe.total_length {
                return Err(SegmentedDownloadError::RangeUnsupported(
                    "server returned inconsistent Content-Range".into(),
                ));
            }
            if response
                .headers()
                .get(CONTENT_ENCODING)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| !value.eq_ignore_ascii_case("identity"))
            {
                return Err(SegmentedDownloadError::RangeUnsupported(
                    "encoded segment response".into(),
                ));
            }
            if let (Some(expected), Some(actual)) = (validator, response.headers().get(ETAG)) {
                let actual = actual.to_str().unwrap_or_default();
                if expected.starts_with('"') && actual != expected {
                    return Err(SegmentedDownloadError::InvalidResponse(
                        "remote representation changed during transfer".into(),
                    ));
                }
            }
            if let (Some(expected), Some(actual)) =
                (validator, response.headers().get(LAST_MODIFIED))
            {
                let actual = actual.to_str().unwrap_or_default();
                if !expected.starts_with('"') && expected != actual {
                    return Err(SegmentedDownloadError::InvalidResponse(
                        "remote modification date changed during transfer".into(),
                    ));
                }
            }
            let expected_chunk_length = response_to - from + 1;
            let mut response = response;
            let mut received_this_response = 0_u64;
            while received_this_response < expected_chunk_length {
                let chunk = tokio::select! {
                    _ = cancellation.cancelled() => return Err(SegmentedDownloadError::Cancelled),
                    result = tokio::time::timeout(self.read_stall_timeout, response.chunk()) => {
                        match result {
                            Err(_) => return Err(SegmentedDownloadError::Request("response body stalled".into())),
                            Ok(Err(error)) => return Err(SegmentedDownloadError::Request(error.to_string())),
                            Ok(Ok(Some(chunk))) => chunk,
                            Ok(Ok(None)) => return Err(SegmentedDownloadError::InvalidResponse("segment body ended before Content-Range".into())),
                        }
                    }
                };
                let remaining = (expected_chunk_length - received_this_response) as usize;
                if chunk.len() > remaining {
                    return Err(SegmentedDownloadError::InvalidResponse(
                        "segment body exceeded Content-Range".into(),
                    ));
                }
                for piece in chunk[..chunk.len().min(remaining)].chunks(self.buffer_size) {
                    self.bandwidth
                        .throttle(piece.len(), Some(cancellation))
                        .await
                        .map_err(|_| SegmentedDownloadError::Cancelled)?;
                    file.write_all(piece).await?;
                    received_this_response += piece.len() as u64;
                    received += piece.len() as u64;
                    let overall = completed.fetch_add(piece.len() as u64, Ordering::SeqCst)
                        + piece.len() as u64;
                    progress(overall, probe.total_length);
                }
            }
        }
        file.flush().await?;
        Ok(())
    }
}

#[derive(Clone)]
struct RangeProbe {
    total_length: u64,
    etag: Option<String>,
    last_modified: Option<String>,
    checksum: Option<RemoteChecksum>,
}

struct SegmentTask<'a, F> {
    url: &'a Url,
    segment: Segment,
    probe: &'a RangeProbe,
    validator: Option<&'a str>,
    request_headers: HeaderMap,
    completed: Arc<AtomicU64>,
    progress: Arc<F>,
}

#[derive(Clone)]
struct Segment {
    from: u64,
    to: u64,
    length: u64,
    path: PathBuf,
}

fn make_segments(output: &Path, length: u64, count: usize, identity: &str) -> Vec<Segment> {
    let base = length / count as u64;
    let remainder = length % count as u64;
    let mut from = 0;
    (0..count)
        .map(|index| {
            let segment_length = base + u64::from((index as u64) < remainder);
            let to = from + segment_length - 1;
            let path = PathBuf::from(format!(
                "{}.segment.{}.{}.{}-{}",
                output.to_string_lossy(),
                identity,
                index,
                from,
                to,
            ));
            let segment = Segment {
                from,
                to,
                length: segment_length,
                path,
            };
            from = to + 1;
            segment
        })
        .collect()
}

fn stable_hash(value: &str) -> String {
    let digest = Sha256::digest(value.as_bytes());
    digest[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn representation_validator(etag: Option<&str>, last_modified: Option<&str>) -> Option<String> {
    etag.filter(|tag| !tag.trim_start().starts_with("W/"))
        .map(str::to_owned)
        .or_else(|| last_modified.map(str::to_owned))
}

fn representation_identity(identity: &str, length: u64, validator: Option<&str>) -> String {
    format!("{identity}\n{length}\n{}", validator.unwrap_or("none"))
}

fn reject_html(headers: &HeaderMap) -> Result<(), SegmentedDownloadError> {
    if headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|media_type| media_type.trim().eq_ignore_ascii_case("text/html"))
    {
        return Err(SegmentedDownloadError::InvalidResponse(
            "server returned an HTML interstitial for a byte range".into(),
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct SegmentLayout {
    version: u8,
    representation_identity: String,
    total_length: u64,
    ranges: Vec<(u64, u64)>,
    #[serde(default)]
    sha256: Vec<Option<String>>,
}

impl SegmentLayout {
    fn for_segments(identity: &str, total_length: u64, segments: &[Segment]) -> Self {
        Self {
            version: 1,
            representation_identity: identity.to_owned(),
            total_length,
            ranges: segments
                .iter()
                .map(|segment| (segment.from, segment.to))
                .collect(),
            sha256: vec![None; segments.len()],
        }
    }

    fn same_ranges(&self, other: &Self) -> bool {
        self.version == other.version
            && self.representation_identity == other.representation_identity
            && self.total_length == other.total_length
            && self.ranges == other.ranges
    }
}

async fn read_layout(path: &Path) -> Option<SegmentLayout> {
    let Ok(data) = fs::read(path).await else {
        return None;
    };
    serde_json::from_slice::<SegmentLayout>(&data).ok()
}

async fn prepare_layout(
    output: &Path,
    manifest_path: &Path,
    expected: SegmentLayout,
) -> Result<SegmentLayout, std::io::Error> {
    if let Some(previous) = read_layout(manifest_path).await
        && previous.same_ranges(&expected)
    {
        let mut sha256 = previous.sha256;
        sha256.resize(expected.ranges.len(), None);
        return Ok(SegmentLayout { sha256, ..expected });
    }
    remove_segment_artifacts(output).await?;
    Ok(expected)
}

async fn discard_unvalidated_segments(
    output: &Path,
    validator: Option<&str>,
    layout: &mut SegmentLayout,
) -> Result<(), std::io::Error> {
    if validator.is_none() {
        remove_segment_artifacts(output).await?;
        layout.sha256.fill(None);
    }
    Ok(())
}

async fn write_layout(path: &Path, layout: &SegmentLayout) -> Result<(), std::io::Error> {
    let bytes = serde_json::to_vec(layout)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let temporary = append_path(path, ".tmp");
    fs::write(&temporary, bytes).await?;
    remove_if_present(path).await?;
    fs::rename(temporary, path).await
}

async fn hash_file(path: &Path) -> Result<String, std::io::Error> {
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
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

async fn segment_matches_checksum(
    segment: &Segment,
    expected_hash: &str,
) -> Result<bool, std::io::Error> {
    let metadata = match fs::metadata(&segment.path).await {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if metadata.len() != segment.length {
        return Ok(false);
    }
    Ok(hash_file(&segment.path)
        .await?
        .eq_ignore_ascii_case(expected_hash))
}

async fn discard_unverified_segments(segments: &[Segment]) -> Result<(), std::io::Error> {
    for segment in segments {
        remove_if_present(&segment.path).await?;
    }
    Ok(())
}

#[derive(Default)]
struct HostProfile {
    bytes_per_second: f64,
    consecutive_failures: usize,
}

fn select_worker_count(authority: &str, requested: usize, adaptive: bool) -> usize {
    let maximum = requested.clamp(1, 8);
    if !adaptive {
        return maximum;
    }
    let profiles = HOST_PROFILES.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(profiles) = profiles.lock() else {
        return maximum;
    };
    let Some(profile) = profiles.get(authority) else {
        return maximum;
    };
    if profile.consecutive_failures > 0 {
        return maximum
            .saturating_sub(profile.consecutive_failures.min(3))
            .max(2)
            .min(maximum);
    }
    if profile.bytes_per_second > 0.0 && profile.bytes_per_second < 1024.0 * 1024.0 {
        maximum.min(2)
    } else if profile.bytes_per_second > 0.0 && profile.bytes_per_second < 4.0 * 1024.0 * 1024.0 {
        maximum.min(3)
    } else {
        maximum
    }
}

fn record_host_failure(authority: &str) {
    let profiles = HOST_PROFILES.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut profiles) = profiles.lock() {
        make_room_for_host_profile(&mut profiles, authority);
        let profile = profiles.entry(authority.to_owned()).or_default();
        profile.consecutive_failures = profile.consecutive_failures.saturating_add(1).min(8);
    }
}

fn record_host_success(authority: &str, bytes: u64, elapsed: Duration) {
    if elapsed.is_zero() {
        return;
    }
    let profiles = HOST_PROFILES.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut profiles) = profiles.lock() {
        make_room_for_host_profile(&mut profiles, authority);
        let profile = profiles.entry(authority.to_owned()).or_default();
        profile.bytes_per_second = if profile.bytes_per_second <= 0.0 {
            bytes as f64 / elapsed.as_secs_f64()
        } else {
            profile.bytes_per_second * 0.7 + (bytes as f64 / elapsed.as_secs_f64()) * 0.3
        };
        profile.consecutive_failures = 0;
    }
}

fn make_room_for_host_profile(profiles: &mut HashMap<String, HostProfile>, authority: &str) {
    if profiles.len() >= MAX_HOST_PROFILES
        && !profiles.contains_key(authority)
        && let Some(oldest) = profiles.keys().next().cloned()
    {
        profiles.remove(&oldest);
    }
}

fn range_disabled(authority: &str) -> bool {
    let disabled = RANGE_DISABLED_UNTIL.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut disabled) = disabled.lock() else {
        return false;
    };
    disabled.retain(|_, until| *until > Instant::now());
    disabled
        .get(authority)
        .is_some_and(|until| *until > Instant::now())
}

fn disable_range(authority: &str) {
    let disabled = RANGE_DISABLED_UNTIL.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut disabled) = disabled.lock() {
        disabled.retain(|_, until| *until > Instant::now());
        if disabled.len() >= MAX_RANGE_DISABLED_HOSTS
            && !disabled.contains_key(authority)
            && let Some(host) = disabled.keys().next().cloned()
        {
            disabled.remove(&host);
        }
        disabled.insert(
            authority.to_owned(),
            Instant::now() + Duration::from_secs(600),
        );
    }
}

#[cfg(test)]
pub(crate) fn forget_host_state(authority: &str) {
    if let Some(profiles) = HOST_PROFILES.get()
        && let Ok(mut profiles) = profiles.lock()
    {
        profiles.remove(authority);
    }
    if let Some(disabled) = RANGE_DISABLED_UNTIL.get()
        && let Ok(mut disabled) = disabled.lock()
    {
        disabled.remove(authority);
    }
}

async fn remove_segment_artifacts(output: &Path) -> Result<(), std::io::Error> {
    let directory = output_directory(output);
    let Some(file_name) = output.file_name() else {
        return Ok(());
    };
    let prefix = format!("{}.segment.", file_name.to_string_lossy());
    let mut entries = match fs::read_dir(directory).await {
        Ok(entries) => entries,
        // The C# enumerator treats a missing directory as empty.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    while let Some(entry) = entries.next_entry().await? {
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            remove_if_present(&entry.path()).await?;
        }
    }
    Ok(())
}

async fn remove_unexpected_segment_artifacts(
    output: &Path,
    expected: &[Segment],
) -> Result<(), std::io::Error> {
    let directory = output_directory(output);
    let Some(file_name) = output.file_name() else {
        return Ok(());
    };
    let prefix = format!("{}.segment.", file_name.to_string_lossy());
    let expected_paths = expected
        .iter()
        .map(|segment| segment.path.clone())
        .collect::<Vec<_>>();
    let mut entries = match fs::read_dir(directory).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    while let Some(entry) = entries.next_entry().await? {
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with(&prefix) {
            continue;
        }
        let path = entry.path();
        if !segment_matches_expected(&expected_paths, &path) {
            remove_if_present(&path).await?;
        }
    }
    Ok(())
}

/// Compares by file name: `read_dir(".")` yields `./name` while the expected
/// paths are stored as `name`.
fn segment_matches_expected(expected: &[PathBuf], entry: &Path) -> bool {
    let Some(name) = entry.file_name() else {
        return false;
    };
    expected.iter().any(|path| {
        path.file_name()
            .is_some_and(|expected_name| expected_name.eq_ignore_ascii_case(name))
    })
}

struct AssemblyCleanup(PathBuf);

impl Drop for AssemblyCleanup {
    fn drop(&mut self) {
        let _ = std_fs::remove_file(&self.0);
    }
}

fn parse_content_range(value: &str) -> Result<(u64, u64, u64), SegmentedDownloadError> {
    let (unit, range) = value
        .split_once(' ')
        .ok_or_else(|| SegmentedDownloadError::RangeUnsupported("missing Content-Range".into()))?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return Err(SegmentedDownloadError::RangeUnsupported(
            "range unit is not bytes".into(),
        ));
    }
    let (range, total) = range
        .split_once('/')
        .ok_or_else(|| SegmentedDownloadError::RangeUnsupported("invalid Content-Range".into()))?;
    let (from, to) = range
        .split_once('-')
        .ok_or_else(|| SegmentedDownloadError::RangeUnsupported("invalid Content-Range".into()))?;
    let parsed = (from.parse(), to.parse(), total.parse());
    match parsed {
        (Ok(from), Ok(to), Ok(total)) if from <= to && to < total => Ok((from, to, total)),
        _ => Err(SegmentedDownloadError::RangeUnsupported(
            "invalid Content-Range bounds".into(),
        )),
    }
}

fn append_path(path: &Path, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{}{}", path.to_string_lossy(), suffix))
}

/// Directory holding an output file's sidecars. `Path::parent` returns an
/// empty path for a bare relative file name, which `read_dir` rejects.
fn output_directory(output: &Path) -> &Path {
    match output.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

async fn remove_if_present(path: &Path) -> Result<(), std::io::Error> {
    match fs::remove_file(path).await {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

async fn has_nonempty_output(path: &Path) -> Result<bool, std::io::Error> {
    match fs::metadata(path).await {
        Ok(metadata) if metadata.len() > 0 => Ok(true),
        Ok(_) => {
            remove_if_present(path).await?;
            Ok(false)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

#[allow(dead_code)]
fn is_sha256(checksum: &RemoteChecksum) -> bool {
    checksum.algorithm == ChecksumAlgorithm::Sha256
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method},
    };

    use super::*;

    /// Wiremock ports are recycled by the OS, so a circuit-breaker entry left
    /// by another test on the same authority would silently make a segmented
    /// download skip its range requests. The port is exclusively ours while
    /// the server is alive, so clearing at start is race-free.
    async fn mock_server() -> MockServer {
        let server = MockServer::start().await;
        forget_host_state(&format!("http://{}", server.address()));
        server
    }

    #[tokio::test]
    async fn resume_without_persistent_hashes_discards_same_length_segments() {
        let directory = test_directory("unverified-segment");
        assert!(fs::create_dir_all(&directory).await.is_ok());
        let path = directory.join("segment");
        assert!(fs::write(&path, [1_u8; 8]).await.is_ok());
        let segment = Segment {
            from: 0,
            to: 7,
            length: 8,
            path: path.clone(),
        };

        assert!(discard_unverified_segments(&[segment]).await.is_ok());
        assert!(fs::metadata(path).await.is_err());
        let _ = fs::remove_dir_all(directory).await;
    }

    fn test_directory(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "cfb-net-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or_default()
        ))
    }

    #[test]
    fn range_download_rejects_non_byte_units() {
        assert!(matches!(
            parse_content_range("items 0-7/8"),
            Err(SegmentedDownloadError::RangeUnsupported(_))
        ));
    }

    #[test]
    fn host_profile_cache_does_not_grow_past_its_limit() {
        let mut profiles: HashMap<String, HostProfile> = (0..MAX_HOST_PROFILES)
            .map(|index| (index.to_string(), HostProfile::default()))
            .collect();
        make_room_for_host_profile(&mut profiles, "new-host");
        profiles.insert("new-host".to_owned(), HostProfile::default());

        assert_eq!(profiles.len(), MAX_HOST_PROFILES);
        assert!(profiles.contains_key("new-host"));
    }

    #[test]
    fn segment_sidecar_path_includes_its_byte_layout() {
        let eight = make_segments(Path::new("file"), 64, 8, "hash");
        let two = make_segments(Path::new("file"), 64, 2, "hash");
        assert_ne!(eight[1].path, two[1].path);
        assert!(eight[1].path.to_string_lossy().contains(".1.8-15"));
        assert!(two[1].path.to_string_lossy().contains(".1.32-63"));
    }

    #[test]
    fn resume_identity_requires_stable_validator_and_tracks_etag_changes() {
        assert_eq!(representation_validator(Some("W/\"weak\""), None), None);
        assert_eq!(
            representation_validator(Some("W/\"weak\""), Some("Wed, 21 Oct 2015 07:28:00 GMT")),
            Some("Wed, 21 Oct 2015 07:28:00 GMT".to_owned())
        );
        assert_eq!(
            representation_validator(Some("\"strong\""), None),
            Some("\"strong\"".to_owned())
        );
        assert_eq!(
            representation_identity("file", 100, Some("\"stable\"")),
            representation_identity("file", 100, Some("\"stable\""))
        );
        assert_ne!(
            representation_identity("file", 100, Some("\"old\"")),
            representation_identity("file", 100, Some("\"new\""))
        );
        assert_ne!(
            representation_identity("file", 100, None),
            representation_identity("file", 100, Some("\"strong\""))
        );
    }

    #[test]
    fn assembly_cleanup_removes_temporary_file_after_failed_operation() {
        let path = test_directory("assembly-cleanup").with_extension("assembling");
        assert!(std::fs::write(&path, [1_u8]).is_ok());
        {
            let _cleanup = AssemblyCleanup(path.clone());
        }
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn resume_layout_mismatch_reclaims_old_segments() {
        let root = test_directory("layout");
        assert!(fs::create_dir_all(&root).await.is_ok());
        let output = root.join("file.part");
        let manifest = append_path(&output, ".segments.json");
        let old_segments = make_segments(&output, 64, 8, "same-representation");
        let old_layout = SegmentLayout::for_segments("repr", 64, &old_segments);
        assert!(fs::write(&old_segments[1].path, [1_u8, 2]).await.is_ok());
        assert!(write_layout(&manifest, &old_layout).await.is_ok());
        let new_segments = make_segments(&output, 64, 2, "same-representation");
        let new_layout = SegmentLayout::for_segments("repr", 64, &new_segments);

        assert!(prepare_layout(&output, &manifest, new_layout).await.is_ok());
        assert!(fs::metadata(&old_segments[1].path).await.is_err());
        let _ = fs::remove_dir_all(root).await;
    }

    #[tokio::test]
    async fn resume_layout_normalizes_truncated_hash_manifest_to_segment_count() {
        let root = test_directory("truncated-byte-map");
        assert!(fs::create_dir_all(&root).await.is_ok());
        let output = root.join("file.part");
        let manifest = append_path(&output, ".segments.json");
        let segments = make_segments(&output, 64, 2, "same-representation");
        let expected = SegmentLayout::for_segments("repr", 64, &segments);
        let corrupted = SegmentLayout {
            sha256: vec![Some("hash-from-old-manifest".to_owned())],
            ..expected.clone()
        };
        assert!(write_layout(&manifest, &corrupted).await.is_ok());

        let prepared = prepare_layout(&output, &manifest, expected).await;

        assert!(prepared.is_ok());
        let prepared = prepared.unwrap_or_else(|_| SegmentLayout::for_segments("repr", 64, &[]));
        assert_eq!(prepared.sha256.len(), segments.len());
        assert_eq!(
            prepared.sha256.first().and_then(Option::as_deref),
            Some("hash-from-old-manifest")
        );
        assert_eq!(prepared.sha256.get(1), Some(&None));
        let _ = fs::remove_dir_all(root).await;
    }

    #[test]
    fn segment_matching_compares_file_names_not_path_spelling() {
        let expected = [PathBuf::from("file.part.segment.1")];
        assert!(segment_matches_expected(
            &expected,
            Path::new("./file.part.segment.1")
        ));
        assert!(segment_matches_expected(
            &expected,
            Path::new("./FILE.PART.SEGMENT.1")
        ));
        assert!(!segment_matches_expected(
            &expected,
            Path::new("./file.part.segment.2")
        ));
    }

    #[tokio::test]
    async fn removing_segment_artifacts_tolerates_a_missing_directory() {
        let root = test_directory("missing-segment-dir");
        let output = root.join("absent").join("file.part");
        assert!(remove_segment_artifacts(&output).await.is_ok());
        assert!(
            remove_unexpected_segment_artifacts(&output, &[])
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn unexpected_segment_sidecars_are_reclaimed() {
        let root = test_directory("orphaned-segments");
        assert!(fs::create_dir_all(&root).await.is_ok());
        let output = root.join("file.part");
        let expected = make_segments(&output, 64, 2, "current");
        let orphan = root.join("file.part.segment.old-layout.9");
        assert!(fs::write(&expected[0].path, [1_u8]).await.is_ok());
        assert!(fs::write(&orphan, [2_u8]).await.is_ok());
        assert!(
            remove_unexpected_segment_artifacts(&output, &expected)
                .await
                .is_ok()
        );
        assert!(fs::metadata(&expected[0].path).await.is_ok());
        assert!(fs::metadata(&orphan).await.is_err());
        let _ = fs::remove_dir_all(root).await;
    }

    #[tokio::test]
    async fn resume_without_validator_discards_old_segment_files() {
        let root = test_directory("no-validator");
        assert!(fs::create_dir_all(&root).await.is_ok());
        let output = root.join("file.part");
        let segments = make_segments(&output, 64, 2, "identity");
        assert!(fs::write(&segments[0].path, [1_u8]).await.is_ok());
        let mut layout = SegmentLayout::for_segments("repr", 64, &segments);
        assert!(
            discard_unvalidated_segments(&output, None, &mut layout)
                .await
                .is_ok()
        );
        assert!(fs::metadata(&segments[0].path).await.is_err());
        let _ = fs::remove_dir_all(root).await;
    }

    #[tokio::test]
    async fn resume_layout_reuses_matching_strong_etag_and_replaces_changed_etag() {
        let root = test_directory("etag-layout");
        assert!(fs::create_dir_all(&root).await.is_ok());
        let output = root.join("file.part");
        let manifest = append_path(&output, ".segments.json");
        let old_identity = stable_hash(&representation_identity("file", 64, Some("\"old\"")));
        let old_segments = make_segments(&output, 64, 2, &old_identity);
        let old_layout = SegmentLayout::for_segments(
            &representation_identity("file", 64, Some("\"old\"")),
            64,
            &old_segments,
        );
        assert!(fs::write(&old_segments[0].path, [1_u8]).await.is_ok());
        assert!(write_layout(&manifest, &old_layout).await.is_ok());
        let same_identity = stable_hash(&representation_identity("file", 64, Some("\"old\"")));
        let same_segments = make_segments(&output, 64, 2, &same_identity);
        let same_layout = SegmentLayout::for_segments(
            &representation_identity("file", 64, Some("\"old\"")),
            64,
            &same_segments,
        );
        let matched = prepare_layout(&output, &manifest, same_layout).await;
        assert!(matched.is_ok());
        assert!(fs::metadata(&old_segments[0].path).await.is_ok());

        let new_identity = stable_hash(&representation_identity("file", 64, Some("\"new\"")));
        let new_segments = make_segments(&output, 64, 2, &new_identity);
        let new_layout = SegmentLayout::for_segments(
            &representation_identity("file", 64, Some("\"new\"")),
            64,
            &new_segments,
        );
        assert!(prepare_layout(&output, &manifest, new_layout).await.is_ok());
        assert!(fs::metadata(&old_segments[0].path).await.is_err());
        let _ = fs::remove_dir_all(root).await;
    }

    #[test]
    fn adaptive_worker_selection_uses_host_throughput_and_failure_profile() {
        let host = format!("adaptive-test-{}", std::process::id());
        assert_eq!(select_worker_count(&host, 6, true), 6);
        let profiles = HOST_PROFILES.get_or_init(|| Mutex::new(HashMap::new()));
        if let Ok(mut profiles) = profiles.lock() {
            profiles.insert(
                host.clone(),
                HostProfile {
                    bytes_per_second: 512.0 * 1024.0,
                    consecutive_failures: 0,
                },
            );
        }
        assert_eq!(select_worker_count(&host, 6, true), 2);
        record_host_failure(&host);
        assert_eq!(select_worker_count(&host, 6, true), 5);
        if let Ok(mut profiles) = profiles.lock() {
            profiles.remove(&host);
        }
    }

    #[tokio::test]
    async fn persistent_byte_map_detects_same_length_segment_corruption() {
        let root = test_directory("byte-map-hash");
        assert!(fs::create_dir_all(&root).await.is_ok());
        let segment = Segment {
            from: 0,
            to: 3,
            length: 4,
            path: root.join("block"),
        };
        assert!(fs::write(&segment.path, [1_u8, 2, 3, 4]).await.is_ok());
        let hash = hash_file(&segment.path).await;
        assert!(hash.is_ok());
        let hash = hash.unwrap_or_default();
        assert!(
            segment_matches_checksum(&segment, &hash)
                .await
                .is_ok_and(|value| value)
        );
        assert!(fs::write(&segment.path, [4_u8, 3, 2, 1]).await.is_ok());
        assert!(
            !segment_matches_checksum(&segment, &hash)
                .await
                .unwrap_or(true)
        );
        let _ = fs::remove_dir_all(root).await;
    }

    #[test]
    fn unsupported_range_circuit_breaker_stops_repeated_probes_for_ten_minutes() {
        let host = format!("range-breaker-test-{}", std::process::id());
        assert!(!range_disabled(&host));
        disable_range(&host);
        assert!(range_disabled(&host));
        let disabled = RANGE_DISABLED_UNTIL.get_or_init(|| Mutex::new(HashMap::new()));
        if let Ok(mut disabled) = disabled.lock() {
            disabled.remove(&host);
        }
    }

    #[test]
    fn weak_etag_uses_last_modified_as_the_resume_if_range_validator() {
        let validator = representation_validator(
            Some("W/\"weak-tag\""),
            Some("Wed, 21 Oct 2015 07:28:00 GMT"),
        );
        assert_eq!(validator.as_deref(), Some("Wed, 21 Oct 2015 07:28:00 GMT"));
    }

    #[tokio::test]
    async fn range_probe_does_not_use_partial_content_md5_as_representation_digest() {
        let server = mock_server().await;
        Mock::given(method("GET"))
            .and(header("range", "bytes=0-0"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", format!("bytes 0-0/{}", MINIMUM_FILE_SIZE))
                    .insert_header(
                        "content-md5",
                        base64::Engine::encode(
                            &base64::engine::general_purpose::STANDARD,
                            [7_u8; 16],
                        ),
                    )
                    .set_body_bytes([7_u8]),
            )
            .mount(&server)
            .await;
        let downloader = AdaptiveSegmentedDownloader::new(
            reqwest::Client::new(),
            BandwidthLimiter::new(0),
            Duration::from_secs(2),
            Duration::from_secs(2),
            16 * 1024,
        );
        let url = match Url::parse(&format!("{}/file", server.uri())) {
            Ok(url) => url,
            Err(error) => panic!("fixture URL should parse: {error}"),
        };
        let probe = downloader
            .probe(
                &url,
                MINIMUM_FILE_SIZE,
                true,
                &HeaderMap::new(),
                &CancellationToken::new(),
            )
            .await;
        assert!(probe.is_ok());
        assert!(probe.is_ok_and(|probe| probe.checksum.is_none()));
    }

    #[tokio::test]
    async fn segmented_probe_sends_provider_headers_and_rejects_html_interstitials() {
        let server = mock_server().await;
        Mock::given(method("GET"))
            .and(header("range", "bytes=0-0"))
            .and(header("authorization", "Bearer fixture"))
            .and(header("user-agent", "fixture-agent"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", format!("bytes 0-0/{}", MINIMUM_FILE_SIZE))
                    .insert_header("content-type", "text/html; charset=utf-8")
                    .set_body_bytes(vec![b'<']),
            )
            .mount(&server)
            .await;
        let downloader = AdaptiveSegmentedDownloader::new(
            reqwest::Client::new(),
            BandwidthLimiter::new(0),
            Duration::from_secs(2),
            Duration::from_secs(2),
            16 * 1024,
        );
        let url = match Url::parse(&format!("{}/file", server.uri())) {
            Ok(url) => url,
            Err(error) => panic!("fixture URL should parse: {error}"),
        };
        let mut headers = HeaderMap::new();
        let authorization = match "Bearer fixture".parse() {
            Ok(value) => value,
            Err(error) => panic!("test authorization header should parse: {error}"),
        };
        let user_agent = match "fixture-agent".parse() {
            Ok(value) => value,
            Err(error) => panic!("test user-agent header should parse: {error}"),
        };
        headers.insert(reqwest::header::AUTHORIZATION, authorization);
        headers.insert(reqwest::header::USER_AGENT, user_agent);
        let result = downloader
            .probe(
                &url,
                MINIMUM_FILE_SIZE,
                false,
                &headers,
                &CancellationToken::new(),
            )
            .await;
        assert!(matches!(
            result,
            Err(SegmentedDownloadError::InvalidResponse(_))
        ));
    }

    #[tokio::test]
    async fn range_probe_falls_back_on_bad_length_and_no_content() {
        let server = mock_server().await;
        Mock::given(method("GET"))
            .and(header("range", "bytes=0-0"))
            .and(wiremock::matchers::path("/bad-length"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", format!("bytes 0-0/{}", MINIMUM_FILE_SIZE))
                    .set_body_bytes(vec![1, 2]),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(header("range", "bytes=0-0"))
            .and(wiremock::matchers::path("/no-content"))
            .respond_with(ResponseTemplate::new(204))
            .mount(&server)
            .await;
        let downloader = AdaptiveSegmentedDownloader::new(
            reqwest::Client::new(),
            BandwidthLimiter::new(0),
            Duration::from_secs(2),
            Duration::from_secs(2),
            16 * 1024,
        );
        let bad_length_url = match Url::parse(&format!("{}/bad-length", server.uri())) {
            Ok(url) => url,
            Err(error) => panic!("fixture URL should parse: {error}"),
        };
        let bad_length = downloader
            .probe(
                &bad_length_url,
                MINIMUM_FILE_SIZE,
                false,
                &HeaderMap::new(),
                &CancellationToken::new(),
            )
            .await;
        assert!(matches!(
            bad_length,
            Err(SegmentedDownloadError::RangeUnsupported(_))
        ));

        let no_content_url = match Url::parse(&format!("{}/no-content", server.uri())) {
            Ok(url) => url,
            Err(error) => panic!("fixture URL should parse: {error}"),
        };
        let request = SegmentedDownloadRequest {
            download_url: no_content_url.clone(),
            stable_identity: "no-content".into(),
            output_file: test_directory("no-content-fallback"),
            expected_length: MINIMUM_FILE_SIZE,
            maximum_segments: 2,
            validate_remote_checksum: false,
            persistent_byte_map: false,
            adaptive_workers: false,
            request_headers: HeaderMap::new(),
        };
        let result = downloader
            .try_download(&request, &CancellationToken::new(), |_, _| {})
            .await;
        let authority = format!(
            "{}://{}:{}",
            no_content_url.scheme(),
            no_content_url.host_str().unwrap_or_default(),
            no_content_url.port_or_known_default().unwrap_or_default()
        );
        assert!(matches!(
            result,
            Ok(result) if result == SegmentedDownloadResult::NOT_ATTEMPTED
        ));
        assert!(range_disabled(&authority));
    }

    #[tokio::test]
    async fn range_probe_falls_back_on_reset_content() {
        let server = mock_server().await;
        Mock::given(method("GET"))
            .and(header("range", "bytes=0-0"))
            .respond_with(ResponseTemplate::new(205))
            .mount(&server)
            .await;
        let root = test_directory("reset-content-fallback");
        assert!(fs::create_dir_all(&root).await.is_ok());
        let url = match Url::parse(&format!("{}/file", server.uri())) {
            Ok(url) => url,
            Err(error) => panic!("fixture URL should parse: {error}"),
        };
        let request = SegmentedDownloadRequest {
            download_url: url,
            stable_identity: "reset-content".into(),
            output_file: root.join("file.part"),
            expected_length: MINIMUM_FILE_SIZE,
            maximum_segments: 2,
            validate_remote_checksum: false,
            persistent_byte_map: false,
            adaptive_workers: false,
            request_headers: HeaderMap::new(),
        };
        let downloader = AdaptiveSegmentedDownloader::new(
            reqwest::Client::new(),
            BandwidthLimiter::new(0),
            Duration::from_secs(2),
            Duration::from_secs(2),
            16 * 1024,
        );

        let result = downloader
            .try_download(&request, &CancellationToken::new(), |_, _| {})
            .await;

        assert!(matches!(
            result,
            Ok(result) if result == SegmentedDownloadResult::NOT_ATTEMPTED
        ));
        let _ = fs::remove_dir_all(root).await;
    }

    #[tokio::test]
    async fn cancellation_after_all_segments_prevents_assembly_commit() {
        let server = mock_server().await;
        Mock::given(method("GET"))
            .and(header("range", "bytes=0-0"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", format!("bytes 0-0/{MINIMUM_FILE_SIZE}"))
                    .set_body_bytes(vec![1]),
            )
            .mount(&server)
            .await;
        for (from, to, byte) in [
            (0, MINIMUM_FILE_SIZE / 2 - 1, 2_u8),
            (MINIMUM_FILE_SIZE / 2, MINIMUM_FILE_SIZE - 1, 3_u8),
        ] {
            Mock::given(method("GET"))
                .and(header("range", format!("bytes={from}-{to}")))
                .respond_with(
                    ResponseTemplate::new(206)
                        .insert_header(
                            "content-range",
                            format!("bytes {from}-{to}/{MINIMUM_FILE_SIZE}"),
                        )
                        .set_body_bytes(vec![byte; (to - from + 1) as usize]),
                )
                .mount(&server)
                .await;
        }

        let root = test_directory("cancel-after-segments");
        assert!(fs::create_dir_all(&root).await.is_ok());
        let output = root.join("file.part");
        let url = match Url::parse(&format!("{}/file", server.uri())) {
            Ok(url) => url,
            Err(error) => panic!("fixture URL should parse: {error}"),
        };
        let downloader = AdaptiveSegmentedDownloader::new(
            reqwest::Client::new(),
            BandwidthLimiter::new(0),
            Duration::from_secs(5),
            Duration::from_secs(5),
            128 * 1024,
        );
        let cancellation = CancellationToken::new();
        let request = SegmentedDownloadRequest {
            download_url: url,
            stable_identity: "cancel-after-segments".into(),
            output_file: output.clone(),
            expected_length: MINIMUM_FILE_SIZE,
            maximum_segments: 2,
            validate_remote_checksum: false,
            persistent_byte_map: false,
            adaptive_workers: false,
            request_headers: HeaderMap::new(),
        };
        let progress_cancellation = cancellation.clone();
        let result = downloader
            .try_download(&request, &cancellation, move |done, total| {
                if done == total {
                    progress_cancellation.cancel();
                }
            })
            .await;

        assert!(matches!(result, Err(SegmentedDownloadError::Cancelled)));
        assert!(!output.exists());
        assert!(!append_path(&output, ".assembling").exists());
        let _ = fs::remove_dir_all(root).await;
    }

    #[tokio::test]
    async fn preexisting_empty_output_is_removed_but_nonempty_output_is_left_alone() {
        let root = test_directory("empty-output");
        assert!(fs::create_dir_all(&root).await.is_ok());
        let output = root.join("file.part");
        assert!(fs::write(&output, []).await.is_ok());
        assert!(
            has_nonempty_output(&output)
                .await
                .is_ok_and(|exists| !exists)
        );
        assert!(fs::metadata(&output).await.is_err());
        assert!(fs::write(&output, [1_u8]).await.is_ok());
        assert!(
            has_nonempty_output(&output)
                .await
                .is_ok_and(|exists| exists)
        );
        assert_eq!(fs::read(&output).await.unwrap_or_default(), vec![1]);
        let _ = fs::remove_dir_all(root).await;
    }

    #[tokio::test]
    async fn expected_zero_length_is_not_attempted() {
        let root = test_directory("empty");
        assert!(fs::create_dir_all(&root).await.is_ok());
        let downloader = AdaptiveSegmentedDownloader::new(
            reqwest::Client::new(),
            BandwidthLimiter::new(0),
            Duration::from_secs(2),
            Duration::from_secs(2),
            16 * 1024,
        );
        let download_url = match Url::parse("http://127.0.0.1:1/file") {
            Ok(url) => url,
            Err(error) => panic!("test URL should parse: {error}"),
        };
        let request = SegmentedDownloadRequest {
            download_url,
            stable_identity: "empty".into(),
            output_file: root.join("empty.part"),
            expected_length: 0,
            maximum_segments: 8,
            validate_remote_checksum: false,
            persistent_byte_map: false,
            adaptive_workers: false,
            request_headers: HeaderMap::new(),
        };
        assert!(
            downloader
                .try_download(&request, &CancellationToken::new(), |_, _| {})
                .await
                .is_ok_and(|result| result == SegmentedDownloadResult::NOT_ATTEMPTED)
        );
        let _ = fs::remove_dir_all(root).await;
    }

    #[tokio::test]
    async fn clamped_range_responses_continue_until_segment_is_complete() {
        let server = mock_server().await;
        Mock::given(method("GET"))
            .and(header("range", "bytes=0-7"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", "bytes 0-3/8")
                    .set_body_bytes(vec![1, 2, 3, 4]),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(header("range", "bytes=4-7"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", "bytes 4-7/8")
                    .set_body_bytes(vec![5, 6, 7, 8]),
            )
            .mount(&server)
            .await;
        let root = test_directory("clamped");
        assert!(fs::create_dir_all(&root).await.is_ok());
        let path = root.join("segment");
        let url = match Url::parse(&format!("{}/file", server.uri())) {
            Ok(url) => url,
            Err(error) => panic!("test URL should parse: {error}"),
        };
        let downloader = AdaptiveSegmentedDownloader::new(
            reqwest::Client::new(),
            BandwidthLimiter::new(0),
            Duration::from_secs(2),
            Duration::from_secs(2),
            16 * 1024,
        );
        let probe = RangeProbe {
            total_length: 8,
            etag: None,
            last_modified: None,
            checksum: None,
        };
        let task = SegmentTask {
            url: &url,
            segment: Segment {
                from: 0,
                to: 7,
                length: 8,
                path: path.clone(),
            },
            probe: &probe,
            validator: None,
            request_headers: HeaderMap::new(),
            completed: Arc::new(AtomicU64::new(0)),
            progress: Arc::new(|_, _| {}),
        };
        assert!(
            downloader
                .download_segment(task, &CancellationToken::new())
                .await
                .is_ok()
        );
        assert_eq!(
            fs::read(path).await.unwrap_or_default(),
            vec![1, 2, 3, 4, 5, 6, 7, 8]
        );
        let _ = fs::remove_dir_all(root).await;
    }

    #[tokio::test]
    async fn oversized_segment_sidecar_is_deleted_and_restarted_at_its_start() {
        let server = mock_server().await;
        Mock::given(method("GET"))
            .and(header("range", "bytes=0-7"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", "bytes 0-7/8")
                    .set_body_bytes(vec![9, 8, 7, 6, 5, 4, 3, 2]),
            )
            .mount(&server)
            .await;
        let root = test_directory("oversized-segment");
        assert!(fs::create_dir_all(&root).await.is_ok());
        let path = root.join("segment");
        assert!(fs::write(&path, vec![0_u8; 9]).await.is_ok());
        let url = match Url::parse(&format!("{}/file", server.uri())) {
            Ok(url) => url,
            Err(error) => panic!("test URL should parse: {error}"),
        };
        let downloader = AdaptiveSegmentedDownloader::new(
            reqwest::Client::new(),
            BandwidthLimiter::new(0),
            Duration::from_secs(2),
            Duration::from_secs(2),
            16 * 1024,
        );
        let probe = RangeProbe {
            total_length: 8,
            etag: None,
            last_modified: None,
            checksum: None,
        };
        let task = SegmentTask {
            url: &url,
            segment: Segment {
                from: 0,
                to: 7,
                length: 8,
                path: path.clone(),
            },
            probe: &probe,
            validator: None,
            request_headers: HeaderMap::new(),
            completed: Arc::new(AtomicU64::new(0)),
            progress: Arc::new(|_, _| {}),
        };
        assert!(
            downloader
                .download_segment(task, &CancellationToken::new())
                .await
                .is_ok()
        );
        assert_eq!(
            fs::read(path).await.unwrap_or_default(),
            vec![9, 8, 7, 6, 5, 4, 3, 2]
        );
        let _ = fs::remove_dir_all(root).await;
    }

    #[tokio::test]
    async fn cancellation_mid_segment_preserves_resume_sidecars() {
        let server = mock_server().await;
        Mock::given(method("GET"))
            .and(header("range", "bytes=0-0"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", format!("bytes 0-0/{}", MINIMUM_FILE_SIZE))
                    .insert_header("etag", "\"resume-tag\"")
                    .set_body_bytes(vec![1]),
            )
            .mount(&server)
            .await;
        for (from, to) in [
            (0, MINIMUM_FILE_SIZE / 2 - 1),
            (MINIMUM_FILE_SIZE / 2, MINIMUM_FILE_SIZE - 1),
        ] {
            Mock::given(method("GET"))
                .and(header("range", format!("bytes={from}-{to}")))
                .respond_with(
                    ResponseTemplate::new(206)
                        .set_delay(Duration::from_secs(30))
                        .insert_header(
                            "content-range",
                            format!("bytes {from}-{to}/{}", MINIMUM_FILE_SIZE),
                        )
                        .insert_header("etag", "\"resume-tag\"")
                        .set_body_bytes(vec![2; (to - from + 1) as usize]),
                )
                .mount(&server)
                .await;
        }
        let root = test_directory("cancel-resume");
        assert!(fs::create_dir_all(&root).await.is_ok());
        let output = root.join("file.part");
        let url = match Url::parse(&format!("{}/file", server.uri())) {
            Ok(url) => url,
            Err(error) => panic!("fixture URL should parse: {error}"),
        };
        let downloader = AdaptiveSegmentedDownloader::new(
            reqwest::Client::new(),
            BandwidthLimiter::new(0),
            Duration::from_secs(5),
            Duration::from_secs(5),
            16 * 1024,
        );
        let cancellation = CancellationToken::new();
        let request = SegmentedDownloadRequest {
            download_url: url,
            stable_identity: "cancel-resume".into(),
            output_file: output.clone(),
            expected_length: MINIMUM_FILE_SIZE,
            maximum_segments: 2,
            validate_remote_checksum: false,
            persistent_byte_map: true,
            adaptive_workers: false,
            request_headers: HeaderMap::new(),
        };
        let download = tokio::spawn({
            let cancellation = cancellation.clone();
            async move {
                downloader
                    .try_download(&request, &cancellation, |_, _| {})
                    .await
            }
        });
        let requests_started = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if server
                    .received_requests()
                    .await
                    .is_some_and(|requests| requests.len() >= 3)
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await;
        assert!(requests_started.is_ok());
        cancellation.cancel();
        let result = tokio::time::timeout(Duration::from_secs(2), download).await;
        assert!(matches!(
            result,
            Ok(Ok(Err(SegmentedDownloadError::Cancelled)))
        ));
        assert!(output.with_file_name("file.part.segments.json").exists());
        assert!(std::fs::read_dir(&root).is_ok_and(|entries| {
            entries
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().contains(".segment."))
        }));
        let _ = fs::remove_dir_all(root).await;
    }

    #[tokio::test]
    async fn segmented_failure_cancels_other_workers_immediately() {
        // ComprehensiveAudit SegmentedFailure_CancelsOtherWorkersImmediately:
        // the first segment fails at once while the sibling would hang; the
        // download must surface the failure instead of waiting for it.
        let server = mock_server().await;
        const SIZE: u64 = MINIMUM_FILE_SIZE;
        Mock::given(method("GET"))
            .and(header("range", "bytes=0-0"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", format!("bytes 0-0/{SIZE}"))
                    .set_body_bytes(vec![1]),
            )
            .mount(&server)
            .await;
        // First segment errors immediately (HTTP 500).
        Mock::given(method("GET"))
            .and(header("range", format!("bytes=0-{}", SIZE / 2 - 1)))
            .respond_with(ResponseTemplate::new(500))
            .mount(&server)
            .await;
        // Second segment would stall for 30 seconds.
        Mock::given(method("GET"))
            .and(header("range", format!("bytes={}-{}", SIZE / 2, SIZE - 1)))
            .respond_with(
                ResponseTemplate::new(206)
                    .set_delay(Duration::from_secs(30))
                    .insert_header(
                        "content-range",
                        format!("bytes {}-{}/{}", SIZE / 2, SIZE - 1, SIZE),
                    )
                    .set_body_bytes(vec![2; (SIZE / 2) as usize]),
            )
            .mount(&server)
            .await;

        let directory = std::env::temp_dir().join(format!(
            "cfb-net-segment-fail-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        assert!(tokio::fs::create_dir_all(&directory).await.is_ok());
        let output = directory.join("file.part");
        let downloader = AdaptiveSegmentedDownloader::new(
            reqwest::Client::new(),
            BandwidthLimiter::new(0),
            Duration::from_secs(30),
            Duration::from_secs(30),
            16 * 1024,
        );
        let cancellation = CancellationToken::new();
        let download_url = match Url::parse(&format!("{}/file", server.uri())) {
            Ok(url) => url,
            Err(error) => panic!("mock server URL should parse: {error}"),
        };
        let request = SegmentedDownloadRequest {
            download_url,
            stable_identity: "audit".into(),
            output_file: output,
            expected_length: SIZE,
            maximum_segments: 2,
            validate_remote_checksum: false,
            persistent_byte_map: false,
            adaptive_workers: false,
            request_headers: HeaderMap::new(),
        };
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            downloader.try_download(&request, &cancellation, |_, _| {}),
        )
        .await;
        assert!(result.is_ok_and(|inner| inner.is_ok_and(|result| !result.completed)));
        let _ = tokio::fs::remove_dir_all(directory).await;
    }
}
