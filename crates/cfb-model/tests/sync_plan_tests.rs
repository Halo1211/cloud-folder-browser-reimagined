mod common;

use std::error::Error;
use std::sync::atomic::{AtomicBool, Ordering};

use cfb_model::{
    CloudFile, CloudFolder, SyncDifference, SyncPlanAction, SyncPlanBuilder, SyncPlanItem,
    build_sync_plan_simple, checksum::ChecksumManifestStore, min_datetime,
};
use common::TempDir;

fn folder_with(file: CloudFile) -> CloudFolder {
    let mut folder = CloudFolder::new("root", min_datetime(), min_datetime(), 0);
    folder.path = "/".to_owned();
    folder.add_file(file);
    folder
}

// Ported from CloudFolderBrowser.Tests/SyncPlanTests.cs

#[test]
fn cancellation_from_progress_for_the_last_file_aborts_the_plan() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let mut file = CloudFile::new("sample.bin", min_datetime(), min_datetime(), 5);
    file.path = "/sample.bin".into();
    let folder = folder_with(file);
    let cancelled = std::sync::atomic::AtomicBool::new(false);
    let mut progress = |_: cfb_model::SyncPlanProgress| {
        cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
    };

    let result = cfb_model::build_sync_plan(
        &[folder],
        &[],
        root.path(),
        true,
        false,
        cfb_model::SyncPlanBuilder {
            progress: Some(&mut progress),
            cancelled: Some(&cancelled),
            ..Default::default()
        },
    );

    assert!(matches!(result, Err(cfb_model::ModelError::Cancelled)));
    Ok(())
}

#[test]
fn build_sync_plan_distinguishes_missing_matching_and_different_size() -> Result<(), Box<dyn Error>>
{
    let root = TempDir::new()?;
    let mut file = CloudFile::new("sample.bin", min_datetime(), min_datetime(), 5);
    file.path = "/sample.bin".to_owned();
    let folder = folder_with(file.clone());

    let missing =
        build_sync_plan_simple(std::slice::from_ref(&folder), &[], root.path(), true, false)?;
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].difference, SyncDifference::Missing);
    assert_eq!(missing[0].action, SyncPlanAction::Download);

    std::fs::write(root.path().join("sample.bin"), [0_u8; 5])?;
    let skipped =
        build_sync_plan_simple(std::slice::from_ref(&folder), &[], root.path(), true, false)?;
    assert!(skipped.is_empty());

    let mut matching = build_sync_plan_simple(
        std::slice::from_ref(&folder),
        &[],
        root.path(),
        false,
        false,
    )?;
    assert_eq!(matching.len(), 1);
    assert_eq!(matching[0].difference, SyncDifference::UpToDate);
    assert_eq!(matching[0].action, SyncPlanAction::Overwrite);

    matching[0].file.modified = chrono::Utc::now() + chrono::Duration::hours(1);
    let newer_folder = folder_with(matching[0].file.clone());
    let newer_cloud = build_sync_plan_simple(&[newer_folder], &[], root.path(), true, false)?;
    assert_eq!(newer_cloud.len(), 1);
    assert_eq!(newer_cloud[0].difference, SyncDifference::ModifiedMismatch);
    assert_eq!(newer_cloud[0].action, SyncPlanAction::Overwrite);

    file.modified = min_datetime();
    let folder = folder_with(file);
    std::fs::write(root.path().join("sample.bin"), [0_u8; 3])?;
    let mismatch = build_sync_plan_simple(&[folder], &[], root.path(), true, false)?;
    assert_eq!(mismatch.len(), 1);
    assert_eq!(mismatch[0].difference, SyncDifference::SizeMismatch);
    assert_eq!(mismatch[0].action, SyncPlanAction::Overwrite);
    Ok(())
}

#[test]
fn build_sync_plan_empty_files_with_matching_size_are_up_to_date() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let mut file = CloudFile::new("empty.bin", min_datetime(), min_datetime(), 0);
    file.path = "/empty.bin".to_owned();
    let folder = folder_with(file);
    std::fs::write(root.path().join("empty.bin"), [])?;

    assert!(
        build_sync_plan_simple(std::slice::from_ref(&folder), &[], root.path(), true, false)?
            .is_empty()
    );

    let visible = build_sync_plan_simple(&[folder], &[], root.path(), false, false)?;
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].difference, SyncDifference::UpToDate);
    Ok(())
}

