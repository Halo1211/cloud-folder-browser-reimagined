mod common;

use std::error::Error;

use cfb_model::checksum::{ChecksumManifestStore, compute_sha256_file};
use common::TempDir;

// Ported from PersistenceTests / ComprehensiveAuditTests /
// BugRegressionTests / SecondPassAuditTests / SeventhPassAuditTests.

#[test]
fn checksum_manifest_detects_same_length_corruption() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let source = root.path().join("payload.txt");
    std::fs::write(&source, "hello")?;
    let store = ChecksumManifestStore::new(root.path().join("checksums.json"));

    let entry = store.record_file(&source)?;
    // SHA-256 of "hello", upper-case hex (Convert.ToHexString in C#).
    assert_eq!(
        entry.sha256,
        "2CF24DBA5FB0A30E26E83B2AC5B9E29E1B161E5C1FA7425E73043362938B9824"
    );
    assert_eq!(store.verify_file(&source)?, Some(true));

    std::fs::write(&source, "jello")?;
    assert_eq!(store.verify_file(&source)?, Some(false));
    Ok(())
}

#[test]
fn compute_sha256_file_matches_known_vector() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let source = root.path().join("empty.bin");
    std::fs::write(&source, [])?;
    assert_eq!(
        compute_sha256_file(&source)?,
        "E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855"
    );
    Ok(())
}

#[test]
fn checksum_manifest_record_returns_independent_snapshot() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let path = root.path().join("file.bin");
    std::fs::write(&path, [1_u8, 2, 3])?;
    let store = ChecksumManifestStore::new(root.path().join("checksums.json"));

    let mut entry = store.record_file(&path)?;
    entry.sha256 = "external mutation".to_owned();

    assert_eq!(store.verify_file(&path)?, Some(true));
    Ok(())
}

#[test]
fn checksum_manifest_find_returns_independent_snapshot() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let payload = root.path().join("payload.bin");
    std::fs::write(&payload, [1_u8, 2, 3])?;
    let store = ChecksumManifestStore::new(root.path().join("checksums.json"));
    store.record_file(&payload)?;

    let mut first = store.find(&payload)?.ok_or("expected a manifest entry")?;
    first.sha256 = "changed-outside-the-store".to_owned();

    let second = store.find(&payload)?.ok_or("expected a manifest entry")?;
    assert_ne!(first.sha256, second.sha256);
    Ok(())
}

#[test]
fn checksum_manifest_invalid_path_does_not_hide_valid_entries() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let file = root.path().join("payload.bin");
    std::fs::write(&file, [1_u8, 2, 3])?;
    let state = root.path().join("checksums.json");
    let store = ChecksumManifestStore::new(state.clone());
    let valid = store.record_file(&file)?;

    let json = serde_json::json!([
        {"Path": "bad\u{0}path", "Size": 3, "Sha256": "bad", "UpdatedUtc": "2026-01-01T00:00:00Z"},
        {
            "Path": valid.path,
            "Size": valid.size,
            "Sha256": valid.sha256,
            "UpdatedUtc": valid.updated_utc,
        }
    ])
    .to_string();
    std::fs::write(&state, json)?;

    let reloaded = ChecksumManifestStore::new(state);
    assert_eq!(reloaded.verify_file(&file)?, Some(true));
    Ok(())
}

#[test]
fn checksum_manifest_ignores_null_entries() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let path = root.path().join("checksums.json");
    std::fs::write(&path, "[null]")?;

    let store = ChecksumManifestStore::new(path);
    assert!(store.find(&root.path().join("file.bin"))?.is_none());
    Ok(())
}

#[test]
fn checksum_manifest_preserves_corrupt_file() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let path = root.path().join("checksums.json");
    std::fs::write(&path, "{invalid json")?;

    let store = ChecksumManifestStore::new(path);
    assert!(store.find(&root.path().join("file.bin"))?.is_none());

    let backups: Vec<_> = std::fs::read_dir(root.path())?
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("checksums.json.corrupt-")
        })
        .collect();
    assert_eq!(backups.len(), 1);
    Ok(())
}

#[test]
fn checksum_default_path_ends_with_app_data_folder() {
    let path = ChecksumManifestStore::default_path();
    assert_eq!(
        path.file_name().and_then(|name| name.to_str()),
        Some("checksums.json")
    );
    assert_eq!(
        path.parent()
            .and_then(|parent| parent.file_name())
            .and_then(|name| name.to_str()),
        Some("CloudFolderBrowser")
    );
    if let Some(base) = std::env::var_os("LOCALAPPDATA").filter(|value| !value.is_empty()) {
        assert!(path.starts_with(std::path::PathBuf::from(base)));
    }
}

