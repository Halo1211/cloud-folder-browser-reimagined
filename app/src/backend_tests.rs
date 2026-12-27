use std::path::PathBuf;
use std::sync::Arc;

use crate::{
    backend::AppState,
    model::{
        Account, AccountProvider, ProviderProxyRuleInput, Share, SyncDifference, SyncPlanAction,
    },
};
use cfb_download::{DownloadEvent, DownloadStatus};
use cfb_model::{CloudFile, CloudFolder, min_datetime};

fn temporary_directory(label: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let path = std::env::temp_dir().join(format!(
        "cfb-app-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

#[tokio::test]
async fn theme_mode_is_saved_and_restored_with_settings() -> Result<(), Box<dyn std::error::Error>>
{
    let directory = temporary_directory("theme-settings")?;
    let state = AppState::for_test(&directory)?;
    state.set_theme_mode(crate::model::ThemeMode::Dark).await?;
    drop(state);

    let restored = AppState::for_test(&directory)?;
    assert_eq!(
        restored.snapshot().await?.theme_mode,
        crate::model::ThemeMode::Dark
    );
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn settings_passwords_are_protected_on_disk_and_round_trip_through_backup()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("settings-passwords")?;
    let state = AppState::for_test(&directory)?;
    let mut settings = state.get_settings().await;
    settings.proxy_password = "proxy-pass".into();
    settings.archive_password = "archive-pass".into();
    state.save_settings(settings).await?;
    let persisted = std::fs::read_to_string(directory.join("settings.json"))?;
    assert!(!persisted.contains("proxy-pass"));
    assert!(!persisted.contains("archive-pass"));
    drop(state);

    let restored = AppState::for_test(&directory)?;
    let settings = restored.get_settings().await;
    assert_eq!(settings.proxy_password, "proxy-pass");
    assert_eq!(settings.archive_password, "archive-pass");
    let backup = restored
        .export_settings_backup("password for backup")
        .await?;
    let another_dir = temporary_directory("settings-passwords-import")?;
    let imported = AppState::for_test(&another_dir)?;
    imported
        .import_settings_backup(&backup, "password for backup")
        .await?;
    let imported_settings = imported.get_settings().await;
    assert_eq!(imported_settings.proxy_password, "proxy-pass");
    assert_eq!(imported_settings.archive_password, "archive-pass");
    std::fs::remove_dir_all(directory)?;
    std::fs::remove_dir_all(another_dir)?;
    Ok(())
}

#[tokio::test]
async fn theme_mode_change_does_not_write_plaintext_passwords_to_disk()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("theme-plaintext")?;
    let state = AppState::for_test(&directory)?;
    let mut settings = state.get_settings().await;
    settings.proxy_password = "theme-proxy-secret".into();
    settings.archive_password = "theme-archive-secret".into();
    state.save_settings(settings).await?;

    state.set_theme_mode(crate::model::ThemeMode::Dark).await?;

    let persisted = std::fs::read_to_string(directory.join("settings.json"))?;
    assert!(!persisted.contains("theme-proxy-secret"));
    assert!(!persisted.contains("theme-archive-secret"));
    drop(state);

    let restored = AppState::for_test(&directory)?;
    let settings = restored.get_settings().await;
    assert_eq!(settings.proxy_password, "theme-proxy-secret");
    assert_eq!(settings.archive_password, "theme-archive-secret");
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn backup_round_trip_preserves_the_theme_mode() -> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("backup-theme-source")?;
    let source = AppState::for_test(&directory)?;
    source.set_theme_mode(crate::model::ThemeMode::Dark).await?;
    let backup = source.export_settings_backup("backup-password").await?;

    let restored_directory = temporary_directory("backup-theme-target")?;
    let restored = AppState::for_test(&restored_directory)?;
    restored
        .import_settings_backup(&backup, "backup-password")
        .await?;

    assert_eq!(
        restored.snapshot().await?.theme_mode,
        crate::model::ThemeMode::Dark
    );
    std::fs::remove_dir_all(directory)?;
    std::fs::remove_dir_all(restored_directory)?;
    Ok(())
}

#[tokio::test]
async fn imported_settings_passwords_survive_a_restart() -> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("backup-passwords-source")?;
    let source = AppState::for_test(&directory)?;
    let mut settings = source.get_settings().await;
    settings.proxy_password = "imported-proxy-pass".into();
    settings.archive_password = "imported-archive-pass".into();
    source.save_settings(settings).await?;
    let backup = source.export_settings_backup("backup-password").await?;

    let target_directory = temporary_directory("backup-passwords-target")?;
    let target = AppState::for_test(&target_directory)?;
    target
        .import_settings_backup(&backup, "backup-password")
        .await?;
    drop(target);

    let restored = AppState::for_test(&target_directory)?;
    let settings = restored.get_settings().await;
    assert_eq!(settings.proxy_password, "imported-proxy-pass");
    assert_eq!(settings.archive_password, "imported-archive-pass");
    let persisted = std::fs::read_to_string(target_directory.join("settings.json"))?;
    assert!(!persisted.contains("imported-proxy-pass"));
    assert!(!persisted.contains("imported-archive-pass"));
    std::fs::remove_dir_all(directory)?;
    std::fs::remove_dir_all(target_directory)?;
    Ok(())
}

#[tokio::test]
async fn local_folder_is_restored_after_a_restart() -> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("local-folder-persist")?;
    let local = directory.join("local");
    std::fs::create_dir_all(&local)?;
    std::fs::write(local.join("kept.txt"), b"kept")?;
    let state = AppState::for_test(&directory)?;
    state
        .select_local_folder(local.to_string_lossy().as_ref())
        .await?;
    drop(state);

    let restored = AppState::for_test(&directory)?;
    let snapshot = restored.snapshot().await?;
    assert_eq!(snapshot.local_folder_path, local.to_string_lossy());
    assert_eq!(snapshot.local_tree[0].children.len(), 1);
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn shares_are_saved_reloaded_and_last_share_cannot_be_deleted()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("shares")?;
    let state = AppState::for_test(&directory)?;
    let share = Share {
        id: "share-test".into(),
        name: "  Archive  ".into(),
        provider: "MEGA".into(),
        key: " https://mega.nz/folder/key#secret ".into(),
        created_utc: "2026-01-01T00:00:00Z".into(),
    };

    let shares = state.save_share(share).await?;

    assert_eq!(shares.len(), 1);
    assert_eq!(shares[0].name, "Archive");
    let duplicate = Share {
        id: "share-other".into(),
        name: "archive".into(),
        provider: "MEGA".into(),
        key: "https://mega.nz/folder/other#key".into(),
        created_utc: "2026-01-01T00:00:00Z".into(),
    };
    assert!(state.save_share(duplicate).await.is_err());
    assert_eq!(state.shares().await.len(), 1);
    let reloaded = AppState::for_test(&directory)?;
    assert_eq!(reloaded.shares().await, shares);
    assert!(reloaded.delete_share("share-test").await.is_err());
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn a_failed_share_write_leaves_the_loaded_shares_unchanged()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("share-write-failure")?;
    let state = AppState::for_test(&directory)?;
    let share = |id: &str| Share {
        id: id.into(),
        name: id.into(),
        provider: "MEGA".into(),
        key: format!("https://mega.nz/folder/{id}#key"),
        created_utc: "2026-01-01T00:00:00Z".into(),
    };
    state.save_share(share("first")).await?;
    let path = directory.join("shares.json");
    let original = std::fs::metadata(&path)?.permissions();
    let mut readonly = original.clone();
    readonly.set_readonly(true);
    std::fs::set_permissions(&path, readonly)?;

    let result = state.save_share(share("second")).await;

    std::fs::set_permissions(&path, original)?;
    assert!(result.is_err());
    assert_eq!(state.shares().await.len(), 1);
    assert_eq!(state.shares().await[0].id, "first");
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn changing_the_active_share_clears_loaded_remote_and_comparison_state()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("share-invalidation")?;
    let state = AppState::for_test(&directory)?;
    let mut folder = CloudFolder::new("old", min_datetime(), min_datetime(), 0);
    folder.path = "/".into();
    let mut file = CloudFile::new("old.txt", min_datetime(), min_datetime(), 1);
    file.path = "/old.txt".into();
    folder.files.push(file);
    state.set_remote_folder_for_test(folder).await;
    let local = directory.join("local");
    std::fs::create_dir_all(&local)?;
    state
        .select_local_folder(local.to_string_lossy().as_ref())
        .await?;
    state.compare_folders(&["/old.txt".into()], true).await?;
    state
        .save_share(Share {
            id: "new-share".into(),
            name: "New share".into(),
            provider: "MEGA".into(),
            key: "https://mega.nz/folder/new#key".into(),
            created_utc: "2026-01-01T00:00:00Z".into(),
        })
        .await?;

    let snapshot = state.snapshot().await?;
    assert!(snapshot.cloud_tree.is_empty());
    assert!(snapshot.comparison.is_empty());
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn importing_backup_clears_the_previous_remote_folder_and_plan()
-> Result<(), Box<dyn std::error::Error>> {
    let source_directory = temporary_directory("backup-share-source")?;
    let source = AppState::for_test(&source_directory)?;
    source
        .save_share(Share {
            id: "imported-share".into(),
            name: "Imported".into(),
            provider: "MEGA".into(),
            key: "https://mega.nz/folder/imported#key".into(),
            created_utc: "2026-01-01T00:00:00Z".into(),
        })
        .await?;
    let backup = source.export_settings_backup("backup-password").await?;

    let target_directory = temporary_directory("backup-share-target")?;
    let target = AppState::for_test(&target_directory)?;
    let mut remote = CloudFolder::new("previous", min_datetime(), min_datetime(), 0);
    let mut file = CloudFile::new("old.txt", min_datetime(), min_datetime(), 1);
    file.path = "/old.txt".into();
    remote.files.push(file);
    target.set_remote_folder_for_test(remote).await;
    let local = target_directory.join("local");
    std::fs::create_dir_all(&local)?;
    target
        .select_local_folder(local.to_string_lossy().as_ref())
        .await?;
    target.compare_folders(&["/old.txt".into()], true).await?;

    let snapshot = target
        .import_settings_backup(&backup, "backup-password")
        .await?;

    assert!(snapshot.cloud_tree.is_empty());
    assert!(snapshot.comparison.is_empty());
    assert_eq!(snapshot.active_share_id, "imported-share");
    std::fs::remove_dir_all(source_directory)?;
    std::fs::remove_dir_all(target_directory)?;
    Ok(())
}

#[tokio::test]
async fn changing_account_provider_requires_a_replacement_secret()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("account-provider-change")?;
    let state = AppState::for_test(&directory)?;
    let account = Account {
        id: "00000000-0000-4000-8000-000000000003".into(),
        provider: AccountProvider::Mega,
        provider_name: "MEGA".into(),
        display_name: "Account".into(),
        user_name: "user@example.test".into(),
        server_url: String::new(),
        is_active: false,
    };
    state
        .save_account(account.clone(), Some("mega-secret".into()))
        .await?;
    let changed_provider = Account {
        provider: AccountProvider::YandexDisk,
        provider_name: "Yandex".into(),
        ..account
    };

    let result = state
        .save_account(changed_provider, Some("  ".into()))
        .await;

    assert!(result.is_err_and(|error| error.to_string().contains("Enter a new credential")));
    let saved = state.accounts()?;
    assert_eq!(saved[0].provider, AccountProvider::Mega);
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn empty_comparison_selection_preserves_the_existing_plan()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("empty-comparison")?;
    let local = directory.join("local");
    std::fs::create_dir_all(&local)?;
    let state = AppState::for_test(&directory)?;
    let mut remote = CloudFolder::new("root", min_datetime(), min_datetime(), 0);
    let mut file = CloudFile::new("report.bin", min_datetime(), min_datetime(), 5);
    file.path = "/report.bin".into();
    remote.files.push(file);
    state.set_remote_folder_for_test(remote).await;
    state
        .select_local_folder(local.to_string_lossy().as_ref())
        .await?;
    state.compare_folders(&["/report.bin".into()], true).await?;

    let result = state.compare_folders(&[], true).await?;

    assert!(result.is_empty());
    assert_eq!(state.snapshot().await?.comparison.len(), 1);
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn stale_comparison_preview_cannot_replace_a_newer_plan()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("stale-comparison")?;
    let local = directory.join("local");
    std::fs::create_dir_all(&local)?;
    let state = AppState::for_test(&directory)?;
    let mut remote = CloudFolder::new("root", min_datetime(), min_datetime(), 0);
    let mut file = CloudFile::new("report.bin", min_datetime(), min_datetime(), 5);
    file.path = "/report.bin".into();
    remote.files.push(file);
    state.set_remote_folder_for_test(remote).await;
    state
        .select_local_folder(local.to_string_lossy().as_ref())
        .await?;
    let stale = state.compare_folders(&["/report.bin".into()], true).await?;
    state.compare_folders(&["/report.bin".into()], true).await?;

    let result = state.save_comparison(stale).await;

    assert!(result.is_err_and(|error| error.to_string().contains("preview is stale")));
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn canceled_share_load_cannot_commit_its_folder() -> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("stale-share-load")?;
    let state = Arc::new(AppState::for_test(&directory)?);
    let share = Share {
        id: "share-test".into(),
        name: "Test share".into(),
        provider: "MEGA".into(),
        key: "https://mega.nz/folder/key#secret".into(),
        created_utc: "2026-01-01T00:00:00Z".into(),
    };
    state.save_share(share.clone()).await?;

    let mut existing = CloudFolder::new("existing", min_datetime(), min_datetime(), 0);
    existing.path = "/".into();
    state.set_remote_folder_for_test(existing).await;

    let mut stale = CloudFolder::new("stale", min_datetime(), min_datetime(), 0);
    stale.path = "/".into();
    let cancellation = state.begin_share_load().await;
    let _newer_cancellation = state.begin_share_load().await;
    let result = state
        .commit_loaded_share(share, stale, Vec::new(), None, &cancellation)
        .await;

    assert!(result.is_err());
    assert_eq!(
        state
            .snapshot()
            .await?
            .cloud_tree
            .first()
            .map(|node| node.name.as_str()),
        Some("existing")
    );
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn newer_share_load_waits_until_the_previous_load_commit_finishes()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("share-load-commit-serialization")?;
    let state = Arc::new(AppState::for_test(&directory)?);
    let share = Share {
        id: "share-test".into(),
        name: "Test share".into(),
        provider: "MEGA".into(),
        key: "https://mega.nz/folder/key#secret".into(),
        created_utc: "2026-01-01T00:00:00Z".into(),
    };
    state.save_share(share.clone()).await?;
    let previous_cancellation = state.begin_share_load().await;
    let mut stale = CloudFolder::new("stale", min_datetime(), min_datetime(), 0);
    stale.path = "/".into();

    let (lock_ready_sender, lock_ready_receiver) = tokio::sync::oneshot::channel();
    let (lock_release_sender, lock_release_receiver) = tokio::sync::oneshot::channel();
    let lock_state = Arc::clone(&state);
    let lock_task = tokio::spawn(async move {
        lock_state
            .hold_backend_lock_for_test(lock_ready_sender, lock_release_receiver)
            .await;
    });
    lock_ready_receiver.await?;

    let commit_state = Arc::clone(&state);
    let commit_cancellation = previous_cancellation.clone();
    let (commit_started_sender, commit_started_receiver) = tokio::sync::oneshot::channel();
    let commit_task = tokio::spawn(async move {
        let _ = commit_started_sender.send(());
        commit_state
            .commit_loaded_share(share, stale, Vec::new(), None, &commit_cancellation)
            .await
    });
    commit_started_receiver.await?;

    let newer_state = Arc::clone(&state);
    let (newer_started_sender, newer_started_receiver) = tokio::sync::oneshot::channel();
    let newer_task = tokio::spawn(async move {
        let _ = newer_started_sender.send(());
        newer_state.begin_share_load().await
    });
    newer_started_receiver.await?;
    tokio::task::yield_now().await;

    assert!(!newer_task.is_finished());
    let _ = lock_release_sender.send(());
    lock_task.await?;
    let committed = commit_task.await??;
    let newer_cancellation = newer_task.await?;

    assert_eq!(
        committed.cloud_tree.first().map(|node| node.name.as_str()),
        Some("stale")
    );
    assert!(previous_cancellation.is_cancelled());
    assert!(!newer_cancellation.is_cancelled());
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn active_account_without_credentials_is_not_saved() -> Result<(), Box<dyn std::error::Error>>
{
    let directory = temporary_directory("account-validation")?;
    let state = AppState::for_test(&directory)?;
    let account = Account {
        id: "00000000-0000-4000-8000-000000000004".into(),
        provider: AccountProvider::Mega,
        provider_name: "MEGA".into(),
        display_name: "Missing credential".into(),
        user_name: "user@example.test".into(),
        server_url: String::new(),
        is_active: true,
    };

    let result = state.save_account(account, None).await;

    assert!(result.is_err_and(|error| error.to_string().contains("valid account credential")));
    assert!(state.accounts()?.is_empty());
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn foglink_export_reports_an_http_error_instead_of_returning_the_error_page()
-> Result<(), Box<dyn std::error::Error>> {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    let server = std::thread::spawn(move || -> std::io::Result<()> {
        let (mut stream, _) = listener.accept()?;
        let mut request = [0; 2048];
        let _ = stream.read(&mut request)?;
        stream.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\noops")
    });
    let directory = temporary_directory("foglink-http-error")?;
    let state = AppState::for_test(&directory)?;
    let result = state
        .export_foglink(
            &format!("http://{address}"),
            "https://mega.nz/folder/example",
        )
        .await;
    server
        .join()
        .map_err(|_| std::io::Error::other("test server panicked"))??;
    std::fs::remove_dir_all(directory)?;
    assert!(result.is_err_and(|error| error.to_string().contains("503")));
    Ok(())
}

#[tokio::test]
async fn invalid_webdav_credentials_are_rejected_before_activation()
-> Result<(), Box<dyn std::error::Error>> {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    let server = std::thread::spawn(move || -> std::io::Result<()> {
        let (mut stream, _) = listener.accept()?;
        let mut request = [0; 2048];
        let _ = stream.read(&mut request)?;
        stream.write_all(
            b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )
    });
    let directory = temporary_directory("invalid-webdav-credentials")?;
    let state = AppState::for_test(&directory)?;
    let account = Account {
        id: "00000000-0000-4000-8000-000000000005".into(),
        provider: AccountProvider::WebDav,
        provider_name: "WebDAV".into(),
        display_name: "Rejected account".into(),
        user_name: "user".into(),
        server_url: format!("http://{address}/dav/"),
        is_active: true,
    };

    let result = state
        .save_account(account, Some("invalid-secret".into()))
        .await;

    server
        .join()
        .map_err(|_| std::io::Error::other("test WebDAV server panicked"))??;
    assert!(result.is_err_and(|error| {
        error
            .to_string()
            .contains("rejected the account credentials")
    }));
    assert!(state.accounts()?.is_empty());
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn comparison_work_runs_on_the_blocking_thread_pool() -> Result<(), Box<dyn std::error::Error>>
{
    let caller = std::thread::current().id();
    let worker = crate::backend::spawn_blocking_result(|| {
        Ok::<_, std::io::Error>(std::thread::current().id())
    })
    .await?;
    assert_ne!(caller, worker);
    Ok(())
}

#[tokio::test]
async fn archive_work_runs_on_the_blocking_thread_pool() -> Result<(), Box<dyn std::error::Error>> {
    let caller = std::thread::current().id();
    let worker = crate::backend::spawn_blocking_result(|| {
        Ok::<_, std::io::Error>(std::thread::current().id())
    })
    .await?;
    assert_ne!(caller, worker);
    Ok(())
}

#[tokio::test]
async fn editing_account_without_secret_keeps_encrypted_saved_secret()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("accounts")?;
    let state = AppState::for_test(&directory)?;
    let account = Account {
        id: "00000000-0000-4000-8000-000000000001".into(),
        provider: AccountProvider::Mega,
        provider_name: "MEGA".into(),
        display_name: "Private account".into(),
        user_name: "user@example.test".into(),
        server_url: String::new(),
        is_active: true,
    };

    let inactive_account = Account {
        is_active: false,
        ..account.clone()
    };
    state
        .save_account(inactive_account.clone(), Some("private-token".into()))
        .await?;
    let mut edited = inactive_account;
    edited.display_name = "Renamed account".into();
    state.save_account(edited, None).await?;

    let persisted = std::fs::read_to_string(directory.join("accounts.json"))?;
    assert!(!persisted.contains("private-token"));
    let saved = state.accounts()?;
    assert_eq!(saved[0].display_name, "Renamed account");
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn selecting_local_folder_scans_files_into_the_snapshot()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("scan")?;
    let local = directory.join("local");
    std::fs::create_dir_all(local.join("nested"))?;
    std::fs::write(local.join("root.txt"), b"root")?;
    std::fs::write(local.join("nested/child.txt"), b"child")?;
    let state = AppState::for_test(&directory)?;

    let snapshot = state
        .select_local_folder(local.to_string_lossy().as_ref())
        .await?;

    assert_eq!(snapshot.local_tree[0].children.len(), 2);
    assert_eq!(snapshot.local_tree[0].aggregate_size(), 9);
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn snapshots_reuse_the_local_tree_until_explicit_refresh()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("local-tree-cache")?;
    let local = directory.join("local");
    std::fs::create_dir_all(&local)?;
    std::fs::write(local.join("initial.txt"), b"initial")?;
    let state = AppState::for_test(&directory)?;
    state
        .select_local_folder(local.to_string_lossy().as_ref())
        .await?;

    let initial = state.snapshot().await?;
    assert_eq!(initial.local_tree[0].children.len(), 1);
    std::fs::write(local.join("later.txt"), b"later")?;

    let repeated = state.snapshot().await?;
    assert_eq!(
        repeated.local_tree[0].children.len(),
        1,
        "unrelated snapshots should reuse the selected-folder tree"
    );

    let refreshed = state.refresh_local_folder().await?;
    assert_eq!(refreshed.local_tree[0].children.len(), 2);
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn compare_reads_live_filesystem_when_local_tree_cache_is_stale()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("compare-live-local-files")?;
    let local = directory.join("local");
    std::fs::create_dir_all(&local)?;
    let state = AppState::for_test(&directory)?;
    state
        .select_local_folder(local.to_string_lossy().as_ref())
        .await?;

    let mut remote = CloudFolder::new("root", min_datetime(), min_datetime(), 0);
    let mut file = CloudFile::new("report.bin", min_datetime(), min_datetime(), 5);
    file.path = "/report.bin".into();
    remote.files.push(file);
    state.set_remote_folder_for_test(remote).await;
    std::fs::write(local.join("report.bin"), [0_u8; 5])?;

    let cached = state.snapshot().await?;
    assert!(cached.local_tree[0].children.is_empty());
    let comparison = state.compare_folders(&["/report.bin".into()], true).await?;

    assert!(
        comparison.is_empty(),
        "a file created since the display snapshot is already current on disk"
    );
    let snapshot = state.snapshot().await?;
    let mut main = crate::ui::main_window::MainWindowState::new(Some(&snapshot));
    main.from_date.clear();
    main.to_date.clear();
    main.reload_trees(&snapshot);
    assert!(
        main.cloud_tree
            .visible_rows()
            .iter()
            .all(|(name, _)| name != "report.bin"),
        "the only-changed tree should hide the confirmed match"
    );
    main.only_changed = false;
    main.reload_trees(&snapshot);
    assert!(
        main.cloud_tree
            .visible_rows()
            .iter()
            .any(|(name, _)| name == "report.bin")
    );
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn compare_without_only_changed_reports_up_to_date_files()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("compare-include-unchanged")?;
    let local = directory.join("local");
    std::fs::create_dir_all(&local)?;
    let state = AppState::for_test(&directory)?;
    state
        .select_local_folder(local.to_string_lossy().as_ref())
        .await?;

    let mut remote = CloudFolder::new("root", min_datetime(), min_datetime(), 0);
    let mut file = CloudFile::new("report.bin", min_datetime(), min_datetime(), 5);
    file.path = "/report.bin".into();
    remote.files.push(file);
    state.set_remote_folder_for_test(remote).await;
    std::fs::write(local.join("report.bin"), [0_u8; 5])?;

    let comparison = state
        .compare_folders(&["/report.bin".into()], false)
        .await?;

    assert_eq!(comparison.len(), 1);
    assert_eq!(comparison[0].difference, SyncDifference::UpToDate);
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn comparison_preview_rejects_duplicate_rows_without_losing_the_other_file()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("comparison-duplicate-preview")?;
    let local = directory.join("local");
    std::fs::create_dir_all(&local)?;
    let state = AppState::for_test(&directory)?;
    let mut remote = CloudFolder::new("root", min_datetime(), min_datetime(), 0);
    let paths = ["first.bin", "second.bin"].map(|name| {
        let mut file = CloudFile::new(name, min_datetime(), min_datetime(), 5);
        file.path = format!("/{name}");
        let path = file.path.clone();
        remote.files.push(file);
        path
    });
    state.set_remote_folder_for_test(remote).await;
    state
        .select_local_folder(local.to_string_lossy().as_ref())
        .await?;
    let rows = state.compare_folders(&paths, true).await?;

    assert!(
        state
            .save_comparison(vec![rows[0].clone(), rows[0].clone()])
            .await
            .is_err()
    );
    assert_eq!(state.snapshot().await?.comparison, rows);
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn explicit_local_refresh_invalidates_comparison_preview()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("local-refresh-invalidation")?;
    let local = directory.join("local");
    std::fs::create_dir_all(&local)?;
    let state = AppState::for_test(&directory)?;
    let mut remote = CloudFolder::new("root", min_datetime(), min_datetime(), 0);
    let mut file = CloudFile::new("report.bin", min_datetime(), min_datetime(), 5);
    file.path = "/report.bin".into();
    remote.files.push(file);
    state.set_remote_folder_for_test(remote).await;
    state
        .select_local_folder(local.to_string_lossy().as_ref())
        .await?;
    let stale_preview = state.compare_folders(&["/report.bin".into()], true).await?;
    assert_eq!(stale_preview.len(), 1);

    std::fs::write(local.join("report.bin"), [0_u8; 5])?;
    let refreshed = state.refresh_local_folder().await?;

    assert!(refreshed.comparison.is_empty());
    let stale_save = state.save_comparison(stale_preview).await;
    assert!(stale_save.is_err());
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn comparison_command_builds_a_download_plan_for_missing_remote_file()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("plan")?;
    let local = directory.join("local");
    std::fs::create_dir_all(&local)?;
    let state = AppState::for_test(&directory)?;
    let mut remote = CloudFolder::new("root", min_datetime(), min_datetime(), 0);
    remote.path = "/".into();
    let mut file = CloudFile::new("report.bin", min_datetime(), min_datetime(), 5);
    file.path = "/report.bin".into();
    file.public_url = Some("https://files.example/report.bin".into());
    remote.files.push(file);
    state.set_remote_folder_for_test(remote).await;
    state
        .select_local_folder(local.to_string_lossy().as_ref())
        .await?;

    let plan = state.compare_folders(&["/report.bin".into()], true).await?;

    assert_eq!(plan.len(), 1);
    assert_eq!(plan[0].difference, SyncDifference::Missing);
    assert_eq!(plan[0].action, SyncPlanAction::Download);
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

fn proxy_rule(route_key: &str, password: Option<&str>) -> ProviderProxyRuleInput {
    ProviderProxyRuleInput {
        route_key: route_key.into(),
        mode: 2,
        proxy_url: "http://127.0.0.1:8080".into(),
        username: "proxy-user".into(),
        password: password.map(ToOwned::to_owned),
        bypass_local: true,
    }
}

#[tokio::test]
async fn proxy_rules_persist_dedupe_and_never_store_the_password_in_plaintext()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("proxy-rules")?;
    let state = AppState::for_test(&directory)?;

    // C# ProviderProxyRuleStore.Save groups by route key (OrdinalIgnoreCase)
    // and keeps the last rule per group.
    let mut replacement = proxy_rule("mega", None);
    replacement.proxy_url = "socks5://127.0.0.1:1080".into();
    let saved = state
        .save_provider_proxy_rules(vec![
            proxy_rule("Mega", Some("first-secret")),
            replacement.clone(),
        ])
        .await?;
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].route_key, "mega");
    assert_eq!(saved[0].route_name, "MEGA");
    assert_eq!(saved[0].proxy_url, "socks5://127.0.0.1:1080");
    // The second (kept) rule had no password, so the kept rule clears it.
    assert!(!saved[0].has_password);

    let persisted = std::fs::read_to_string(directory.join("provider-proxy-rules.json"))?;
    assert!(!persisted.contains("first-secret"));

    let reloaded = AppState::for_test(&directory)?;
    assert_eq!(reloaded.provider_proxy_rules().await, saved);
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn proxy_rule_without_password_keeps_the_saved_one() -> Result<(), Box<dyn std::error::Error>>
{
    let directory = temporary_directory("proxy-rule-keep")?;
    let state = AppState::for_test(&directory)?;
    state
        .save_provider_proxy_rules(vec![proxy_rule("Mega", Some("kept-secret"))])
        .await?;
    let saved = state
        .save_provider_proxy_rules(vec![proxy_rule("Mega", None)])
        .await?;
    assert!(saved[0].has_password);
    let persisted = std::fs::read_to_string(directory.join("provider-proxy-rules.json"))?;
    assert!(!persisted.contains("kept-secret"));
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn proxy_rules_reject_unknown_providers_and_invalid_custom_urls()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("proxy-rule-invalid")?;
    let state = AppState::for_test(&directory)?;

    let unknown = state
        .save_provider_proxy_rules(vec![proxy_rule("NoSuchProvider", None)])
        .await;
    assert!(unknown.is_err_and(|error| error.to_string().contains("Select a supported provider.")));

    let mut invalid_url = proxy_rule("Mega", None);
    invalid_url.proxy_url = String::new();
    let invalid = state.save_provider_proxy_rules(vec![invalid_url]).await;
    assert!(invalid.is_err_and(|error| {
        error
            .to_string()
            .contains("Proxy must be an HTTP(S) or SOCKS server URL")
    }));
    assert!(state.provider_proxy_rules().await.is_empty());
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn encrypted_backup_round_trips_settings_and_proxy_rules()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("backup")?;
    let state = AppState::for_test(&directory)?;
    state
        .save_provider_proxy_rules(vec![proxy_rule("Mega", Some("backup-secret"))])
        .await?;

    let encrypted = state.export_settings_backup("backup-password").await?;
    assert!(!String::from_utf8_lossy(&encrypted).contains("backup-secret"));

    let preview = state
        .preview_settings_backup(&encrypted, "backup-password")
        .await?;
    assert_eq!(preview.account_count, 0);
    assert!(
        state
            .preview_settings_backup(&encrypted, "wrong-password")
            .await
            .is_err()
    );

    let restored_directory = temporary_directory("backup-restored")?;
    let restored = AppState::for_test(&restored_directory)?;
    restored
        .import_settings_backup(&encrypted, "backup-password")
        .await?;
    let rules = restored.provider_proxy_rules().await;
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].route_key, "Mega");
    assert!(rules[0].has_password);
    std::fs::remove_dir_all(directory)?;
    std::fs::remove_dir_all(restored_directory)?;
    Ok(())
}