#[test]
fn build_sync_plan_unknown_remote_size_does_not_force_false_mismatch() -> Result<(), Box<dyn Error>>
{
    let root = TempDir::new()?;
    let mut file = CloudFile::new("share.zip", min_datetime(), min_datetime(), 0);
    file.path = "/share.zip".to_owned();
    file.has_known_size = false;
    let folder = folder_with(file);
    std::fs::write(root.path().join("share.zip"), [0_u8; 17])?;

    assert!(build_sync_plan_simple(&[folder], &[], root.path(), true, false)?.is_empty());
    Ok(())
}

#[test]
fn sync_plan_item_uses_sanitized_rename_for_collision_checks_and_download()
-> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let mut file = CloudFile::new("sample.bin", min_datetime(), min_datetime(), 5);
    file.path = "/folder/sample.bin".to_owned();
    let mut item = SyncPlanItem::new(
        file,
        SyncDifference::SizeMismatch,
        SyncPlanAction::Rename,
        "Different size",
        root.path().join("folder").join("sample.bin"),
    );
    item.target_name = "report?.bin".to_owned();

    assert_eq!(item.get_target_cloud_path(), "/folder/report_.bin");
    let applied = item.apply();
    assert_eq!(applied.local_name_override, "report_.bin");
    Ok(())
}

// Additional behaviour ported from the audit test suites
// (ComprehensiveAuditTests, FourthPassAuditTests, TenthPassAuditTests).

#[test]
fn sync_plan_preserves_distinct_case_sensitive_remote_names() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let mut folder = CloudFolder::new("root", min_datetime(), min_datetime(), 0);
    folder.path = "/".to_owned();
    let mut upper = CloudFile::new("File.bin", min_datetime(), min_datetime(), 1);
    upper.path = "/File.bin".to_owned();
    folder.add_file(upper);
    let mut lower = CloudFile::new("file.bin", min_datetime(), min_datetime(), 2);
    lower.path = "/file.bin".to_owned();
    folder.add_file(lower);

    // The same folder passed twice must be de-duplicated (group by path),
    // while case-distinct remote names stay distinct (Ordinal grouping).
    let plan = build_sync_plan_simple(&[folder.clone(), folder], &[], root.path(), true, false)?;
    assert_eq!(plan.len(), 2);
    let sizes: Vec<i64> = plan.iter().map(|item| item.file.size).collect();
    assert_eq!(sizes, vec![1, 2]);
    Ok(())
}

#[test]
fn sync_plan_preserves_remote_paths_before_local_collision_review() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    for (first, second) in [
        ("/a%20b.bin", "/a b.bin"),
        ("/folder%2Ffile.bin", "/folder/file.bin"),
        ("/name.bin", "/name.bin "),
    ] {
        let mut folder = CloudFolder::new("root", min_datetime(), min_datetime(), 0);
        folder.path = "/".to_owned();
        let mut first_file = CloudFile::new("first", min_datetime(), min_datetime(), 1);
        first_file.path = first.to_owned();
        folder.add_file(first_file);
        let mut second_file = CloudFile::new("second", min_datetime(), min_datetime(), 2);
        second_file.path = second.to_owned();
        folder.add_file(second_file);

        let plan =
            build_sync_plan_simple(&[folder.clone(), folder], &[], root.path(), true, false)?;
        assert_eq!(
            plan.len(),
            2,
            "paths {first} and {second} must stay distinct"
        );
    }
    Ok(())
}

#[test]
fn sync_plan_cancelled_empty_selection_still_reports_cancellation() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let cancelled = AtomicBool::new(true);
    let builder = SyncPlanBuilder {
        cancelled: Some(&cancelled),
        ..SyncPlanBuilder::default()
    };
    let result = cfb_model::build_sync_plan(&[], &[], root.path(), true, false, builder);
    assert!(matches!(result, Err(cfb_model::ModelError::Cancelled)));
    assert!(cancelled.load(Ordering::Relaxed));
    Ok(())
}

#[test]
fn sync_plan_reports_progress() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let mut file = CloudFile::new("sample.bin", min_datetime(), min_datetime(), 5);
    file.path = "/sample.bin".to_owned();
    let folder = folder_with(file);

    let mut seen: Vec<(usize, usize, String)> = Vec::new();
    {
        let mut progress = |step: cfb_model::SyncPlanProgress| {
            seen.push((step.processed, step.total, step.current_file.clone()));
        };
        let builder = SyncPlanBuilder {
            progress: Some(&mut progress),
            ..SyncPlanBuilder::default()
        };
        let plan = cfb_model::build_sync_plan(&[folder], &[], root.path(), true, false, builder)?;
        assert_eq!(plan.len(), 1);
    }
    assert_eq!(
        seen,
        vec![(0, 1, "sample.bin".to_owned()), (1, 1, String::new())]
    );
    Ok(())
}

