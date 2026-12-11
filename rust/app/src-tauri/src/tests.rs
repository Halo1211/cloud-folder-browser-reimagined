#[cfg(test)]
mod tests {
    use crate::error::AppError;
    use crate::mock::{AppState, MOCK_JSON, TransferAction, provider_display_name};
    use crate::model::{
        Account, AccountProvider, DownloadJobStatus, NodeKind, Settings, Share, SyncDifference,
        SyncPlanAction, ThemeMode,
    };

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn state() -> Result<AppState, AppError> {
        AppState::load()
    }

    #[test]
    fn bundled_dataset_parses_into_the_view_model() -> TestResult {
        let state = state()?;
        let snapshot = state.snapshot()?;
        assert_eq!(snapshot.product_name, "Cloud Folder Browser Reimagined");
        assert_eq!(snapshot.theme_mode, ThemeMode::System);
        assert!(snapshot.shares.len() >= 3);
        assert!(!snapshot.cloud_tree.is_empty());
        assert!(!snapshot.local_tree.is_empty());
        assert!(!snapshot.queue.is_empty());
        assert!(!snapshot.history.is_empty());
        assert!(!snapshot.accounts.is_empty());
        assert!(!snapshot.routes.is_empty());
        assert_eq!(
            snapshot
                .shares
                .iter()
                .find(|share| share.id == snapshot.active_share_id)
                .map(|share| share.name.as_str()),
            Some("MEGA / Family archive 2024")
        );
        Ok(())
    }

    #[test]
    fn snapshot_round_trips_through_json() -> TestResult {
        let state = state()?;
        let snapshot = state.snapshot()?;
        let text = serde_json::to_string(&snapshot)?;
        let restored = AppState::from_json(&text)?;
        assert_eq!(restored.snapshot()?, snapshot);
        Ok(())
    }

    #[test]
    fn mock_json_is_a_snapshot_document() -> TestResult {
        // Guard against the shared mock file drifting away from the Rust model.
        let parsed: crate::model::Snapshot = serde_json::from_str(MOCK_JSON)?;
        assert_eq!(parsed.app_version, "1.0.4");
        assert_eq!(parsed.settings.maximum_downloads, 4);
        assert_eq!(parsed.settings.dns_provider_label(), "System (Windows)");
        assert_eq!(parsed.settings.dns_transport_label(), "DNS-over-HTTPS");
        Ok(())
    }

    #[test]
    fn comparison_plan_covers_every_action_and_difference() -> TestResult {
        let state = state()?;
        let plan = state.compare_folders()?;
        for action in [
            SyncPlanAction::Download,
            SyncPlanAction::Overwrite,
            SyncPlanAction::Skip,
            SyncPlanAction::Rename,
        ] {
            assert!(
                plan.iter().any(|row| row.action == action),
                "missing action {action:?}"
            );
        }
        for difference in [
            SyncDifference::Missing,
            SyncDifference::UpToDate,
            SyncDifference::SizeMismatch,
            SyncDifference::ModifiedMismatch,
            SyncDifference::ChecksumMismatch,
            SyncDifference::Unverified,
        ] {
            assert!(
                plan.iter().any(|row| row.difference == difference),
                "missing difference {difference:?}"
            );
        }
        // Renamed rows must carry a target name, like SyncPreviewForm validates.
        for row in plan
            .iter()
            .filter(|row| row.action == SyncPlanAction::Rename)
        {
            assert!(!row.target_name.trim().is_empty());
            assert_ne!(row.target_name, row.file_name);
        }
        Ok(())
    }

