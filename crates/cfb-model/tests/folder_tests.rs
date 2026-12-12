mod common;

use std::error::Error;

use cfb_model::{
    CloudFile, CloudFolder, LocalFile, LocalFolder, RemoteResource, RemoteResourceList,
    min_datetime,
};
use common::TempDir;

// Ported from CloudFolderBrowser.Tests/FolderTests.cs

#[test]
fn calculate_folder_size_is_idempotent() -> Result<(), Box<dyn Error>> {
    let mut child = CloudFolder::new("child", min_datetime(), min_datetime(), 0);
    child.path = "/child/".to_owned();
    child.size_top_directory_only = 20;
    child.add_file(CloudFile::new(
        "child.bin",
        min_datetime(),
        min_datetime(),
        20,
    ));

    let mut root = CloudFolder::new("root", min_datetime(), min_datetime(), 0);
    root.path = "/".to_owned();
    root.size_top_directory_only = 10;
    root.add_file(CloudFile::new(
        "root.bin",
        min_datetime(),
        min_datetime(),
        10,
    ));
    root.add_subfolder(child);

    root.calculate_folder_size();
    let first_size = root.size;
    let first_count = root.files_number;
    root.calculate_folder_size();

    assert_eq!(first_size, 30);
    assert_eq!(first_size, root.size);
    assert_eq!(first_count, 2);
    assert_eq!(first_count, root.files_number);
    Ok(())
}

#[test]
fn save_to_json_rejects_folder_without_source_url() {
    let folder = CloudFolder::new("empty", min_datetime(), min_datetime(), 0);
    let result = folder.save_to_json(std::path::Path::new("jsons"));
    match result {
        Ok(_) => panic!("expected an error for a folder without a source URL"),
        Err(error) => assert!(
            error
                .to_string()
                .to_ascii_lowercase()
                .contains("source url"),
            "unexpected error message: {error}"
        ),
    }
}

#[test]
fn yandex_resource_conversion_preserves_file_size() -> Result<(), Box<dyn Error>> {
    let now = chrono::Utc::now();
    let resource = RemoteResource::new(
        "public-key",
        "archive.bin",
        now - chrono::Duration::days(2),
        now - chrono::Duration::days(1),
        "/archive.bin",
        123_456,
        Some("https://disk.yandex.example/archive.bin".to_owned()),
    );

    let file = CloudFile::from_remote_resource(&resource);

    assert_eq!(file.size, 123_456);
    assert!(file.has_known_size);
    Ok(())
}

// Additional behaviour ported from the audit test suites
// (FourthPassAuditTests, SixthPassAuditTests, SeventhPassAuditTests,
// ComprehensiveAuditTests).

#[test]
fn default_cloud_folder_can_be_enumerated_and_populated() {
    let mut folder = CloudFolder::default();
    assert!(folder.get_flat_files_list().is_empty());
    assert_eq!(folder.path, "/");

    folder.add_file(CloudFile::new(
        "file.bin",
        min_datetime(),
        min_datetime(),
        1,
    ));
    folder.calculate_folder_size();
    assert_eq!(folder.files_number, 1);
}

#[test]
fn cloud_folder_name_trims_trailing_spaces_and_dots() {
    let folder = CloudFolder::new("name. .", min_datetime(), min_datetime(), 0);
    assert_eq!(folder.name, "name");
}

#[test]
fn get_flat_files_list_is_preorder() {
    let mut grandchild = CloudFolder::new("grandchild", min_datetime(), min_datetime(), 0);
    grandchild.add_file(CloudFile::new("g.bin", min_datetime(), min_datetime(), 1));
    let mut child = CloudFolder::new("child", min_datetime(), min_datetime(), 0);
    child.add_file(CloudFile::new("c.bin", min_datetime(), min_datetime(), 1));
    child.add_subfolder(grandchild);

    let mut root = CloudFolder::new("root", min_datetime(), min_datetime(), 0);
    root.add_file(CloudFile::new("r.bin", min_datetime(), min_datetime(), 1));
    root.add_subfolder(child);

    let names: Vec<String> = root
        .get_flat_files_list()
        .iter()
        .map(|file| file.name.clone())
        .collect();
    assert_eq!(
        names,
        vec!["r.bin".to_owned(), "c.bin".to_owned(), "g.bin".to_owned()]
    );
}

#[test]
fn add_file_updates_folder_modified_but_add_subfolder_does_not() -> Result<(), Box<dyn Error>> {
    let later = chrono::Utc::now() + chrono::Duration::hours(1);
    let mut folder = CloudFolder::new("root", min_datetime(), min_datetime(), 0);
    folder.add_file(CloudFile::new("file.bin", min_datetime(), later, 1));
    assert_eq!(folder.modified, later);

    let mut earlier_child = CloudFolder::new("child", min_datetime(), min_datetime(), 0);
    earlier_child.add_file(CloudFile::new("child.bin", min_datetime(), later, 1));
    let mut parent = CloudFolder::new("parent", min_datetime(), min_datetime(), 0);
    parent.add_subfolder(CloudFolder::new("other", min_datetime(), min_datetime(), 0));
    parent.add_subfolder(earlier_child);
    // C#: AddSubfolder's Modified propagation is commented out.
    assert_eq!(parent.modified, min_datetime());
    Ok(())
}