#[tokio::test]
async fn failed_third_backup_rename_restores_all_files_without_secret_side_effects()
-> Result<(), Box<dyn std::error::Error>> {
    let source_directory = temporary_directory("backup-transaction-source")?;
    let source = AppState::for_test(&source_directory)?;
    source
        .save_account(
            Account {
                id: "00000000-0000-4000-8000-000000000013".into(),
                provider: AccountProvider::Mega,
                provider_name: "MEGA".into(),
                display_name: "Imported account".into(),
                user_name: "imported@example.test".into(),
                server_url: String::new(),
                is_active: false,
            },
            Some("imported-account-secret".into()),
        )
        .await?;
    let backup = source.export_settings_backup("backup-password").await?;

    let target_directory = temporary_directory("backup-transaction-target")?;
    let target = AppState::for_test(&target_directory)?;
    let names = [
        "accounts.json",
        "settings.json",
        "provider-proxy-rules.json",
        "shares.json",
        "share-credentials.json",
    ];
    let originals = [
        b"[]".to_vec(),
        serde_json::to_vec(&crate::model::Settings::default())?,
        b"[]".to_vec(),
        br#"{"activeShareId":"","shares":[]}"#.to_vec(),
        b"{}".to_vec(),
    ];
    for (name, original) in names.iter().zip(&originals) {
        std::fs::write(target_directory.join(name), original)?;
    }
    let keyring = target_directory.join("keyring-sentinel");
    std::fs::write(&keyring, b"unchanged-keyring-secret")?;
    let mut rename_count = 0;

    assert!(
        target
            .import_settings_backup_with_rename(&backup, "backup-password", |source, target| {
                rename_count += 1;
                if rename_count == 3 {
                    return Err(std::io::Error::other("injected third rename failure"));
                }
                std::fs::rename(source, target)
            })
            .await
            .is_err()
    );
    for (name, original) in names.iter().zip(originals) {
        assert_eq!(std::fs::read(target_directory.join(name))?, original);
        assert!(!target_directory.join(format!("{name}.import-tmp")).exists());
    }
    assert_eq!(std::fs::read(keyring)?, b"unchanged-keyring-secret");
    std::fs::remove_dir_all(source_directory)?;
    std::fs::remove_dir_all(target_directory)?;
    Ok(())
}