    #[test]
    fn saving_a_share_upserts_and_selects_it() -> TestResult {
        let state = state()?;
        let before = state.shares()?;
        let share = Share {
            id: "share-test".to_string(),
            name: "  Test share  ".to_string(),
            provider: "MEGA".to_string(),
            key: " https://mega.nz/folder/test#key ".to_string(),
            created_utc: "2025-01-01T00:00:00Z".to_string(),
        };
        let saved = state.save_share(share)?;
        assert_eq!(saved.len(), before.len() + 1);
        let inserted = saved
            .iter()
            .find(|item| item.id == "share-test")
            .ok_or_else(|| "share was not inserted".to_string())?;
        assert_eq!(inserted.name, "Test share");
        assert_eq!(inserted.key, "https://mega.nz/folder/test#key");
        assert_eq!(state.snapshot()?.active_share_id, "share-test");

        let mut edited = inserted.clone();
        edited.name = "Renamed share".to_string();
        let updated = state.save_share(edited)?;
        assert_eq!(updated.len(), before.len() + 1);
        assert!(
            updated
                .iter()
                .any(|item| item.id == "share-test" && item.name == "Renamed share")
        );
        Ok(())
    }

    #[test]
    fn saving_a_share_requires_a_name_and_key() -> TestResult {
        let state = state()?;
        let mut share = state
            .shares()?
            .first()
            .cloned()
            .ok_or_else(|| "mock data has no shares".to_string())?;
        share.name = "   ".to_string();
        assert!(matches!(
            state.save_share(share.clone()),
            Err(AppError::Validation(_))
        ));
        share.name = "Valid".to_string();
        share.key = "  ".to_string();
        assert!(matches!(
            state.save_share(share),
            Err(AppError::Validation(_))
        ));
        Ok(())
    }

    #[test]
    fn deleting_shares_repairs_the_active_share_and_keeps_one() -> TestResult {
        let state = state()?;
        let shares = state.shares()?;
        let active = state.snapshot()?.active_share_id;
        assert_eq!(shares.len(), 3);
        let remaining = state.delete_share(&active)?;
        assert_eq!(remaining.len(), 2);
        assert_ne!(state.snapshot()?.active_share_id, active);

        let next = remaining
            .first()
            .map(|share| share.id.clone())
            .ok_or_else(|| "no shares left".to_string())?;
        state.delete_share(&next)?;
        let last = state.shares()?;
        assert_eq!(last.len(), 1);
        let last_id = last
            .first()
            .map(|share| share.id.clone())
            .ok_or_else(|| "no shares left".to_string())?;
        assert!(matches!(
            state.delete_share(&last_id),
            Err(AppError::Validation(_))
        ));
        Ok(())
    }

    #[test]
    fn deleting_or_selecting_an_unknown_share_is_not_found() -> TestResult {
        let state = state()?;
        assert!(matches!(
            state.delete_share("share-missing"),
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            state.select_share("share-missing"),
            Err(AppError::NotFound(_))
        ));
        let snapshot = state.select_share("share-mega-music")?;
        assert_eq!(snapshot.active_share_id, "share-mega-music");
        Ok(())
    }

    #[test]
    fn selecting_a_local_folder_rejects_blank_paths() -> TestResult {
        let state = state()?;
        assert!(matches!(
            state.select_local_folder("   "),
            Err(AppError::Validation(_))
        ));
        let snapshot = state.select_local_folder("D:\\Sync\\Archive")?;
        assert_eq!(snapshot.local_folder_path, "D:\\Sync\\Archive");
        Ok(())
    }

    #[test]
    fn comparison_plan_can_be_saved_after_the_preview_edits_actions() -> TestResult {
        let state = state()?;
        let mut plan = state.compare_folders()?;
        let row = plan.first_mut().ok_or_else(|| "empty plan".to_string())?;
        row.action = SyncPlanAction::Skip;
        let saved = state.save_comparison(plan.clone())?;
        assert_eq!(saved, plan);
        assert!(matches!(
            state.save_comparison(Vec::new()),
            Err(AppError::Validation(_))
        ));
        Ok(())
    }