#[test]
fn sync_plan_checksum_branches() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let mut file = CloudFile::new("sample.bin", min_datetime(), min_datetime(), 3);
    file.path = "/sample.bin".to_owned();
    let folder = folder_with(file);
    let local = root.path().join("sample.bin");
    std::fs::write(&local, [1_u8, 2, 3])?;

    let store = ChecksumManifestStore::new(root.path().join("checksums.json"));

    // No baseline yet, and matching files are not skipped.
    let builder = SyncPlanBuilder {
        checksum_store: Some(&store),
        ..SyncPlanBuilder::default()
    };
    let unverified = cfb_model::build_sync_plan(
        std::slice::from_ref(&folder),
        &[],
        root.path(),
        false,
        true,
        builder,
    )?;
    assert_eq!(unverified.len(), 1);
    assert_eq!(unverified[0].difference, SyncDifference::Unverified);
    assert_eq!(unverified[0].action, SyncPlanAction::Overwrite);

    store.record_file(&local)?;

    let builder = SyncPlanBuilder {
        checksum_store: Some(&store),
        ..SyncPlanBuilder::default()
    };
    let verified = cfb_model::build_sync_plan(
        std::slice::from_ref(&folder),
        &[],
        root.path(),
        false,
        true,
        builder,
    )?;
    assert_eq!(verified.len(), 1);
    assert_eq!(verified[0].difference, SyncDifference::UpToDate);
    assert!(verified[0].reason.contains("SHA-256"));

    // Same-size corruption is detected by the manifest.
    std::fs::write(&local, [4_u8, 5, 6])?;
    let builder = SyncPlanBuilder {
        checksum_store: Some(&store),
        ..SyncPlanBuilder::default()
    };
    let corrupted = cfb_model::build_sync_plan(&[folder], &[], root.path(), false, true, builder)?;
    assert_eq!(corrupted.len(), 1);
    assert_eq!(corrupted[0].difference, SyncDifference::ChecksumMismatch);
    Ok(())
}

#[test]
fn sync_plan_mixed_folders_contribute_direct_files_while_checked_contribute_trees()
-> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;

    let mut checked = CloudFolder::new("checked", min_datetime(), min_datetime(), 0);
    checked.path = "/".to_owned();
    let mut checked_file = CloudFile::new("checked.bin", min_datetime(), min_datetime(), 1);
    checked_file.path = "/checked.bin".to_owned();
    checked.add_file(checked_file);
    let mut checked_sub = CloudFolder::new("sub", min_datetime(), min_datetime(), 0);
    checked_sub.path = "/sub/".to_owned();
    let mut nested = CloudFile::new("sub.bin", min_datetime(), min_datetime(), 1);
    nested.path = "/sub/sub.bin".to_owned();
    checked_sub.add_file(nested);
    checked.add_subfolder(checked_sub);

    let mut mixed = CloudFolder::new("mixed", min_datetime(), min_datetime(), 0);
    mixed.path = "/mixed/".to_owned();
    let mut mixed_file = CloudFile::new("mixed.bin", min_datetime(), min_datetime(), 1);
    mixed_file.path = "/mixed.bin".to_owned();
    mixed.add_file(mixed_file);
    // Duplicate of the checked file: de-duplication spans both lists.
    let mut duplicate = CloudFile::new("checked.bin", min_datetime(), min_datetime(), 9);
    duplicate.path = "/checked.bin".to_owned();
    mixed.add_file(duplicate);
    let mut mixed_sub = CloudFolder::new("mixedsub", min_datetime(), min_datetime(), 0);
    mixed_sub.path = "/mixedsub/".to_owned();
    let mut mixed_nested = CloudFile::new("nested.bin", min_datetime(), min_datetime(), 1);
    mixed_nested.path = "/mixedsub/nested.bin".to_owned();
    mixed_sub.add_file(mixed_nested);
    mixed.add_subfolder(mixed_sub);

    let plan = build_sync_plan_simple(&[checked], &[mixed], root.path(), true, false)?;
    let names: Vec<String> = plan.iter().map(|item| item.file.name.clone()).collect();
    assert_eq!(
        names,
        vec![
            "checked.bin".to_owned(),
            "sub.bin".to_owned(),
            "mixed.bin".to_owned()
        ]
    );
    Ok(())
}