#[test]
fn local_folder_counts_files_across_the_tree() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    std::fs::write(root.path().join("one.bin"), [0_u8; 3])?;
    let child = root.path().join("child");
    std::fs::create_dir(&child)?;
    std::fs::write(child.join("two.bin"), [0_u8; 5])?;

    let mut folder = LocalFolder::scan(root.path());

    folder.calculate_folder_size();

    assert_eq!(folder.files_number_top_directory_only(), 1);
    assert_eq!(folder.files_number, 2);
    assert_eq!(folder.size, 8);
    Ok(())
}

#[cfg(unix)]
#[test]
fn local_scan_skips_symlinked_directories() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let outside = TempDir::new()?;
    std::fs::write(outside.path().join("hidden.bin"), [0_u8; 9])?;
    std::os::unix::fs::symlink(outside.path(), root.path().join("linked"))?;
    std::fs::write(root.path().join("visible.bin"), [0_u8; 4])?;

    let mut folder = LocalFolder::scan(root.path());
    folder.calculate_folder_size();

    assert!(folder.subfolders.is_empty());
    assert_eq!(folder.files_number, 1);
    assert_eq!(folder.size, 4);
    Ok(())
}

#[test]
fn local_folder_default_instance_has_usable_empty_collections() {
    let mut folder = LocalFolder::new();
    assert!(folder.files.is_empty());
    assert!(folder.subfolders.is_empty());

    folder.calculate_folder_size();
    assert_eq!(folder.size, 0);
    assert_eq!(folder.files_number, 0);
}

#[test]
fn local_scan_skips_a_file_removed_after_enumeration() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let mut folder = LocalFolder::new();
    assert!(!folder.try_add_scanned_file(&root.path().join("removed.bin")));
    assert!(folder.files.is_empty());
    assert_eq!(folder.size_top_directory_only, 0);
    Ok(())
}

fn remote_file(name: &str, path: &str, size: i64) -> RemoteResource {
    RemoteResource::new(
        "public-key",
        name,
        min_datetime(),
        min_datetime(),
        path,
        size,
        None,
    )
}

#[test]
fn remote_resource_list_conversion_builds_files_and_subfolders() {
    let mut dir = remote_file("subdir", "/subdir", 0);
    dir.is_dir = true;
    dir.embedded = vec![remote_file("inner.bin", "/subdir/inner.bin", 40)];

    let list = RemoteResourceList {
        public_key: "public-key".to_owned(),
        name: "root. ".to_owned(),
        path: "/root".to_owned(),
        created: min_datetime(),
        modified: min_datetime(),
        items: vec![
            remote_file("a.bin", "/root/a.bin", 100),
            dir,
            remote_file("b.bin", "/root/b.bin", 50),
        ],
    };

    let folder = CloudFolder::from_remote_resource_list(&list);

    assert_eq!(folder.name, "root");
    assert_eq!(folder.path, "/root");
    assert_eq!(folder.public_key.as_deref(), Some("public-key"));
    assert_eq!(folder.files.len(), 2);
    assert_eq!(folder.size, 150);
    assert_eq!(folder.size_top_directory_only, 150);
    assert_eq!(folder.subfolders.len(), 1);
    assert_eq!(folder.subfolders[0].files.len(), 1);
    assert_eq!(folder.subfolders[0].files[0].size, 40);
    assert_eq!(folder.subfolders[0].size, 40);
}

#[test]
fn remote_resource_embedded_conversion_sums_file_sizes() {
    let mut inner_dir = remote_file("inner", "/inner", 0);
    inner_dir.is_dir = true;
    inner_dir.embedded = vec![remote_file("deep.bin", "/inner/deep.bin", 10)];

    let mut resource = remote_file("root", "/root", 999);
    resource.embedded = vec![
        remote_file("a.bin", "/root/a.bin", 30),
        remote_file("b.bin", "/root/b.bin", 20),
        inner_dir,
    ];

    let folder = CloudFolder::from_remote_resource(&resource);

    assert_eq!(folder.files.len(), 2);
    assert_eq!(folder.size, 50);
    assert_eq!(folder.size_top_directory_only, 50);
    assert_eq!(folder.subfolders.len(), 1);
    assert_eq!(folder.subfolders[0].size, 10);
}