    #[test]
    fn queue_control_pauses_resumes_and_cancels() -> TestResult {
        let state = state()?;
        let paused = state.control_transfer("job-kyoto-walk", TransferAction::Pause)?;
        let job = paused
            .iter()
            .find(|job| job.id == "job-kyoto-walk")
            .ok_or_else(|| "job missing".to_string())?;
        assert_eq!(job.status, DownloadJobStatus::Paused);
        assert_eq!(job.bytes_per_second, 0);
        assert_eq!(job.eta_seconds, 0);

        let resumed = state.control_transfer("job-kyoto-walk", TransferAction::Resume)?;
        let job = resumed
            .iter()
            .find(|job| job.id == "job-kyoto-walk")
            .ok_or_else(|| "job missing".to_string())?;
        assert_eq!(job.status, DownloadJobStatus::Downloading);
        assert!(job.bytes_per_second > 0);
        assert!(job.eta_seconds > 0);

        let cancelled = state.control_transfer("job-img-2043", TransferAction::Cancel)?;
        assert!(cancelled.iter().all(|job| job.id != "job-img-2043"));
        assert!(matches!(
            state.control_transfer("job-img-2043", TransferAction::Cancel),
            Err(AppError::NotFound(_))
        ));
        Ok(())
    }

    #[test]
    fn queue_control_rejects_finished_or_unknown_transfers() -> TestResult {
        let state = state()?;
        assert!(matches!(
            state.control_transfer("job-missing", TransferAction::Pause),
            Err(AppError::NotFound(_))
        ));
        // Pausing twice is invalid: the second pause finds the job paused.
        // (job-family-tree starts out paused in the bundled dataset, so pause
        // the actively downloading kyoto-walk job instead.)
        state.control_transfer("job-kyoto-walk", TransferAction::Pause)?;
        assert!(matches!(
            state.control_transfer("job-kyoto-walk", TransferAction::Pause),
            Err(AppError::Validation(_))
        ));
        Ok(())
    }

    #[test]
    fn start_transfers_queues_every_non_skipped_row_once() -> TestResult {
        let state = state()?;
        let plan = state.compare_folders()?;
        let expected_new = plan
            .iter()
            .filter(|row| row.action != SyncPlanAction::Skip)
            .count();
        let before = state.queue()?.len();
        let queue = state.start_transfers()?;
        assert_eq!(queue.len(), before + expected_new);
        let again = state.start_transfers()?;
        assert_eq!(again.len(), queue.len(), "queuing twice must be idempotent");
        let queued = again
            .iter()
            .filter(|job| job.status == DownloadJobStatus::Queued)
            .count();
        assert!(queued >= expected_new);
        let renamed = again
            .iter()
            .find(|job| job.file_name == "DSC_0101 (cloud).jpg")
            .ok_or_else(|| "renamed target missing".to_string())?;
        assert!(renamed.save_path.ends_with("DSC_0101 (cloud).jpg"));
        assert!(renamed.segments >= 1);
        Ok(())
    }

    #[test]
    fn clearing_completed_history_keeps_interrupted_downloads() -> TestResult {
        let state = state()?;
        let before = state.history()?;
        let completed = before
            .iter()
            .filter(|entry| entry.status == DownloadJobStatus::Completed)
            .count();
        assert!(completed > 0);
        let after = state.clear_completed_history()?;
        assert_eq!(after.len(), before.len() - completed);
        assert!(
            after
                .iter()
                .all(|entry| entry.status != DownloadJobStatus::Completed)
        );
        assert!(
            after
                .iter()
                .any(|entry| entry.status == DownloadJobStatus::Failed)
        );
        Ok(())
    }

    #[test]
    fn retry_history_only_accepts_resumable_entries() -> TestResult {
        let state = state()?;
        assert!(matches!(
            state.retry_history(&[]),
            Err(AppError::Validation(_))
        ));
        let queue = state.retry_history(&["hist-3".to_string()])?;
        assert!(queue.iter().any(|job| job.id == "hist-3"));
        let queued = queue
            .iter()
            .find(|job| job.id == "hist-3")
            .ok_or_else(|| "retried job missing".to_string())?;
        assert_eq!(queued.status, DownloadJobStatus::Queued);
        assert_eq!(queued.bytes_downloaded, 10485760);
        assert!(matches!(
            state.retry_history(&["hist-4".to_string()]),
            Err(AppError::Validation(_))
        ));
        assert!(matches!(
            state.retry_history(&["nope".to_string()]),
            Err(AppError::NotFound(_))
        ));
        Ok(())
    }