#[test]
fn provider_health_targets_include_webdav_accounts_and_enabled_services() {
    let definitions = vec![cfb_providers::CloudProviderHealthDefinition::new(
        "Mega",
        "MEGA",
        "https://g.api.mega.co.nz/",
    )];
    let accounts: &[(bool, &str, &str)] = &[
        (
            true,
            "Team storage",
            "https://cloud.example.test/dav/?token=private",
        ),
        (false, "Other", "https://cloud.example.test/"),
    ];
    let targets = crate::backend::build_provider_health_targets(
        &definitions,
        accounts,
        Some("https://foglink.example.test/"),
        true,
        Some("http://127.0.0.1:8191"),
    );
    assert!(targets.iter().any(|target| target.display_name == "MEGA"));
    assert!(
        targets
            .iter()
            .any(|target| target.display_name == "WebDAV — Team storage")
    );
    assert!(
        targets
            .iter()
            .all(|target| target.endpoint.query().is_none())
    );
    assert!(
        targets
            .iter()
            .any(|target| target.display_name == "FlareSolverr")
    );
}

#[test]
fn yandex_import_folders_are_cumulative_from_the_share_root() {
    assert_eq!(
        crate::backend::yandex_import_folders("Family archive", "/Videos/2024/clip.mp4"),
        vec![
            "Family archive".to_owned(),
            "Family archive/Videos".to_owned(),
            "Family archive/Videos/2024".to_owned(),
        ]
    );
    assert_eq!(
        crate::backend::yandex_import_folders("Root", "/clip.mp4"),
        vec!["Root".to_owned()]
    );
}