#[test]
fn checksum_store_missing_directory_created_only_on_save() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let absent_dir = root.path().join("absent-dir");
    let manifest = absent_dir.join("checksums.json");
    let store = ChecksumManifestStore::new(manifest.clone());
    let file = root.path().join("payload.bin");
    std::fs::write(&file, [1_u8, 2, 3])?;

    // Looking up a baseline must not create the directory (the C#
    // default location is only created by the first successful save).
    assert!(store.find(&file)?.is_none());
    assert!(!absent_dir.exists());

    store.record_file(&file)?;
    assert!(manifest.is_file());
    Ok(())
}

#[test]
fn checksum_failed_initial_write_does_not_publish_an_unstored_baseline()
-> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let file = root.path().join("payload.bin");
    std::fs::write(&file, [1_u8, 2, 3])?;
    // The manifest path itself is a directory, so replacing it must fail.
    let target = root.path().join("checksums.json");
    std::fs::create_dir(&target)?;
    let store = ChecksumManifestStore::new(target);

    assert!(store.record_file(&file).is_err());
    assert!(store.find(&file)?.is_none());
    assert_eq!(store.verify_file(&file)?, None);
    Ok(())
}

#[test]
fn checksum_records_from_two_instances_preserve_each_other() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let first = root.path().join("first.bin");
    let second = root.path().join("second.bin");
    std::fs::write(&first, [1_u8, 2, 3])?;
    std::fs::write(&second, [4_u8, 5, 6])?;
    let manifest = root.path().join("checksums.json");

    // Two store instances over one manifest (the app creates a fresh
    // store per download run and per sync comparison). Instance A loads
    // its empty snapshot before instance B records the first file, so
    // A's later save must not erase B's baseline.
    let store_a = ChecksumManifestStore::new(manifest.clone());
    let store_b = ChecksumManifestStore::new(manifest.clone());
    assert!(store_a.find(&first)?.is_none());
    store_b.record_file(&first)?;
    store_a.record_file(&second)?;

    let fresh = ChecksumManifestStore::new(manifest);
    assert_eq!(fresh.verify_file(&first)?, Some(true));
    assert_eq!(fresh.verify_file(&second)?, Some(true));
    Ok(())
}

#[test]
fn concurrent_stores_preserve_each_checksum_baseline() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let manifest = root.path().join("checksums.json");
    let files: Vec<_> = (0..8)
        .map(|index| root.path().join(format!("file-{index}.bin")))
        .collect();
    for file in &files {
        std::fs::write(file, [1_u8, 2, 3])?;
    }
    let start = std::sync::Barrier::new(files.len());
    std::thread::scope(|scope| -> Result<(), Box<dyn Error>> {
        let mut workers = Vec::new();
        for file in &files {
            let store = ChecksumManifestStore::new(&manifest);
            let start = &start;
            workers.push(scope.spawn(move || {
                start.wait();
                store.record_file(file)
            }));
        }
        for worker in workers {
            worker.join().map_err(|_| "checksum worker panicked")??;
        }
        Ok(())
    })?;
    let store = ChecksumManifestStore::new(manifest);
    for file in files {
        assert_eq!(store.verify_file(&file)?, Some(true));
    }
    Ok(())
}

#[test]
#[cfg(unix)]
fn checksum_manifest_distinguishes_file_names_that_differ_by_case() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let upper = root.path().join("Report.bin");
    let lower = root.path().join("report.bin");
    std::fs::write(&upper, [1_u8])?;
    std::fs::write(&lower, [2_u8])?;
    if std::fs::read(&upper)? == [2_u8] {
        // This volume uses case-insensitive names.
        return Ok(());
    }
    let store = ChecksumManifestStore::new(root.path().join("checksums.json"));
    store.record_file(&upper)?;
    store.record_file(&lower)?;
    assert_eq!(store.verify_file(&upper)?, Some(true));
    assert_eq!(store.verify_file(&lower)?, Some(true));
    Ok(())
}

#[test]
fn warmed_manifest_reader_sees_updates_from_another_store() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let manifest = root.path().join("checksums.json");
    let payload = root.path().join("payload.bin");
    std::fs::write(&payload, "content")?;
    let reader = ChecksumManifestStore::new(&manifest);
    assert!(reader.find(&payload)?.is_none());
    ChecksumManifestStore::new(manifest).record_file(&payload)?;
    assert_eq!(reader.verify_file(&payload)?, Some(true));
    Ok(())
}

#[test]
fn checksum_failed_replacement_keeps_previous_baseline() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let file = root.path().join("payload.bin");
    let manifest = root.path().join("checksums.json");
    std::fs::write(&file, [1_u8, 2, 3])?;
    let store = ChecksumManifestStore::new(manifest.clone());
    let old_hash = store.record_file(&file)?.sha256;

    std::fs::write(&file, [4_u8, 5, 6])?;
    // Block the temporary path so the atomic replace cannot proceed.
    std::fs::create_dir(root.path().join("checksums.json.tmp"))?;

    assert!(store.record_file(&file).is_err());
    let found = store.find(&file)?.ok_or("expected the previous baseline")?;
    assert_eq!(found.sha256, old_hash);
    assert_eq!(store.verify_file(&file)?, Some(false));
    Ok(())
}
