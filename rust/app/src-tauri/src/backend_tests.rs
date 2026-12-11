use std::path::PathBuf;

use crate::{
    backend::AppState,
    model::{Account, AccountProvider, Share, SyncDifference, SyncPlanAction},
};
use cfb_model::{CloudFile, CloudFolder, min_datetime};

fn temporary_directory(label: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let path = std::env::temp_dir().join(format!(
        "cfb-tauri-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    std::fs::create_dir_all(&path)?;
    Ok(path)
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
    let reloaded = AppState::for_test(&directory)?;
    assert_eq!(reloaded.shares().await, shares);
    assert!(reloaded.delete_share("share-test").await.is_err());
    std::fs::remove_dir_all(directory)?;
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

    state.save_account(account.clone(), Some("private-token".into()))?;
    let mut edited = account;
    edited.display_name = "Renamed account".into();
    state.save_account(edited, None)?;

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

    let plan = state.compare_folders(&["/report.bin".into()]).await?;

    assert_eq!(plan.len(), 1);
    assert_eq!(plan[0].difference, SyncDifference::Missing);
    assert_eq!(plan[0].action, SyncPlanAction::Download);
    std::fs::remove_dir_all(directory)?;
    Ok(())
}