#[test]
fn sync_plan_item_apply_to_propagates_into_folder_tree() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let mut child = CloudFolder::new("folder", min_datetime(), min_datetime(), 0);
    child.path = "/folder/".to_owned();
    let mut file = CloudFile::new("sample.bin", min_datetime(), min_datetime(), 5);
    file.path = "/folder/sample.bin".to_owned();
    child.add_file(file);
    let mut folder = CloudFolder::new("root", min_datetime(), min_datetime(), 0);
    folder.path = "/".to_owned();
    folder.add_subfolder(child);

    let mut plan =
        build_sync_plan_simple(std::slice::from_ref(&folder), &[], root.path(), true, false)?;
    assert_eq!(plan.len(), 1);
    plan[0].action = SyncPlanAction::Rename;
    plan[0].target_name = "report?.bin".to_owned();

    assert!(plan[0].apply_to(&mut folder));
    let tree_file = &folder.subfolders[0].files[0];
    assert_eq!(tree_file.planned_action, SyncPlanAction::Rename);
    assert_eq!(tree_file.local_name_override, "report_.bin");

    let mut absent_file = CloudFile::new("absent.bin", min_datetime(), min_datetime(), 1);
    absent_file.path = "/absent.bin".to_owned();
    let mut absent_item = SyncPlanItem::new(
        absent_file,
        SyncDifference::Missing,
        SyncPlanAction::Download,
        "missing",
        root.path().join("absent.bin"),
    );
    assert!(!absent_item.apply_to(&mut folder));
    Ok(())
}

#[test]
fn apply_plan_propagates_matching_items_across_trees() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let mut file = CloudFile::new("sample.bin", min_datetime(), min_datetime(), 5);
    file.path = "/sample.bin".to_owned();
    let mut folder = folder_with(file);

    let mut plan =
        build_sync_plan_simple(std::slice::from_ref(&folder), &[], root.path(), true, false)?;
    assert_eq!(
        cfb_model::apply_plan(&mut plan, std::slice::from_mut(&mut folder)),
        1
    );
    assert_eq!(folder.files[0].planned_action, SyncPlanAction::Download);
    Ok(())
}

#[test]
fn build_sync_plan_verify_sha256_without_store_is_an_error() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let mut file = CloudFile::new("sample.bin", min_datetime(), min_datetime(), 5);
    file.path = "/sample.bin".to_owned();
    let folder = folder_with(file);

    let result = cfb_model::build_sync_plan(
        std::slice::from_ref(&folder),
        &[],
        root.path(),
        true,
        true,
        SyncPlanBuilder::default(),
    );
    assert!(
        matches!(result, Err(cfb_model::ModelError::InvalidInput(_))),
        "verify_sha256 without a checksum store must not silently degrade: {result:?}"
    );
    Ok(())
}

#[test]
fn build_sync_plan_simple_verify_sha256_missing_file_still_downloads() -> Result<(), Box<dyn Error>>
{
    let root = TempDir::new()?;
    let mut file = CloudFile::new("sample.bin", min_datetime(), min_datetime(), 5);
    file.path = "/sample.bin".to_owned();
    let folder = folder_with(file);

    // The simple builder supplies the default manifest store, so
    // requesting verification must not fail for lack of a store.
    let plan = build_sync_plan_simple(std::slice::from_ref(&folder), &[], root.path(), true, true)?;
    assert_eq!(plan.len(), 1);
    assert_eq!(plan[0].difference, SyncDifference::Missing);
    Ok(())
}

#[test]
fn sync_plan_item_without_parent_directory_is_an_error() {
    let mut file = CloudFile::new("file.bin", min_datetime(), min_datetime(), 1);
    file.path = "/file.bin".to_owned();
    let item = SyncPlanItem::new(
        file,
        SyncDifference::Missing,
        SyncPlanAction::Download,
        "missing",
        std::path::PathBuf::from("file.bin"),
    );
    assert!(matches!(
        item.get_target_local_path(),
        Err(cfb_model::ModelError::NoParentDirectory)
    ));

    let mut renamed = item;
    renamed.action = SyncPlanAction::Rename;
    renamed.target_name = "new?.bin".to_owned();
    assert!(matches!(
        renamed.get_target_local_path(),
        Err(cfb_model::ModelError::NoParentDirectory)
    ));
}

