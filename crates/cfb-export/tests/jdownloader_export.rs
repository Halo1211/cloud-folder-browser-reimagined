//! Ported from `CloudFolderBrowser.Tests/JDownloaderExportAuditTests.cs` plus
//! the JDownloader export-link cases of `FifthPassAuditTests.cs`
//! (`JdExport_PreservesEncodedUrl`, `JdExport_UnknownSizeIsNotReportedAsEmpty`).

use std::error::Error;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use cfb_export::{ExportError, JdLink, create_archive, create_jd_export_link, get_safe_path_name};
use cfb_model::{CloudFile, min_datetime};
use serde_json::Value;
use tempfile::TempDir;
use zip::ZipArchive;

const ENCODED_URL: &str = "https://example.com/a%23b.bin?token=a%2Bb";

fn create_file() -> CloudFile {
    let mut file = CloudFile::new("file.bin", min_datetime(), min_datetime(), 0);
    file.path = "/file.bin".to_owned();
    file.public_url = Some(ENCODED_URL.to_owned());
    file
}

fn export(root: &Path, folder: &str) -> Result<PathBuf, ExportError> {
    create_archive(&[create_file()], folder, root, create_jd_export_link)
}

fn collect_files(directory: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            collect_files(&path, files)?;
        } else {
            files.push(path);
        }
    }
    Ok(())
}

fn read_entry(archive_path: &Path, name: &str) -> Result<String, Box<dyn Error>> {
    let mut archive = ZipArchive::new(File::open(archive_path)?)?;
    let mut entry = archive.by_name(name)?;
    let mut text = String::new();
    entry.read_to_string(&mut text)?;
    Ok(text)
}

fn entry_names(archive_path: &Path) -> Result<Vec<String>, Box<dyn Error>> {
    let archive = ZipArchive::new(File::open(archive_path)?)?;
    let names = archive
        .file_names()
        .map(|name| name.map(|name| name.into_owned()))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(names)
}

#[test]
fn export_does_not_remove_an_existing_links_directory() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let user_data = root.path().join("Links").join("user-data");
    fs::create_dir_all(&user_data)?;
    let sentinel = user_data.join("keep.txt");
    fs::write(&sentinel, "retain this data")?;

    let archive_path = export(root.path(), "fixture")?;

    assert_eq!(fs::read_to_string(&sentinel)?, "retain this data");
    assert_eq!(entry_names(&archive_path)?.len(), 2);
    Ok(())
}

#[test]
fn export_sanitizes_output_folder_and_stays_within_export_root() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    for name in ["..", "CON", "../outside"] {
        let archive_path = export(root.path(), name)?;
        let expected = root
            .path()
            .join("linkcontainers")
            .join(get_safe_path_name(name));
        assert_eq!(
            archive_path.parent(),
            Some(expected.as_path()),
            "export root for {name}"
        );
    }
    Ok(())
}

#[test]
fn export_failure_does_not_leave_partial_archive_or_change_existing_data()
-> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let links = root.path().join("Links");
    fs::create_dir_all(&links)?;
    let sentinel = links.join("keep.txt");
    fs::write(&sentinel, "existing data")?;

    let mut calls = 0_u32;
    let result = create_archive(
        &[create_file(), create_file()],
        "fixture",
        root.path(),
        |file| {
            calls += 1;
            if calls == 2 {
                Err(ExportError::InvalidData("fixture failure".to_owned()))
            } else {
                create_jd_export_link(file)
            }
        },
    );

    assert!(result.is_err());
    assert_eq!(fs::read_to_string(&sentinel)?, "existing data");
    let mut left_behind = Vec::new();
    collect_files(root.path(), &mut left_behind)?;
    assert!(
        left_behind.iter().all(|path| path == &sentinel),
        "temporary or final archive left behind: {left_behind:?}"
    );
    assert!(
        left_behind
            .iter()
            .all(|path| !path.to_string_lossy().ends_with(".tmp"))
    );
    Ok(())
}

