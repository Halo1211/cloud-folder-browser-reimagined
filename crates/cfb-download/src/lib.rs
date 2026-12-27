mod history;
mod job;
mod limits;
mod manager;
mod post_process;

pub use history::{
    DownloadHistoryEntry, DownloadHistoryError, DownloadHistoryStore, DownloadStatus,
};
pub use job::{
    DownloadConfig, DownloadEvent, DownloadFailure, DownloadJob, DownloadProgressSnapshot,
    DownloadReport, DownloadSource, MegaDownloadSource, OverwriteMode,
};
pub use limits::GlobalLimits;
pub use manager::{
    DownloadControl, DownloadError, DownloadManager, TransferDestination, validate_jobs,
};
pub use post_process::{PostProcessingError, PostProcessingResult, find_par2, process_download};

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use std::{future::Future, path::PathBuf, pin::Pin, time::Duration};

    use cfb_accounts::{AesGcmSecretProtector, SecretProtector};
    use cfb_model::ChecksumManifestStore;
    use cfb_net::{
        BandwidthLimiter, CloudflareSession, DebridError, DebridLinkResolver, DebridProvider,
        DebridResolvedLink, DownloadLinkResolver, FlareSolverrCookie, NetworkConfiguration,
    };
    use mega_client::download::encrypt_download_data;
    use tempfile::TempDir;
    use tokio::sync::mpsc;
    use wiremock::{
        Mock, MockServer, Request, Respond, ResponseTemplate,
        matchers::{header, method, path},
    };
    use zip::{ZipWriter, write::SimpleFileOptions};

    use super::*;

    fn history_entry(path: PathBuf) -> DownloadHistoryEntry {
        DownloadHistoryEntry {
            id: "00000000-0000-4000-8000-000000000001".into(),
            cloud_service: 6,
            file_name: "fixture.bin".into(),
            cloud_path: "/fixture.bin".into(),
            source_url: "https://files.example/fixture.bin".into(),
            save_path: path.to_string_lossy().into_owned(),
            expected_size: 10,
            has_known_size: true,
            requires_link_resolver: false,
            bytes_on_disk: 0,
            status: DownloadStatus::Queued,
            error: String::new(),
            sha256: String::new(),
            requested_route_id: "direct".into(),
            effective_route_id: String::new(),
            effective_route_name: String::new(),
            updated_utc: chrono::Utc::now(),
        }
    }

    struct PanicLinkResolver(std::sync::Arc<std::sync::atomic::AtomicBool>);

    impl DownloadLinkResolver for PanicLinkResolver {
        fn display_name(&self) -> &str {
            "panic fixture"
        }

        fn resolve<'a>(
            &'a self,
            _source: &'a reqwest::Url,
            _cancellation: &'a tokio_util::sync::CancellationToken,
        ) -> Pin<Box<dyn Future<Output = Result<DebridResolvedLink, DebridError>> + Send + 'a>>
        {
            Box::pin(async {
                self.0.store(true, std::sync::atomic::Ordering::Relaxed);
                panic!("fixture resolver panic")
            })
        }
    }

    #[tokio::test]
    async fn history_json_round_trips_csharp_pascal_case_and_numeric_status() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("history.json");
        let store = DownloadHistoryStore::new(&path);
        let entry = history_entry(directory.path().join("fixture.bin"));

        store.upsert(&entry).await.unwrap();
        let json = tokio::fs::read_to_string(&path).await.unwrap();
        assert!(json.contains("\"FileName\""));
        assert!(json.contains("\"SourceUrl\""));
        assert!(json.contains("\"Status\": 0"));
        let restored = store.get_all().await.unwrap();
        assert_eq!(restored[0].id, entry.id);
        assert_eq!(restored[0].source_url, entry.source_url);
        assert_eq!(restored[0].status, entry.status);
    }

    #[tokio::test]
    async fn history_reload_marks_interrupted_download_paused() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("history.json");
        let store = DownloadHistoryStore::new(&path);
        let mut entry = history_entry(directory.path().join("fixture.bin"));
        entry.status = DownloadStatus::Downloading;
        store.upsert(&entry).await.unwrap();

        let restored = DownloadHistoryStore::new(&path).get_all().await.unwrap();

        assert_eq!(restored[0].status, DownloadStatus::Paused);
    }

    #[tokio::test]
    async fn protected_history_hides_source_url_and_restores_with_injected_protector() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("secure-history.json");
        let protector: std::sync::Arc<dyn SecretProtector> =
            std::sync::Arc::new(AesGcmSecretProtector::new(&[42; 32]).unwrap());
        let store = DownloadHistoryStore::with_secret_protector(&path, protector.clone());
        let mut entry = history_entry(directory.path().join("fixture.bin"));
        entry.source_url = "https://mega.example/file#private-key".into();

        store.upsert(&entry).await.unwrap();

        let persisted = tokio::fs::read_to_string(&path).await.unwrap();
        assert!(!persisted.contains("private-key"));
        assert!(persisted.contains("\"ProtectedSourceUrl\""));
        let restored = DownloadHistoryStore::with_secret_protector(&path, protector)
            .get_all()
            .await
            .unwrap();
        assert_eq!(restored[0].source_url, entry.source_url);
    }

    #[tokio::test]
    async fn corrupt_history_is_preserved_and_null_entries_are_ignored() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("history.json");
        tokio::fs::write(&path, "{not-json").await.unwrap();
        let store = DownloadHistoryStore::new(&path);

        assert!(store.get_all().await.unwrap().is_empty());
        let backups = std::fs::read_dir(directory.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("history.json.corrupt-")
            })
            .count();
        assert_eq!(backups, 1);
        tokio::fs::write(&path, "[null]").await.unwrap();
        assert!(
            DownloadHistoryStore::new(&path)
                .get_all()
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn http_download_resumes_partial_file_and_commits_exact_payload() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/file.bin"))
            .and(header("range", "bytes=5-"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", "bytes 5-9/10")
                    .set_body_bytes(b"world".to_vec()),
            )
            .expect(1)
            .mount(&server)
            .await;

        let directory = TempDir::new().unwrap();
        let output = directory.path().join("file.bin");
        tokio::fs::write(output.with_extension("bin.part"), b"hello")
            .await
            .unwrap();
        let job = DownloadJob::http(
            "resume",
            "file.bin",
            format!("{}/file.bin", server.uri()),
            &output,
            Some(10),
        );
        let manager = DownloadManager::new(DownloadConfig::default(), None);
        let (events, mut receiver) = mpsc::channel(32);

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.completed, 1);
        assert_eq!(tokio::fs::read(output).await.unwrap(), b"helloworld");
        let mut saw_progress = false;
        while let Ok(Some(event)) =
            tokio::time::timeout(Duration::from_millis(5), receiver.recv()).await
        {
            if let DownloadEvent::Progress {
                bytes_transferred,
                total_bytes,
                percent,
                ..
            } = event
            {
                saw_progress =
                    bytes_transferred == 10 && total_bytes == Some(10) && percent == Some(100.0);
            }
        }
        assert!(saw_progress);
        server.verify().await;
    }

    #[tokio::test]
    async fn large_http_download_uses_offline_segment_ranges() {
        const SIZE: usize = 16 * 1024 * 1024;
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/large"))
            .and(header("range", "bytes=0-0"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", format!("bytes 0-0/{SIZE}"))
                    .insert_header("etag", "\"large-fixture\"")
                    .set_body_bytes(vec![1]),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/large"))
            .and(header("range", format!("bytes=0-{}", SIZE / 2 - 1)))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", format!("bytes 0-{}/{SIZE}", SIZE / 2 - 1))
                    .insert_header("etag", "\"large-fixture\"")
                    .set_body_bytes(vec![1; SIZE / 2]),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/large"))
            .and(header("range", format!("bytes={}-{}", SIZE / 2, SIZE - 1)))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header(
                        "content-range",
                        format!("bytes {}-{}/{SIZE}", SIZE / 2, SIZE - 1),
                    )
                    .insert_header("etag", "\"large-fixture\"")
                    .set_body_bytes(vec![2; SIZE / 2]),
            )
            .expect(1)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let output = directory.path().join("large.bin");
        let config = DownloadConfig {
            maximum_segments_per_file: 2,
            persistent_byte_map_enabled: false,
            ..DownloadConfig::default()
        };
        let manager = DownloadManager::new(config, None);
        let (events, receiver) = mpsc::channel(32);
        let drain_events = tokio::spawn(async move {
            let mut receiver = receiver;
            while receiver.recv().await.is_some() {}
        });
        let job = DownloadJob::http(
            "large",
            "large.bin",
            format!("{}/large", server.uri()),
            &output,
            Some(SIZE as u64),
        );

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.completed, 1);
        let bytes = tokio::fs::read(output).await.unwrap();
        assert_eq!(bytes.len(), SIZE);
        assert!(bytes[..SIZE / 2].iter().all(|byte| *byte == 1));
        assert!(bytes[SIZE / 2..].iter().all(|byte| *byte == 2));
        drain_events.await.unwrap();
        server.verify().await;
    }

    #[tokio::test]
    async fn cancelled_segmented_download_keeps_segment_sidecars_for_resume() {
        const SIZE: usize = 16 * 1024 * 1024;
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/large"))
            .and(header("range", "bytes=0-0"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", format!("bytes 0-0/{SIZE}"))
                    .insert_header("etag", "\"large-fixture\"")
                    .set_body_bytes(vec![1]),
            )
            .mount(&server)
            .await;
        for (range, content_range, byte) in [
            (
                format!("bytes=0-{}", SIZE / 2 - 1),
                format!("bytes 0-{}/{SIZE}", SIZE / 2 - 1),
                1_u8,
            ),
            (
                format!("bytes={}-{}", SIZE / 2, SIZE - 1),
                format!("bytes {}-{}/{SIZE}", SIZE / 2, SIZE - 1),
                2_u8,
            ),
        ] {
            Mock::given(method("GET"))
                .and(path("/large"))
                .and(header("range", range.as_str()))
                .respond_with(
                    ResponseTemplate::new(206)
                        .set_delay(Duration::from_millis(500))
                        .insert_header("content-range", content_range)
                        .insert_header("etag", "\"large-fixture\"")
                        .set_body_bytes(vec![byte; SIZE / 2]),
                )
                .mount(&server)
                .await;
        }
        let directory = TempDir::new().unwrap();
        let output = directory.path().join("large.bin");
        let config = DownloadConfig {
            maximum_segments_per_file: 2,
            ..DownloadConfig::default()
        };
        let server_uri = server.uri();
        let new_job = |output: &std::path::Path| {
            DownloadJob::http(
                "large-cancelled",
                "large.bin",
                format!("{server_uri}/large"),
                output,
                Some(SIZE as u64),
            )
        };
        let manager = DownloadManager::new(config.clone(), None);
        let control = manager.control();
        let (events, receiver) = mpsc::channel(32);
        let drain_events = tokio::spawn(async move {
            let mut receiver = receiver;
            while receiver.recv().await.is_some() {}
        });
        let first_job = new_job(&output);
        let run = tokio::spawn(async move { manager.run(vec![first_job], events).await });

        // Wait until the segmented transfer is in flight: its manifest
        // and at least one segment sidecar exist on disk.
        let manifest = directory.path().join("large.bin.part.segments.json");
        let started = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let has_segment = std::fs::read_dir(directory.path()).is_ok_and(|entries| {
                    entries.flatten().any(|entry| {
                        entry
                            .file_name()
                            .to_string_lossy()
                            .contains(".part.segment.")
                    })
                });
                if manifest.exists() && has_segment {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        assert!(started.is_ok(), "segmented download did not start in time");

        control.cancel();
        let report = run.await.unwrap().unwrap();
        assert_eq!(report.paused, 1);

        // Cancelling must keep the partial transfer state, like the
        // single-stream path keeps its .part file, so a later run can
        // resume the segmented download instead of starting over.
        assert!(
            manifest.exists(),
            "segment manifest was discarded on cancel"
        );
        let segment_count = std::fs::read_dir(directory.path())
            .unwrap()
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .contains(".part.segment.")
            })
            .count();
        assert!(
            segment_count >= 1,
            "segment sidecars were discarded on cancel"
        );

        // A fresh manager (as after an app restart) resumes and completes.
        let manager = DownloadManager::new(config, None);
        let (events, receiver) = mpsc::channel(32);
        let drain_events_2 = tokio::spawn(async move {
            let mut receiver = receiver;
            while receiver.recv().await.is_some() {}
        });
        let report = manager.run(vec![new_job(&output)], events).await.unwrap();
        assert_eq!(report.completed, 1, "resume report: {report:?}");
        let bytes = tokio::fs::read(&output).await.unwrap();
        assert_eq!(bytes.len(), SIZE);
        assert!(bytes[..SIZE / 2].iter().all(|byte| *byte == 1));
        assert!(bytes[SIZE / 2..].iter().all(|byte| *byte == 2));
        drain_events.await.unwrap();
        drain_events_2.await.unwrap();
    }

    #[tokio::test]
    async fn paused_manager_does_not_start_jobs_until_resumed() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/file"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"ok".to_vec()))
            .expect(1)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let job = DownloadJob::http(
            "paused",
            "file",
            format!("{}/file", server.uri()),
            directory.path().join("file"),
            Some(2),
        );
        let manager = DownloadManager::new(DownloadConfig::default(), None);
        let control = manager.control();
        control.pause();
        let (events, mut receiver) = mpsc::channel(32);
        let run = tokio::spawn(async move { manager.run(vec![job], events).await });

        assert!(matches!(
            receiver.recv().await,
            Some(DownloadEvent::Queued { .. })
        ));
        assert!(
            tokio::time::timeout(Duration::from_millis(50), receiver.recv())
                .await
                .is_err()
        );
        control.resume();
        let report = run.await.unwrap().unwrap();

        assert_eq!(report.completed, 1);
        server.verify().await;
    }

    #[tokio::test]
    async fn pausing_in_flight_http_headers_retries_after_resume() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/slow"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_delay(Duration::from_millis(250))
                    .set_body_bytes(b"ok".to_vec()),
            )
            .expect(2)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let output = directory.path().join("slow.bin");
        let job = DownloadJob::http(
            "slow",
            "slow.bin",
            format!("{}/slow", server.uri()),
            &output,
            Some(2),
        );
        let manager = DownloadManager::new(DownloadConfig::default(), None);
        let control = manager.control();
        let (events, mut receiver) = mpsc::channel(32);
        let run = tokio::spawn(async move { manager.run(vec![job], events).await });
        assert!(matches!(
            receiver.recv().await,
            Some(DownloadEvent::Queued { .. })
        ));
        assert!(matches!(
            receiver.recv().await,
            Some(DownloadEvent::Started { .. })
        ));
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if !server
                    .received_requests()
                    .await
                    .unwrap_or_default()
                    .is_empty()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();

        control.pause();
        let mut saw_paused = false;
        for _ in 0..4 {
            if matches!(
                tokio::time::timeout(Duration::from_secs(1), receiver.recv())
                    .await
                    .unwrap(),
                Some(DownloadEvent::StatusChanged {
                    status: DownloadStatus::Paused,
                    ..
                })
            ) {
                saw_paused = true;
                break;
            }
        }
        assert!(saw_paused);
        control.resume();
        let report = run.await.unwrap().unwrap();

        assert_eq!(report.completed, 1);
        assert_eq!(tokio::fs::read(output).await.unwrap(), b"ok");
        server.verify().await;
    }

    #[tokio::test]
    async fn mega_download_uses_mega_client_decryption() {
        let plaintext = b"decrypted mega fixture";
        let key = [7_u8; 16];
        let iv = [9_u8; 8];
        let encrypted = encrypt_download_data(plaintext, &key, &iv).unwrap();
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/cipher"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(encrypted.ciphertext))
            .expect(1)
            .mount(&server)
            .await;

        let directory = TempDir::new().unwrap();
        let output = directory.path().join("mega.bin");
        let job = DownloadJob::mega(
            "mega",
            "mega.bin",
            MegaDownloadSource {
                url: format!("{}/cipher", server.uri()),
                file_key: key.to_vec(),
                iv: iv.to_vec(),
                meta_mac: encrypted.meta_mac.to_vec(),
                expected_cipher_size: Some(plaintext.len() as u64),
            },
            &output,
            Some(plaintext.len() as u64),
        );
        let manager = DownloadManager::new(DownloadConfig::default(), None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.completed, 1);
        assert_eq!(tokio::fs::read(output).await.unwrap(), plaintext);
    }

    #[tokio::test]
    async fn required_link_resolver_downloads_resolved_url_and_keeps_source_in_history() {
        let resolver_server = MockServer::start().await;
        let file_server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "download": format!("{}/actual-file", file_server.uri()),
                "filename": "actual.bin",
                "filesize": 6
            })))
            .expect(1)
            .mount(&resolver_server)
            .await;
        Mock::given(method("GET"))
            .and(path("/actual-file"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"actual".to_vec()))
            .expect(1)
            .mount(&file_server)
            .await;
        let directory = TempDir::new().unwrap();
        let source_url = "https://share.example/s/private-share";
        let history = std::sync::Arc::new(DownloadHistoryStore::new(
            directory.path().join("history.json"),
        ));
        let resolver = DebridLinkResolver::new(
            DebridProvider::RealDebrid,
            "fixture-token",
            format!("{}/resolve", resolver_server.uri()),
            reqwest::Client::new(),
        )
        .unwrap();
        let manager = DownloadManager::new(DownloadConfig::default(), None)
            .with_history_store(history.clone())
            .with_link_resolver(std::sync::Arc::new(resolver));
        let mut job = DownloadJob::http(
            "resolved",
            "actual.bin",
            source_url,
            directory.path().join("actual.bin"),
            None,
        );
        job.requires_link_resolver = true;
        let (events, _receiver) = mpsc::channel(32);

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.completed, 1);
        assert_eq!(
            tokio::fs::read(directory.path().join("actual.bin"))
                .await
                .unwrap(),
            b"actual"
        );
        let entry = history.get_all().await.unwrap().remove(0);
        assert_eq!(entry.source_url, source_url);
        assert_eq!(entry.expected_size, 6);
        assert_eq!(entry.effective_route_name, "Real-Debrid");
        resolver_server.verify().await;
        file_server.verify().await;
    }

    #[tokio::test]
    async fn manager_rejects_bad_remote_checksum_without_final_file() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/bad"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("content-md5", "AAAAAAAAAAAAAAAAAAAAAA==")
                    .set_body_bytes(b"not the expected content".to_vec()),
            )
            .expect(1)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let output = directory.path().join("bad.bin");
        let job = DownloadJob::http(
            "bad-checksum",
            "bad.bin",
            format!("{}/bad", server.uri()),
            &output,
            None,
        );
        let config = DownloadConfig {
            max_retries: 0,
            ..DownloadConfig::default()
        };
        let manager = DownloadManager::new(config, None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.failed, 1);
        assert!(!output.exists());
        assert!(!output.with_extension("bin.part").exists());
    }

    #[tokio::test]
    async fn scheduler_obeys_priority_and_per_host_limit() {
        let server = MockServer::start().await;
        for resource_path in ["/low", "/high", "/other"] {
            Mock::given(method("GET"))
                .and(path(resource_path))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_delay(Duration::from_millis(100))
                        .set_body_bytes(vec![1; 32]),
                )
                .mount(&server)
                .await;
        }
        let directory = TempDir::new().unwrap();
        let mut low = DownloadJob::http(
            "low",
            "low",
            format!("{}/low", server.uri()),
            directory.path().join("low"),
            Some(32),
        );
        low.priority = 0;
        let mut high = DownloadJob::http(
            "high",
            "high",
            format!("{}/high", server.uri()),
            directory.path().join("high"),
            Some(32),
        );
        high.priority = 10;
        let config = DownloadConfig {
            max_concurrent: 2,
            max_concurrent_per_host: 1,
            ..DownloadConfig::default()
        };
        let manager = DownloadManager::new(config, None);
        let (events, mut receiver) = mpsc::channel(64);

        let started_at = std::time::Instant::now();
        let report = manager
            .run(
                vec![
                    low,
                    high,
                    DownloadJob::http(
                        "other",
                        "other",
                        format!("{}/other", server.uri()),
                        directory.path().join("other"),
                        Some(32),
                    ),
                ],
                events,
            )
            .await
            .unwrap();

        assert_eq!(report.completed, 3);
        assert!(started_at.elapsed() >= Duration::from_millis(250));
        let mut started = Vec::new();
        while let Ok(Some(event)) =
            tokio::time::timeout(Duration::from_millis(5), receiver.recv()).await
        {
            if let DownloadEvent::Started { id } = event {
                started.push(id);
            }
        }
        assert_eq!(started.first().map(String::as_str), Some("high"));
    }

    struct CountingResponder {
        active: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        maximum: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Respond for CountingResponder {
        fn respond(&self, _request: &Request) -> ResponseTemplate {
            use std::sync::atomic::Ordering;

            let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.maximum.fetch_max(active, Ordering::SeqCst);
            let counter = self.active.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                counter.fetch_sub(1, Ordering::SeqCst);
            });
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(100))
                .set_body_bytes(b"ok".to_vec())
        }
    }

    #[tokio::test]
    async fn global_limits_bound_concurrent_downloads_across_managers() {
        use std::sync::atomic::Ordering;

        let active = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let maximum = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(CountingResponder {
                active: active.clone(),
                maximum: maximum.clone(),
            })
            .expect(2)
            .mount(&server)
            .await;

        let directory = TempDir::new().unwrap();
        let limits = std::sync::Arc::new(GlobalLimits::new(1, 2, 0));
        let config = DownloadConfig {
            max_concurrent: 4,
            max_concurrent_per_host: 4,
            ..DownloadConfig::default()
        };
        let first_manager =
            DownloadManager::new(config.clone(), None).with_global_limits(limits.clone());
        let second_manager = DownloadManager::new(config, None).with_global_limits(limits);
        let first_job = DownloadJob::http(
            "global-first",
            "first.bin",
            format!("{}/first", server.uri()),
            directory.path().join("first.bin"),
            Some(2),
        );
        let second_job = DownloadJob::http(
            "global-second",
            "second.bin",
            format!("{}/second", server.uri()),
            directory.path().join("second.bin"),
            Some(2),
        );
        let (first_events, first_receiver) = mpsc::channel(32);
        let (second_events, second_receiver) = mpsc::channel(32);
        let drain_first = tokio::spawn(async move {
            let mut receiver = first_receiver;
            while receiver.recv().await.is_some() {}
        });
        let drain_second = tokio::spawn(async move {
            let mut receiver = second_receiver;
            while receiver.recv().await.is_some() {}
        });

        let (first, second) = tokio::join!(
            first_manager.run(vec![first_job], first_events),
            second_manager.run(vec![second_job], second_events),
        );

        assert_eq!(first.unwrap().completed, 1);
        assert_eq!(second.unwrap().completed, 1);
        assert_eq!(maximum.load(Ordering::SeqCst), 1);
        drain_first.await.unwrap();
        drain_second.await.unwrap();
        server.verify().await;
    }

    #[tokio::test]
    async fn download_manager_can_run_again_after_a_completed_run() {
        let directory = TempDir::new().unwrap();
        let manager = DownloadManager::new(DownloadConfig::default(), None);
        manager.control().cancel();
        let job = || {
            DownloadJob::http(
                "repeat",
                "repeat.bin",
                "https://example.invalid/repeat".to_owned(),
                directory.path().join("repeat.bin"),
                Some(1),
            )
        };
        let (events, _receiver) = mpsc::channel(16);
        let first = manager.run(vec![job()], events).await;
        let (events, mut receiver) = mpsc::channel(16);
        let second = manager.run(vec![job()], events).await;

        assert!(first.is_ok_and(|report| report.paused == 1));
        assert!(second.is_ok_and(|report| report.paused == 1));
        assert!(matches!(
            receiver.try_recv(),
            Ok(DownloadEvent::Queued { .. })
        ));
    }

    #[tokio::test]
    async fn history_upsert_many_preserves_status_values_and_route_fields() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("history.json");
        let store = DownloadHistoryStore::new(&path);
        let mut first = history_entry(directory.path().join("one.bin"));
        first.status = DownloadStatus::Paused;
        first.requested_route_id = "automatic".into();
        first.effective_route_id = "account:test".into();
        first.effective_route_name = "Test route".into();
        let mut second = history_entry(directory.path().join("two.bin"));
        second.id = "00000000-0000-4000-8000-000000000002".into();

        store.upsert_many(&[first.clone(), second]).await.unwrap();
        let all = store.get_all().await.unwrap();

        assert_eq!(all.len(), 2);
        assert!(all.iter().any(|entry| {
            entry.status == DownloadStatus::Paused
                && entry.requested_route_id == "automatic"
                && entry.effective_route_name == "Test route"
        }));
    }

    #[tokio::test]
    async fn manager_retries_transient_http_errors_up_to_configured_limit() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/retry"))
            .respond_with(ResponseTemplate::new(503))
            .expect(2)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let job = DownloadJob::http(
            "retry",
            "retry.bin",
            format!("{}/retry", server.uri()),
            directory.path().join("retry.bin"),
            Some(1),
        );
        let config = DownloadConfig {
            max_retries: 1,
            retry_delay: Duration::ZERO,
            ..DownloadConfig::default()
        };
        let manager = DownloadManager::new(config, None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.failed, 1);
        assert_eq!(report.failures[0].id, "retry");
        server.verify().await;
    }

    struct CloudflareRetryResponder {
        redirect_location: String,
    }

    impl Respond for CloudflareRetryResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let has_refreshed_cookie = request
                .headers
                .get("cookie")
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.contains("clearance=refreshed"))
                && request
                    .headers
                    .get("user-agent")
                    .and_then(|value| value.to_str().ok())
                    == Some("browser-fixture");
            if has_refreshed_cookie {
                ResponseTemplate::new(302)
                    .insert_header("location", self.redirect_location.as_str())
            } else {
                ResponseTemplate::new(403)
            }
        }
    }

    struct RejectRedirectCookieResponder;

    impl Respond for RejectRedirectCookieResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            if request
                .headers
                .get("cookie")
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.contains("clearance=refreshed"))
            {
                ResponseTemplate::new(403)
            } else {
                ResponseTemplate::new(200).set_body_bytes(b"download".to_vec())
            }
        }
    }

    #[tokio::test]
    async fn manager_refreshes_flaresolverr_session_after_http_challenge() {
        let solver = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                r#"{"status":"ok","solution":{"userAgent":"browser-fixture","cookies":[{"name":"clearance","value":"refreshed","domain":"127.0.0.1","path":"/","secure":false}]}}"#,
            ))
            .expect(1)
            .mount(&solver)
            .await;

        let foreign = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/final"))
            .respond_with(RejectRedirectCookieResponder)
            .expect(1)
            .mount(&foreign)
            .await;

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/download"))
            .respond_with(CloudflareRetryResponder {
                redirect_location: format!("{}/final", foreign.uri()),
            })
            .expect(2)
            .mount(&server)
            .await;

        let directory = TempDir::new().unwrap();
        let job = DownloadJob::http(
            "flare-retry",
            "flare-retry.bin",
            format!("{}/download", server.uri()),
            directory.path().join("flare-retry.bin"),
            Some(8),
        );
        let config = DownloadConfig {
            max_retries: 1,
            retry_delay: Duration::ZERO,
            ..DownloadConfig::default()
        };
        let sensitive_client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let manager = DownloadManager::new(config, None)
            .with_flare_solverr(
                solver.uri(),
                Duration::from_secs(2),
                NetworkConfiguration {
                    proxy_mode: cfb_net::ProxyMode::Direct,
                    ..NetworkConfiguration::default()
                },
            )
            .with_sensitive_http_client(sensitive_client);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.completed, 1);
        assert_eq!(
            tokio::fs::read(directory.path().join("flare-retry.bin"))
                .await
                .unwrap(),
            b"download"
        );
        solver.verify().await;
        server.verify().await;
        foreign.verify().await;
    }

    struct CookieRedirectResponder;

    impl Respond for CookieRedirectResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            if request.url.path() == "/private/source" {
                ResponseTemplate::new(302).insert_header("location", "/public/final")
            } else if request
                .headers
                .get("cookie")
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.contains("clearance=secret"))
            {
                ResponseTemplate::new(403)
            } else {
                ResponseTemplate::new(200).set_body_bytes(b"download".to_vec())
            }
        }
    }

    #[tokio::test]
    async fn refreshed_cookie_is_rechecked_before_following_a_redirect() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(CookieRedirectResponder)
            .expect(2)
            .mount(&server)
            .await;

        let directory = TempDir::new().unwrap();
        let session = CloudflareSession::new(
            "browser-fixture",
            vec![FlareSolverrCookie {
                name: "clearance".into(),
                value: "secret".into(),
                domain: "127.0.0.1".into(),
                path: "/private".into(),
                secure: false,
            }],
        );
        let job = DownloadJob::http(
            "redirect-cookie",
            "redirect-cookie.bin",
            format!("{}/private/source", server.uri()),
            directory.path().join("redirect-cookie.bin"),
            Some(8),
        )
        .with_cloudflare_session(session);
        let sensitive_client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let manager = DownloadManager::new(
            DownloadConfig {
                segmented_downloads_enabled: false,
                retry_delay: Duration::ZERO,
                ..DownloadConfig::default()
            },
            None,
        )
        .with_sensitive_http_client(sensitive_client);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.completed, 1);
        assert_eq!(
            tokio::fs::read(directory.path().join("redirect-cookie.bin"))
                .await
                .unwrap(),
            b"download"
        );
        server.verify().await;
    }

    #[tokio::test]
    async fn cancelled_before_start_persists_queued_jobs_as_paused() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/never"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let history = std::sync::Arc::new(DownloadHistoryStore::new(
            directory.path().join("history.json"),
        ));
        let job = DownloadJob::http(
            "cancelled",
            "cancelled.bin",
            format!("{}/never", server.uri()),
            directory.path().join("cancelled.bin"),
            Some(1),
        );
        let manager = DownloadManager::new(DownloadConfig::default(), None)
            .with_history_store(history.clone());
        manager.control().cancel();
        let (events, _receiver) = mpsc::channel(32);

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.paused, 1);
        assert_eq!(
            history.get_all().await.unwrap()[0].status,
            DownloadStatus::Paused
        );
        server.verify().await;
    }

    #[tokio::test]
    async fn history_write_failure_does_not_abort_transfer() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/file"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"ok".to_vec()))
            .expect(1)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let output = directory.path().join("file.bin");
        let history = std::sync::Arc::new(DownloadHistoryStore::new(directory.path()));
        let manager =
            DownloadManager::new(DownloadConfig::default(), None).with_history_store(history);
        let job = DownloadJob::http(
            "history-error",
            "file.bin",
            format!("{}/file", server.uri()),
            &output,
            Some(2),
        );
        let (events, _receiver) = mpsc::channel(32);

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.completed, 1);
        assert_eq!(tokio::fs::read(output).await.unwrap(), b"ok");
        server.verify().await;
    }

    #[tokio::test]
    async fn existing_file_can_be_skipped_without_a_request() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/skip"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let output = directory.path().join("existing.bin");
        tokio::fs::write(&output, b"keep").await.unwrap();
        let mut job = DownloadJob::http(
            "skip",
            "existing.bin",
            format!("{}/skip", server.uri()),
            &output,
            Some(4),
        );
        job.overwrite_existing = false;
        let manager = DownloadManager::new(DownloadConfig::default(), None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.skipped, 1);
        assert_eq!(tokio::fs::read(output).await.unwrap(), b"keep");
        server.verify().await;
    }

    #[tokio::test]
    async fn old_plaintext_source_url_history_remains_readable() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("legacy-history.json");
        tokio::fs::write(
            &path,
            r#"[{"Id":"legacy","CloudService":6,"FileName":"legacy.bin","SourceUrl":"https://files.example/legacy.bin","SavePath":"legacy.bin","Status":2}]"#,
        )
        .await
        .unwrap();

        let restored = DownloadHistoryStore::new(path).get_all().await.unwrap();

        assert_eq!(restored[0].source_url, "https://files.example/legacy.bin");
        assert!(!restored[0].has_known_size);
    }

    #[test]
    fn history_retry_job_preserves_unknown_size_and_resolver_requirement() {
        let directory = TempDir::new().unwrap();
        let mut entry = history_entry(directory.path().join("retry.bin"));
        entry.expected_size = 0;
        entry.has_known_size = false;
        entry.requires_link_resolver = true;

        let retry = entry.to_retry_job().unwrap();

        assert_eq!(retry.expected_size, None);
        assert!(retry.requires_link_resolver);
        assert_eq!(retry.id, entry.id);
    }

    #[test]
    fn history_retry_job_rejects_negative_size_and_relative_destination() {
        let mut entry = DownloadHistoryEntry::new("invalid.bin", "relative.bin");
        entry.source_url = "https://files.example/invalid.bin".into();
        assert!(entry.to_retry_job().is_none());
        entry.save_path = std::env::temp_dir()
            .join("invalid.bin")
            .to_string_lossy()
            .into_owned();
        entry.expected_size = -1;
        assert!(entry.to_retry_job().is_none());
    }

    #[test]
    fn history_retry_job_refuses_native_mega_entries() {
        let directory = TempDir::new().unwrap();

        // A native MEGA job round-tripped through history: the persisted
        // `SourceUrl` is the CDN URL for the encrypted payload, without the
        // file key/IV/MAC needed to decrypt it, so it must never be retried
        // as a plain HTTP download (that would write ciphertext to disk).
        let job = DownloadJob::mega(
            "mega-retry",
            "mega.bin",
            MegaDownloadSource {
                url: "https://cdn.example/mega.bin".into(),
                file_key: vec![7; 16],
                iv: vec![9; 8],
                meta_mac: vec![0; 8],
                expected_cipher_size: Some(10),
            },
            directory.path().join("mega.bin"),
            Some(10),
        );
        let entry = job.history_entry();
        assert!(entry.is_native_mega());
        assert!(entry.to_retry_job().is_none());

        // Legacy MEGA entries (C# `CloudServiceType.Mega` = 1) may lack the
        // newer route fields entirely and must still be refused.
        let mut legacy = history_entry(directory.path().join("legacy.bin"));
        legacy.cloud_service = 1;
        legacy.effective_route_id.clear();
        legacy.effective_route_name.clear();
        assert!(legacy.is_native_mega());
        assert!(legacy.to_retry_job().is_none());

        // The native route marker alone (service lost or mislabelled) must
        // also refuse the retry.
        let mut routed = history_entry(directory.path().join("routed.bin"));
        routed.effective_route_id = cfb_net::route_ids::MEGA_NATIVE.into();
        assert!(routed.is_native_mega());
        assert!(routed.to_retry_job().is_none());
    }

    #[test]
    fn history_retry_job_still_retries_plain_http_entries() {
        let directory = TempDir::new().unwrap();
        let mut entry = history_entry(directory.path().join("plain.bin"));
        entry.effective_route_id = "direct".into();
        entry.effective_route_name = "Direct".into();

        assert!(!entry.is_native_mega());
        let retry = entry.to_retry_job().unwrap();

        assert!(matches!(retry.source, DownloadSource::Http { .. }));
        assert_eq!(retry.source_url(), entry.source_url);
    }

    #[test]
    fn bandwidth_configuration_uses_cfb_net_limiter() {
        let limiter = BandwidthLimiter::new(64);
        assert!(limiter.is_limited());
        assert_eq!(limiter.bytes_per_second(), 64 * 1024);
    }

    #[test]
    fn cloud_file_conversion_keeps_download_metadata_and_local_override() {
        let directory = TempDir::new().unwrap();
        let mut file = cfb_model::CloudFile::new(
            "remote-name.bin",
            cfb_model::min_datetime(),
            cfb_model::min_datetime(),
            42,
        );
        file.path = "/remote/path.bin".into();
        file.public_url = Some("https://files.example/path.bin".into());
        file.local_name_override = "local-name.bin".into();
        file.download_history_id = Some("existing-history-id".into());
        file.download_priority = 7;
        file.requires_link_resolver = true;

        let job =
            DownloadJob::from_cloud_file(&file, directory.path().join("local-name.bin")).unwrap();

        assert_eq!(job.id, "existing-history-id");
        assert_eq!(job.file_name, "local-name.bin");
        assert_eq!(job.expected_size, Some(42));
        assert_eq!(job.cloud_path, "/remote/path.bin");
        assert_eq!(job.priority, 7);
        assert!(job.requires_link_resolver);
    }

    #[tokio::test]
    async fn manager_records_completed_file_in_cfb_model_checksum_manifest() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/file"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"manifest data".to_vec()))
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let output = directory.path().join("manifest.bin");
        let manifest = std::sync::Arc::new(ChecksumManifestStore::new(
            directory.path().join("checksums.json"),
        ));
        let manager = DownloadManager::new(DownloadConfig::default(), Some(manifest.clone()));
        let (events, _receiver) = mpsc::channel(32);
        let job = DownloadJob::http(
            "manifest",
            "manifest.bin",
            format!("{}/file", server.uri()),
            &output,
            Some(13),
        );

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.completed, 1);
        assert_eq!(manifest.verify_file(&output).unwrap(), Some(true));
    }

    #[tokio::test]
    async fn manifest_write_failure_does_not_fail_the_download() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/file"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"manifest data".to_vec()))
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let output = directory.path().join("manifest.bin");
        let manifest_path = directory.path().join("checksums.json");
        // A directory at the manifest path makes the write fail.
        std::fs::create_dir(&manifest_path).unwrap();
        let manifest = std::sync::Arc::new(ChecksumManifestStore::new(&manifest_path));
        let history = std::sync::Arc::new(DownloadHistoryStore::new(
            directory.path().join("history.json"),
        ));
        let config = DownloadConfig {
            record_sha256: true,
            ..DownloadConfig::default()
        };
        let manager =
            DownloadManager::new(config, Some(manifest)).with_history_store(history.clone());
        let (events, _receiver) = mpsc::channel(32);
        let job = DownloadJob::http(
            "manifest",
            "manifest.bin",
            format!("{}/file", server.uri()),
            &output,
            Some(13),
        );

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.completed, 1);
        let entry = history.get_all().await.unwrap().remove(0);
        assert!(
            entry.error.contains("Checksum manifest"),
            "warning should reach history: {}",
            entry.error
        );
    }

    #[tokio::test]
    async fn zip_post_processing_extracts_files_without_removing_archive() {
        let directory = TempDir::new().unwrap();
        let archive_path = directory.path().join("bundle.zip");
        let archive = std::fs::File::create(&archive_path).unwrap();
        let mut writer = ZipWriter::new(archive);
        writer
            .start_file("folder/readme.txt", SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut writer, b"archive content").unwrap();
        writer.finish().unwrap();
        let config = DownloadConfig {
            archive_post_processing_enabled: true,
            ..DownloadConfig::default()
        };

        let result = process_download(
            &archive_path,
            &config,
            &tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap();

        assert!(result.processed);
        assert!(archive_path.is_file());
        assert_eq!(
            tokio::fs::read_to_string(directory.path().join("bundle/folder/readme.txt"))
                .await
                .unwrap(),
            "archive content"
        );
    }

    #[tokio::test]
    async fn zip_post_processing_rejects_parent_directory_traversal() {
        let directory = TempDir::new().unwrap();
        let archive_path = directory.path().join("unsafe.zip");
        let archive = std::fs::File::create(&archive_path).unwrap();
        let mut writer = ZipWriter::new(archive);
        writer
            .start_file("../escape.txt", SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut writer, b"must not escape").unwrap();
        writer.finish().unwrap();
        let config = DownloadConfig {
            archive_post_processing_enabled: true,
            ..DownloadConfig::default()
        };

        let result = process_download(
            &archive_path,
            &config,
            &tokio_util::sync::CancellationToken::new(),
        )
        .await;

        assert!(matches!(result, Err(PostProcessingError::UnsafeArchive)));
        assert!(!directory.path().join("escape.txt").exists());
    }

    #[tokio::test]
    async fn html_interstitial_is_rejected_without_committing_the_payload() {
        let server = MockServer::start().await;
        let html = b"<html>login required</html>";
        Mock::given(method("GET"))
            .and(path("/file.zip"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("content-type", "text/html; charset=utf-8")
                    .set_body_bytes(html.to_vec()),
            )
            .expect(1)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let output = directory.path().join("file.zip");
        let history = std::sync::Arc::new(DownloadHistoryStore::new(
            directory.path().join("history.json"),
        ));
        let manager = DownloadManager::new(
            DownloadConfig {
                max_retries: 0,
                ..DownloadConfig::default()
            },
            None,
        )
        .with_history_store(history.clone());
        let job = DownloadJob::http(
            "interstitial",
            "file.zip",
            format!("{}/file.zip", server.uri()),
            &output,
            Some(html.len() as u64),
        );
        let (events, _receiver) = mpsc::channel(32);

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.failed, 1);
        assert!(!output.exists());
        assert!(!output.with_extension("zip.part").exists());
        assert_eq!(
            history.get_all().await.unwrap()[0].status,
            DownloadStatus::Failed
        );
        server.verify().await;
    }

    #[tokio::test]
    async fn transfer_artifact_path_collisions_are_rejected_before_requests() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"payload".to_vec()))
            .expect(0)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let first = directory.path().join("x");
        let second = directory.path().join("x.part");
        let jobs = vec![
            DownloadJob::http("first", "x", server.uri(), &first, None),
            DownloadJob::http("second", "x.part", server.uri(), &second, None),
        ];
        let manager = DownloadManager::new(DownloadConfig::default(), None);
        let (events, _receiver) = mpsc::channel(32);

        let result = manager.run(jobs, events).await;

        assert!(matches!(result, Err(DownloadError::InvalidJob(_))));
        assert!(!first.exists());
        assert!(!second.exists());
        server.verify().await;
    }

    #[tokio::test]
    async fn windows_unsafe_download_target_is_rejected_before_writing() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"payload".to_vec()))
            .expect(0)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let output = directory.path().join("NUL.bin");
        let job = DownloadJob::http("unsafe", "NUL.bin", server.uri(), &output, None);
        let manager = DownloadManager::new(DownloadConfig::default(), None);
        let (events, _receiver) = mpsc::channel(32);

        let result = manager.run(vec![job], events).await;

        assert!(matches!(result, Err(DownloadError::InvalidJob(_))));
        assert!(!output.exists());
        server.verify().await;
    }

    #[tokio::test]
    async fn repeated_run_does_not_repeat_a_completed_download() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/once"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"once".to_vec()))
            .expect(1)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let history = std::sync::Arc::new(DownloadHistoryStore::new(
            directory.path().join("history.json"),
        ));
        let job = DownloadJob::http(
            "repeat",
            "once.bin",
            format!("{}/once", server.uri()),
            directory.path().join("once.bin"),
            Some(4),
        );
        let manager = DownloadManager::new(DownloadConfig::default(), None)
            .with_history_store(history.clone());
        let (events, _receiver) = mpsc::channel(32);
        let first = manager.run(vec![job.clone()], events).await.unwrap();
        let (events, _receiver) = mpsc::channel(32);

        let second = manager.run(vec![job], events).await.unwrap();

        assert_eq!(first.completed, 1);
        assert_eq!(second.completed, 0);
        assert_eq!(
            history.get_all().await.unwrap()[0].status,
            DownloadStatus::Completed
        );
        server.verify().await;
    }

    #[tokio::test]
    async fn completed_history_does_not_skip_the_same_job_at_a_new_destination() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/file"))
            .respond_with(ResponseTemplate::new(200).set_body_string("data"))
            .expect(2)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let history = std::sync::Arc::new(DownloadHistoryStore::new(
            directory.path().join("history.json"),
        ));
        let mut job = DownloadJob::http(
            "renamed",
            "old.bin",
            format!("{}/file", server.uri()),
            directory.path().join("old.bin"),
            Some(4),
        );
        let manager =
            DownloadManager::new(DownloadConfig::default(), None).with_history_store(history);
        let (events, _receiver) = mpsc::channel(32);
        assert_eq!(
            manager
                .run(vec![job.clone()], events)
                .await
                .unwrap()
                .completed,
            1
        );

        let new_path = directory.path().join("renamed.bin");
        job.file_name = "renamed.bin".into();
        job.save_path = new_path.to_string_lossy().into_owned();
        let (events, _receiver) = mpsc::channel(32);
        assert_eq!(manager.run(vec![job], events).await.unwrap().completed, 1);
        assert_eq!(std::fs::read(new_path).unwrap(), b"data");
    }

    #[test]
    fn validates_that_jobs_have_distinct_ids() {
        let directory = TempDir::new().unwrap();
        let jobs = ["first.bin", "second.bin"].map(|name| {
            DownloadJob::http(
                "same-job",
                name,
                format!("https://example.com/{name}"),
                directory.path().join(name),
                None,
            )
        });
        assert!(matches!(
            validate_jobs(&jobs),
            Err(DownloadError::InvalidJob(_))
        ));
    }

    #[tokio::test]
    async fn mega_history_uses_the_mega_service_and_native_route() {
        let directory = TempDir::new().unwrap();
        let job = DownloadJob::mega(
            "mega-history",
            "mega.bin",
            MegaDownloadSource {
                url: "https://mega.example/cipher".into(),
                file_key: vec![7; 16],
                iv: vec![9; 8],
                meta_mac: vec![0; 8],
                expected_cipher_size: None,
            },
            directory.path().join("mega.bin"),
            None,
        );

        let entry = job.history_entry();

        assert_eq!(entry.cloud_service, 1);
        assert_eq!(entry.effective_route_id, "mega-native");
        assert_eq!(entry.effective_route_name, "MEGA native");
    }

    #[test]
    fn generated_history_entry_ids_are_guid_compatible() {
        let directory = TempDir::new().unwrap();
        let job = DownloadJob::http(
            "caller-label",
            "id.bin",
            "https://files.example/id.bin",
            directory.path().join("id.bin"),
            None,
        );

        assert!(uuid::Uuid::parse_str(&job.history_entry().id).is_ok());
    }

    #[tokio::test]
    async fn download_preserves_remote_modification_time() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/dated"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"dated".to_vec()))
            .expect(1)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let output = directory.path().join("dated.bin");
        let remote_modified = chrono::DateTime::from_timestamp(1_600_000_000, 0)
            .unwrap_or_else(|| panic!("fixture timestamp should be representable"));
        let job = DownloadJob::http(
            "dated",
            "dated.bin",
            format!("{}/dated", server.uri()),
            &output,
            Some(5),
        )
        .with_remote_modified_utc(remote_modified);
        let manager = DownloadManager::new(DownloadConfig::default(), None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.completed, 1);
        assert_eq!(
            std::fs::metadata(output)
                .unwrap()
                .modified()
                .unwrap()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
            1_600_000_000
        );
        server.verify().await;
    }

    #[tokio::test]
    async fn only_if_remote_newer_discards_a_stale_partial_before_transfer() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/newer"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"new".to_vec()))
            .expect(1)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let output = directory.path().join("existing.bin");
        std::fs::write(&output, b"old").unwrap();
        let old_modified = std::time::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&output)
            .unwrap()
            .set_modified(old_modified)
            .unwrap();
        let remote_modified = chrono::DateTime::from_timestamp(1_700_000_000, 0)
            .unwrap_or_else(|| panic!("fixture timestamp should be representable"));
        let partial = output.with_file_name("existing.bin.part");
        std::fs::write(&partial, b"stale-partial").unwrap();
        let job = DownloadJob::http(
            "newer",
            "existing.bin",
            format!("{}/newer", server.uri()),
            &output,
            Some(3),
        )
        .with_overwrite_mode(OverwriteMode::IfRemoteNewer)
        .with_remote_modified_utc(remote_modified);
        let manager = DownloadManager::new(DownloadConfig::default(), None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.completed, 1);
        assert_eq!(std::fs::read(output).unwrap(), b"new");
        server.verify().await;
    }

    #[tokio::test]
    async fn only_if_remote_newer_skips_when_the_local_file_is_newer() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let output = directory.path().join("newer-local.bin");
        std::fs::write(&output, b"keep").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&output)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000))
            .unwrap();
        let remote_modified = chrono::DateTime::from_timestamp(1_600_000_000, 0)
            .unwrap_or_else(|| panic!("fixture timestamp should be representable"));
        let job = DownloadJob::http(
            "older-remote",
            "newer-local.bin",
            format!("{}/not-requested", server.uri()),
            &output,
            None,
        )
        .with_overwrite_mode(OverwriteMode::IfRemoteNewer)
        .with_remote_modified_utc(remote_modified);
        let manager = DownloadManager::new(DownloadConfig::default(), None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.skipped, 1);
        assert_eq!(std::fs::read(output).unwrap(), b"keep");
        server.verify().await;
    }

    #[tokio::test]
    async fn ask_overwrite_mode_uses_the_configured_async_decision() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/ask"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"replacement".to_vec()))
            .expect(1)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let output = directory.path().join("ask.bin");
        std::fs::write(&output, b"old").unwrap();
        let job = DownloadJob::http(
            "ask",
            "ask.bin",
            format!("{}/ask", server.uri()),
            &output,
            Some(11),
        )
        .with_overwrite_mode(OverwriteMode::Ask);
        let manager = DownloadManager::new(DownloadConfig::default(), None)
            .with_overwrite_prompt(|_| async { true });
        let (events, _receiver) = mpsc::channel(32);

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.completed, 1);
        assert_eq!(std::fs::read(output).unwrap(), b"replacement");
        server.verify().await;
    }

    #[tokio::test]
    async fn cancelling_an_unanswered_overwrite_request_finishes_without_writing() {
        let directory = TempDir::new().unwrap();
        let output = directory.path().join("ask.bin");
        std::fs::write(&output, b"old").unwrap();
        let (prompted, mut prompt_event) = mpsc::channel(1);
        let manager = DownloadManager::new(DownloadConfig::default(), None).with_overwrite_prompt(
            move |_| {
                let prompted = prompted.clone();
                async move {
                    prompted.send(()).await.unwrap();
                    std::future::pending::<bool>().await
                }
            },
        );
        let control = manager.control();
        let job = DownloadJob::http(
            "ask-cancel",
            "ask.bin",
            "http://127.0.0.1:1/unused",
            &output,
            Some(3),
        )
        .with_overwrite_mode(OverwriteMode::Ask);
        let (events, _receiver) = mpsc::channel(32);
        let worker = tokio::spawn(async move { manager.run(vec![job], events).await });
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(3), prompt_event.recv())
                .await
                .unwrap(),
            Some(())
        );
        control.cancel();
        let report = tokio::time::timeout(Duration::from_secs(3), worker)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(report.paused, 1);
        assert_eq!(std::fs::read(output).unwrap(), b"old");
    }

    #[tokio::test]
    async fn http_transfer_sends_user_agent_basic_auth_and_custom_headers() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/private"))
            .and(header("authorization", "Basic dXNlcjpwYXNz"))
            .and(header("user-agent", "CloudFolderBrowser/1.0"))
            .and(header("cookie", "session=fixture"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"ok".to_vec()))
            .expect(1)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let url = server.uri().replacen("http://", "http://user:pass@", 1);
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            reqwest::header::COOKIE,
            reqwest::header::HeaderValue::from_static("session=fixture"),
        );
        let job = DownloadJob::http(
            "auth",
            "private.bin",
            format!("{url}/private"),
            directory.path().join("private.bin"),
            Some(2),
        )
        .with_request_headers(headers);
        let manager = DownloadManager::new(DownloadConfig::default(), None);
        let (events, _receiver) = mpsc::channel(32);

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.completed, 1);
        server.verify().await;
    }

    #[tokio::test]
    async fn resumed_transfer_validates_whole_representation_checksum() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/resume"))
            .and(header("range", "bytes=3-"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", "bytes 3-5/6")
                    // A whole-representation checksum sent on the 206. (A
                    // Content-MD5 on a 206 would describe only the selected
                    // range bytes, so Digest is the header that must be
                    // validated against the assembled file.)
                    .insert_header(
                        "digest",
                        "SHA-256=WtTEuIaHve9RS/mMK6P99Z/RWL5cLTOqAJ2ar2BeN9g=",
                    )
                    .set_body_bytes(b"def".to_vec()),
            )
            .expect(1)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let output = directory.path().join("resume.bin");
        std::fs::write(output.with_file_name("resume.bin.part"), b"abc").unwrap();
        let job = DownloadJob::http(
            "checksum-resume",
            "resume.bin",
            format!("{}/resume", server.uri()),
            &output,
            Some(6),
        );
        let manager = DownloadManager::new(
            DownloadConfig {
                max_retries: 0,
                ..DownloadConfig::default()
            },
            None,
        );
        let (events, _receiver) = mpsc::channel(32);

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.failed, 1);
        assert!(!output.exists());
        server.verify().await;
    }

    #[tokio::test]
    async fn resolver_retries_are_reported_as_retry_events() {
        let resolver_server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(503))
            .expect(2)
            .mount(&resolver_server)
            .await;
        let directory = TempDir::new().unwrap();
        let resolver = DebridLinkResolver::new(
            DebridProvider::RealDebrid,
            "fixture-token",
            format!("{}/resolve", resolver_server.uri()),
            reqwest::Client::new(),
        )
        .unwrap();
        let manager = DownloadManager::new(
            DownloadConfig {
                max_retries: 1,
                retry_delay: Duration::ZERO,
                ..DownloadConfig::default()
            },
            None,
        )
        .with_link_resolver(std::sync::Arc::new(resolver));
        let mut job = DownloadJob::http(
            "resolver-retry",
            "retry.bin",
            "https://share.example/file",
            directory.path().join("retry.bin"),
            None,
        );
        job.requires_link_resolver = true;
        let (events, mut receiver) = mpsc::channel(32);

        let report = manager.run(vec![job], events).await.unwrap();

        assert_eq!(report.failed, 1);
        assert!(
            std::iter::from_fn(|| receiver.try_recv().ok())
                .any(|event| matches!(event, DownloadEvent::Retry { attempt: 1, .. }))
        );
        resolver_server.verify().await;
    }

    #[tokio::test]
    async fn panicked_worker_releases_host_slot_and_is_reported_as_failed() {
        let server = MockServer::start().await;
        let resolver_called = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let resolver_called_on_request = resolver_called.clone();
        Mock::given(method("GET"))
            .and(path("/next"))
            .respond_with(move |_: &Request| {
                if resolver_called_on_request.load(std::sync::atomic::Ordering::Relaxed) {
                    ResponseTemplate::new(200).set_body_bytes(b"next".to_vec())
                } else {
                    ResponseTemplate::new(400)
                }
            })
            .expect(1)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let panic_job = {
            let mut job = DownloadJob::http(
                "panicking",
                "panic.bin",
                format!("{}/share", server.uri()),
                directory.path().join("panic.bin"),
                None,
            );
            job.priority = 10;
            job.requires_link_resolver = true;
            job
        };
        let next_job = DownloadJob::http(
            "next",
            "next.bin",
            format!("{}/next", server.uri()),
            directory.path().join("next.bin"),
            Some(4),
        );
        let manager = DownloadManager::new(
            DownloadConfig {
                max_concurrent: 2,
                max_concurrent_per_host: 1,
                max_retries: 0,
                ..DownloadConfig::default()
            },
            None,
        )
        .with_link_resolver(std::sync::Arc::new(PanicLinkResolver(resolver_called)));
        let (events, mut receiver) = mpsc::channel(16);

        let report = tokio::time::timeout(Duration::from_secs(10), async {
            let run =
                tokio::spawn(async move { manager.run(vec![panic_job, next_job], events).await });
            while receiver.recv().await.is_some() {}
            run.await.unwrap().unwrap()
        })
        .await
        .expect("scheduler did not finish after the worker panic");

        assert_eq!(report.failed, 1);
        assert_eq!(report.completed, 1);
        assert_eq!(report.failures[0].id, "panicking");
        assert!(report.failures[0].message.contains("panicked"));
        server.verify().await;
    }

    #[tokio::test]
    async fn terminal_status_event_waits_for_a_full_event_channel() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/terminal"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_delay(Duration::from_millis(50))
                    .set_body_bytes(b"done".to_vec()),
            )
            .expect(1)
            .mount(&server)
            .await;
        let directory = TempDir::new().unwrap();
        let output = directory.path().join("terminal.bin");
        let job = DownloadJob::http(
            "terminal",
            "terminal.bin",
            format!("{}/terminal", server.uri()),
            &output,
            Some(4),
        );
        let manager = std::sync::Arc::new(DownloadManager::new(DownloadConfig::default(), None));
        let control = manager.control();
        control.pause();
        let (events, mut receiver) = mpsc::channel(1);
        let run_manager = manager.clone();
        let run_events = events.clone();
        let run = tokio::spawn(async move { run_manager.run(vec![job], run_events).await });

        assert!(matches!(
            receiver.recv().await,
            Some(DownloadEvent::Queued { .. })
        ));
        events
            .send(DownloadEvent::Progress {
                id: "filler".to_owned(),
                bytes_transferred: 0,
                total_bytes: None,
                percent: None,
                bytes_per_second: 0.0,
                eta: None,
            })
            .await
            .unwrap();
        control.resume();
        tokio::time::timeout(Duration::from_secs(2), async {
            while !output.exists() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();

        assert!(matches!(
            receiver.recv().await,
            Some(DownloadEvent::Progress { id, .. }) if id == "filler"
        ));
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(2), receiver.recv())
                .await
                .unwrap(),
            Some(DownloadEvent::StatusChanged {
                id,
                status: DownloadStatus::Completed
            }) if id == "terminal"
        ));
        assert_eq!(run.await.unwrap().unwrap().completed, 1);
    }

    #[tokio::test]
    async fn partial_content_rejects_clamped_and_mismatched_ranges() {
        for (resource, content_range, payload) in [
            ("/clamped", "bytes 0-3/5", b"four".to_vec()),
            ("/length", "bytes 0-4/5", b"four".to_vec()),
        ] {
            let server = MockServer::start().await;
            let content_length = payload.len().to_string();
            Mock::given(method("GET"))
                .and(path(resource))
                .respond_with(
                    ResponseTemplate::new(206)
                        .insert_header("content-range", content_range)
                        .insert_header("content-length", content_length)
                        .set_body_bytes(payload),
                )
                .expect(1)
                .mount(&server)
                .await;
            let directory = TempDir::new().unwrap();
            let job = DownloadJob::http(
                resource,
                "range.bin",
                format!("{}{}", server.uri(), resource),
                directory.path().join("range.bin"),
                Some(5),
            );
            let manager = DownloadManager::new(
                DownloadConfig {
                    max_retries: 0,
                    ..DownloadConfig::default()
                },
                None,
            );
            let (events, _receiver) = mpsc::channel(16);

            let report = manager.run(vec![job], events).await.unwrap();

            assert_eq!(report.failed, 1);
            assert!(
                report.failures[0]
                    .message
                    .contains("inconsistent Content-Range"),
                "{}",
                report.failures[0].message
            );
            assert!(!directory.path().join("range.bin").exists());
            server.verify().await;
        }
    }
}