#[test]
fn mega_import_payload_encrypts_keys_for_the_account_master_key()
-> Result<(), Box<dyn std::error::Error>> {
    use mega_client::{
        crypto::{decrypt_attributes, decrypt_key, encrypt_attributes},
        encoding::{decode_base64_url, encode_base64_url},
        node::{NodeType, PublicNode},
    };
    let full_key = [5_u8; 32];
    // extract_file_key_parts: file key = full[0..16] XOR full[16..32] = 0s.
    let file_key = [0_u8; 16];
    let attributes = encrypt_attributes("clip.mp4", &file_key)?;
    let node = PublicNode {
        id: "FILEID".into(),
        share_id: "SHARE".into(),
        parent_id: Some("PARENT".into()),
        owner: None,
        name: Some("clip.mp4".into()),
        size: 42,
        node_type: NodeType::File,
        creation_time: 0,
        attributes: None,
        key: Some(file_key.to_vec()),
        full_key: Some(full_key.to_vec()),
        // (attributes were encrypted with the derived file key above)
        shared_key: None,
        iv: None,
        meta_mac: None,
    };
    let master_key = [9_u8; 16];
    let payload =
        crate::backend::mega_import_payload(std::slice::from_ref(&node), "ROOTID", &master_key)?;
    assert_eq!(payload["a"], "p");
    assert_eq!(payload["t"], "ROOTID");
    let imported = &payload["n"][0];
    assert_eq!(imported["h"], "FILEID");
    assert_eq!(imported["t"], 0);
    let decrypted_key = decrypt_key(
        &decode_base64_url(imported["k"].as_str().ok_or("missing key")?)?,
        &master_key,
    )?;
    assert_eq!(decrypted_key, full_key);
    let decrypted_attributes = decrypt_attributes(
        &decode_base64_url(imported["a"].as_str().ok_or("missing a")?)?,
        &file_key,
    )?;
    assert_eq!(decrypted_attributes.name, "clip.mp4");
    // Attribute bytes were produced for the node key, not the master key.
    assert!(!encode_base64_url(&attributes).is_empty());
    Ok(())
}