#[test]
fn export_writes_known_empty_size_and_encoded_url_into_zip_entry() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let archive_path = export(root.path(), "fixture")?;

    let value: Value = serde_json::from_str(&read_entry(&archive_path, "000_000")?)?;
    let link = value.get("downloadLink").ok_or("missing downloadLink")?;
    assert_eq!(link.get("size").and_then(Value::as_i64), Some(0));
    assert_eq!(link.get("url").and_then(Value::as_str), Some(ENCODED_URL));
    assert_eq!(value.get("enabled").and_then(Value::as_bool), Some(true));
    Ok(())
}

#[test]
fn export_writes_package_entry_without_internal_helpers() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let archive_path = export(root.path(), "fixture")?;

    let value: Value = serde_json::from_str(&read_entry(&archive_path, "000")?)?;
    let expected_root = if cfg!(windows) { "\\" } else { "/" };
    assert_eq!(
        value.get("packageID").and_then(Value::as_str),
        Some(expected_root)
    );
    assert_eq!(
        value.get("name").and_then(Value::as_str),
        Some(expected_root)
    );
    assert_eq!(
        value.get("downloadFolder").and_then(Value::as_str),
        Some(expected_root)
    );
    assert!(value.get("linksCount").is_none());
    assert!(value.get("numberId").is_none());
    Ok(())
}

#[test]
fn export_separate_runs_keep_both_archives() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let first = export(root.path(), "fixture")?;
    let original = fs::read(&first)?;
    let second = export(root.path(), "fixture")?;

    assert_ne!(first, second);
    assert_eq!(fs::read(&first)?, original);
    assert!(second.is_file());
    Ok(())
}

#[test]
fn export_numbers_packages_and_links_in_input_order() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let mut first = create_file();
    first.path = "/alpha/first.bin".to_owned();
    let mut second = create_file();
    second.path = "/alpha/second.bin".to_owned();
    let mut third = create_file();
    third.path = "/beta/third.bin".to_owned();

    let archive_path = create_archive(
        &[first, second, third],
        "fixture",
        root.path(),
        create_jd_export_link,
    )?;

    assert_eq!(
        entry_names(&archive_path)?,
        vec!["000", "000_000", "000_001", "001", "001_000"]
    );
    let package: Value = serde_json::from_str(&read_entry(&archive_path, "001")?)?;
    let expected_folder = if cfg!(windows) { "\\beta" } else { "/beta" };
    assert_eq!(
        package.get("downloadFolder").and_then(Value::as_str),
        Some(expected_folder)
    );
    Ok(())
}

#[test]
fn jd_export_preserves_encoded_url() -> Result<(), Box<dyn Error>> {
    for url in [
        "https://example.com/a%23b.bin?token=x%2By&mode=a+b",
        "https://example.com/a%3Fb.bin?token=x%26y",
    ] {
        let mut file = CloudFile::new("file.bin", min_datetime(), min_datetime(), 1);
        file.public_url = Some(url.to_owned());
        let link: JdLink = create_jd_export_link(&file)?;
        assert_eq!(link.download_link.url, url);
    }
    Ok(())
}

#[test]
fn jd_export_unknown_size_is_not_reported_as_empty() -> Result<(), Box<dyn Error>> {
    let mut file = CloudFile::new("file.bin", min_datetime(), min_datetime(), 0);
    file.public_url = Some("https://example.com/file".to_owned());
    file.has_known_size = false;
    assert_eq!(create_jd_export_link(&file)?.download_link.size, -1);
    Ok(())
}

#[test]
fn jd_export_requires_a_public_url() {
    let file = CloudFile::new("file.bin", min_datetime(), min_datetime(), 1);
    assert!(matches!(
        create_jd_export_link(&file),
        Err(ExportError::InvalidData(_))
    ));
}

#[cfg(windows)]
#[test]
fn export_package_folder_uses_windows_directory_separator() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let mut file = create_file();
    file.path = "/a/b.bin".to_owned();

    let archive_path = create_archive(&[file], "fixture", root.path(), create_jd_export_link)?;

    let package: Value = serde_json::from_str(&read_entry(&archive_path, "000")?)?;
    assert_eq!(
        package.get("downloadFolder").and_then(Value::as_str),
        Some("\\a")
    );
    Ok(())
}
