use std::{
    collections::{HashMap, HashSet},
    fs::File,
    future::Future,
    io::{Read, Write},
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use aes::{
    Aes128,
    cipher::{Block, BlockEncrypt, KeyInit},
};
use base64::Engine as _;
use cfb_model::ChecksumManifestStore;
use cfb_net::{
    AdaptiveSegmentedDownloader, BandwidthLimiter, ChecksumAlgorithm, DownloadLinkResolver,
    FlareSolverrClient, NetworkConfiguration, RemoteChecksum, RemoteChecksumMismatch,
    RemoteChecksumValidator, SegmentedDownloadError, SegmentedDownloadRequest,
};
use reqwest::{
    Client, StatusCode, Url,
    header::{
        ACCEPT_ENCODING, AUTHORIZATION, CONTENT_ENCODING, CONTENT_RANGE, CONTENT_TYPE, COOKIE,
        HeaderMap, HeaderValue, LOCATION, PROXY_AUTHORIZATION, RANGE, USER_AGENT,
    },
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::{
    fs::{self, OpenOptions},
    io::AsyncWriteExt,
    sync::{mpsc, watch},
    task::JoinSet,
    time::Instant,
};
use tokio_util::sync::CancellationToken;

use crate::{
    DownloadConfig, DownloadEvent, DownloadFailure, DownloadHistoryError, DownloadHistoryStore,
    DownloadJob, DownloadReport, DownloadSource, DownloadStatus, GlobalLimits, PostProcessingError,
    process_download,
};

#[derive(Debug, Error)]
pub enum DownloadError {
    #[error("invalid download job: {0}")]
    InvalidJob(String),
    #[error("download request failed: {0}")]
    Request(String),
    #[error("server returned HTTP status {0}")]
    HttpStatus(u16),
    #[error("download response was invalid: {0}")]
    InvalidResponse(String),
    #[error("download size mismatch: received {received} bytes, expected {expected}")]
    SizeMismatch { received: u64, expected: u64 },
    #[error("remote checksum validation failed: {0}")]
    RemoteChecksum(String),
    #[error("local SHA-256 does not match the requested checksum")]
    Sha256Mismatch,
    #[error("MEGA decryption failed: {0}")]
    Mega(String),
    #[error("download was cancelled")]
    Cancelled,
    #[error("download is paused")]
    Paused,
    #[error("file operation failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("download history operation failed: {0}")]
    History(#[from] DownloadHistoryError),
    #[error("download post-processing failed: {0}")]
    PostProcessing(#[from] PostProcessingError),
}

#[derive(Clone)]
pub struct DownloadControl {
    cancellation: CancellationToken,
    paused: watch::Sender<bool>,
}

impl DownloadControl {
    pub fn pause(&self) {
        self.paused.send_replace(true);
    }

    pub fn resume(&self) {
        self.paused.send_replace(false);
    }

    pub fn cancel(&self) {
        self.cancellation.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancellation.is_cancelled()
    }

    /// Whether both handles refer to the same manager run. Used to ignore a
    /// stale run's finalization after the job was cancelled and retried.
    pub fn same_run(&self, other: &DownloadControl) -> bool {
        self.paused.same_channel(&other.paused)
    }
}

pub struct DownloadManager {
    config: DownloadConfig,
    history: Option<Arc<DownloadHistoryStore>>,
    checksum_manifest: Option<Arc<ChecksumManifestStore>>,
    link_resolver: Option<Arc<dyn DownloadLinkResolver>>,
    client: Client,
    sensitive_http_client: Option<Client>,
    flare_solverr: Option<FlareSolverrRefreshConfig>,
    bandwidth: BandwidthLimiter,
    global_limits: Option<Arc<GlobalLimits>>,
    control: DownloadControl,
    run_started: AtomicBool,
    overwrite_prompt: Option<OverwritePrompt>,
}

#[derive(Clone)]
struct FlareSolverrRefreshConfig {
    endpoint: String,
    timeout: Duration,
    network: NetworkConfiguration,
}

type OverwritePrompt =
    Arc<dyn Fn(DownloadJob) -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync>;
type DownloadTaskResult = (DownloadJob, Result<DownloadStatus, DownloadError>);
type JoinedDownloadTaskResult =
    Result<(tokio::task::Id, DownloadTaskResult), tokio::task::JoinError>;

async fn acquire_global_permit(
    limits: &GlobalLimits,
    host: &str,
    cancellation: &CancellationToken,
    paused: &mut watch::Receiver<bool>,
) -> Result<Option<crate::limits::GlobalLimitPermit>, DownloadError> {
    loop {
        if cancellation.is_cancelled() {
            return Ok(None);
        }
        if *paused.borrow() && wait_until_active(cancellation, paused).await.is_err() {
            return Ok(None);
        }
        match limits.acquire(host, cancellation, paused).await {
            Ok(Some(permit)) => return Ok(Some(permit)),
            Ok(None) if cancellation.is_cancelled() => return Ok(None),
            Ok(None) => {}
            Err(_) => {
                return Err(DownloadError::Request(
                    "global download limits are unavailable".into(),
                ));
            }
        }
    }
}

impl DownloadManager {
    pub fn new(
        config: DownloadConfig,
        checksum_manifest: Option<Arc<ChecksumManifestStore>>,
    ) -> Self {
        let (paused, _) = watch::channel(false);
        let bandwidth = BandwidthLimiter::new(
            i64::try_from(config.bandwidth_limit_kib_per_second).unwrap_or(i64::MAX),
        );
        Self {
            config,
            history: None,
            checksum_manifest,
            link_resolver: None,
            client: Client::new(),
            sensitive_http_client: None,
            flare_solverr: None,
            bandwidth,
            global_limits: None,
            control: DownloadControl {
                cancellation: CancellationToken::new(),
                paused,
            },
            run_started: AtomicBool::new(false),
            overwrite_prompt: None,
        }
    }

    pub fn with_history_store(mut self, history: Arc<DownloadHistoryStore>) -> Self {
        self.history = Some(history);
        self
    }

    /// Shares app-wide concurrency, per-host, and bandwidth limits with other managers.
    pub fn with_global_limits(mut self, limits: Arc<GlobalLimits>) -> Self {
        self.bandwidth = limits.bandwidth_limiter();
        self.global_limits = Some(limits);
        self
    }

    pub fn with_link_resolver(mut self, resolver: Arc<dyn DownloadLinkResolver>) -> Self {
        self.link_resolver = Some(resolver);
        self
    }

    pub fn with_http_client(mut self, client: Client) -> Self {
        self.client = client;
        self
    }

    /// Supplies a redirect-disabled client for requests carrying session cookies.
    pub fn with_sensitive_http_client(mut self, client: Client) -> Self {
        self.sensitive_http_client = Some(client);
        self
    }

    /// Enables FlareSolverr refresh using the provider's network configuration.
    pub fn with_flare_solverr(
        mut self,
        endpoint: impl Into<String>,
        timeout: Duration,
        network: NetworkConfiguration,
    ) -> Self {
        self.flare_solverr = Some(FlareSolverrRefreshConfig {
            endpoint: endpoint.into(),
            timeout,
            network,
        });
        self
    }

    /// Installs the asynchronous approval callback used by `OverwriteMode::Ask`.
    /// Without a callback, an existing destination is safely skipped.
    pub fn with_overwrite_prompt<F, Fut>(mut self, prompt: F) -> Self
    where
        F: Fn(DownloadJob) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = bool> + Send + 'static,
    {
        self.overwrite_prompt = Some(Arc::new(move |job| Box::pin(prompt(job))));
        self
    }

    pub fn control(&self) -> DownloadControl {
        self.control.clone()
    }

    pub async fn run(
        &self,
        jobs: Vec<DownloadJob>,
        events: mpsc::Sender<DownloadEvent>,
    ) -> Result<DownloadReport, DownloadError> {
        validate_jobs(&jobs)?;
        if self
            .run_started
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            // Overlapping runs on one manager would silently drop jobs.
            return Err(DownloadError::InvalidJob(
                "the download manager is already running".to_owned(),
            ));
        }
        let _reset_run_started = RunStartedReset(&self.run_started);
        // Only skip a job when that same job already completed and its file is
        // still on disk at the recorded size. Skipping purely by destination
        // path silently dropped legitimate re-downloads after the user
        // deleted or replaced the file, and hid the attempt from history.
        let completed: HashMap<String, (PathBuf, Option<u64>)> = match &self.history {
            Some(history) => history
                .get_all()
                .await
                .unwrap_or_default()
                .into_iter()
                .filter(|entry| entry.status == DownloadStatus::Completed)
                .map(|entry| {
                    let size = entry
                        .has_known_size
                        .then(|| u64::try_from(entry.expected_size).ok())
                        .flatten();
                    (entry.id, (PathBuf::from(entry.save_path), size))
                })
                .collect(),
            None => HashMap::new(),
        };
        let mut skipped = 0_usize;
        let mut pending = Vec::new();
        for job in jobs {
            let already_complete = match completed.get(job.history_id()) {
                Some((path, size)) if path_equal(path, Path::new(&job.save_path)) => {
                    match fs::metadata(path).await {
                        Ok(metadata) => {
                            metadata.is_file()
                                && size.is_none_or(|expected| metadata.len() == expected)
                                && job
                                    .expected_size
                                    .is_none_or(|expected| metadata.len() == expected)
                        }
                        Err(_) => false,
                    }
                }
                _ => false,
            };
            if already_complete {
                skipped += 1;
            } else {
                pending.push(job);
            }
        }
        let mut report = DownloadReport {
            skipped,
            ..DownloadReport::default()
        };
        if let Some(history) = &self.history {
            let entries: Vec<_> = pending.iter().map(DownloadJob::history_entry).collect();
            let _ = history.upsert_many(&entries).await;
        }
        for job in &pending {
            emit(&events, DownloadEvent::Queued { id: job.id.clone() });
        }

        let mut active_hosts: HashMap<String, usize> = HashMap::new();
        let mut tasks: JoinSet<DownloadTaskResult> = JoinSet::new();
        let mut task_metadata: HashMap<tokio::task::Id, (String, String)> = HashMap::new();
        let mut paused = self.control.paused.subscribe();
        let max_concurrent = self.config.max_concurrent.clamp(1, 64);
        let per_host = self.config.max_concurrent_per_host.clamp(1, 32);

        while !pending.is_empty() || !tasks.is_empty() {
            if self.control.is_cancelled() {
                for job in pending.drain(..) {
                    self.update_history(&job, DownloadStatus::Paused, "").await;
                    emit_status(&events, &job.id, DownloadStatus::Paused).await;
                    report.paused += 1;
                }
            }

            while !self.control.is_cancelled()
                && !*paused.borrow()
                && tasks.len() < max_concurrent
                && !pending.is_empty()
            {
                let Some(index) = choose_next(&pending, &active_hosts, per_host) else {
                    break;
                };
                let job = pending.remove(index);
                let host = host_key(job.source_url())?;
                *active_hosts.entry(host.clone()).or_default() += 1;
                let client = self.client.clone();
                let sensitive_http_client = self.sensitive_http_client.clone();
                let config = self.config.clone();
                let bandwidth = self.bandwidth.clone();
                let global_limits = self.global_limits.clone();
                let history = self.history.clone();
                let manifest = self.checksum_manifest.clone();
                let resolver = self.link_resolver.clone();
                let flare_solverr = self.flare_solverr.clone();
                let overwrite_prompt = self.overwrite_prompt.clone();
                let cancellation = self.control.cancellation.clone();
                let pause_rx = self.control.paused.subscribe();
                let events = events.clone();
                let task_id = job.id.clone();
                let task_host = host.clone();
                let abort_handle = tasks.spawn(async move {
                    let result = execute_job(
                        &client,
                        sensitive_http_client.as_ref(),
                        &config,
                        &bandwidth,
                        global_limits.as_deref(),
                        history.as_deref(),
                        manifest,
                        resolver.as_deref(),
                        flare_solverr.as_ref(),
                        overwrite_prompt,
                        job.clone(),
                        events,
                        cancellation,
                        pause_rx,
                    )
                    .await;
                    (job, result)
                });
                task_metadata.insert(abort_handle.id(), (task_id, task_host));
            }

            if tasks.is_empty() {
                if pending.is_empty() || self.control.is_cancelled() {
                    break;
                }
                tokio::select! {
                    _ = self.control.cancellation.cancelled() => {},
                    changed = paused.changed() => {
                        if changed.is_err() {
                            break;
                        }
                    }
                }
                continue;
            }

            tokio::select! {
                joined = tasks.join_next_with_id() => {
                    if let Some(joined) = joined {
                        record_joined_task(joined, &mut task_metadata, &mut active_hosts, &mut report);
                    }
                }
                changed = paused.changed() => {
                    if changed.is_err() {
                        break;
                    }
                }
                _ = self.control.cancellation.cancelled(),
                    if cancellation_wait_enabled(&self.control.cancellation) => {}
            }
        }

        while let Some(joined) = tasks.join_next_with_id().await {
            record_joined_task(joined, &mut task_metadata, &mut active_hosts, &mut report);
        }
        Ok(report)
    }

    async fn update_history(&self, job: &DownloadJob, status: DownloadStatus, error: &str) {
        let Some(history) = &self.history else {
            return;
        };
        let mut entry = job.history_entry();
        entry.status = status;
        entry.error = error.to_owned();
        let partial = partial_bytes_path(job);
        if let Ok(metadata) = fs::metadata(&partial).await {
            entry.bytes_on_disk = metadata.len();
        } else if let Ok(metadata) = fs::metadata(&job.save_path).await {
            entry.bytes_on_disk = metadata.len();
        }
        let _ = history.upsert(&entry).await;
    }
}

struct RunStartedReset<'a>(&'a AtomicBool);

impl Drop for RunStartedReset<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// The output and working files used by a download, including segment names.
pub struct TransferDestination {
    paths: Vec<(PathBuf, bool)>,
}

impl From<&DownloadJob> for TransferDestination {
    fn from(job: &DownloadJob) -> Self {
        let output = PathBuf::from(&job.save_path);
        let partial = partial_path(&output);
        let is_mega = matches!(&job.source, DownloadSource::Mega(_));
        let artifacts = transfer_artifact_paths(&output, is_mega);
        let mut paths = vec![(output, false)];
        paths.extend(artifacts.into_iter().map(|path| (path, false)));
        if is_mega {
            paths.push((suffix_path(&partial, ".encrypted"), true));
        }
        paths.push((partial, true));
        Self { paths }
    }
}

impl TransferDestination {
    #[must_use]
    pub fn overlaps(&self, other: &Self) -> bool {
        self.paths.iter().any(|(candidate, wildcard)| {
            other.paths.iter().any(|(existing, existing_wildcard)| {
                paths_conflict(candidate, *wildcard, existing, *existing_wildcard)
            })
        })
    }
}

pub fn validate_jobs(jobs: &[DownloadJob]) -> Result<(), DownloadError> {
    let mut destinations = Vec::with_capacity(jobs.len());
    let mut job_ids = HashSet::with_capacity(jobs.len());
    let mut history_ids = HashSet::with_capacity(jobs.len());
    for job in jobs {
        if job.id.trim().is_empty() || job.file_name.trim().is_empty() {
            return Err(DownloadError::InvalidJob(
                "job id and filename must not be empty".to_owned(),
            ));
        }
        if job.expected_size.is_some_and(|size| size > i64::MAX as u64) {
            return Err(DownloadError::InvalidJob(
                "expected file size is outside the supported range".to_owned(),
            ));
        }
        if !job_ids.insert(job.id.as_str()) || !history_ids.insert(job.history_id()) {
            return Err(DownloadError::InvalidJob(
                "download job IDs must be unique".into(),
            ));
        }
        host_key(job.source_url())?;
        let destination = Path::new(&job.save_path);
        if destination.as_os_str().is_empty() || !destination.is_absolute() {
            return Err(DownloadError::InvalidJob(
                "destination path must be absolute and non-empty".to_owned(),
            ));
        }
        let current = TransferDestination::from(job);
        for (path, is_segment_prefix) in &current.paths {
            if *is_segment_prefix {
                validate_existing_segment_paths(path)?;
            } else {
                validate_target_path(path)?;
            }
        }
        match std::fs::metadata(destination) {
            Ok(metadata) if !metadata.is_file() => {
                return Err(DownloadError::InvalidJob(
                    "download destination is not a regular file".into(),
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        if destinations
            .iter()
            .any(|existing| current.overlaps(existing))
        {
            return Err(DownloadError::InvalidJob(
                "download destinations or transfer artifacts overlap".to_owned(),
            ));
        }
        destinations.push(current);
    }
    Ok(())
}

fn validate_target_path(path: &Path) -> Result<(), DownloadError> {
    for component in path.components() {
        match component {
            std::path::Component::Normal(name) => {
                let name = name.to_string_lossy();
                if cfb_model::paths::get_safe_path_name(&name) != name {
                    return Err(DownloadError::InvalidJob(
                        "destination path contains an unsafe Windows component".to_owned(),
                    ));
                }
            }
            std::path::Component::CurDir | std::path::Component::ParentDir => {
                return Err(DownloadError::InvalidJob(
                    "destination path contains a traversal component".to_owned(),
                ));
            }
            std::path::Component::Prefix(_) | std::path::Component::RootDir => {}
        }
    }
    #[cfg(windows)]
    {
        let mut current = Some(path);
        while let Some(ancestor) = current {
            match std::fs::symlink_metadata(ancestor) {
                Ok(metadata) if is_reparse_point(&metadata) => {
                    return Err(DownloadError::InvalidJob(
                        "destination path traverses a reparse point".to_owned(),
                    ));
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(DownloadError::Io(error)),
            }
            current = ancestor.parent();
        }
    }
    #[cfg(not(windows))]
    {
        // On Unix, system ancestors (/var on macOS, a symlinked home) are
        // routinely symlinks; only the destination itself is user-controlled.
        match std::fs::symlink_metadata(path) {
            Ok(metadata) if is_reparse_point(&metadata) => {
                return Err(DownloadError::InvalidJob(
                    "destination path traverses a reparse point".to_owned(),
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(DownloadError::Io(error)),
        }
    }
    Ok(())
}

fn validate_existing_segment_paths(partial: &Path) -> Result<(), DownloadError> {
    let Some(directory) = partial.parent() else {
        return Ok(());
    };
    let Some(file_name) = partial.file_name().and_then(|name| name.to_str()) else {
        return Ok(());
    };
    let prefix = format!("{file_name}.segment.");
    let prefix = prefix.to_ascii_lowercase();
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(DownloadError::Io(error)),
    };
    for entry in entries {
        let entry = entry?;
        // NTFS resolves names case-insensitively, so the check must too.
        if entry
            .file_name()
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with(&prefix)
        {
            validate_target_path(&entry.path())?;
        }
    }
    Ok(())
}

fn transfer_artifact_paths(output: &Path, mega: bool) -> Vec<PathBuf> {
    let partial = partial_path(output);
    let mut paths = vec![
        partial.clone(),
        partial_validator_path(&partial),
        suffix_path(&partial, ".assembling"),
        suffix_path(&partial, ".segments.json"),
        suffix_path(&partial, ".segments.json.tmp"),
    ];
    if mega {
        let encrypted = suffix_path(&partial, ".encrypted");
        paths.extend([
            encrypted.clone(),
            partial_validator_path(&encrypted),
            suffix_path(&encrypted, ".assembling"),
            suffix_path(&encrypted, ".segments.json"),
            suffix_path(&encrypted, ".segments.json.tmp"),
        ]);
    }
    paths
}

fn paths_conflict(
    left: &Path,
    left_is_segment_prefix: bool,
    right: &Path,
    right_is_segment_prefix: bool,
) -> bool {
    if path_equal(left, right) || path_starts_with(left, right) || path_starts_with(right, left) {
        return true;
    }
    fn segment_match(prefix_path: &Path, candidate: &Path, is_prefix: bool) -> bool {
        if !is_prefix
            || !prefix_path
                .parent()
                .zip(candidate.parent())
                .is_some_and(|(left, right)| path_equal(left, right))
        {
            return false;
        }
        let Some(prefix) = prefix_path.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        let Some(name) = candidate.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        #[cfg(windows)]
        {
            name.to_lowercase()
                .starts_with(&format!("{}.segment.", prefix.to_lowercase()))
        }
        #[cfg(not(windows))]
        {
            name.starts_with(&format!("{prefix}.segment."))
        }
    }
    segment_match(left, right, left_is_segment_prefix)
        || segment_match(right, left, right_is_segment_prefix)
}

fn path_equal(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    {
        cfb_model::paths::destination_key(left) == cfb_model::paths::destination_key(right)
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

fn path_starts_with(path: &Path, base: &Path) -> bool {
    #[cfg(windows)]
    {
        cfb_model::paths::destination_key(path).starts_with(cfb_model::paths::destination_key(base))
    }
    #[cfg(not(windows))]
    {
        path.starts_with(base)
    }
}

fn is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn download_request_parts(
    source_url: &str,
    job: &DownloadJob,
) -> Result<(reqwest::Url, HeaderMap), DownloadError> {
    let mut url = reqwest::Url::parse(source_url)
        .map_err(|_| DownloadError::InvalidJob("source URL is invalid".to_owned()))?;
    let username = url.username().to_owned();
    let password = url.password().map(str::to_owned);
    if !username.is_empty() || password.is_some() {
        url.set_username("")
            .map_err(|()| DownloadError::InvalidJob("source URL credentials are invalid".into()))?;
        url.set_password(None)
            .map_err(|()| DownloadError::InvalidJob("source URL credentials are invalid".into()))?;
    }
    let mut headers = job.request_headers.clone();
    if !headers.contains_key(USER_AGENT) {
        headers.insert(
            USER_AGENT,
            HeaderValue::from_static("CloudFolderBrowser/1.0"),
        );
    }
    if !headers.contains_key(AUTHORIZATION) && (!username.is_empty() || password.is_some()) {
        let credentials = format!("{}:{}", username, password.unwrap_or_default());
        let encoded = base64::engine::general_purpose::STANDARD.encode(credentials);
        let value = HeaderValue::from_str(&format!("Basic {encoded}"))
            .map_err(|_| DownloadError::InvalidJob("source URL credentials are invalid".into()))?;
        headers.insert(AUTHORIZATION, value);
    }
    Ok((url, headers))
}

fn is_interstitial_media_type(content_type: &str, target: &Path) -> bool {
    let media_type = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let extension = target
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match media_type.as_str() {
        "text/html" | "application/xhtml+xml" => !matches!(extension.as_str(), "html" | "htm"),
        "application/json" | "text/json" => !matches!(extension.as_str(), "json" | "jsonl"),
        _ => media_type.ends_with("+json") && !matches!(extension.as_str(), "json" | "jsonl"),
    }
}

fn mega_file_size_is_acceptable(config: &DownloadConfig, expected: u64, actual: u64) -> bool {
    !config.check_downloaded_file_size || config.mega_file_size_is_acceptable(expected, actual)
}

fn date_time_to_system_time(value: chrono::DateTime<chrono::Utc>) -> Option<std::time::SystemTime> {
    // The C# DateTime.MinValue sentinel (and anything before the Windows
    // FILETIME epoch) cannot be applied meaningfully as a file timestamp.
    if value <= cfb_model::min_datetime() || value.timestamp() < -11_644_473_600 {
        return None;
    }
    let seconds = value.timestamp();
    let nanos = value.timestamp_subsec_nanos();
    if seconds >= 0 {
        std::time::UNIX_EPOCH.checked_add(Duration::new(seconds as u64, nanos))
    } else {
        let seconds = seconds.unsigned_abs();
        let duration = if nanos == 0 {
            Duration::new(seconds, 0)
        } else {
            Duration::new(seconds.saturating_sub(1), 1_000_000_000 - nanos)
        };
        std::time::UNIX_EPOCH.checked_sub(duration)
    }
}

fn choose_next(
    pending: &[DownloadJob],
    active_hosts: &HashMap<String, usize>,
    per_host: usize,
) -> Option<usize> {
    pending
        .iter()
        .enumerate()
        .filter_map(|(index, job)| {
            let host = host_key(job.source_url()).ok()?;
            let active = active_hosts.get(&host).copied().unwrap_or_default();
            (active < per_host).then_some((index, active, job.priority, job.expected_size))
        })
        .min_by(|left, right| {
            left.1
                .cmp(&right.1)
                .then_with(|| right.2.cmp(&left.2))
                .then_with(|| left.3.unwrap_or(u64::MAX).cmp(&right.3.unwrap_or(u64::MAX)))
                .then_with(|| left.0.cmp(&right.0))
        })
        .map(|value| value.0)
}

fn host_key(url: &str) -> Result<String, DownloadError> {
    let parsed = reqwest::Url::parse(url)
        .map_err(|_| DownloadError::InvalidJob("source URL is invalid".to_owned()))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(DownloadError::InvalidJob(
            "source URL must be an absolute HTTP(S) URL".to_owned(),
        ));
    }
    Ok(format!(
        "{}:{}",
        parsed.host_str().unwrap_or_default().to_ascii_lowercase(),
        parsed.port_or_known_default().unwrap_or_default()
    ))
}

fn decrement_host(active_hosts: &mut HashMap<String, usize>, host: &str) {
    match active_hosts.get_mut(host) {
        Some(active) if *active > 1 => *active -= 1,
        Some(_) => {
            active_hosts.remove(host);
        }
        None => {}
    }
}

fn cancellation_wait_enabled(cancellation: &CancellationToken) -> bool {
    !cancellation.is_cancelled()
}

fn record_joined_task(
    joined: JoinedDownloadTaskResult,
    task_metadata: &mut HashMap<tokio::task::Id, (String, String)>,
    active_hosts: &mut HashMap<String, usize>,
    report: &mut DownloadReport,
) {
    match joined {
        Ok((task_id, (job, result))) => {
            if let Some((_, host)) = task_metadata.remove(&task_id) {
                decrement_host(active_hosts, &host);
            } else if let Ok(host) = host_key(job.source_url()) {
                decrement_host(active_hosts, &host);
            }
            match result {
                Ok(DownloadStatus::Completed) => report.completed += 1,
                Ok(DownloadStatus::Skipped) => report.skipped += 1,
                Ok(DownloadStatus::Paused) => report.paused += 1,
                Ok(DownloadStatus::Failed) => report.failed += 1,
                Ok(DownloadStatus::Queued | DownloadStatus::Downloading) => {}
                Err(error) => {
                    report.failed += 1;
                    report.failures.push(DownloadFailure {
                        id: job.id,
                        message: error.to_string(),
                    });
                }
            }
        }
        Err(join_error) => {
            let (id, host) = task_metadata
                .remove(&join_error.id())
                .unwrap_or_else(|| (format!("worker-{}", join_error.id()), String::new()));
            if !host.is_empty() {
                decrement_host(active_hosts, &host);
            }
            report.failed += 1;
            report.failures.push(DownloadFailure {
                id,
                message: join_error.to_string(),
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn execute_job(
    client: &Client,
    sensitive_http_client: Option<&Client>,
    config: &DownloadConfig,
    bandwidth: &BandwidthLimiter,
    global_limits: Option<&GlobalLimits>,
    history: Option<&DownloadHistoryStore>,
    manifest: Option<Arc<ChecksumManifestStore>>,
    resolver: Option<&dyn DownloadLinkResolver>,
    flare_solverr: Option<&FlareSolverrRefreshConfig>,
    overwrite_prompt: Option<OverwritePrompt>,
    mut job: DownloadJob,
    events: mpsc::Sender<DownloadEvent>,
    cancellation: CancellationToken,
    mut paused: watch::Receiver<bool>,
) -> Result<DownloadStatus, DownloadError> {
    let host = host_key(job.source_url())?;
    let mut global_permit = if let Some(limits) = global_limits {
        match acquire_global_permit(limits, &host, &cancellation, &mut paused).await? {
            Some(permit) => Some(permit),
            None => {
                update_history_with(history, &job, DownloadStatus::Paused, "").await;
                emit_status(&events, &job.id, DownloadStatus::Paused).await;
                return Ok(DownloadStatus::Paused);
            }
        }
    } else {
        None
    };
    emit(&events, DownloadEvent::Started { id: job.id.clone() });
    update_history_with(history, &job, DownloadStatus::Downloading, "").await;
    let mut attempt = 0;
    let mut partial_reset_done = false;
    let mut overwrite_approved = false;
    // Remote checksum remembered across attempts of this run, mirroring the
    // C# `_expectedRemoteChecksum` field: a resumed (206) response often
    // carries no checksum of its own, and without remembering the one seen
    // on an earlier attempt a remote change during resume would silently
    // mix the old prefix with the new tail.
    let mut expected_remote_checksum: Option<RemoteChecksum> = None;
    let mut active_job = job.clone();
    if job.requires_link_resolver && resolver.is_none() {
        let error =
            DownloadError::Request("a required download-link resolver is not configured".into());
        update_history_with(history, &job, DownloadStatus::Failed, &error.to_string()).await;
        emit_status(&events, &job.id, DownloadStatus::Failed).await;
        return Err(error);
    }
    loop {
        if cancellation.is_cancelled() {
            let history_job = job_for_history(&job, &active_job);
            update_history_with(history, &history_job, DownloadStatus::Paused, "").await;
            emit_status(&events, &job.id, DownloadStatus::Paused).await;
            return Ok(DownloadStatus::Paused);
        }
        active_job = job.clone();
        if job.requires_link_resolver
            && let Some(resolver) = resolver
        {
            let source = reqwest::Url::parse(job.source_url())
                .map_err(|_| DownloadError::InvalidJob("source URL is invalid".to_owned()))?;
            match resolver.resolve(&source, &cancellation).await {
                Ok(resolved) => {
                    if let DownloadSource::Http { url } = &mut active_job.source {
                        *url = resolved.download_url.to_string();
                    }
                    active_job.effective_route_id = resolved
                        .route_id
                        .unwrap_or_else(|| active_job.requested_route_id.clone());
                    active_job.effective_route_name =
                        resolved.route_display_name.unwrap_or_default();
                    if active_job.expected_size.is_none() {
                        active_job.expected_size = resolved.file_size;
                    }
                }
                Err(_) => {
                    if cancellation.is_cancelled() {
                        update_history_with(history, &job, DownloadStatus::Paused, "").await;
                        emit_status(&events, &job.id, DownloadStatus::Paused).await;
                        return Ok(DownloadStatus::Paused);
                    }
                    let error = DownloadError::Request("download link resolution failed".into());
                    if attempt < config.max_retries {
                        attempt += 1;
                        emit(
                            &events,
                            DownloadEvent::Retry {
                                id: job.id.clone(),
                                attempt,
                                error: error.to_string(),
                            },
                        );
                        if wait_before_retry(
                            retry_delay(config.retry_delay, attempt),
                            &cancellation,
                            &mut paused,
                        )
                        .await
                        .is_ok()
                        {
                            continue;
                        }
                        // The wait only ends early on cancellation: record a
                        // pause like every other cancellation path instead of
                        // falling through to the failure handler.
                        let history_job = job_for_history(&job, &active_job);
                        update_history_with(history, &history_job, DownloadStatus::Paused, "")
                            .await;
                        emit_status(&events, &job.id, DownloadStatus::Paused).await;
                        return Ok(DownloadStatus::Paused);
                    }
                    let history_job = job_for_history(&job, &active_job);
                    update_history_with(
                        history,
                        &history_job,
                        DownloadStatus::Failed,
                        &error.to_string(),
                    )
                    .await;
                    emit_status(&events, &job.id, DownloadStatus::Failed).await;
                    return Err(error);
                }
            }
        }
        let transfer_client = if active_job.cloudflare_session.is_some() {
            match sensitive_http_client {
                Some(client) => client,
                None => {
                    let error = DownloadError::Request(
                        "a redirect-disabled client is required for browser-session cookies"
                            .to_owned(),
                    );
                    update_history_with(history, &job, DownloadStatus::Failed, &error.to_string())
                        .await;
                    emit_status(&events, &job.id, DownloadStatus::Failed).await;
                    return Err(error);
                }
            }
        } else {
            client
        };
        let result = transfer_job(
            transfer_client,
            config,
            bandwidth,
            &active_job,
            overwrite_prompt.as_ref(),
            &mut partial_reset_done,
            &mut overwrite_approved,
            &mut expected_remote_checksum,
            &events,
            &cancellation,
            &mut paused,
        )
        .await;
        match result {
            Ok(TransferResult::Skipped) => {
                let history_job = job_for_history(&job, &active_job);
                update_history_with(history, &history_job, DownloadStatus::Skipped, "").await;
                emit_status(&events, &job.id, DownloadStatus::Skipped).await;
                return Ok(DownloadStatus::Skipped);
            }
            Ok(TransferResult::Downloaded { size }) => {
                if active_job.expected_size.is_none() {
                    active_job.expected_size = Some(size);
                }
                let post_message = if config.archive_post_processing_enabled {
                    match process_download(Path::new(&job.save_path), config, &cancellation).await {
                        Ok(result) => result.message,
                        Err(PostProcessingError::Cancelled) if cancellation.is_cancelled() => {
                            "Post-processing cancelled; the downloaded file is complete.".to_owned()
                        }
                        Err(error) => format!("Post-processing warning: {error}"),
                    }
                } else {
                    String::new()
                };
                // Verify and record the checksum of the final bytes: PAR2
                // repair and extraction run first and may rewrite the file.
                let (sha256, manifest_warning) =
                    match calculate_and_verify_sha256(config, manifest, &job).await {
                        Ok(pair) => pair,
                        Err(error) => {
                            if matches!(&error, DownloadError::Sha256Mismatch) {
                                let _ = fs::remove_file(&job.save_path).await;
                            }
                            let history_job = job_for_history(&job, &active_job);
                            update_history_with(
                                history,
                                &history_job,
                                DownloadStatus::Failed,
                                &error.to_string(),
                            )
                            .await;
                            emit_status(&events, &job.id, DownloadStatus::Failed).await;
                            return Err(error);
                        }
                    };
                let mut entry = job_for_history(&job, &active_job).history_entry();
                entry.status = DownloadStatus::Completed;
                entry.error = match (post_message.is_empty(), manifest_warning) {
                    (true, None) => String::new(),
                    (false, None) => post_message,
                    (true, Some(warning)) => warning,
                    (false, Some(warning)) => format!("{post_message}; {warning}"),
                };
                entry.sha256 = sha256;
                entry.bytes_on_disk = fs::metadata(&job.save_path)
                    .await
                    .map(|metadata| metadata.len())
                    .unwrap_or_default();
                if let Some(history) = history {
                    let _ = history.upsert(&entry).await;
                }
                emit_status(&events, &job.id, DownloadStatus::Completed).await;
                return Ok(DownloadStatus::Completed);
            }
            Err(DownloadError::Cancelled) => {
                // Keep the .part file and any segmented-download
                // sidecars (segment files and their manifest) so a
                // later run can resume this transfer, mirroring the
                // C# behaviour on cancellation. Stale sidecars that no
                // longer match the remote representation are discarded
                // by the segmented downloader when it next runs.
                let history_job = job_for_history(&job, &active_job);
                update_history_with(history, &history_job, DownloadStatus::Paused, "").await;
                emit_status(&events, &job.id, DownloadStatus::Paused).await;
                return Ok(DownloadStatus::Paused);
            }
            Err(DownloadError::Paused) => {
                let history_job = job_for_history(&job, &active_job);
                update_history_with(history, &history_job, DownloadStatus::Paused, "").await;
                emit_status(&events, &job.id, DownloadStatus::Paused).await;
                drop(global_permit.take());
                if wait_until_active(&cancellation, &mut paused).await.is_err() {
                    update_history_with(history, &history_job, DownloadStatus::Paused, "").await;
                    return Ok(DownloadStatus::Paused);
                }
                global_permit = if let Some(limits) = global_limits {
                    match acquire_global_permit(limits, &host, &cancellation, &mut paused).await? {
                        Some(permit) => Some(permit),
                        None => return Ok(DownloadStatus::Paused),
                    }
                } else {
                    None
                };
                update_history_with(history, &history_job, DownloadStatus::Downloading, "").await;
                emit_status(&events, &job.id, DownloadStatus::Downloading).await;
                continue;
            }
            Err(error) if attempt < config.max_retries => {
                attempt += 1;
                emit(
                    &events,
                    DownloadEvent::Retry {
                        id: job.id.clone(),
                        attempt,
                        error: error.to_string(),
                    },
                );
                if matches!(
                    &error,
                    DownloadError::RemoteChecksum(_) | DownloadError::Mega(_)
                ) {
                    expected_remote_checksum = None;
                    clear_integrity_artifacts(&job).await;
                }
                if !job.requires_link_resolver
                    && should_refresh_flare_solverr(&error)
                    && let Some(refresh) = flare_solverr
                {
                    let refresh_client = FlareSolverrClient::from_configuration(
                        &refresh.endpoint,
                        refresh.timeout,
                        &refresh.network,
                    );
                    if let Ok(refresh_client) = refresh_client
                        && let Ok(source) = Url::parse(job.source_url())
                        && let Ok(session) =
                            refresh_client.get_session(&source, &cancellation).await
                    {
                        job.cloudflare_session = Some(session);
                    }
                }
                // Do not hold a global slot during the backoff: other
                // downloads should run while this one waits to retry.
                drop(global_permit.take());
                if wait_before_retry(
                    retry_delay(config.retry_delay, attempt),
                    &cancellation,
                    &mut paused,
                )
                .await
                .is_err()
                {
                    let history_job = job_for_history(&job, &active_job);
                    update_history_with(history, &history_job, DownloadStatus::Paused, "").await;
                    emit_status(&events, &job.id, DownloadStatus::Paused).await;
                    return Ok(DownloadStatus::Paused);
                }
                if let Some(limits) = global_limits {
                    match acquire_global_permit(limits, &host, &cancellation, &mut paused).await {
                        Ok(Some(permit)) => global_permit = Some(permit),
                        Ok(None) => {
                            let history_job = job_for_history(&job, &active_job);
                            update_history_with(history, &history_job, DownloadStatus::Paused, "")
                                .await;
                            emit_status(&events, &job.id, DownloadStatus::Paused).await;
                            return Ok(DownloadStatus::Paused);
                        }
                        Err(error) => {
                            let history_job = job_for_history(&job, &active_job);
                            update_history_with(history, &history_job, DownloadStatus::Paused, "")
                                .await;
                            emit_status(&events, &job.id, DownloadStatus::Paused).await;
                            return Err(error);
                        }
                    }
                }
            }
            Err(error) => {
                if matches!(
                    &error,
                    DownloadError::RemoteChecksum(_) | DownloadError::Mega(_)
                ) {
                    clear_integrity_artifacts(&job).await;
                }
                let history_job = job_for_history(&job, &active_job);
                update_history_with(
                    history,
                    &history_job,
                    DownloadStatus::Failed,
                    &error.to_string(),
                )
                .await;
                emit_status(&events, &job.id, DownloadStatus::Failed).await;
                return Err(error);
            }
        }
    }
}

fn job_for_history(original: &DownloadJob, active: &DownloadJob) -> DownloadJob {
    let mut history_job = active.clone();
    history_job.source.clone_from(&original.source);
    history_job
}

fn should_refresh_flare_solverr(error: &DownloadError) -> bool {
    matches!(
        error,
        DownloadError::HttpStatus(401 | 403 | 404 | 429 | 503)
    )
}

enum TransferResult {
    Downloaded { size: u64 },
    Skipped,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
struct RemoteValidatorSidecar {
    version: u8,
    etag: Option<String>,
    last_modified: Option<String>,
    size: Option<u64>,
    checksum_algorithm: Option<String>,
    checksum_base64: Option<String>,
}

impl RemoteValidatorSidecar {
    fn checksum(&self) -> Option<RemoteChecksum> {
        let algorithm = match self
            .checksum_algorithm
            .as_deref()?
            .to_ascii_lowercase()
            .as_str()
        {
            "sha256" | "sha-256" => ChecksumAlgorithm::Sha256,
            "md5" => ChecksumAlgorithm::Md5,
            _ => return None,
        };
        let expected = base64::engine::general_purpose::STANDARD
            .decode(self.checksum_base64.as_deref()?)
            .ok()?;
        let expected_length = match algorithm {
            ChecksumAlgorithm::Sha256 => 32,
            ChecksumAlgorithm::Md5 => 16,
        };
        (expected.len() == expected_length).then_some(RemoteChecksum {
            algorithm,
            expected,
        })
    }

    fn set_checksum(&mut self, checksum: Option<&RemoteChecksum>) {
        if let Some(checksum) = checksum {
            self.checksum_algorithm = Some(checksum.algorithm.as_str().to_owned());
            self.checksum_base64 =
                Some(base64::engine::general_purpose::STANDARD.encode(&checksum.expected));
        }
    }

    fn if_range(&self) -> Option<&str> {
        self.etag
            .as_deref()
            .filter(|etag| !etag.trim_start().starts_with("W/"))
            .or(self.last_modified.as_deref())
    }

    fn matches_partial_response(
        &self,
        headers: &HeaderMap,
        total_size: u64,
        if_range_sent: bool,
        response_checksum: Option<&RemoteChecksum>,
    ) -> bool {
        if self.size.is_some_and(|size| size != total_size) {
            return false;
        }
        let response_etag = header_text(headers, "etag");
        if let Some(etag) = self.etag.as_deref() {
            match response_etag {
                Some(actual) if actual != etag => return false,
                None if !if_range_sent && self.last_modified.is_none() => return false,
                _ => {}
            }
        }
        let response_modified = header_text(headers, "last-modified");
        if let Some(last_modified) = self.last_modified.as_deref() {
            match response_modified {
                Some(actual) if actual != last_modified => return false,
                None if !if_range_sent && self.etag.is_none() => return false,
                _ => {}
            }
        }
        if let (Some(expected), Some(actual)) = (self.checksum(), response_checksum)
            && expected != *actual
        {
            return false;
        }
        true
    }

    fn from_response(
        headers: &HeaderMap,
        size: Option<u64>,
        partial_response: bool,
        previous: Option<&Self>,
        checksum: Option<&RemoteChecksum>,
    ) -> Self {
        let mut validator = if partial_response {
            previous.cloned().unwrap_or_default()
        } else {
            Self::default()
        };
        validator.version = 1;
        if let Some(etag) = header_text(headers, "etag") {
            validator.etag = Some(etag.to_owned());
        }
        if let Some(last_modified) = header_text(headers, "last-modified") {
            validator.last_modified = Some(last_modified.to_owned());
        }
        if size.is_some() {
            validator.size = size;
        }
        validator.set_checksum(checksum);
        validator
    }

    fn has_information(&self) -> bool {
        self.etag.is_some()
            || self.last_modified.is_some()
            || self.size.is_some()
            || self.checksum_algorithm.is_some()
            || self.checksum_base64.is_some()
    }
}

fn header_text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

async fn read_validator_sidecar(path: &Path) -> Option<RemoteValidatorSidecar> {
    let bytes = fs::read(path).await.ok()?;
    let validator: RemoteValidatorSidecar = serde_json::from_slice(&bytes).ok()?;
    (validator.version == 1).then_some(validator)
}

async fn write_validator_sidecar(
    path: &Path,
    validator: &RemoteValidatorSidecar,
) -> Result<(), DownloadError> {
    if !validator.has_information() {
        let _ = fs::remove_file(path).await;
        return Ok(());
    }
    let bytes =
        serde_json::to_vec(validator).map_err(|error| std::io::Error::other(error.to_string()))?;
    fs::write(path, bytes).await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn transfer_job(
    client: &Client,
    config: &DownloadConfig,
    bandwidth: &BandwidthLimiter,
    job: &DownloadJob,
    overwrite_prompt: Option<&OverwritePrompt>,
    partial_reset_done: &mut bool,
    overwrite_approved: &mut bool,
    expected_remote_checksum: &mut Option<RemoteChecksum>,
    events: &mpsc::Sender<DownloadEvent>,
    cancellation: &CancellationToken,
    paused: &mut watch::Receiver<bool>,
) -> Result<TransferResult, DownloadError> {
    let output = Path::new(&job.save_path);
    validate_target_path(output)?;
    let output_exists = fs::try_exists(output).await?;
    let mut mode = if job.overwrite_existing {
        job.overwrite_mode
    } else {
        crate::OverwriteMode::Never
    };
    if output_exists && mode == crate::OverwriteMode::Ask {
        if !*overwrite_approved && let Some(prompt) = overwrite_prompt {
            *overwrite_approved = tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Err(DownloadError::Cancelled),
                _ = paused.wait_for(|paused| *paused) => return Err(DownloadError::Paused),
                approved = prompt(job.clone()) => approved,
            };
        }
        if !*overwrite_approved {
            return Ok(TransferResult::Skipped);
        }
        mode = crate::OverwriteMode::Always;
    }
    if output_exists
        && match mode {
            crate::OverwriteMode::Never | crate::OverwriteMode::Ask => true,
            crate::OverwriteMode::Always => false,
            crate::OverwriteMode::IfRemoteNewer => {
                let Some(remote_modified) = job.remote_modified_utc else {
                    return Ok(TransferResult::Skipped);
                };
                let local_modified = fs::metadata(output).await?.modified()?;
                match date_time_to_system_time(remote_modified) {
                    Some(remote) => remote <= local_modified,
                    None => true,
                }
            }
        }
    {
        return Ok(TransferResult::Skipped);
    }
    let partial = partial_path(output);
    validate_partial_file(&partial).await?;
    if matches!(&job.source, DownloadSource::Mega(_)) {
        validate_partial_file(&suffix_path(&partial, ".encrypted")).await?;
    }
    if output_exists
        && !*partial_reset_done
        && matches!(
            mode,
            crate::OverwriteMode::Always | crate::OverwriteMode::IfRemoteNewer
        )
    {
        let _ = fs::remove_file(&partial).await;
        remove_validator_sidecar(&partial).await;
        remove_segment_artifacts(&partial).await;
        if matches!(&job.source, DownloadSource::Mega(_)) {
            let encrypted = suffix_path(&partial, ".encrypted");
            let _ = fs::remove_file(&encrypted).await;
            remove_validator_sidecar(&encrypted).await;
            remove_segment_artifacts(&encrypted).await;
        }
    }
    *partial_reset_done = true;
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).await?;
    }
    let downloaded_size = match &job.source {
        DownloadSource::Http { url } => {
            transfer_http(
                client,
                config,
                bandwidth,
                job,
                url,
                &partial,
                job.expected_size,
                expected_remote_checksum,
                events,
                cancellation,
                paused,
            )
            .await?
        }
        DownloadSource::Mega(source) => {
            let encrypted_partial = suffix_path(&partial, ".encrypted");
            let cipher_size = transfer_http(
                client,
                config,
                bandwidth,
                job,
                &source.url,
                &encrypted_partial,
                source.expected_cipher_size,
                expected_remote_checksum,
                events,
                cancellation,
                paused,
            )
            .await?;
            if source
                .expected_cipher_size
                .is_some_and(|expected| expected != cipher_size)
            {
                return Err(DownloadError::SizeMismatch {
                    received: cipher_size,
                    expected: source.expected_cipher_size.unwrap_or_default(),
                });
            }
            let encrypted_path = encrypted_partial.clone();
            let plaintext_path = partial.clone();
            let file_key = source.file_key.clone();
            let iv = source.iv.clone();
            let meta_mac = source.meta_mac.clone();
            let cancellation = cancellation.clone();
            tokio::task::spawn_blocking(move || {
                decrypt_mega_file_streaming(
                    &encrypted_path,
                    &plaintext_path,
                    &file_key,
                    &iv,
                    &meta_mac,
                    &cancellation,
                )
            })
            .await
            .map_err(|error| DownloadError::Mega(error.to_string()))??;
            let _ = fs::remove_file(&encrypted_partial).await;
            remove_validator_sidecar(&encrypted_partial).await;
            let plaintext_size = fs::metadata(&partial).await?.len();
            if let Some(expected) = job.expected_size
                && !mega_file_size_is_acceptable(config, expected, plaintext_size)
            {
                return Err(DownloadError::SizeMismatch {
                    received: plaintext_size,
                    expected,
                });
            }
            plaintext_size
        }
    };

    if let Some(expected) = job.expected_size {
        let is_mega = matches!(&job.source, DownloadSource::Mega(_));
        let acceptable_mega_size =
            is_mega && mega_file_size_is_acceptable(config, expected, downloaded_size);
        if downloaded_size != expected && !acceptable_mega_size {
            return Err(DownloadError::SizeMismatch {
                received: downloaded_size,
                expected,
            });
        }
    }
    replace_download_file(&partial, output).await?;
    remove_validator_sidecar(&partial).await;
    if matches!(&job.source, DownloadSource::Mega(_)) {
        remove_validator_sidecar(&suffix_path(&partial, ".encrypted")).await;
    }
    if let Some(modified) = job.remote_modified_utc
        && let Some(modified) = date_time_to_system_time(modified)
    {
        // The file is already committed; a timestamp the filesystem cannot
        // represent must not turn a successful download into a failure.
        let _ = std::fs::OpenOptions::new()
            .write(true)
            .open(output)
            .and_then(|file| file.set_modified(modified));
    }
    Ok(TransferResult::Downloaded {
        size: downloaded_size,
    })
}

async fn validate_partial_file(path: &Path) -> Result<(), DownloadError> {
    match fs::symlink_metadata(path).await {
        Ok(metadata) if metadata.is_file() && !is_reparse_point(&metadata) => Ok(()),
        Ok(_) => Err(DownloadError::InvalidJob(
            "partial download path is not a regular file".into(),
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[allow(clippy::too_many_arguments)]
async fn send_http_request(
    client: &Client,
    request_url: &Url,
    request_headers: HeaderMap,
    job: &DownloadJob,
    existing: u64,
    resuming: bool,
    if_range: Option<&str>,
    cancellation: &CancellationToken,
    paused: &mut watch::Receiver<bool>,
) -> Result<reqwest::Response, DownloadError> {
    let mut current_url = request_url.clone();
    let initial_origin = request_url.origin();
    let mut redirects = 0;
    loop {
        let mut headers = request_headers.clone();
        if current_url.origin() != initial_origin {
            headers.remove(AUTHORIZATION);
            headers.remove(PROXY_AUTHORIZATION);
            headers.remove(COOKIE);
        }
        if let Some(session) = &job.cloudflare_session {
            headers.remove(COOKIE);
            if !session.user_agent.trim().is_empty()
                && let Ok(user_agent) = HeaderValue::from_str(&session.user_agent)
            {
                headers.insert(USER_AGENT, user_agent);
            }
            let cookie_header = session.cookie_header(&current_url);
            if !cookie_header.is_empty() {
                let cookie = HeaderValue::from_str(&cookie_header).map_err(|_| {
                    DownloadError::InvalidJob("browser session cookie is invalid".to_owned())
                })?;
                headers.insert(COOKIE, cookie);
            }
        }

        let mut request = client
            .get(current_url.clone())
            .headers(headers)
            .header(ACCEPT_ENCODING, "identity");
        if resuming {
            request = request.header(RANGE, format!("bytes={existing}-"));
            if let Some(if_range) = if_range {
                request = request.header("if-range", if_range);
            }
        }
        let response = tokio::select! {
            _ = cancellation.cancelled() => return Err(DownloadError::Cancelled),
            _ = paused.changed() => return Err(DownloadError::Paused),
            response = tokio::time::timeout(Duration::from_secs(60), request.send()) => {
                match response {
                    Ok(Ok(response)) => response,
                    Ok(Err(_)) => return Err(DownloadError::Request("HTTP transfer request failed".to_owned())),
                    Err(_) => return Err(DownloadError::Request("HTTP response headers timed out".to_owned())),
                }
            },
        };
        if job.cloudflare_session.is_none() || !is_http_redirect(response.status()) {
            return Ok(response);
        }
        if redirects >= 10 {
            return Err(DownloadError::InvalidResponse(
                "server returned too many redirects".to_owned(),
            ));
        }
        let location = response
            .headers()
            .get(LOCATION)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| {
                DownloadError::InvalidResponse(
                    "server returned a redirect without a valid location".to_owned(),
                )
            })?;
        let mut next_url = current_url.join(location).map_err(|_| {
            DownloadError::InvalidResponse("server returned an invalid redirect URL".to_owned())
        })?;
        if !matches!(next_url.scheme(), "http" | "https") || next_url.host_str().is_none() {
            return Err(DownloadError::InvalidResponse(
                "server redirected to a non-HTTP URL".to_owned(),
            ));
        }
        if !next_url.username().is_empty() || next_url.password().is_some() {
            next_url.set_username("").map_err(|()| {
                DownloadError::InvalidResponse("redirect URL credentials are invalid".to_owned())
            })?;
            next_url.set_password(None).map_err(|()| {
                DownloadError::InvalidResponse("redirect URL credentials are invalid".to_owned())
            })?;
        }
        drop(response);
        current_url = next_url;
        redirects += 1;
    }
}

fn is_http_redirect(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::MOVED_PERMANENTLY
            | StatusCode::FOUND
            | StatusCode::SEE_OTHER
            | StatusCode::TEMPORARY_REDIRECT
            | StatusCode::PERMANENT_REDIRECT
    )
}

#[allow(clippy::too_many_arguments)]
async fn transfer_http(
    client: &Client,
    config: &DownloadConfig,
    bandwidth: &BandwidthLimiter,
    job: &DownloadJob,
    url: &str,
    partial: &Path,
    expected_size: Option<u64>,
    expected_remote_checksum: &mut Option<RemoteChecksum>,
    events: &mpsc::Sender<DownloadEvent>,
    cancellation: &CancellationToken,
    paused: &mut watch::Receiver<bool>,
) -> Result<u64, DownloadError> {
    wait_until_active(cancellation, paused).await?;
    validate_target_path(partial)?;
    validate_existing_segment_paths(partial)?;
    if let Some(parent) = partial.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).await?;
    }
    let validator_path = partial_validator_path(partial);
    validate_target_path(&validator_path)?;
    let mut existing = match fs::metadata(partial).await {
        Ok(metadata) => metadata.len(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        Err(error) => return Err(error.into()),
    };
    let mut saved_validator = if existing > 0 {
        read_validator_sidecar(&validator_path).await
    } else {
        remove_validator_sidecar(partial).await;
        None
    };
    if saved_validator
        .as_ref()
        .and_then(|validator| validator.size)
        .zip(expected_size)
        .is_some_and(|(saved_size, expected)| saved_size != expected)
    {
        fs::remove_file(partial).await?;
        remove_validator_sidecar(partial).await;
        remove_segment_artifacts(partial).await;
        existing = 0;
        saved_validator = None;
        *expected_remote_checksum = None;
    }
    if expected_size.is_some_and(|size| existing > size) {
        fs::remove_file(partial).await?;
        remove_validator_sidecar(partial).await;
        remove_segment_artifacts(partial).await;
        existing = 0;
        saved_validator = None;
        *expected_remote_checksum = None;
    }
    if config.validate_remote_checksums
        && expected_remote_checksum.is_none()
        && let Some(checksum) = saved_validator
            .as_ref()
            .and_then(RemoteValidatorSidecar::checksum)
    {
        *expected_remote_checksum = Some(checksum);
    }
    // Without a known total size we cannot prove a resumed Range response belongs to
    // the same remote representation. A validator sidecar may supply the known size
    // for a safe conditional resume; otherwise preserve legacy restart behavior.
    let resuming = existing > 0
        && (expected_size.is_some()
            || saved_validator
                .as_ref()
                .is_some_and(|value| value.size.is_some()));
    if existing == 0
        && config.segmented_downloads_enabled
        && job.cloudflare_session.is_none()
        && expected_size.is_some_and(|size| {
            AdaptiveSegmentedDownloader::calculate_segment_count(
                size,
                config.maximum_segments_per_file,
            ) > 1
        })
    {
        let (url, request_headers) = download_request_parts(url, job)?;
        let segmented = AdaptiveSegmentedDownloader::new(
            client.clone(),
            bandwidth.clone(),
            Duration::from_secs(60),
            Duration::from_secs(90),
            128 * 1024,
        );
        let request = SegmentedDownloadRequest {
            download_url: url,
            stable_identity: job.id.clone(),
            output_file: partial.to_path_buf(),
            expected_length: expected_size.unwrap_or_default(),
            maximum_segments: config.maximum_segments_per_file.clamp(1, 8),
            validate_remote_checksum: config.validate_remote_checksums,
            persistent_byte_map: config.persistent_byte_map_enabled,
            adaptive_workers: true,
            request_headers,
        };
        let progress_id = job.id.clone();
        let progress_sender = events.clone();
        let started = std::time::Instant::now();
        let segment_cancellation = CancellationToken::new();
        let watcher_token = segment_cancellation.clone();
        let watcher_cancellation = cancellation.clone();
        let mut watcher_pause = paused.clone();
        let pause_watcher = tokio::spawn(async move {
            loop {
                if watcher_cancellation.is_cancelled() || *watcher_pause.borrow() {
                    watcher_token.cancel();
                    break;
                }
                tokio::select! {
                    _ = watcher_cancellation.cancelled() => {
                        watcher_token.cancel();
                        break;
                    }
                    changed = watcher_pause.changed() => {
                        if changed.is_err() || *watcher_pause.borrow() {
                            watcher_token.cancel();
                            break;
                        }
                    }
                }
            }
        });
        let result = segmented
            .try_download(&request, &segment_cancellation, move |done, total| {
                let elapsed = started.elapsed().as_secs_f64().max(0.001);
                let rate = done as f64 / elapsed;
                let percent = if total == 0 {
                    None
                } else {
                    Some((done as f64 * 100.0 / total as f64).clamp(0.0, 100.0))
                };
                let eta = (total > done && rate > 1.0)
                    .then(|| Duration::from_secs_f64((total - done) as f64 / rate));
                let _ = progress_sender.try_send(DownloadEvent::Progress {
                    id: progress_id.clone(),
                    bytes_transferred: done,
                    total_bytes: Some(total),
                    percent,
                    bytes_per_second: rate,
                    eta,
                });
            })
            .await;
        pause_watcher.abort();
        let result = result.map_err(|error| match error {
            SegmentedDownloadError::Cancelled if *paused.borrow() => DownloadError::Paused,
            SegmentedDownloadError::Cancelled => DownloadError::Cancelled,
            SegmentedDownloadError::Checksum(error) => {
                DownloadError::RemoteChecksum(error.to_string())
            }
            other => DownloadError::Request(other.to_string()),
        })?;
        if result.completed {
            return fs::metadata(partial)
                .await
                .map(|metadata| metadata.len())
                .map_err(DownloadError::Io);
        }
    }
    let (request_url, request_headers) = download_request_parts(url, job)?;
    let if_range = if resuming {
        saved_validator
            .as_ref()
            .and_then(RemoteValidatorSidecar::if_range)
    } else {
        None
    };
    let if_range_sent = if_range.is_some();
    let response = send_http_request(
        client,
        &request_url,
        request_headers,
        job,
        existing,
        resuming,
        if_range,
        cancellation,
        paused,
    )
    .await?;
    let status = response.status();
    if status == StatusCode::RANGE_NOT_SATISFIABLE && resuming {
        let total = response
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|value| value.to_str().ok())
            .and_then(parse_unsatisfied_range);
        let response_checksum = config
            .validate_remote_checksums
            .then(|| RemoteChecksumValidator::read_for_partial_response(response.headers()))
            .flatten();
        if total.is_some_and(|total| {
            saved_validator.as_ref().is_some_and(|validator| {
                !validator.matches_partial_response(
                    response.headers(),
                    total,
                    if_range_sent,
                    response_checksum.as_ref(),
                )
            })
        }) {
            drop(response);
            fs::remove_file(partial).await?;
            remove_validator_sidecar(partial).await;
            remove_segment_artifacts(partial).await;
            *expected_remote_checksum = None;
            return Box::pin(transfer_http(
                client,
                config,
                bandwidth,
                job,
                url,
                partial,
                expected_size,
                expected_remote_checksum,
                events,
                cancellation,
                paused,
            ))
            .await;
        }
        if total.is_some_and(|total| total < existing) {
            // The partial is longer than the remote file (an overlong
            // response kept it): discard it and restart without a range, like
            // the C# does, instead of failing every retry forever.
            drop(response);
            fs::remove_file(partial).await?;
            remove_validator_sidecar(partial).await;
            remove_segment_artifacts(partial).await;
            *expected_remote_checksum = None;
            return Box::pin(transfer_http(
                client,
                config,
                bandwidth,
                job,
                url,
                partial,
                expected_size,
                expected_remote_checksum,
                events,
                cancellation,
                paused,
            ))
            .await;
        }
        if total == Some(existing) && expected_size.is_none_or(|expected| expected == existing) {
            let checksum_headers = response.headers().clone();
            let checksum = checksum_for_complete_partial(&checksum_headers)
                .or_else(|| expected_remote_checksum.clone());
            if config.validate_remote_checksums
                && let Some(checksum) = checksum
            {
                match RemoteChecksumValidator::validate_file(partial, &checksum).await {
                    Ok(()) => {}
                    Err(RemoteChecksumMismatch::Mismatch { .. }) => {
                        drop(response);
                        fs::remove_file(partial).await?;
                        remove_validator_sidecar(partial).await;
                        remove_segment_artifacts(partial).await;
                        *expected_remote_checksum = None;
                        return Box::pin(transfer_http(
                            client,
                            config,
                            bandwidth,
                            job,
                            url,
                            partial,
                            expected_size,
                            expected_remote_checksum,
                            events,
                            cancellation,
                            paused,
                        ))
                        .await;
                    }
                    Err(error) => {
                        return Err(DownloadError::RemoteChecksum(error.to_string()));
                    }
                }
            }
            return Ok(existing);
        }
        return Err(DownloadError::InvalidResponse(
            "server rejected a partial range that is not complete".to_owned(),
        ));
    }
    if !status.is_success() {
        return Err(DownloadError::HttpStatus(status.as_u16()));
    }
    if response
        .headers()
        .get(CONTENT_ENCODING)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|encoding| !encoding.eq_ignore_ascii_case("identity"))
    {
        return Err(DownloadError::InvalidResponse(
            "server returned an encoded representation".to_owned(),
        ));
    }
    if matches!(status, StatusCode::NO_CONTENT | StatusCode::RESET_CONTENT) {
        return Err(DownloadError::InvalidResponse(
            "server returned no file content".to_owned(),
        ));
    }
    if let Some(content_type) = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        && is_interstitial_media_type(content_type, Path::new(&job.save_path))
    {
        return Err(DownloadError::InvalidResponse(format!(
            "server returned an interstitial media type: {}",
            content_type.split(';').next().unwrap_or_default().trim()
        )));
    }
    let append = status == StatusCode::PARTIAL_CONTENT && resuming;
    let mut total_size = expected_size;
    if status == StatusCode::PARTIAL_CONTENT {
        let range = response
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|value| value.to_str().ok())
            .and_then(parse_content_range)
            .ok_or_else(|| {
                DownloadError::InvalidResponse("invalid Content-Range header".to_owned())
            })?;
        let (from, to, total) = range;
        let expected_from = if append { existing } else { 0 };
        let range_length = to
            .checked_sub(from)
            .and_then(|length| length.checked_add(1));
        if from != expected_from
            || range_length.is_none()
            || to.checked_add(1) != Some(total)
            || response
                .content_length()
                .is_some_and(|content_length| Some(content_length) != range_length)
        {
            return Err(DownloadError::InvalidResponse(
                "inconsistent Content-Range header".to_owned(),
            ));
        }
        let response_checksum = config
            .validate_remote_checksums
            .then(|| RemoteChecksumValidator::read_for_partial_response(response.headers()))
            .flatten();
        if append
            && saved_validator.as_ref().is_some_and(|validator| {
                !validator.matches_partial_response(
                    response.headers(),
                    total,
                    if_range_sent,
                    response_checksum.as_ref(),
                )
            })
        {
            drop(response);
            fs::remove_file(partial).await?;
            remove_validator_sidecar(partial).await;
            remove_segment_artifacts(partial).await;
            *expected_remote_checksum = None;
            return Box::pin(transfer_http(
                client,
                config,
                bandwidth,
                job,
                url,
                partial,
                expected_size,
                expected_remote_checksum,
                events,
                cancellation,
                paused,
            ))
            .await;
        }
        if expected_size.is_some_and(|expected| expected != total) {
            return Err(DownloadError::SizeMismatch {
                received: total,
                expected: expected_size.unwrap_or_default(),
            });
        }
        total_size = Some(total);
    } else if let Some(length) = response.content_length() {
        let total = if append {
            existing.saturating_add(length)
        } else {
            length
        };
        if expected_size.is_some_and(|expected| expected != total) {
            return Err(DownloadError::SizeMismatch {
                received: total,
                expected: expected_size.unwrap_or_default(),
            });
        }
        total_size = Some(total);
    }
    let response_headers = response.headers().clone();
    // A Content-MD5 on a 206 response describes only the selected range,
    // not the whole representation, so it must not be used to validate
    // the assembled file (mirrors the C# `includeContentMd5` rule and
    // the segmented downloader).
    let response_checksum = if status == StatusCode::PARTIAL_CONTENT {
        RemoteChecksumValidator::read_for_partial_response(&response_headers)
    } else {
        RemoteChecksumValidator::read(&response_headers)
    };
    if config.validate_remote_checksums {
        // Mirror the C# `_expectedRemoteChecksum` handling: a full response
        // replaces the remembered checksum (including clearing it when the
        // response carries none); a partial response replaces it only when
        // it carries one. Validation below uses the remembered
        // value, so a change of the remote representation between attempts
        // is detected instead of silently mixing old and new bytes.
        if status == StatusCode::PARTIAL_CONTENT {
            if response_checksum.is_some() {
                *expected_remote_checksum = response_checksum.clone();
            }
        } else {
            *expected_remote_checksum = response_checksum.clone();
        }
    }
    let remote_checksum = if config.validate_remote_checksums {
        expected_remote_checksum.clone()
    } else {
        None
    };
    let validator = RemoteValidatorSidecar::from_response(
        &response_headers,
        total_size.or(expected_size),
        status == StatusCode::PARTIAL_CONTENT,
        saved_validator.as_ref(),
        response_checksum.as_ref(),
    );
    let mut destination = OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(partial)
        .await?;
    // Persist the validator only after the partial was opened/truncated: if
    // the open fails, a sidecar describing the new response would make the
    // next retry resume on top of the old representation's bytes.
    write_validator_sidecar(&validator_path, &validator).await?;
    let resume_base = if append { existing } else { 0 };
    let mut transferred = resume_base;
    let started = Instant::now();
    let mut response = response;
    loop {
        wait_until_active(cancellation, paused).await?;
        let chunk = tokio::select! {
            _ = cancellation.cancelled() => {
                let _ = destination.flush().await;
                return Err(DownloadError::Cancelled);
            }
            changed = paused.changed() => {
                let _ = destination.flush().await;
                let _ = changed;
                return Err(DownloadError::Paused);
            }
            chunk = tokio::time::timeout(Duration::from_secs(90), response.chunk()) => {
                match chunk {
                    Ok(Ok(chunk)) => chunk,
                    Ok(Err(_)) => return Err(DownloadError::Request("HTTP response body failed".to_owned())),
                    Err(_) => return Err(DownloadError::Request("HTTP response body stalled".to_owned())),
                }
            },
        };
        let Some(chunk) = chunk else {
            break;
        };
        tokio::select! {
            _ = cancellation.cancelled() => {
                let _ = destination.flush().await;
                return Err(DownloadError::Cancelled);
            }
            changed = paused.changed() => {
                let _ = destination.flush().await;
                let _ = changed;
                return Err(DownloadError::Paused);
            }
            result = bandwidth.throttle(chunk.len(), Some(cancellation)) => {
                result.map_err(|_| DownloadError::Cancelled)?;
            }
        }
        destination.write_all(&chunk).await?;
        transferred = transferred.saturating_add(chunk.len() as u64);
        let elapsed = started.elapsed().as_secs_f64().max(0.001);
        let rate = transferred.saturating_sub(resume_base) as f64 / elapsed;
        let percent = total_size.map(|total| {
            if total == 0 {
                100.0
            } else {
                (transferred as f64 * 100.0 / total as f64).clamp(0.0, 100.0)
            }
        });
        let eta = total_size
            .filter(|total| *total > transferred && rate > 1.0)
            .map(|total| Duration::from_secs_f64((total - transferred) as f64 / rate));
        emit(
            events,
            DownloadEvent::Progress {
                id: job.id.clone(),
                bytes_transferred: transferred,
                total_bytes: total_size,
                percent,
                bytes_per_second: rate,
                eta,
            },
        );
    }
    destination.flush().await?;
    destination.sync_all().await?;
    drop(destination);
    if let Some(expected) = total_size
        && transferred != expected
    {
        return Err(DownloadError::SizeMismatch {
            received: transferred,
            expected,
        });
    }
    if let Some(checksum) = remote_checksum {
        match RemoteChecksumValidator::validate_file(partial, &checksum).await {
            Ok(()) => {}
            Err(RemoteChecksumMismatch::Mismatch { .. }) if append => {
                fs::remove_file(partial).await?;
                remove_validator_sidecar(partial).await;
                remove_segment_artifacts(partial).await;
                *expected_remote_checksum = None;
                return Box::pin(transfer_http(
                    client,
                    config,
                    bandwidth,
                    job,
                    url,
                    partial,
                    expected_size,
                    expected_remote_checksum,
                    events,
                    cancellation,
                    paused,
                ))
                .await;
            }
            Err(error) => return Err(DownloadError::RemoteChecksum(error.to_string())),
        }
    }
    Ok(transferred)
}

fn checksum_for_complete_partial(headers: &HeaderMap) -> Option<cfb_net::RemoteChecksum> {
    RemoteChecksumValidator::read_for_partial_response(headers)
}

fn parse_content_range(value: &str) -> Option<(u64, u64, u64)> {
    let (unit, range) = value.split_once(' ')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (span, total) = range.split_once('/')?;
    let (from, to) = span.split_once('-')?;
    Some((from.parse().ok()?, to.parse().ok()?, total.parse().ok()?))
}

fn decrypt_mega_file_streaming(
    ciphertext_path: &Path,
    plaintext_path: &Path,
    file_key: &[u8],
    iv: &[u8],
    expected_meta_mac: &[u8],
    cancellation: &CancellationToken,
) -> Result<(), DownloadError> {
    if file_key.len() != 16 || iv.len() != 8 || expected_meta_mac.len() != 8 {
        return Err(DownloadError::Mega(
            "MEGA decryption key, IV, or MAC has an invalid length".to_owned(),
        ));
    }
    let mut input = File::open(ciphertext_path)?;
    let input_size = input.metadata()?.len();
    let mut output = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(plaintext_path)?;
    if input_size == 0 {
        output.flush()?;
        output.sync_all()?;
        return Ok(());
    }

    let cipher =
        Aes128::new_from_slice(file_key).map_err(|error| DownloadError::Mega(error.to_string()))?;
    let chunk_positions = mega_chunk_positions(input_size);
    let mut chunk_position_index = 0_usize;
    let mut file_mac = [0_u8; 16];
    let mut chunk_mac = [0_u8; 16];
    let mut counter = 0_u64;
    let mut position = 0_u64;
    while position < input_size {
        if cancellation.is_cancelled() {
            return Err(DownloadError::Cancelled);
        }
        let block_length = usize::try_from((input_size - position).min(16))
            .map_err(|error| DownloadError::Mega(error.to_string()))?;
        if chunk_positions.get(chunk_position_index) == Some(&position) {
            if position != 0 {
                update_mega_file_mac(&mut file_mac, &chunk_mac, file_key)?;
            }
            chunk_mac[..8].copy_from_slice(iv);
            chunk_mac[8..].copy_from_slice(iv);
            chunk_position_index += 1;
        }
        let mut encrypted = [0_u8; 16];
        input.read_exact(&mut encrypted[..block_length])?;
        let mut counter_block = [0_u8; 16];
        counter_block[..8].copy_from_slice(iv);
        counter_block[8..].copy_from_slice(&counter.to_be_bytes());
        counter = counter.wrapping_add(1);
        let mut counter_block = Block::<Aes128>::clone_from_slice(&counter_block);
        cipher.encrypt_block(&mut counter_block);
        let mut plaintext = [0_u8; 16];
        for index in 0..block_length {
            plaintext[index] = encrypted[index] ^ counter_block[index];
            chunk_mac[index] ^= plaintext[index];
        }
        output.write_all(&plaintext[..block_length])?;
        let encrypted_mac = mega_client::crypto::aes_cbc_encrypt(&chunk_mac, file_key, &[0; 16])
            .map_err(|error| DownloadError::Mega(error.to_string()))?;
        chunk_mac.copy_from_slice(&encrypted_mac);
        position += block_length as u64;
    }
    update_mega_file_mac(&mut file_mac, &chunk_mac, file_key)?;
    let actual_meta_mac = [
        file_mac[0] ^ file_mac[4],
        file_mac[1] ^ file_mac[5],
        file_mac[2] ^ file_mac[6],
        file_mac[3] ^ file_mac[7],
        file_mac[8] ^ file_mac[12],
        file_mac[9] ^ file_mac[13],
        file_mac[10] ^ file_mac[14],
        file_mac[11] ^ file_mac[15],
    ];
    if !meta_mac_matches(&actual_meta_mac, expected_meta_mac) {
        return Err(DownloadError::Mega(
            "MEGA file checksum validation failed".to_owned(),
        ));
    }
    output.flush()?;
    output.sync_all()?;
    Ok(())
}

/// Compares the MEGA meta-MAC without short-circuiting on the first
/// differing byte; the ciphertext is server-controlled.
fn meta_mac_matches(actual: &[u8; 8], expected: &[u8]) -> bool {
    actual.len() == expected.len()
        && actual
            .iter()
            .zip(expected)
            .fold(0_u8, |acc, (left, right)| acc | (left ^ right))
            == 0
}

fn update_mega_file_mac(
    file_mac: &mut [u8; 16],
    chunk_mac: &[u8; 16],
    file_key: &[u8],
) -> Result<(), DownloadError> {
    for (file_byte, chunk_byte) in file_mac.iter_mut().zip(chunk_mac) {
        *file_byte ^= chunk_byte;
    }
    let encrypted = mega_client::crypto::aes_cbc_encrypt(file_mac, file_key, &[0; 16])
        .map_err(|error| DownloadError::Mega(error.to_string()))?;
    file_mac.copy_from_slice(&encrypted);
    Ok(())
}

fn mega_chunk_positions(size: u64) -> Vec<u64> {
    let mut positions = vec![0_u64];
    let mut chunk_start = 0_u64;
    for index in 1..=8_u64 {
        let step = index * 131_072;
        if chunk_start >= size.saturating_sub(step) {
            break;
        }
        chunk_start += step;
        positions.push(chunk_start);
    }
    while chunk_start.saturating_add(1_048_576) < size {
        chunk_start += 1_048_576;
        positions.push(chunk_start);
    }
    positions
}

async fn clear_integrity_artifacts(job: &DownloadJob) {
    let partial = partial_path(Path::new(&job.save_path));
    let _ = fs::remove_file(&partial).await;
    remove_validator_sidecar(&partial).await;
    remove_segment_artifacts(&partial).await;
    if matches!(&job.source, DownloadSource::Mega(_)) {
        let encrypted = suffix_path(&partial, ".encrypted");
        let _ = fs::remove_file(&encrypted).await;
        remove_validator_sidecar(&encrypted).await;
        remove_segment_artifacts(&encrypted).await;
    }
}

fn parse_unsatisfied_range(value: &str) -> Option<u64> {
    let (unit, total) = value.split_once(' ')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (range, total) = total.split_once('/')?;
    if range != "*" {
        return None;
    }
    total.parse().ok()
}

async fn calculate_and_verify_sha256(
    config: &DownloadConfig,
    manifest: Option<Arc<ChecksumManifestStore>>,
    job: &DownloadJob,
) -> Result<(String, Option<String>), DownloadError> {
    let output = PathBuf::from(&job.save_path);
    let mut digest = String::new();
    if job.expected_sha256.is_some() || config.record_sha256 {
        match RemoteChecksumValidator::calculate_sha256(&output).await {
            Ok(value) => digest = value,
            Err(error) if job.expected_sha256.is_some() => {
                return Err(DownloadError::Io(error));
            }
            Err(_) => {}
        }
    }
    if job
        .expected_sha256
        .as_ref()
        .is_some_and(|expected| !digest.eq_ignore_ascii_case(expected))
    {
        return Err(DownloadError::Sha256Mismatch);
    }
    let mut manifest_warning = None;
    if config.record_sha256
        && let Some(manifest) = manifest
    {
        match tokio::task::spawn_blocking(move || manifest.record_file(&output)).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => {
                manifest_warning = Some(format!("Checksum manifest not updated: {error}"));
            }
            Err(error) => {
                manifest_warning = Some(format!("Checksum manifest task failed: {error}"));
            }
        }
    }
    Ok((digest, manifest_warning))
}

async fn update_history_with(
    history: Option<&DownloadHistoryStore>,
    job: &DownloadJob,
    status: DownloadStatus,
    error: &str,
) {
    let Some(history) = history else {
        return;
    };
    let mut entry = job.history_entry();
    entry.status = status;
    entry.error = error.to_owned();
    let partial = partial_bytes_path(job);
    if let Ok(metadata) = fs::metadata(&partial).await {
        entry.bytes_on_disk = metadata.len();
    } else if let Ok(metadata) = fs::metadata(&job.save_path).await {
        entry.bytes_on_disk = metadata.len();
    }
    let _ = history.upsert(&entry).await;
}

fn partial_bytes_path(job: &DownloadJob) -> PathBuf {
    let partial = partial_path(Path::new(&job.save_path));
    if matches!(&job.source, DownloadSource::Mega(_)) {
        suffix_path(&partial, ".encrypted")
    } else {
        partial
    }
}

async fn wait_until_active(
    cancellation: &CancellationToken,
    paused: &mut watch::Receiver<bool>,
) -> Result<(), DownloadError> {
    loop {
        if cancellation.is_cancelled() {
            return Err(DownloadError::Cancelled);
        }
        if !*paused.borrow() {
            return Ok(());
        }
        tokio::select! {
            _ = cancellation.cancelled() => return Err(DownloadError::Cancelled),
            changed = paused.changed() => {
                if changed.is_err() {
                    return Err(DownloadError::Cancelled);
                }
            }
        }
    }
}

async fn wait_before_retry(
    delay: Duration,
    cancellation: &CancellationToken,
    paused: &mut watch::Receiver<bool>,
) -> Result<(), DownloadError> {
    let until = Instant::now() + delay;
    loop {
        wait_until_active(cancellation, paused).await?;
        let remaining = until.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(());
        }
        tokio::select! {
            _ = cancellation.cancelled() => return Err(DownloadError::Cancelled),
            _ = tokio::time::sleep(remaining) => return Ok(()),
            changed = paused.changed() => {
                if changed.is_err() {
                    return Err(DownloadError::Cancelled);
                }
            }
        }
    }
}

fn retry_delay(base: Duration, attempt: u32) -> Duration {
    // C# floors the configured delay at one second.
    let base = base.max(Duration::from_secs(1));
    let multiplier = 1_u128 << attempt.min(5);
    let jitter_seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.subsec_nanos() as u64);
    let jitter_percent = (jitter_seed % 21) as i16 - 10;
    let scaled_nanos = base
        .as_nanos()
        .saturating_mul(multiplier)
        .saturating_mul((100 + jitter_percent) as u128)
        / 100;
    Duration::from_nanos(
        u64::try_from(scaled_nanos.min(Duration::from_secs(30).as_nanos())).unwrap_or(u64::MAX),
    )
}

fn emit(events: &mpsc::Sender<DownloadEvent>, event: DownloadEvent) {
    let _ = events.try_send(event);
}

async fn emit_status(events: &mpsc::Sender<DownloadEvent>, id: &str, status: DownloadStatus) {
    let _ = events
        .send(DownloadEvent::StatusChanged {
            id: id.to_owned(),
            status,
        })
        .await;
}

fn partial_path(output: &Path) -> PathBuf {
    suffix_path(output, ".part")
}

fn partial_validator_path(partial: &Path) -> PathBuf {
    suffix_path(partial, ".validator.json")
}

async fn remove_validator_sidecar(partial: &Path) {
    let _ = fs::remove_file(partial_validator_path(partial)).await;
}

async fn remove_segment_artifacts(partial: &Path) {
    let Some(directory) = partial.parent() else {
        return;
    };
    for suffix in [".segments.json", ".segments.json.tmp", ".assembling"] {
        let _ = fs::remove_file(suffix_path(partial, suffix)).await;
    }
    let Some(file_name) = partial.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    let prefix = format!("{file_name}.segment.");
    let mut entries = match fs::read_dir(directory).await {
        Ok(entries) => entries,
        Err(_) => return,
    };
    loop {
        match entries.next_entry().await {
            Ok(Some(entry)) => {
                if entry
                    .file_name()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .starts_with(&prefix.to_ascii_lowercase())
                {
                    let _ = fs::remove_file(entry.path()).await;
                }
            }
            Ok(None) | Err(_) => return,
        }
    }
}

fn suffix_path(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

async fn replace_download_file(source: &Path, destination: &Path) -> Result<(), std::io::Error> {
    fs::rename(source, destination).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::{
        Mock, MockServer, Request, Respond, ResponseTemplate,
        matchers::{header, method, path},
    };

    #[test]
    fn disabling_mega_size_check_does_not_apply_the_legacy_minimum_ratio() {
        let config = DownloadConfig {
            check_downloaded_file_size: false,
            check_file_size_error: 0.9,
            ..DownloadConfig::default()
        };
        assert!(mega_file_size_is_acceptable(&config, 1000, 100));

        let checked = DownloadConfig {
            check_downloaded_file_size: true,
            ..config
        };
        assert!(!mega_file_size_is_acceptable(&checked, 1000, 100));
        assert!(mega_file_size_is_acceptable(&checked, 1000, 900));
    }

    #[test]
    fn http_416_checksum_ignores_content_md5_from_the_error_response() {
        let mut headers = HeaderMap::new();
        let content_md5 = HeaderValue::from_static("AAAAAAAAAAAAAAAAAAAAAA==");
        headers.insert(
            reqwest::header::HeaderName::from_static("content-md5"),
            content_md5,
        );

        assert!(checksum_for_complete_partial(&headers).is_none());
    }
    use mega_client::download::{decrypt_download_data, encrypt_download_data};

    #[test]
    fn streaming_mega_decryption_matches_the_reference_across_chunk_boundaries() {
        let directory = tempfile::tempdir()
            .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
        let plaintext: Vec<u8> = (0_usize..2_500_019)
            .map(|index| (index.wrapping_mul(31) % 251) as u8)
            .collect();
        let key = [7_u8; 16];
        let iv = [9_u8; 8];
        let encrypted = encrypt_download_data(&plaintext, &key, &iv)
            .unwrap_or_else(|error| panic!("fixture should encrypt: {error}"));
        let ciphertext_path = directory.path().join("cipher");
        let plaintext_path = directory.path().join("plain");
        std::fs::write(&ciphertext_path, &encrypted.ciphertext)
            .unwrap_or_else(|error| panic!("ciphertext fixture should be written: {error}"));
        let expected = decrypt_download_data(&encrypted.ciphertext, &key, &iv, &encrypted.meta_mac)
            .unwrap_or_else(|error| panic!("reference decryption should succeed: {error}"));

        let result = decrypt_mega_file_streaming(
            &ciphertext_path,
            &plaintext_path,
            &key,
            &iv,
            &encrypted.meta_mac,
            &CancellationToken::new(),
        );

        assert!(result.is_ok());
        assert_eq!(
            std::fs::read(plaintext_path)
                .unwrap_or_else(|error| panic!("plaintext should be readable: {error}")),
            expected
        );
    }

    #[test]
    fn streaming_mega_decryption_stops_when_cancelled() {
        let directory = tempfile::tempdir()
            .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
        let input = directory.path().join("cipher");
        let output = directory.path().join("plain");
        std::fs::write(&input, [1_u8; 128])
            .unwrap_or_else(|error| panic!("ciphertext fixture should be written: {error}"));
        let cancellation = CancellationToken::new();
        cancellation.cancel();

        let result =
            decrypt_mega_file_streaming(&input, &output, &[7; 16], &[9; 8], &[0; 8], &cancellation);

        assert!(matches!(result, Err(DownloadError::Cancelled)));
    }

    #[test]
    fn retry_delay_applies_exponential_attempt_offset_and_bounded_jitter() {
        let base = Duration::from_secs(10);

        let delay = retry_delay(base, 1);

        assert!((Duration::from_secs(18)..=Duration::from_secs(22)).contains(&delay));
        assert!(retry_delay(base, 6) <= Duration::from_secs(30));
    }

    #[test]
    fn destination_validation_rejects_ads_and_trailing_dot_components() {
        let root = std::env::temp_dir();
        for unsafe_name in ["stream.bin:secret", "trailing.bin.", "aux.txt"] {
            let result = validate_target_path(&root.join(unsafe_name));
            assert!(matches!(result, Err(DownloadError::InvalidJob(_))));
        }
    }

    #[cfg(unix)]
    #[test]
    fn unix_destination_validation_allows_a_symlinked_parent() {
        let directory = tempfile::tempdir()
            .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
        let real = directory.path().join("real");
        let linked = directory.path().join("linked");
        std::fs::create_dir(&real)
            .unwrap_or_else(|error| panic!("target directory should be created: {error}"));
        std::os::unix::fs::symlink(&real, &linked)
            .unwrap_or_else(|error| panic!("directory symlink should be created: {error}"));

        let result = validate_target_path(&linked.join("file.bin"));

        assert!(result.is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn destination_validation_rejects_reparse_points_on_partial_artifacts() {
        let directory = tempfile::tempdir()
            .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
        let output = directory.path().join("file.bin");
        let outside = directory.path().join("outside");
        std::fs::write(&outside, b"outside")
            .unwrap_or_else(|error| panic!("outside fixture should be written: {error}"));
        let partial = suffix_path(&output, ".part");
        std::os::unix::fs::symlink(&outside, &partial)
            .unwrap_or_else(|error| panic!("partial symlink should be created: {error}"));
        let job = DownloadJob::http(
            "partial-link",
            "file.bin",
            "https://example.test/a",
            &output,
            None,
        );
        assert!(matches!(
            validate_jobs(std::slice::from_ref(&job)),
            Err(DownloadError::InvalidJob(_))
        ));

        std::fs::remove_file(&partial)
            .unwrap_or_else(|error| panic!("partial symlink should be removed: {error}"));
        let segment = suffix_path(&partial, ".segment.0");
        std::os::unix::fs::symlink(&outside, &segment)
            .unwrap_or_else(|error| panic!("segment symlink should be created: {error}"));
        assert!(matches!(
            validate_jobs(&[job]),
            Err(DownloadError::InvalidJob(_))
        ));
    }

    #[cfg(windows)]
    #[test]
    fn destination_validation_rejects_windows_reparse_points_on_partial_artifacts() {
        let directory = tempfile::tempdir()
            .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
        let output = directory.path().join("file.bin");
        let outside = directory.path().join("outside");
        std::fs::write(&outside, b"outside")
            .unwrap_or_else(|error| panic!("outside fixture should be written: {error}"));
        let partial = suffix_path(&output, ".part");
        if std::os::windows::fs::symlink_file(&outside, &partial).is_err() {
            return;
        }
        let job = DownloadJob::http(
            "partial-link",
            "file.bin",
            "https://example.test/a",
            &output,
            None,
        );
        assert!(matches!(
            validate_jobs(std::slice::from_ref(&job)),
            Err(DownloadError::InvalidJob(_))
        ));
        std::fs::remove_file(&partial)
            .unwrap_or_else(|error| panic!("partial symlink should be removed: {error}"));
        let segment = suffix_path(&partial, ".segment.0");
        std::os::windows::fs::symlink_file(&outside, &segment)
            .unwrap_or_else(|error| panic!("segment symlink should be created: {error}"));
        assert!(matches!(
            validate_jobs(std::slice::from_ref(&job)),
            Err(DownloadError::InvalidJob(_))
        ));
        std::fs::remove_file(&segment)
            .unwrap_or_else(|error| panic!("segment symlink should be removed: {error}"));
        // NTFS is case-insensitive: an uppercased sidecar name must be
        // validated too.
        let upper_segment = suffix_path(&partial, ".SEGMENT.0");
        std::os::windows::fs::symlink_file(&outside, &upper_segment)
            .unwrap_or_else(|error| panic!("uppercase segment symlink should be created: {error}"));
        assert!(matches!(
            validate_jobs(&[job]),
            Err(DownloadError::InvalidJob(_))
        ));
    }

    #[test]
    fn mega_integrity_cleanup_removes_encrypted_segment_sidecars() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap_or_else(|error| panic!("test runtime should be created: {error}"));
        runtime.block_on(async {
            let directory = tempfile::tempdir()
                .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
            let output = directory.path().join("mega.bin");
            let encrypted = suffix_path(&partial_path(&output), ".encrypted");
            let segment = suffix_path(&encrypted, ".segment.0");
            let map = suffix_path(&encrypted, ".segments.json");
            std::fs::write(&segment, b"bad segment")
                .unwrap_or_else(|error| panic!("segment fixture should be written: {error}"));
            std::fs::write(&map, b"bad map")
                .unwrap_or_else(|error| panic!("map fixture should be written: {error}"));
            let job = DownloadJob::mega(
                "cleanup",
                "mega.bin",
                crate::MegaDownloadSource {
                    url: "https://mega.example/file".to_owned(),
                    file_key: vec![0; 16],
                    iv: vec![0; 8],
                    meta_mac: vec![0; 8],
                    expected_cipher_size: None,
                },
                &output,
                None,
            );

            clear_integrity_artifacts(&job).await;

            assert!(!segment.exists());
            assert!(!map.exists());
        });
    }

    #[test]
    fn retry_backoff_has_a_one_second_floor() {
        assert!(retry_delay(Duration::ZERO, 0) >= Duration::from_millis(900));
        assert!(retry_delay(Duration::ZERO, 1) >= Duration::from_millis(1800));
    }

    #[cfg(windows)]
    #[test]
    fn mixed_separators_are_the_same_windows_path() {
        let first = DownloadJob::http(
            "a",
            "a.bin",
            "https://example.test/a",
            "C:/tmp/x/a.bin",
            None,
        );
        let second = DownloadJob::http(
            "b",
            "a.bin",
            "https://example.test/b",
            r"C:\tmp\x\a.bin",
            None,
        );
        assert!(matches!(
            validate_jobs(&[first, second]),
            Err(DownloadError::InvalidJob(_))
        ));
    }

    #[test]
    fn existing_directory_is_rejected_as_a_download_destination()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let destination = root.path().join("report.bin");
        std::fs::create_dir(&destination)?;
        let job = DownloadJob::http(
            "job",
            "report.bin",
            "https://example.test/report.bin",
            &destination,
            Some(10),
        );
        assert!(matches!(
            validate_jobs(&[job]),
            Err(DownloadError::InvalidJob(_))
        ));
        Ok(())
    }

    #[test]
    fn artifact_path_validation_rejects_each_known_collision_suffix() {
        let root = std::env::temp_dir();
        for suffix in [
            ".part",
            ".part.assembling",
            ".part.segments.json",
            ".part.validator.json",
            ".part.segment.anything",
        ] {
            let first = DownloadJob::http(
                "first",
                "file",
                "https://example.test/a",
                root.join("file"),
                None,
            );
            let second = DownloadJob::http(
                "second",
                "artifact",
                "https://example.test/b",
                root.join(format!("file{suffix}")),
                None,
            );
            assert!(matches!(
                validate_jobs(&[first, second]),
                Err(DownloadError::InvalidJob(_))
            ));
        }
    }

    #[tokio::test]
    async fn download_replace_does_not_depend_on_a_stale_backup() {
        let directory = tempfile::tempdir()
            .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
        let source = directory.path().join("file.part");
        let destination = directory.path().join("file");
        let stale_backup = suffix_path(&destination, ".download-backup");
        std::fs::write(&source, b"new file")
            .unwrap_or_else(|error| panic!("temporary download should be written: {error}"));
        std::fs::write(&destination, b"old file")
            .unwrap_or_else(|error| panic!("existing destination should be written: {error}"));
        std::fs::create_dir(&stale_backup)
            .unwrap_or_else(|error| panic!("stale backup directory should be created: {error}"));

        let result = replace_download_file(&source, &destination).await;

        assert!(result.is_ok(), "{result:?}");
        assert_eq!(
            std::fs::read(&destination)
                .unwrap_or_else(|error| panic!("replaced download should be readable: {error}")),
            b"new file"
        );
    }

    #[test]
    fn cancellation_disables_the_ready_cancellation_select_branch() {
        let cancellation = CancellationToken::new();
        assert!(cancellation_wait_enabled(&cancellation));

        cancellation.cancel();

        assert!(!cancellation_wait_enabled(&cancellation));
    }

    #[tokio::test]
    async fn manager_retries_transient_http_errors_twice_then_succeeds() {
        // B1: two retry attempts (transient failure, then success on 3rd request).
        let server = MockServer::start().await;
        let responder = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        struct Flaky {
            calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        }
        impl Respond for Flaky {
            fn respond(&self, _request: &Request) -> ResponseTemplate {
                let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if n < 2 {
                    ResponseTemplate::new(503)
                } else {
                    ResponseTemplate::new(200).set_body_bytes(b"ok".to_vec())
                }
            }
        }
        Mock::given(method("GET"))
            .and(path("/flaky"))
            .respond_with(Flaky {
                calls: responder.clone(),
            })
            .expect(3)
            .mount(&server)
            .await;
        let directory =
            tempfile::tempdir().unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let output = directory.path().join("flaky.bin");
        let job = DownloadJob::http(
            "flaky",
            "flaky.bin",
            format!("{}/flaky", server.uri()),
            &output,
            Some(2),
        );
        let config = DownloadConfig {
            max_retries: 2,
            retry_delay: Duration::ZERO,
            ..DownloadConfig::default()
        };
        let manager = DownloadManager::new(config, None);
        let (events, mut receiver) = mpsc::channel(64);

        let report = manager
            .run(vec![job], events)
            .await
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));

        assert_eq!(report.completed, 1);
        assert_eq!(report.failed, 0);
        assert_eq!(
            tokio::fs::read(&output)
                .await
                .unwrap_or_else(|error| panic!("unexpected error: {error}")),
            b"ok"
        );
        let retries: Vec<u32> = std::iter::from_fn(|| receiver.try_recv().ok())
            .filter_map(|event| match event {
                DownloadEvent::Retry { attempt, .. } => Some(attempt),
                _ => None,
            })
            .collect();
        assert_eq!(retries, vec![1, 2]);
        assert_eq!(responder.load(std::sync::atomic::Ordering::SeqCst), 3);
        server.verify().await;
    }

    #[tokio::test]
    async fn unknown_size_resume_restarts_when_remote_representation_changed() {
        // B1: remote response changed + restart after interrupted transfer.
        // A stale partial from a previous representation must not be mixed with
        // bytes from a different representation when size is unknown.
        let server = MockServer::start().await;
        // If code incorrectly resumes with Range, server would return a tail that
        // produces a mixed/corrupted file. The safe behavior is to restart.
        Mock::given(method("GET"))
            .and(path("/changed"))
            .and(header("range", "bytes=5-"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", "bytes 5-9/10")
                    .set_body_bytes(b"ZZZZZ".to_vec()),
            )
            .expect(0)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/changed"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"YYYYYZZZZZ".to_vec()))
            .expect(1)
            .mount(&server)
            .await;
        let directory =
            tempfile::tempdir().unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let output = directory.path().join("changed.bin");
        // Partial left from an older representation ("AAAAAXXXXX").
        std::fs::write(output.with_file_name("changed.bin.part"), b"AAAAA")
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let job = DownloadJob::http(
            "changed",
            "changed.bin",
            format!("{}/changed", server.uri()),
            &output,
            None,
        );
        let config = DownloadConfig {
            max_retries: 0,
            ..DownloadConfig::default()
        };
        let manager = DownloadManager::new(config, None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager
            .run(vec![job], events)
            .await
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));

        assert_eq!(report.completed, 1);
        // Must be the full new representation, not "AAAAAZZZZZ".
        assert_eq!(
            tokio::fs::read(&output)
                .await
                .unwrap_or_else(|error| panic!("unexpected error: {error}")),
            b"YYYYYZZZZZ"
        );
        server.verify().await;
    }

    #[tokio::test]
    async fn restarted_run_resumes_partial_after_pause_using_range() {
        // B1: restart after pause (new manager run resumes existing .part).
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/resume-after-restart"))
            .and(header("range", "bytes=5-"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", "bytes 5-9/10")
                    .set_body_bytes(b"ZZZZZ".to_vec()),
            )
            .expect(1)
            .mount(&server)
            .await;
        let directory =
            tempfile::tempdir().unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let output = directory.path().join("resume.bin");
        std::fs::write(output.with_file_name("resume.bin.part"), b"AAAAA")
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let job = DownloadJob::http(
            "resume-restart",
            "resume.bin",
            format!("{}/resume-after-restart", server.uri()),
            &output,
            Some(10),
        );
        let manager = DownloadManager::new(DownloadConfig::default(), None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager
            .run(vec![job], events)
            .await
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));

        assert_eq!(report.completed, 1);
        assert_eq!(
            tokio::fs::read(&output)
                .await
                .unwrap_or_else(|error| panic!("unexpected error: {error}")),
            b"AAAAAZZZZZ"
        );
        server.verify().await;
    }

    #[tokio::test]
    async fn resumed_transfer_ignores_range_only_content_md5_on_206() {
        // A Content-MD5 on a 206 response describes only the selected range
        // bytes ("world"), not the whole representation. Validating the
        // assembled file against it (the C# code only reads Content-MD5 for
        // 200 responses) falsely rejects a perfectly valid resume.
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/resume-md5"))
            .and(header("range", "bytes=5-"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", "bytes 5-9/10")
                    // base64 MD5 of the range body "world" only.
                    .insert_header("content-md5", "fXkwN6B2AYZXSwKC8vQ15w==")
                    .set_body_bytes(b"world".to_vec()),
            )
            .expect(1)
            .mount(&server)
            .await;
        let directory =
            tempfile::tempdir().unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let output = directory.path().join("resume-md5.bin");
        std::fs::write(output.with_file_name("resume-md5.bin.part"), b"hello")
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let job = DownloadJob::http(
            "resume-md5",
            "resume-md5.bin",
            format!("{}/resume-md5", server.uri()),
            &output,
            Some(10),
        );
        let config = DownloadConfig {
            max_retries: 0,
            ..DownloadConfig::default()
        };
        let manager = DownloadManager::new(config, None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager
            .run(vec![job], events)
            .await
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));

        assert_eq!(report.completed, 1, "report: {report:?}");
        assert_eq!(
            tokio::fs::read(&output)
                .await
                .unwrap_or_else(|error| panic!("unexpected error: {error}")),
            b"helloworld"
        );
        server.verify().await;
    }

    #[tokio::test]
    async fn remote_change_during_resume_fails_remembered_checksum_and_restarts_fresh() {
        // Attempt 1 receives a full response carrying the SHA-256 of the old
        // representation, then the connection drops mid-body. Attempt 2
        // resumes with Range, but the remote has meanwhile changed to a
        // different representation of the same size, and the 206 response
        // carries no checksum of its own. The assembled file would be a
        // silent mix of old prefix and new tail ("AAAAAZZZZZ") unless the
        // checksum remembered from attempt 1 is validated (the C# code
        // keeps `_expectedRemoteChecksum` across attempts). On mismatch the
        // partial must be discarded and attempt 3 downloads the new remote
        // representation from scratch.
        let listener = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap_or_else(|error| panic!("test server should bind: {error}"));
        listener
            .set_nonblocking(true)
            .unwrap_or_else(|error| panic!("test listener should be nonblocking: {error}"));
        let address = listener
            .local_addr()
            .unwrap_or_else(|error| panic!("test listener should have an address: {error}"));
        let (request_sender, request_receiver) = std::sync::mpsc::channel();
        let server_handle = std::thread::spawn(move || {
            use std::io::{Read as _, Write as _};

            // SHA-256 (base64) of "AAAAAXXXXX" (old) and "YYYYYZZZZZ" (new).
            const OLD_DIGEST: &str = "DNTRNfuhvCBQx/hYgnONDrk8WzufKLr7K/fcdBbYNAA=";
            const NEW_DIGEST: &str = "Urmw+edKF6+XMXsIAAtycoKNqgvGAlyqIfT5G7e2lVM=";
            let mut handled = 0_usize;
            while handled < 3 {
                let deadline = std::time::Instant::now() + Duration::from_secs(3);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            if std::time::Instant::now() >= deadline {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(error) => panic!("test server should accept: {error}"),
                    }
                };
                stream
                    .set_nonblocking(false)
                    .unwrap_or_else(|error| panic!("test stream should be blocking: {error}"));
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap_or_else(|error| panic!("test stream timeout should be set: {error}"));
                stream
                    .set_write_timeout(Some(Duration::from_secs(5)))
                    .unwrap_or_else(|error| panic!("test stream timeout should be set: {error}"));
                let mut request = Vec::new();
                let mut buffer = [0_u8; 1024];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    let count = stream
                        .read(&mut buffer)
                        .unwrap_or_else(|error| panic!("test server should read request: {error}"));
                    if count == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..count]);
                }
                let _ = request_sender.send(String::from_utf8_lossy(&request).into_owned());
                let response: Vec<u8> = match handled {
                    0 => format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: 10\r\nDigest: SHA-256={OLD_DIGEST}\r\nConnection: close\r\n\r\nAAAAA"
                    )
                    .into_bytes(),
                    1 => b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 5-9/10\r\nContent-Length: 5\r\nConnection: close\r\n\r\nZZZZZ".to_vec(),
                    _ => format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: 10\r\nDigest: SHA-256={NEW_DIGEST}\r\nConnection: close\r\n\r\nYYYYYZZZZZ"
                    )
                    .into_bytes(),
                };
                stream
                    .write_all(&response)
                    .unwrap_or_else(|error| panic!("test server should write response: {error}"));
                let _ = stream.shutdown(std::net::Shutdown::Both);
                handled += 1;
            }
        });

        let directory =
            tempfile::tempdir().unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let output = directory.path().join("changed-remote.bin");
        let job = DownloadJob::http(
            "changed-remote",
            "changed-remote.bin",
            format!("http://{address}/changed-remote"),
            &output,
            Some(10),
        );
        let config = DownloadConfig {
            max_retries: 2,
            retry_delay: Duration::ZERO,
            ..DownloadConfig::default()
        };
        let manager = DownloadManager::new(config, None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager
            .run(vec![job], events)
            .await
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));

        assert_eq!(report.completed, 1, "report: {report:?}");
        assert_eq!(
            tokio::fs::read(&output)
                .await
                .unwrap_or_else(|error| panic!("unexpected error: {error}")),
            b"YYYYYZZZZZ"
        );
        server_handle
            .join()
            .unwrap_or_else(|_| panic!("test server thread should finish"));
        let mut requests = Vec::new();
        while let Ok(request) = request_receiver.try_recv() {
            requests.push(request);
        }
        assert_eq!(requests.len(), 3, "requests: {requests:?}");
        assert!(
            requests[1].to_ascii_lowercase().contains("range: bytes=5-"),
            "second request should resume: {}",
            requests[1]
        );
        assert!(
            !requests[2].to_ascii_lowercase().contains("range:"),
            "third request should restart from scratch: {}",
            requests[2]
        );
    }

    #[test]
    fn meta_mac_comparison_accepts_only_identical_bytes() {
        let mac = [1_u8, 2, 3, 4, 5, 6, 7, 8];
        assert!(meta_mac_matches(&mac, &mac));
        let mut last_differs = mac;
        last_differs[7] = 9;
        assert!(!meta_mac_matches(&mac, &last_differs));
        let mut first_differs = mac;
        first_differs[0] = 0;
        assert!(!meta_mac_matches(&mac, &first_differs));
        assert!(!meta_mac_matches(&mac, &mac[..7]));
    }

    #[tokio::test]
    async fn server_ignoring_range_with_200_replaces_partial_with_full_body() {
        // The server ignores `Range: bytes=5-` and returns the full
        // representation with 200. The existing partial must be truncated
        // and replaced by the full body, never appended to.
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/ignore-range"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"ABCDEFGHIJ".to_vec()))
            .expect(1)
            .mount(&server)
            .await;
        let directory =
            tempfile::tempdir().unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let output = directory.path().join("ignore-range.bin");
        std::fs::write(output.with_file_name("ignore-range.bin.part"), b"AAAAA")
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let job = DownloadJob::http(
            "ignore-range",
            "ignore-range.bin",
            format!("{}/ignore-range", server.uri()),
            &output,
            Some(10),
        );
        let config = DownloadConfig {
            max_retries: 0,
            ..DownloadConfig::default()
        };
        let manager = DownloadManager::new(config, None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager
            .run(vec![job], events)
            .await
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));

        assert_eq!(report.completed, 1, "report: {report:?}");
        assert_eq!(
            tokio::fs::read(&output)
                .await
                .unwrap_or_else(|error| panic!("unexpected error: {error}")),
            b"ABCDEFGHIJ"
        );
        server.verify().await;
    }

    #[tokio::test]
    async fn unwritable_partial_path_fails_without_touching_completed_destination() {
        // A directory at the .part path must fail before the HTTP request. The previously
        // completed destination must stay byte-for-byte intact and the job
        // must be reported Failed, not Completed.
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/disk-failure"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"REPLACEMENT".to_vec()))
            .expect(0)
            .mount(&server)
            .await;
        let directory =
            tempfile::tempdir().unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let output = directory.path().join("disk-failure.bin");
        std::fs::write(&output, b"ORIGINAL")
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let partial = directory.path().join("disk-failure.bin.part");
        std::fs::create_dir(&partial).unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let job = DownloadJob::http(
            "disk-failure",
            "disk-failure.bin",
            format!("{}/disk-failure", server.uri()),
            &output,
            Some(11),
        )
        .with_overwrite_mode(crate::OverwriteMode::Always);
        let config = DownloadConfig {
            max_retries: 0,
            ..DownloadConfig::default()
        };
        let manager = DownloadManager::new(config, None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager
            .run(vec![job], events)
            .await
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));

        assert_eq!(report.completed, 0, "report: {report:?}");
        assert_eq!(report.failed, 1, "report: {report:?}");
        assert_eq!(
            std::fs::read(&output).unwrap_or_else(|error| panic!("unexpected error: {error}")),
            b"ORIGINAL"
        );
        assert!(partial.is_dir());
        // A failed open must not leave a sidecar describing bytes the partial
        // does not contain: the next retry would trust it.
        assert!(
            !directory
                .path()
                .join("disk-failure.bin.part.validator.json")
                .exists()
        );
        server.verify().await;
    }

    #[tokio::test]
    async fn connection_drop_mid_body_resumes_from_bytes_actually_written() {
        // Attempt 1: the server closes the connection after 5 of 10 declared
        // bytes. The retry must resume with `Range: bytes=5-` based on the
        // bytes actually written to the partial file, and complete the file.
        let listener = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap_or_else(|error| panic!("test server should bind: {error}"));
        listener
            .set_nonblocking(true)
            .unwrap_or_else(|error| panic!("test listener should be nonblocking: {error}"));
        let address = listener
            .local_addr()
            .unwrap_or_else(|error| panic!("test listener should have an address: {error}"));
        let (request_sender, request_receiver) = std::sync::mpsc::channel();
        let server_handle = std::thread::spawn(move || {
            use std::io::{Read as _, Write as _};

            let mut handled = 0_usize;
            while handled < 2 {
                let deadline = std::time::Instant::now() + Duration::from_secs(3);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            if std::time::Instant::now() >= deadline {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(error) => panic!("test server should accept: {error}"),
                    }
                };
                stream
                    .set_nonblocking(false)
                    .unwrap_or_else(|error| panic!("test stream should be blocking: {error}"));
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap_or_else(|error| panic!("test stream timeout should be set: {error}"));
                stream
                    .set_write_timeout(Some(Duration::from_secs(5)))
                    .unwrap_or_else(|error| panic!("test stream timeout should be set: {error}"));
                let mut request = Vec::new();
                let mut buffer = [0_u8; 1024];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    let count = stream
                        .read(&mut buffer)
                        .unwrap_or_else(|error| panic!("test server should read request: {error}"));
                    if count == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..count]);
                }
                let _ = request_sender.send(String::from_utf8_lossy(&request).into_owned());
                let response: &[u8] = match handled {
                    0 => b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nhello",
                    _ => b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 5-9/10\r\nContent-Length: 5\r\nConnection: close\r\n\r\nworld",
                };
                stream
                    .write_all(response)
                    .unwrap_or_else(|error| panic!("test server should write response: {error}"));
                let _ = stream.shutdown(std::net::Shutdown::Both);
                handled += 1;
            }
        });

        let directory =
            tempfile::tempdir().unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let output = directory.path().join("drop-resume.bin");
        let job = DownloadJob::http(
            "drop-resume",
            "drop-resume.bin",
            format!("http://{address}/drop-resume"),
            &output,
            Some(10),
        );
        let config = DownloadConfig {
            max_retries: 1,
            retry_delay: Duration::ZERO,
            ..DownloadConfig::default()
        };
        let manager = DownloadManager::new(config, None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager
            .run(vec![job], events)
            .await
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));

        assert_eq!(report.completed, 1, "report: {report:?}");
        assert_eq!(
            tokio::fs::read(&output)
                .await
                .unwrap_or_else(|error| panic!("unexpected error: {error}")),
            b"helloworld"
        );
        server_handle
            .join()
            .unwrap_or_else(|_| panic!("test server thread should finish"));
        let mut requests = Vec::new();
        while let Ok(request) = request_receiver.try_recv() {
            requests.push(request);
        }
        assert_eq!(requests.len(), 2, "requests: {requests:?}");
        assert!(
            requests[1].to_ascii_lowercase().contains("range: bytes=5-"),
            "retry should resume at the written offset: {}",
            requests[1]
        );
    }

    #[tokio::test]
    async fn unterminated_chunked_body_is_not_accepted_as_complete() {
        // The server sends a chunked body with one chunk and then closes the
        // connection without the terminating 0-size chunk. With no known
        // expected size and no Content-Length there is no size check to fall
        // back on, so the framing error must surface and the job must fail
        // (keeping the partial) instead of completing a truncated file.
        let listener = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap_or_else(|error| panic!("test server should bind: {error}"));
        listener
            .set_nonblocking(true)
            .unwrap_or_else(|error| panic!("test listener should be nonblocking: {error}"));
        let address = listener
            .local_addr()
            .unwrap_or_else(|error| panic!("test listener should have an address: {error}"));
        let server_handle = std::thread::spawn(move || {
            use std::io::{Read as _, Write as _};

            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "timed out waiting for the download request"
                        );
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => panic!("test server should accept: {error}"),
                }
            };
            stream
                .set_nonblocking(false)
                .unwrap_or_else(|error| panic!("test stream should be blocking: {error}"));
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap_or_else(|error| panic!("test stream timeout should be set: {error}"));
            stream
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap_or_else(|error| panic!("test stream timeout should be set: {error}"));
            let mut request = Vec::new();
            let mut buffer = [0_u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let count = stream
                    .read(&mut buffer)
                    .unwrap_or_else(|error| panic!("test server should read request: {error}"));
                if count == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..count]);
            }
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\nhello\r\n",
                )
                .unwrap_or_else(|error| panic!("test server should write response: {error}"));
            let _ = stream.shutdown(std::net::Shutdown::Both);
        });

        let directory =
            tempfile::tempdir().unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let output = directory.path().join("chunked-drop.bin");
        let partial = directory.path().join("chunked-drop.bin.part");
        let job = DownloadJob::http(
            "chunked-drop",
            "chunked-drop.bin",
            format!("http://{address}/chunked-drop"),
            &output,
            None,
        );
        let config = DownloadConfig {
            max_retries: 0,
            ..DownloadConfig::default()
        };
        let manager = DownloadManager::new(config, None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager
            .run(vec![job], events)
            .await
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));

        assert_eq!(report.completed, 0, "report: {report:?}");
        assert_eq!(report.failed, 1, "report: {report:?}");
        assert!(!output.exists());
        assert_eq!(
            std::fs::read(&partial).unwrap_or_else(|error| panic!("unexpected error: {error}")),
            b"hello"
        );
        server_handle
            .join()
            .unwrap_or_else(|_| panic!("test server thread should finish"));
    }

    #[tokio::test]
    async fn unknown_size_restart_keeps_partial_when_server_returns_error() {
        // B1 regression: restarting an unknown-size transfer must not delete the
        // existing partial before the server proves a fresh response is usable.
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/fail-restart"))
            .and(header("range", "bytes=5-"))
            .respond_with(ResponseTemplate::new(206).set_body_bytes(b"ZZZZZ".to_vec()))
            .expect(0)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/fail-restart"))
            .respond_with(ResponseTemplate::new(503))
            .expect(1)
            .mount(&server)
            .await;
        let directory =
            tempfile::tempdir().unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let output = directory.path().join("fail.bin");
        let partial = output.with_file_name("fail.bin.part");
        std::fs::write(&partial, b"AAAAA")
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let job = DownloadJob::http(
            "fail-restart",
            "fail.bin",
            format!("{}/fail-restart", server.uri()),
            &output,
            None,
        );
        let config = DownloadConfig {
            max_retries: 0,
            ..DownloadConfig::default()
        };
        let manager = DownloadManager::new(config, None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager
            .run(vec![job], events)
            .await
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));

        assert_eq!(report.completed, 0);
        assert_eq!(report.failed, 1);
        assert_eq!(
            std::fs::read(&partial).unwrap_or_else(|error| panic!("unexpected error: {error}")),
            b"AAAAA"
        );
        server.verify().await;
    }

    #[tokio::test]
    async fn failed_overwrite_must_not_modify_existing_completed_destination() {
        // Regression: a failed overwrite must leave the previously completed
        // destination byte-for-byte intact.
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/fail-overwrite"))
            .respond_with(ResponseTemplate::new(503))
            .expect(1)
            .mount(&server)
            .await;
        let directory =
            tempfile::tempdir().unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let output = directory.path().join("existing.bin");
        std::fs::write(&output, b"ORIGINAL")
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let job = DownloadJob::http(
            "fail-overwrite",
            "existing.bin",
            format!("{}/fail-overwrite", server.uri()),
            &output,
            None,
        )
        .with_overwrite_mode(crate::OverwriteMode::Always);
        let config = DownloadConfig {
            max_retries: 0,
            ..DownloadConfig::default()
        };
        let manager = DownloadManager::new(config, None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager
            .run(vec![job], events)
            .await
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));

        assert_eq!(report.completed, 0);
        assert_eq!(report.failed, 1);
        assert_eq!(
            std::fs::read(&output).unwrap_or_else(|error| panic!("unexpected error: {error}")),
            b"ORIGINAL"
        );
        server.verify().await;
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn locked_destination_preserves_original_and_downloaded_partial()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::windows::fs::OpenOptionsExt;

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/locked-destination"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"REPLACEMENT"))
            .expect(1)
            .mount(&server)
            .await;
        let directory = tempfile::tempdir()?;
        let output = directory.path().join("existing.bin");
        std::fs::write(&output, b"ORIGINAL")?;
        // Allow reads but deny delete sharing, so Windows refuses replacement.
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&output)?;
        let job = DownloadJob::http(
            "locked-destination",
            "existing.bin",
            format!("{}/locked-destination", server.uri()),
            &output,
            Some(11),
        )
        .with_overwrite_mode(crate::OverwriteMode::Always);
        let manager = DownloadManager::new(
            DownloadConfig {
                max_retries: 0,
                ..DownloadConfig::default()
            },
            None,
        );
        let (events, _receiver) = mpsc::channel(32);
        let report = manager.run(vec![job], events).await?;

        assert_eq!(report.completed, 0);
        assert_eq!(report.failed, 1);
        drop(lock);
        assert_eq!(std::fs::read(&output)?, b"ORIGINAL");
        assert_eq!(std::fs::read(partial_path(&output))?, b"REPLACEMENT");
        server.verify().await;
        Ok(())
    }

    #[tokio::test]
    async fn truncated_overwrite_must_not_modify_existing_destination() {
        // Regression: a 200 response truncated before its declared
        // Content-Length must fail without touching the completed file.
        let listener = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap_or_else(|error| panic!("test server should bind: {error}"));
        listener
            .set_nonblocking(true)
            .unwrap_or_else(|error| panic!("test listener should be nonblocking: {error}"));
        let address = listener
            .local_addr()
            .unwrap_or_else(|error| panic!("test listener should have an address: {error}"));
        let (request_sender, request_receiver) = std::sync::mpsc::channel();
        let server_handle = std::thread::spawn(move || {
            use std::io::{Read as _, Write as _};

            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "timed out waiting for the download request"
                        );
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => panic!("test server should accept: {error}"),
                }
            };
            stream
                .set_nonblocking(false)
                .unwrap_or_else(|error| panic!("test stream should be blocking: {error}"));
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap_or_else(|error| panic!("test stream timeout should be set: {error}"));
            stream
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap_or_else(|error| panic!("test stream timeout should be set: {error}"));
            let mut request = Vec::new();
            let mut buffer = [0_u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let count = stream
                    .read(&mut buffer)
                    .unwrap_or_else(|error| panic!("test server should read request: {error}"));
                if count == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..count]);
            }
            request_sender
                .send(request)
                .unwrap_or_else(|_| panic!("test should receive the request"));
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 10000\r\nConnection: close\r\n\r\nHELLO",
                )
                .unwrap_or_else(|error| panic!("test server should write response: {error}"));
            let _ = stream.shutdown(std::net::Shutdown::Both);
        });

        let directory =
            tempfile::tempdir().unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let output = directory.path().join("existing.bin");
        std::fs::write(&output, b"ORIGINAL")
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));
        let job = DownloadJob::http(
            "truncated-overwrite",
            "existing.bin",
            format!("http://{address}/truncated-overwrite"),
            &output,
            Some(10_000),
        )
        .with_overwrite_mode(crate::OverwriteMode::Always);
        let config = DownloadConfig {
            max_retries: 0,
            ..DownloadConfig::default()
        };
        let manager = DownloadManager::new(config, None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager
            .run(vec![job], events)
            .await
            .unwrap_or_else(|error| panic!("unexpected error: {error}"));

        assert_eq!(report.completed, 0);
        assert_eq!(report.failed, 1);
        assert_eq!(
            std::fs::read(&output).unwrap_or_else(|error| panic!("unexpected error: {error}")),
            b"ORIGINAL"
        );
        let request = request_receiver
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|error| panic!("server should receive the request: {error}"));
        assert!(
            request.starts_with(b"GET /truncated-overwrite "),
            "unexpected request: {}",
            String::from_utf8_lossy(&request)
        );
        server_handle
            .join()
            .unwrap_or_else(|_| panic!("test server thread should finish"));
    }

    #[tokio::test]
    async fn restarted_resume_sends_if_range_from_validator_sidecar_and_removes_sidecar_on_success()
    {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/resume-validator"))
            .and(header("range", "bytes=5-"))
            .and(header("if-range", "\"version-1\""))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", "bytes 5-9/10")
                    .insert_header("etag", "\"version-1\"")
                    .insert_header("last-modified", "Wed, 21 Oct 2015 07:28:00 GMT")
                    .set_body_bytes(b"world".to_vec()),
            )
            .expect(1)
            .mount(&server)
            .await;

        let directory =
            tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
        let output = directory.path().join("resume-validator.bin");
        let partial = output.with_file_name("resume-validator.bin.part");
        let sidecar = output.with_file_name("resume-validator.bin.part.validator.json");
        std::fs::write(&partial, b"hello")
            .unwrap_or_else(|error| panic!("partial should be written: {error}"));
        std::fs::write(
            &sidecar,
            br#"{"version":1,"etag":"\"version-1\"","last_modified":"Wed, 21 Oct 2015 07:28:00 GMT","size":10,"checksum_algorithm":null,"checksum_base64":null}"#,
        )
        .unwrap_or_else(|error| panic!("validator sidecar should be written: {error}"));
        let job = DownloadJob::http(
            "resume-validator",
            "resume-validator.bin",
            format!("{}/resume-validator", server.uri()),
            &output,
            Some(10),
        );
        let manager = DownloadManager::new(
            DownloadConfig {
                max_retries: 0,
                ..DownloadConfig::default()
            },
            None,
        );
        let (events, _receiver) = mpsc::channel(32);

        let report = manager
            .run(vec![job], events)
            .await
            .unwrap_or_else(|error| panic!("download should succeed: {error}"));

        assert_eq!(report.completed, 1, "report: {report:?}");
        assert_eq!(
            std::fs::read(&output)
                .unwrap_or_else(|error| panic!("download should be readable: {error}")),
            b"helloworld"
        );
        assert!(
            !sidecar.exists(),
            "completed downloads remove validator sidecars"
        );
        server.verify().await;
    }

    #[tokio::test]
    async fn changed_etag_discards_partial_and_restarts_without_range() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap_or_else(|error| panic!("test server should bind: {error}"));
        listener
            .set_nonblocking(true)
            .unwrap_or_else(|error| panic!("test listener should be nonblocking: {error}"));
        let address = listener
            .local_addr()
            .unwrap_or_else(|error| panic!("test listener should have an address: {error}"));
        let (request_sender, request_receiver) = std::sync::mpsc::channel();
        let server_handle = std::thread::spawn(move || {
            use std::io::{Read as _, Write as _};

            for attempt in 0..2 {
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(
                                std::time::Instant::now() < deadline,
                                "timed out waiting for request {attempt}"
                            );
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(error) => panic!("test server should accept: {error}"),
                    }
                };
                stream
                    .set_nonblocking(false)
                    .unwrap_or_else(|error| panic!("test stream should be blocking: {error}"));
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap_or_else(|error| panic!("test stream timeout should be set: {error}"));
                stream
                    .set_write_timeout(Some(Duration::from_secs(5)))
                    .unwrap_or_else(|error| panic!("test stream timeout should be set: {error}"));
                let mut request = Vec::new();
                let mut buffer = [0_u8; 1024];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    let count = stream
                        .read(&mut buffer)
                        .unwrap_or_else(|error| panic!("test server should read: {error}"));
                    if count == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..count]);
                }
                request_sender
                    .send(String::from_utf8_lossy(&request).into_owned())
                    .unwrap_or_else(|_| panic!("test should record each request"));
                let response = if attempt == 0 {
                    b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 5-9/10\r\nETag: \"version-2\"\r\nContent-Length: 5\r\nConnection: close\r\n\r\nZZZZZ".as_slice()
                } else {
                    b"HTTP/1.1 200 OK\r\nETag: \"version-2\"\r\nContent-Length: 10\r\nConnection: close\r\n\r\nYYYYYZZZZZ".as_slice()
                };
                stream
                    .write_all(response)
                    .unwrap_or_else(|error| panic!("test server should write: {error}"));
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        });

        let directory =
            tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
        let output = directory.path().join("changed-etag.bin");
        let partial = output.with_file_name("changed-etag.bin.part");
        let sidecar = output.with_file_name("changed-etag.bin.part.validator.json");
        std::fs::write(&partial, b"AAAAA")
            .unwrap_or_else(|error| panic!("partial should be written: {error}"));
        std::fs::write(
            &sidecar,
            br#"{"version":1,"etag":"\"version-1\"","last_modified":null,"size":10,"checksum_algorithm":null,"checksum_base64":null}"#,
        )
        .unwrap_or_else(|error| panic!("validator sidecar should be written: {error}"));
        let job = DownloadJob::http(
            "changed-etag",
            "changed-etag.bin",
            format!("http://{address}/changed-etag"),
            &output,
            Some(10),
        );
        let manager = DownloadManager::new(
            DownloadConfig {
                max_retries: 0,
                ..DownloadConfig::default()
            },
            None,
        );
        let (events, _receiver) = mpsc::channel(32);

        let report = manager
            .run(vec![job], events)
            .await
            .unwrap_or_else(|error| panic!("download should succeed: {error}"));

        assert_eq!(report.completed, 1, "report: {report:?}");
        assert_eq!(
            std::fs::read(&output)
                .unwrap_or_else(|error| panic!("download should be readable: {error}")),
            b"YYYYYZZZZZ"
        );
        server_handle
            .join()
            .unwrap_or_else(|_| panic!("test server thread should finish"));
        let requests: Vec<String> =
            std::iter::from_fn(|| request_receiver.try_recv().ok()).collect();
        assert_eq!(requests.len(), 2, "requests: {requests:?}");
        assert!(requests[0].to_ascii_lowercase().contains("range: bytes=5-"));
        assert!(
            requests[0]
                .to_ascii_lowercase()
                .contains("if-range: \"version-1\"")
        );
        assert!(
            !requests[1].to_ascii_lowercase().contains("range:"),
            "changed representation must be requested from byte zero: {}",
            requests[1]
        );
        assert!(!sidecar.exists());
    }

    #[tokio::test]
    async fn corrupt_validator_sidecar_keeps_legacy_range_resume_behavior() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/corrupt-validator"))
            .and(header("range", "bytes=5-"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", "bytes 5-9/10")
                    .set_body_bytes(b"world".to_vec()),
            )
            .expect(1)
            .mount(&server)
            .await;

        let directory =
            tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
        let output = directory.path().join("corrupt-validator.bin");
        let partial = output.with_file_name("corrupt-validator.bin.part");
        let sidecar = output.with_file_name("corrupt-validator.bin.part.validator.json");
        std::fs::write(&partial, b"hello")
            .unwrap_or_else(|error| panic!("partial should be written: {error}"));
        std::fs::write(&sidecar, b"{broken json")
            .unwrap_or_else(|error| panic!("corrupt sidecar fixture should be written: {error}"));
        let job = DownloadJob::http(
            "corrupt-validator",
            "corrupt-validator.bin",
            format!("{}/corrupt-validator", server.uri()),
            &output,
            Some(10),
        );
        let manager = DownloadManager::new(
            DownloadConfig {
                max_retries: 0,
                ..DownloadConfig::default()
            },
            None,
        );
        let (events, _receiver) = mpsc::channel(32);

        let report = manager
            .run(vec![job], events)
            .await
            .unwrap_or_else(|error| panic!("legacy resume should succeed: {error}"));

        assert_eq!(report.completed, 1, "report: {report:?}");
        assert_eq!(
            std::fs::read(&output)
                .unwrap_or_else(|error| panic!("download should be readable: {error}")),
            b"helloworld"
        );
        assert!(
            !sidecar.exists(),
            "successful legacy resumes also remove stale sidecars"
        );
        server.verify().await;
    }

    #[tokio::test]
    async fn interrupted_download_persists_validators_for_a_later_run() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap_or_else(|error| panic!("test server should bind: {error}"));
        listener
            .set_nonblocking(true)
            .unwrap_or_else(|error| panic!("test listener should be nonblocking: {error}"));
        let address = listener
            .local_addr()
            .unwrap_or_else(|error| panic!("test listener should have an address: {error}"));
        let (request_sender, request_receiver) = std::sync::mpsc::channel();
        let server_handle = std::thread::spawn(move || {
            use std::io::{Read as _, Write as _};

            for attempt in 0..2 {
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(
                                std::time::Instant::now() < deadline,
                                "timed out waiting for request {attempt}"
                            );
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(error) => panic!("test server should accept: {error}"),
                    }
                };
                stream
                    .set_nonblocking(false)
                    .unwrap_or_else(|error| panic!("test stream should be blocking: {error}"));
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap_or_else(|error| panic!("test stream timeout should be set: {error}"));
                stream
                    .set_write_timeout(Some(Duration::from_secs(5)))
                    .unwrap_or_else(|error| panic!("test stream timeout should be set: {error}"));
                let mut request = Vec::new();
                let mut buffer = [0_u8; 1024];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    let count = stream
                        .read(&mut buffer)
                        .unwrap_or_else(|error| panic!("test server should read: {error}"));
                    if count == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..count]);
                }
                request_sender
                    .send(String::from_utf8_lossy(&request).into_owned())
                    .unwrap_or_else(|_| panic!("test should record each request"));
                let response = if attempt == 0 {
                    b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nETag: \"version-1\"\r\nDigest: SHA-256=DNTRNfuhvCBQx/hYgnONDrk8WzufKLr7K/fcdBbYNAA=\r\nConnection: close\r\n\r\nAAAAA".as_slice()
                } else {
                    b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 5-9/10\r\nContent-Length: 5\r\nETag: \"version-1\"\r\nDigest: SHA-256=DNTRNfuhvCBQx/hYgnONDrk8WzufKLr7K/fcdBbYNAA=\r\nConnection: close\r\n\r\nXXXXX".as_slice()
                };
                stream
                    .write_all(response)
                    .unwrap_or_else(|error| panic!("test server should write: {error}"));
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        });

        let directory =
            tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
        let output = directory.path().join("persist-validator.bin");
        let partial = output.with_file_name("persist-validator.bin.part");
        let sidecar = output.with_file_name("persist-validator.bin.part.validator.json");
        let job = DownloadJob::http(
            "persist-validator",
            "persist-validator.bin",
            format!("http://{address}/persist-validator"),
            &output,
            Some(10),
        );
        let config = DownloadConfig {
            max_retries: 0,
            ..DownloadConfig::default()
        };
        let first_manager = DownloadManager::new(config.clone(), None);
        let (events, _receiver) = mpsc::channel(32);
        let first_report = first_manager
            .run(vec![job.clone()], events)
            .await
            .unwrap_or_else(|error| panic!("first run should return a report: {error}"));

        assert_eq!(first_report.failed, 1, "truncated first response must fail");
        assert_eq!(
            std::fs::read(&partial)
                .unwrap_or_else(|error| panic!("written partial should be readable: {error}")),
            b"AAAAA"
        );
        let saved_sidecar = std::fs::read(&sidecar)
            .unwrap_or_else(|error| panic!("remote validators should be persisted: {error}"));
        let saved: serde_json::Value = serde_json::from_slice(&saved_sidecar)
            .unwrap_or_else(|error| panic!("sidecar should be valid JSON: {error}"));
        assert_eq!(saved["etag"], "\"version-1\"");
        assert_eq!(saved["size"], 10);
        assert_eq!(saved["checksum_algorithm"], "SHA256");
        assert_eq!(
            saved["checksum_base64"],
            "DNTRNfuhvCBQx/hYgnONDrk8WzufKLr7K/fcdBbYNAA="
        );

        let second_manager = DownloadManager::new(config, None);
        let (events, _receiver) = mpsc::channel(32);
        let second_report = second_manager
            .run(vec![job], events)
            .await
            .unwrap_or_else(|error| panic!("second run should return a report: {error}"));

        assert_eq!(second_report.completed, 1, "report: {second_report:?}");
        assert_eq!(
            std::fs::read(&output)
                .unwrap_or_else(|error| panic!("completed file should be readable: {error}")),
            b"AAAAAXXXXX"
        );
        assert!(
            !sidecar.exists(),
            "completed downloads remove validator sidecars"
        );
        server_handle
            .join()
            .unwrap_or_else(|_| panic!("test server thread should finish"));
        let requests: Vec<String> =
            std::iter::from_fn(|| request_receiver.try_recv().ok()).collect();
        assert_eq!(requests.len(), 2, "requests: {requests:?}");
        assert!(!requests[0].to_ascii_lowercase().contains("range:"));
        assert!(requests[1].to_ascii_lowercase().contains("range: bytes=5-"));
        assert!(
            requests[1]
                .to_ascii_lowercase()
                .contains("if-range: \"version-1\"")
        );
    }
}
