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
    AdaptiveSegmentedDownloader, BandwidthLimiter, DownloadLinkResolver, RemoteChecksumValidator,
    SegmentedDownloadError, SegmentedDownloadRequest,
};
use reqwest::{
    Client, StatusCode,
    header::{
        ACCEPT_ENCODING, AUTHORIZATION, CONTENT_ENCODING, CONTENT_RANGE, CONTENT_TYPE, HeaderMap,
        HeaderValue, RANGE, USER_AGENT,
    },
};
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
}

pub struct DownloadManager {
    config: DownloadConfig,
    history: Option<Arc<DownloadHistoryStore>>,
    checksum_manifest: Option<Arc<ChecksumManifestStore>>,
    link_resolver: Option<Arc<dyn DownloadLinkResolver>>,
    client: Client,
    bandwidth: BandwidthLimiter,
    global_limits: Option<Arc<GlobalLimits>>,
    control: DownloadControl,
    run_started: AtomicBool,
    overwrite_prompt: Option<OverwritePrompt>,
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
            return Ok(DownloadReport::default());
        }
        let _reset_run_started = RunStartedReset(&self.run_started);
        let completed_destinations: HashSet<PathBuf> = match &self.history {
            Some(history) => history
                .get_all()
                .await
                .unwrap_or_default()
                .into_iter()
                .filter(|entry| entry.status == DownloadStatus::Completed)
                .map(|entry| PathBuf::from(entry.save_path))
                .collect(),
            None => HashSet::new(),
        };
        let skipped = jobs
            .iter()
            .filter(|job| completed_destinations.contains(Path::new(&job.save_path)))
            .count();
        let mut pending: Vec<_> = jobs
            .into_iter()
            .filter(|job| !completed_destinations.contains(Path::new(&job.save_path)))
            .collect();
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
                let config = self.config.clone();
                let bandwidth = self.bandwidth.clone();
                let global_limits = self.global_limits.clone();
                let history = self.history.clone();
                let manifest = self.checksum_manifest.clone();
                let resolver = self.link_resolver.clone();
                let overwrite_prompt = self.overwrite_prompt.clone();
                let cancellation = self.control.cancellation.clone();
                let pause_rx = self.control.paused.subscribe();
                let events = events.clone();
                let task_id = job.id.clone();
                let task_host = host.clone();
                let abort_handle = tasks.spawn(async move {
                    let result = execute_job(
                        &client,
                        &config,
                        &bandwidth,
                        global_limits.as_deref(),
                        history.as_deref(),
                        manifest,
                        resolver.as_deref(),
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

fn validate_jobs(jobs: &[DownloadJob]) -> Result<(), DownloadError> {
    let mut destinations = Vec::<(PathBuf, bool)>::new();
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
        host_key(job.source_url())?;
        let destination = PathBuf::from(&job.save_path);
        if destination.as_os_str().is_empty() || !destination.is_absolute() {
            return Err(DownloadError::InvalidJob(
                "destination path must be absolute and non-empty".to_owned(),
            ));
        }
        validate_target_path(&destination)?;
        let is_mega = matches!(&job.source, DownloadSource::Mega(_));
        let artifacts = transfer_artifact_paths(&destination, is_mega);
        for path in std::iter::once(&destination).chain(artifacts.iter()) {
            validate_target_path(path)?;
        }
        validate_existing_segment_paths(&partial_path(&destination))?;
        if is_mega {
            validate_existing_segment_paths(&suffix_path(
                &partial_path(&destination),
                ".encrypted",
            ))?;
        }
        let mut current = vec![(destination.clone(), false)];
        current.extend(artifacts.into_iter().map(|path| (path, false)));
        current.push((partial_path(&destination), true));
        if is_mega {
            current.push((suffix_path(&partial_path(&destination), ".encrypted"), true));
        }
        if current.iter().any(|(candidate, wildcard)| {
            destinations.iter().any(|(existing, existing_wildcard)| {
                paths_conflict(candidate, *wildcard, existing, *existing_wildcard)
            })
        }) {
            return Err(DownloadError::InvalidJob(
                "download destinations or transfer artifacts overlap".to_owned(),
            ));
        }
        destinations.extend(current);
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
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(DownloadError::Io(error)),
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            validate_target_path(&entry.path())?;
        }
    }
    Ok(())
}

fn transfer_artifact_paths(output: &Path, mega: bool) -> Vec<PathBuf> {
    let partial = partial_path(output);
    let mut paths = vec![
        partial.clone(),
        suffix_path(&partial, ".assembling"),
        suffix_path(&partial, ".segments.json"),
    ];
    if mega {
        let encrypted = suffix_path(&partial, ".encrypted");
        paths.extend([
            encrypted.clone(),
            suffix_path(&encrypted, ".assembling"),
            suffix_path(&encrypted, ".segments.json"),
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
        name.to_ascii_lowercase()
            .starts_with(&format!("{}.segment.", prefix.to_ascii_lowercase()))
    }
    segment_match(left, right, left_is_segment_prefix)
        || segment_match(right, left, right_is_segment_prefix)
}

fn path_equal(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

fn path_starts_with(path: &Path, base: &Path) -> bool {
    #[cfg(windows)]
    {
        let path = path.to_string_lossy().to_ascii_lowercase();
        let base = base.to_string_lossy().to_ascii_lowercase();
        path == base
            || path
                .strip_prefix(&base)
                .is_some_and(|tail| tail.starts_with('\\') || tail.starts_with('/'))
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

fn date_time_to_system_time(value: chrono::DateTime<chrono::Utc>) -> Option<std::time::SystemTime> {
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
    config: &DownloadConfig,
    bandwidth: &BandwidthLimiter,
    global_limits: Option<&GlobalLimits>,
    history: Option<&DownloadHistoryStore>,
    manifest: Option<Arc<ChecksumManifestStore>>,
    resolver: Option<&dyn DownloadLinkResolver>,
    overwrite_prompt: Option<OverwritePrompt>,
    job: DownloadJob,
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
        let result = transfer_job(
            client,
            config,
            bandwidth,
            &active_job,
            overwrite_prompt.as_ref(),
            !partial_reset_done,
            &events,
            &cancellation,
            &mut paused,
        )
        .await;
        partial_reset_done = true;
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
                let sha256 = match calculate_and_verify_sha256(config, manifest, &job).await {
                    Ok(digest) => digest,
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
                let mut entry = job_for_history(&job, &active_job).history_entry();
                entry.status = DownloadStatus::Completed;
                entry.error = post_message;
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
                    clear_integrity_artifacts(&job).await;
                }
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

enum TransferResult {
    Downloaded { size: u64 },
    Skipped,
}

#[allow(clippy::too_many_arguments)]
async fn transfer_job(
    client: &Client,
    config: &DownloadConfig,
    bandwidth: &BandwidthLimiter,
    job: &DownloadJob,
    overwrite_prompt: Option<&OverwritePrompt>,
    initial_transfer: bool,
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
        let approved = match overwrite_prompt {
            Some(prompt) => prompt(job.clone()).await,
            None => false,
        };
        if !approved {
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
    if output_exists
        && initial_transfer
        && matches!(
            mode,
            crate::OverwriteMode::Always | crate::OverwriteMode::IfRemoteNewer
        )
    {
        let partial = partial_path(output);
        let _ = fs::remove_file(&partial).await;
        remove_segment_artifacts(&partial).await;
        if matches!(&job.source, DownloadSource::Mega(_)) {
            let encrypted = suffix_path(&partial, ".encrypted");
            let _ = fs::remove_file(&encrypted).await;
            remove_segment_artifacts(&encrypted).await;
        }
    }
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).await?;
    }
    let partial = partial_path(output);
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
            let _ = fs::remove_file(encrypted_partial).await;
            let plaintext_size = fs::metadata(&partial).await?.len();
            if let Some(expected) = job.expected_size
                && plaintext_size < config.minimum_mega_file_size(expected)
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
        let acceptable_mega_size = matches!(&job.source, DownloadSource::Mega(_))
            && downloaded_size >= config.minimum_mega_file_size(expected);
        if downloaded_size != expected && !acceptable_mega_size {
            return Err(DownloadError::SizeMismatch {
                received: downloaded_size,
                expected,
            });
        }
    }
    replace_download_file(&partial, output).await?;
    if let Some(modified) = job.remote_modified_utc
        && let Some(modified) = date_time_to_system_time(modified)
    {
        std::fs::OpenOptions::new()
            .write(true)
            .open(output)?
            .set_modified(modified)?;
    }
    Ok(TransferResult::Downloaded {
        size: downloaded_size,
    })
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
    let mut existing = match fs::metadata(partial).await {
        Ok(metadata) => metadata.len(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        Err(error) => return Err(error.into()),
    };
    if expected_size.is_some_and(|size| existing > size) {
        fs::remove_file(partial).await?;
        existing = 0;
    }
    if existing == 0
        && config.segmented_downloads_enabled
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
    let mut request = client
        .get(request_url)
        .headers(request_headers)
        .header(ACCEPT_ENCODING, "identity");
    if existing > 0 {
        request = request.header(RANGE, format!("bytes={existing}-"));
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
    let status = response.status();
    if status == StatusCode::RANGE_NOT_SATISFIABLE && existing > 0 {
        let total = response
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|value| value.to_str().ok())
            .and_then(parse_unsatisfied_range);
        if total == Some(existing) && expected_size.is_none_or(|expected| expected == existing) {
            let checksum_headers = response.headers().clone();
            if config.validate_remote_checksums
                && let Some(checksum) = checksum_for_complete_partial(&checksum_headers)
            {
                RemoteChecksumValidator::validate_file(partial, &checksum)
                    .await
                    .map_err(|error| DownloadError::RemoteChecksum(error.to_string()))?;
            }
            return Ok(existing);
        }
        if expected_size.is_none() && total.is_some_and(|remote_total| remote_total < existing) {
            drop(response);
            fs::remove_file(partial).await?;
            remove_segment_artifacts(partial).await;
            return Box::pin(transfer_http(
                client,
                config,
                bandwidth,
                job,
                url,
                partial,
                expected_size,
                events,
                cancellation,
                paused,
            ))
            .await;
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
    let append = status == StatusCode::PARTIAL_CONTENT && existing > 0;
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
    let remote_checksum = if config.validate_remote_checksums {
        let checksum_headers = response.headers().clone();
        RemoteChecksumValidator::read(&checksum_headers)
    } else {
        None
    };
    let mut destination = OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(partial)
        .await?;
    let mut transferred = if append { existing } else { 0 };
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
        let rate = transferred.saturating_sub(existing) as f64 / elapsed;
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
        RemoteChecksumValidator::validate_file(partial, &checksum)
            .await
            .map_err(|error| DownloadError::RemoteChecksum(error.to_string()))?;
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
    if actual_meta_mac != expected_meta_mac {
        return Err(DownloadError::Mega(
            "MEGA file checksum validation failed".to_owned(),
        ));
    }
    output.flush()?;
    output.sync_all()?;
    Ok(())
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
    remove_segment_artifacts(&partial).await;
    if matches!(&job.source, DownloadSource::Mega(_)) {
        let encrypted = suffix_path(&partial, ".encrypted");
        let _ = fs::remove_file(&encrypted).await;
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
) -> Result<String, DownloadError> {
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
    if config.record_sha256
        && let Some(manifest) = manifest
    {
        let _ = tokio::task::spawn_blocking(move || manifest.record_file(&output)).await;
    }
    Ok(digest)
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

async fn remove_segment_artifacts(partial: &Path) {
    let Some(directory) = partial.parent() else {
        return;
    };
    for suffix in [".segments.json", ".assembling"] {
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
    fn destination_validation_rejects_symlinked_ancestors() {
        let directory = tempfile::tempdir()
            .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
        let real = directory.path().join("real");
        let linked = directory.path().join("linked");
        std::fs::create_dir(&real)
            .unwrap_or_else(|error| panic!("target directory should be created: {error}"));
        std::os::unix::fs::symlink(&real, &linked)
            .unwrap_or_else(|error| panic!("directory symlink should be created: {error}"));

        let result = validate_target_path(&linked.join("file.bin"));

        assert!(matches!(result, Err(DownloadError::InvalidJob(_))));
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
    fn artifact_path_validation_rejects_each_known_collision_suffix() {
        let root = std::env::temp_dir();
        for suffix in [
            ".part",
            ".part.assembling",
            ".part.segments.json",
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
}