#[test]
fn remote_resource_empty_embedded_leaves_top_size_at_constructor_value() {
    // The constructor receives size 0 (the resource's own size is not
    // used), and an empty embedded list must not touch the top size.
    let resource = remote_file("empty", "/empty", 999);

    let folder = CloudFolder::from_remote_resource(&resource);

    assert!(folder.files.is_empty());
    assert!(folder.subfolders.is_empty());
    assert_eq!(folder.size, 0);
    assert_eq!(folder.size_top_directory_only, 0);
}

#[test]
fn copy_remote_appends_embedded_and_republishes_top_size() {
    let mut folder = CloudFolder::new("root", min_datetime(), min_datetime(), 10);
    let mut dir = remote_file("subdir", "/subdir", 0);
    dir.is_dir = true;
    dir.embedded = vec![remote_file("inner.bin", "/subdir/inner.bin", 3)];

    let mut resource = remote_file("root", "/root", 0);
    resource.embedded = vec![
        remote_file("a.bin", "/a.bin", 5),
        remote_file("b.bin", "/b.bin", 7),
        dir,
    ];

    folder.copy_remote(&resource);

    assert_eq!(folder.files.len(), 2);
    assert_eq!(folder.subfolders.len(), 1);
    assert_eq!(folder.size, 22);
    assert_eq!(folder.size_top_directory_only, 22);
}

#[test]
fn try_add_scanned_file_rejects_a_directory() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let dir_path = root.path().join("subdir");
    std::fs::create_dir(&dir_path)?;

    assert!(LocalFile::from_path(&dir_path).is_none());

    let mut folder = LocalFolder::new();
    assert!(!folder.try_add_scanned_file(&dir_path));
    assert!(folder.files.is_empty());
    assert_eq!(folder.size_top_directory_only, 0);
    Ok(())
}

#[test]
fn local_folder_get_files_returns_only_files_recursively() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let top = root.path().join("top.bin");
    std::fs::write(&top, [0_u8; 1])?;
    let sub = root.path().join("sub");
    std::fs::create_dir(&sub)?;
    let nested = sub.join("nested.bin");
    std::fs::write(&nested, [0_u8; 2])?;

    let mut folder = LocalFolder::new();
    folder.path = root.path().to_string_lossy().into_owned();

    let mut files = folder.get_files();
    files.sort();
    let mut expected = vec![top, nested];
    expected.sort();
    assert_eq!(files, expected);
    Ok(())
}

#[cfg(unix)]
#[test]
fn local_folder_get_files_skips_symlinked_directories() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let outside = TempDir::new()?;
    std::fs::write(outside.path().join("hidden.bin"), [0_u8; 9])?;
    std::os::unix::fs::symlink(outside.path(), root.path().join("linked"))?;
    let visible = root.path().join("visible.bin");
    std::fs::write(&visible, [0_u8; 4])?;

    let mut folder = LocalFolder::new();
    folder.path = root.path().to_string_lossy().into_owned();

    assert_eq!(folder.get_files(), vec![visible]);
    Ok(())
}

#[cfg(windows)]
fn create_junction(link: &std::path::Path, target: &std::path::Path) -> Result<(), Box<dyn Error>> {
    use std::os::windows::fs::MetadataExt;
    let status = std::process::Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(link)
        .arg(target)
        .status()?;
    assert!(
        status.success(),
        "mklink /J failed for {link:?} -> {target:?}"
    );
    // Prove the fixture really is a reparse point; a plain directory
    // would make the scan assertions below vacuous.
    let attributes = std::fs::symlink_metadata(link)?.file_attributes();
    assert_ne!(
        attributes & 0x400,
        0,
        "fixture is not a reparse point ({link:?})"
    );
    Ok(())
}

#[cfg(windows)]
#[test]
fn local_scan_skips_windows_junction_directories() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let outside = TempDir::new()?;
    std::fs::write(outside.path().join("hidden.bin"), [0_u8; 9])?;
    let visible = root.path().join("visible.bin");
    std::fs::write(&visible, [0_u8; 4])?;
    let junction = root.path().join("linked");
    create_junction(&junction, outside.path())?;

    let mut folder = LocalFolder::scan(root.path());
    folder.calculate_folder_size();

    assert!(
        folder.subfolders.is_empty(),
        "junction must not be descended into"
    );
    assert_eq!(folder.files_number, 1);
    assert_eq!(folder.size, 4);

    let mut files = folder.get_files();
    files.sort();
    let mut expected = vec![visible];
    expected.sort();
    assert_eq!(files, expected);

    // Remove the junction itself (not its target) before TempDir drop.
    let _ = std::fs::remove_dir(&junction);
    Ok(())
}

#[test]
fn local_scan_counts_available_file_only_once() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let path = root.path().join("present.bin");
    std::fs::write(&path, [0_u8; 7])?;

    let mut folder = LocalFolder::new();
    assert!(folder.try_add_scanned_file(&path));
    assert_eq!(folder.size_top_directory_only, 7);
    assert_eq!(folder.files.len(), 1);
    assert_eq!(folder.files[0].full_path, path);
    Ok(())
}