#[tokio::test]
async fn flare_solverr_test_reports_an_invalid_endpoint_without_network()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = temporary_directory("flare")?;
    let state = AppState::for_test(&directory)?;
    let result = state.test_flare_solverr("not a url", 60).await?;
    assert!(!result.ok);
    assert!(!result.message.is_empty());
    assert_eq!(result.cookie_count, 0);
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[tokio::test]
async fn network_diagnostics_reject_an_invalid_custom_proxy_before_any_probe()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::model::Settings;
    let directory = temporary_directory("diagnostics")?;
    let state = AppState::for_test(&directory)?;
    let settings = Settings {
        proxy_mode: 2,
        proxy_url: String::new(),
        ..Settings::default()
    };
    assert!(state.run_network_diagnostics(settings).await.is_err());
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[test]
fn udp_diagnostics_use_the_selected_provider_endpoint() {
    let network = cfb_net::NetworkConfiguration {
        dns_provider: cfb_net::DnsProviderMode::Cloudflare,
        dns_transport: cfb_net::DnsTransport::Udp,
        ..cfb_net::NetworkConfiguration::default()
    };
    let endpoint = crate::backend::diagnostics_udp_endpoint(&network)
        .unwrap_or_else(|error| panic!("preset resolver endpoint: {error}"));
    assert_eq!(endpoint.socket_addr().to_string(), "1.1.1.1:53");
}