#[test]
fn sync_plan_cancelled_mid_loop_reports_cancellation() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let mut folder = CloudFolder::new("root", min_datetime(), min_datetime(), 0);
    folder.path = "/".to_owned();
    for name in ["a.bin", "b.bin"] {
        let mut file = CloudFile::new(name, min_datetime(), min_datetime(), 1);
        file.path = format!("/{name}");
        folder.add_file(file);
    }

    let cancelled = AtomicBool::new(false);
    let result = {
        let mut progress = |_step: cfb_model::SyncPlanProgress| {
            cancelled.store(true, Ordering::Relaxed);
        };
        let builder = SyncPlanBuilder {
            progress: Some(&mut progress),
            cancelled: Some(&cancelled),
            ..SyncPlanBuilder::default()
        };
        cfb_model::build_sync_plan(&[folder], &[], root.path(), true, false, builder)
    };
    assert!(matches!(result, Err(cfb_model::ModelError::Cancelled)));
    Ok(())
}

#[test]
fn sync_plan_cancelled_by_completion_callback() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let cancelled = AtomicBool::new(false);
    let mut progress = |_step: cfb_model::SyncPlanProgress| {
        cancelled.store(true, Ordering::Relaxed);
    };
    let result = cfb_model::build_sync_plan(
        &[],
        &[],
        root.path(),
        true,
        false,
        SyncPlanBuilder {
            progress: Some(&mut progress),
            cancelled: Some(&cancelled),
            ..SyncPlanBuilder::default()
        },
    );
    assert!(matches!(result, Err(cfb_model::ModelError::Cancelled)));
    Ok(())
}

#[test]
fn sync_plan_rejects_a_file_where_a_parent_directory_is_required() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    std::fs::write(root.path().join("blocked"), b"existing file")?;
    let mut file = CloudFile::new("child.bin", min_datetime(), min_datetime(), 1);
    file.path = "/blocked/child.bin".to_owned();
    let result = build_sync_plan_simple(&[folder_with(file)], &[], root.path(), true, false);
    assert!(matches!(
        result,
        Err(cfb_model::ModelError::InvalidInput(_))
    ));
    Ok(())
}

#[test]
fn sync_plan_reports_directory_conflict_and_offers_skip() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    std::fs::create_dir(root.path().join("sample.bin"))?;
    let mut file = CloudFile::new("sample.bin", min_datetime(), min_datetime(), 1);
    file.path = "/sample.bin".to_owned();
    let plan = build_sync_plan_simple(&[folder_with(file)], &[], root.path(), true, false)?;
    assert_eq!(plan.len(), 1);
    assert_eq!(plan[0].action, SyncPlanAction::Skip);
    assert!(plan[0].reason.contains("directory"));
    Ok(())
}

#[test]
fn comparison_cancellation_is_checked_while_hashing_a_large_file() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let payload = root.path().join("sample.bin");
    std::fs::write(&payload, vec![42_u8; 1024 * 1024])?;
    let manifest = ChecksumManifestStore::new(root.path().join("checksums.json"));
    manifest.record_file(&payload)?;
    let mut file = CloudFile::new("sample.bin", min_datetime(), min_datetime(), 1024 * 1024);
    file.path = "/sample.bin".to_owned();
    let checks = std::cell::Cell::new(0);
    let result = cfb_model::build_sync_plan_cancellable(
        &[folder_with(file)],
        &[],
        root.path(),
        false,
        true,
        SyncPlanBuilder {
            checksum_store: Some(&manifest),
            ..SyncPlanBuilder::default()
        },
        || {
            checks.set(checks.get() + 1);
            checks.get() == 8
        },
    );
    assert!(matches!(result, Err(cfb_model::ModelError::Cancelled)));
    assert_eq!(checks.get(), 8);
    Ok(())
}

#[test]
fn sync_plan_item_target_local_path_sanitizes_rename() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let mut file = CloudFile::new("report?.bin", min_datetime(), min_datetime(), 1);
    file.path = "/folder?/report?.bin".to_owned();
    let existing = root.path().join("folder_").join("report_.bin");
    let mut item = SyncPlanItem::new(
        file,
        SyncDifference::Missing,
        SyncPlanAction::Download,
        "missing",
        existing.clone(),
    );

    assert_eq!(item.get_target_local_path()?, existing);

    item.action = SyncPlanAction::Rename;
    item.target_name = "new?.bin".to_owned();
    assert_eq!(
        item.get_target_local_path()?,
        root.path().join("folder_").join("new_.bin")
    );
    Ok(())
}