    #[test]
    fn activating_an_account_deactivates_its_siblings() -> TestResult {
        let state = state()?;
        let accounts = state.activate_account("acct-mega-shared")?;
        let mega: Vec<_> = accounts
            .iter()
            .filter(|account| account.provider == AccountProvider::Mega)
            .collect();
        assert_eq!(mega.len(), 2);
        assert!(
            mega.iter()
                .any(|account| account.id == "acct-mega-shared" && account.is_active)
        );
        assert!(
            mega.iter()
                .any(|account| account.id == "acct-mega-personal" && !account.is_active)
        );
        let yandex = accounts
            .iter()
            .find(|account| account.provider == AccountProvider::YandexDisk)
            .ok_or_else(|| "yandex account missing".to_string())?;
        assert!(yandex.is_active, "other providers must not be touched");
        assert!(matches!(
            state.activate_account("acct-missing"),
            Err(AppError::NotFound(_))
        ));
        Ok(())
    }

    #[test]
    fn saving_an_account_fills_the_provider_label() -> TestResult {
        let state = state()?;
        let account = Account {
            id: "acct-new".to_string(),
            provider: AccountProvider::WebDav,
            provider_name: String::new(),
            display_name: "  Archive server  ".to_string(),
            user_name: " albert ".to_string(),
            server_url: "https://dav.example.net/ ".to_string(),
            is_active: true,
        };
        let accounts = state.save_account(account)?;
        let saved = accounts
            .iter()
            .find(|item| item.id == "acct-new")
            .ok_or_else(|| "account missing".to_string())?;
        assert_eq!(saved.display_name, "Archive server");
        assert_eq!(saved.user_name, "albert");
        assert_eq!(saved.server_url, "https://dav.example.net/");
        assert_eq!(saved.provider_name, "WebDAV / Nextcloud / ownCloud");
        assert!(saved.is_active);
        Ok(())
    }

    #[test]
    fn saving_an_account_without_a_name_fails() -> TestResult {
        let state = state()?;
        let account = Account {
            id: "acct-new".to_string(),
            provider: AccountProvider::Mega,
            provider_name: "MEGA".to_string(),
            display_name: "  ".to_string(),
            user_name: String::new(),
            server_url: String::new(),
            is_active: false,
        };
        assert!(matches!(
            state.save_account(account),
            Err(AppError::Validation(_))
        ));
        Ok(())
    }

    #[test]
    fn removing_the_active_account_promotes_a_sibling() -> TestResult {
        let state = state()?;
        let accounts = state.remove_account("acct-mega-personal")?;
        assert!(accounts.iter().all(|item| item.id != "acct-mega-personal"));
        let shared = accounts
            .iter()
            .find(|item| item.id == "acct-mega-shared")
            .ok_or_else(|| "sibling missing".to_string())?;
        assert!(shared.is_active);
        assert!(matches!(
            state.remove_account("acct-mega-personal"),
            Err(AppError::NotFound(_))
        ));
        Ok(())
    }

    #[test]
    fn provider_labels_match_the_account_editor() {
        assert_eq!(provider_display_name(AccountProvider::Mega), "MEGA");
        assert_eq!(
            provider_display_name(AccountProvider::WebDav),
            "WebDAV / Nextcloud / ownCloud"
        );
        assert_eq!(
            provider_display_name(AccountProvider::RealDebrid),
            "Real-Debrid"
        );
        assert_eq!(provider_display_name(AccountProvider::TorBox), "TorBox");
        assert_eq!(
            provider_display_name(AccountProvider::Premiumize),
            "Premiumize.me"
        );
    }

    #[test]
    fn settings_are_validated_and_saved() -> TestResult {
        let state = state()?;
        let defaults = state.settings()?;
        assert_eq!(defaults.overwrite_mode, 0);
        assert!(defaults.segmented_downloads_enabled);

        let mut updated = defaults.clone();
        updated.maximum_downloads = 8;
        updated.maximum_downloads_per_host = 3;
        let saved = state.save_settings(updated)?;
        assert_eq!(saved.maximum_downloads, 8);
        assert_eq!(state.settings()?.maximum_downloads_per_host, 3);

        let mut invalid = saved;
        invalid.maximum_downloads = 0;
        assert!(matches!(
            state.save_settings(invalid),
            Err(AppError::Validation(_))
        ));
        Ok(())
    }