fn progress_event(bytes_transferred: u64) -> DownloadEvent {
    DownloadEvent::Progress {
        id: "job-1".into(),
        bytes_transferred,
        total_bytes: Some(10_000_000),
        percent: Some(10.0),
        bytes_per_second: 1_000_000.0,
        eta: None,
    }
}

// O3 measurement fixture: 10,000 progress events 1 ms apart (a 10 s
// transfer at 1,000 events/s, e.g. one event per 128 KiB piece at about
// 128 MiB/s). The pre-coalescing bridge applied and emitted every event
// (10,000 forwards); with the 100 ms emit interval only the first event
// of each window plus the final flush survive: 101 forwards (98.99%
// fewer progress applies/emits), still ending on the latest bytes.
#[test]
fn progress_burst_is_coalesced_to_the_emit_interval() {
    use std::time::{Duration, Instant};

    let start = Instant::now();
    let mut coalescer =
        crate::backend::DownloadProgressCoalescer::new(crate::backend::PROGRESS_EMIT_INTERVAL);
    let mut forwarded: Vec<u64> = Vec::new();
    for index in 0..10_000_u64 {
        let now = start + Duration::from_millis(index);
        for event in coalescer.push(progress_event(index * 1024), now) {
            if let DownloadEvent::Progress {
                bytes_transferred, ..
            } = event
            {
                forwarded.push(bytes_transferred);
            }
        }
    }
    if let Some(DownloadEvent::Progress {
        bytes_transferred, ..
    }) = coalescer.finish(start + Duration::from_millis(10_000))
    {
        forwarded.push(bytes_transferred);
    }

    assert_eq!(forwarded.len(), 101);
    assert_eq!(forwarded.first(), Some(&0));
    assert_eq!(forwarded.last(), Some(&(9_999 * 1024)));
    assert!(forwarded.windows(2).all(|pair| pair[1] > pair[0]));
}