    #[test]
    fn settings_validation_rejects_each_out_of_range_field() -> TestResult {
        let state = state()?;
        let base = state.settings()?;
        let cases: [fn(&mut Settings); 9] = [
            |settings| settings.maximum_segments_per_file = 9,
            |settings| settings.maximum_downloads_per_host = 0,
            |settings| settings.overwrite_mode = 4,
            |settings| settings.dns_provider = 6,
            |settings| settings.dns_transport = 3,
            |settings| settings.proxy_mode = 3,
            |settings| settings.connect_timeout_seconds = 4,
            |settings| settings.check_file_size_error = 1.5,
            |settings| settings.flare_solverr_timeout_seconds = 1,
        ];
        for mutate in cases {
            let mut candidate = base.clone();
            mutate(&mut candidate);
            assert!(
                matches!(state.save_settings(candidate), Err(AppError::Validation(_))),
                "a mutated setting should have been rejected"
            );
        }
        Ok(())
    }

    #[test]
    fn custom_dns_requires_an_endpoint() -> TestResult {
        let state = state()?;
        let mut settings = state.settings()?;
        settings.dns_provider = 5;
        settings.custom_dns_server = "  ".to_string();
        assert!(matches!(
            state.save_settings(settings),
            Err(AppError::Validation(_))
        ));
        Ok(())
    }

    #[test]
    fn network_test_reports_the_active_resolver() -> TestResult {
        let state = state()?;
        let result = state.run_network_test()?;
        assert!(result.ok);
        assert!(result.message.contains("DNS-over-HTTPS"));
        assert!(result.message.contains("System (Windows)"));
        assert!(result.latency_ms > 0);
        Ok(())
    }

    #[test]
    fn network_test_flags_a_custom_proxy_without_a_url() -> TestResult {
        let state = state()?;
        let mut settings = state.settings()?;
        settings.proxy_mode = 2;
        settings.proxy_url = String::new();
        state.save_settings(settings)?;
        let result = state.run_network_test()?;
        assert!(!result.ok);
        assert!(result.message.contains("proxy URL"));
        assert!(result.resolved_addresses.is_empty());
        Ok(())
    }

    #[test]
    fn theme_mode_is_switchable() -> TestResult {
        let state = state()?;
        assert_eq!(state.theme_mode()?, ThemeMode::System);
        assert_eq!(state.set_theme_mode(ThemeMode::Dark)?, ThemeMode::Dark);
        assert_eq!(state.snapshot()?.theme_mode, ThemeMode::Dark);
        assert_eq!(state.set_theme_mode(ThemeMode::Light)?, ThemeMode::Light);
        Ok(())
    }

    #[test]
    fn folder_sizes_are_aggregated_like_the_winforms_tree() -> TestResult {
        let state = state()?;
        let snapshot = state.snapshot()?;
        let root = snapshot
            .cloud_tree
            .first()
            .ok_or_else(|| "missing cloud tree".to_string())?;
        assert_eq!(root.kind, NodeKind::Folder);
        let files_total: u64 = root
            .walk()
            .iter()
            .filter(|node| node.kind == NodeKind::File)
            .map(|node| node.size_bytes)
            .sum();
        assert_eq!(root.aggregate_size(), files_total);
        assert!(root.walk().len() > root.children.len());
        assert!(root.aggregate_size() > 2_000_000_000);
        Ok(())
    }

    #[test]
    fn transfer_progress_and_resumability_match_the_ui_rules() -> TestResult {
        let state = state()?;
        let queue = state.queue()?;
        let job = queue
            .iter()
            .find(|job| job.id == "job-kyoto-walk")
            .ok_or_else(|| "queued job missing".to_string())?;
        assert!((job.progress() - 0.2474).abs() < 0.001);
        assert!(DownloadJobStatus::Paused.is_resumable());
        assert!(DownloadJobStatus::Failed.is_resumable());
        assert!(!DownloadJobStatus::Completed.is_resumable());
        assert!(!DownloadJobStatus::Downloading.is_resumable());
        Ok(())
    }
}