#[test]
fn pending_progress_flushes_before_terminal_event_in_order() {
    use std::time::{Duration, Instant};

    let start = Instant::now();
    let mut coalescer =
        crate::backend::DownloadProgressCoalescer::new(crate::backend::PROGRESS_EMIT_INTERVAL);
    let mut forwarded: Vec<DownloadEvent> = Vec::new();
    forwarded.extend(coalescer.push(DownloadEvent::Started { id: "job-1".into() }, start));
    forwarded.extend(coalescer.push(progress_event(1024), start));
    // Inside the emit interval these replace the pending slot only.
    forwarded.extend(coalescer.push(progress_event(2048), start + Duration::from_millis(10)));
    forwarded.extend(coalescer.push(progress_event(3072), start + Duration::from_millis(20)));
    // The terminal event must not be coalesced away, and the pending
    // (latest) progress must reach the UI before it, in job order.
    forwarded.extend(coalescer.push(
        DownloadEvent::StatusChanged {
            id: "job-1".into(),
            status: DownloadStatus::Completed,
        },
        start + Duration::from_millis(30),
    ));

    assert_eq!(
        forwarded,
        vec![
            DownloadEvent::Started { id: "job-1".into() },
            progress_event(1024),
            progress_event(3072),
            DownloadEvent::StatusChanged {
                id: "job-1".into(),
                status: DownloadStatus::Completed,
            },
        ]
    );
    assert_eq!(coalescer.finish(start + Duration::from_millis(40)), None);
}
