mod common;

use std::error::Error;

use cfb_model::{CloudFile, CloudFolder, min_datetime, paths::get_hash_string, saved_cache};
use common::TempDir;

fn nested_root() -> CloudFolder {
    let mut root = CloudFolder::new("root", min_datetime(), min_datetime(), 0);
    root.path = "/".to_owned();
    let mut child = CloudFolder::new("child", min_datetime(), min_datetime(), 0);
    child.path = "/child/".to_owned();
    let mut file = CloudFile::new("file.bin", min_datetime(), min_datetime(), 7);
    file.path = "/child/file.bin".to_owned();
    child.add_file(file);
    root.add_subfolder(child);
    root
}

// Ported from SeventhPassAuditTests / OctoberAuditTests.

#[test]
fn saved_folder_cache_round_trips_existing_nested_tree() -> Result<(), Box<dyn Error>> {
    let json = saved_cache::serialize(&nested_root())?;
    let loaded = saved_cache::deserialize(&json)?.ok_or("expected a folder")?;

    assert_eq!(loaded.subfolders.len(), 1);
    assert_eq!(loaded.subfolders[0].files.len(), 1);
    assert_eq!(loaded.subfolders[0].files[0].name, "file.bin");
    assert_eq!(loaded.subfolders[0].files[0].size, 7);
    Ok(())
}

#[test]
fn saved_folder_cache_rejects_missing_collections() -> Result<(), Box<dyn Error>> {
    for field in ["Subfolders", "Files"] {
        let mut value: serde_json::Value =
            serde_json::from_str(&saved_cache::serialize(&nested_root())?)?;
        let object = value.as_object_mut().ok_or("expected a JSON object")?;
        object.insert(field.to_owned(), serde_json::Value::Null);
        assert!(
            saved_cache::deserialize(&value.to_string()).is_err(),
            "null {field} must be rejected"
        );
    }
    Ok(())
}

#[test]
fn saved_folder_cache_rejects_null_child() -> Result<(), Box<dyn Error>> {
    let mut value: serde_json::Value =
        serde_json::from_str(&saved_cache::serialize(&nested_root())?)?;
    let object = value.as_object_mut().ok_or("expected a JSON object")?;
    object.insert(
        "Subfolders".to_owned(),
        serde_json::json!([serde_json::Value::Null]),
    );
    assert!(saved_cache::deserialize(&value.to_string()).is_err());
    Ok(())
}

#[test]
fn saved_folder_cache_rejects_injected_local_folder_subtype() -> Result<(), Box<dyn Error>> {
    let mut value: serde_json::Value =
        serde_json::from_str(&saved_cache::serialize(&nested_root())?)?;
    let child = value
        .get_mut("Subfolders")
        .and_then(serde_json::Value::as_array_mut)
        .and_then(|array| array.first_mut())
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("expected a child folder object")?;
    child.insert(
        "$type".to_owned(),
        serde_json::Value::String("CloudFolderBrowser.LocalFolder, CloudFolderBrowser".to_owned()),
    );
    assert!(saved_cache::deserialize(&value.to_string()).is_err());
    Ok(())
}

#[test]
fn saved_cache_accepts_missing_collections_like_the_csharp_constructor()
-> Result<(), Box<dyn Error>> {
    let loaded = saved_cache::deserialize(r#"{"Path":"/"}"#)?.ok_or("expected a folder")?;
    assert!(loaded.files.is_empty());
    assert!(loaded.subfolders.is_empty());
    assert!(loaded.name.is_empty());
    // An explicit null is still rejected (the C# post-check).
    assert!(saved_cache::deserialize(r#"{"Path":"/","Files":null}"#).is_err());
    assert!(saved_cache::deserialize(r#"{"Path":"/","Subfolders":null}"#).is_err());
    Ok(())
}

#[test]
fn saved_cache_derives_top_directory_size_from_legacy_size() -> Result<(), Box<dyn Error>> {
    let loaded =
        saved_cache::deserialize(r#"{"Path":"/","Size":100}"#)?.ok_or("expected a folder")?;
    assert_eq!(loaded.size_top_directory_only, 100);
    Ok(())
}

#[test]
fn saved_cache_rejects_invalid_tree_metadata() {
    for json in [
        r#"{"Name":"root","Path":null}"#,
        r#"{"Name":"root","Path":"/","Size":-1}"#,
        r#"{"Name":"root","Path":"/","Files":[{"Name":null,"Path":"/file"}]}"#,
        r#"{"Name":"root","Path":"/","Files":[{"Name":"file","Path":null}]}"#,
        r#"{"Name":"root","Path":"/","Files":[{"Name":"file","Path":"/file","Size":-1}]}"#,
    ] {
        assert!(
            saved_cache::deserialize(json).is_err(),
            "payload must be rejected: {json}"
        );
    }
}

#[test]
fn saved_folder_cache_failed_write_preserves_previous_file() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let cache_dir = root.path().join("jsons");
    let mut folder = CloudFolder::new("before", min_datetime(), min_datetime(), 0);
    folder.path = "/".to_owned();
    folder.original_string = Some("https://example.invalid/fixture".to_owned());

    folder.save_to_json(&cache_dir)?;
    let original_string = folder.original_string.clone().ok_or("original string")?;
    let cache_path = saved_cache::cache_file_path(&cache_dir, &original_string);
    assert!(cache_path.exists());
    // The C# test uses Utility.GetHashString; the file name must agree.
    assert_eq!(
        cache_path.file_name().and_then(|name| name.to_str()),
        Some(format!("{}.json", get_hash_string(&original_string)).as_str())
    );
    let original = std::fs::read_to_string(&cache_path)?;

    let tmp_path = cache_dir.join(format!(
        "{}.tmp",
        cache_path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("cache file name")?
    ));
    std::fs::create_dir(&tmp_path)?;

    folder.name = "after".to_owned();
    assert!(folder.save_to_json(&cache_dir).is_err());
    assert_eq!(std::fs::read_to_string(&cache_path)?, original);
    Ok(())
}

#[test]
fn saved_cache_load_null_document_returns_empty_folder() -> Result<(), Box<dyn Error>> {
    // C# CloudFolder.LoadFromJson: Deserialize(json) ?? new CloudFolder(),
    // so an existing cache file containing `null` yields an empty root
    // folder, distinguishable from a missing cache file (None).
    assert!(saved_cache::deserialize("null")?.is_none());

    let root = TempDir::new()?;
    let cache_dir = root.path().join("jsons");
    std::fs::create_dir_all(&cache_dir)?;
    let url = "https://example.invalid/null-cache";
    std::fs::write(saved_cache::cache_file_path(&cache_dir, url), "null")?;

    let loaded = saved_cache::load(&cache_dir, url)?;
    let folder = loaded.ok_or("expected an empty folder for a null cache document")?;
    assert_eq!(folder.path, "/");
    assert!(folder.name.is_empty());
    assert!(folder.files.is_empty());
    assert!(folder.subfolders.is_empty());
    Ok(())
}

#[test]
fn saved_cache_deserialize_trims_folder_names() -> Result<(), Box<dyn Error>> {
    // Newtonsoft invokes the C# Name setter, which trims trailing
    // spaces and dots on load.
    let mut value: serde_json::Value =
        serde_json::from_str(&saved_cache::serialize(&nested_root())?)?;
    let object = value.as_object_mut().ok_or("expected a JSON object")?;
    object.insert(
        "Name".to_owned(),
        serde_json::Value::String("root. ".to_owned()),
    );
    let child = object
        .get_mut("Subfolders")
        .and_then(serde_json::Value::as_array_mut)
        .and_then(|array| array.first_mut())
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("expected a child folder object")?;
    child.insert(
        "Name".to_owned(),
        serde_json::Value::String("child. ".to_owned()),
    );

    let loaded = saved_cache::deserialize(&value.to_string())?.ok_or("expected a folder")?;
    assert_eq!(loaded.name, "root");
    assert_eq!(loaded.subfolders[0].name, "child");
    Ok(())
}

#[test]
fn saved_cache_rejects_non_json_garbage() -> Result<(), Box<dyn Error>> {
    assert!(saved_cache::deserialize("this is not json {{{").is_err());

    let root = TempDir::new()?;
    let cache_dir = root.path().join("jsons");
    std::fs::create_dir_all(&cache_dir)?;
    let url = "https://example.invalid/garbage";
    std::fs::write(
        saved_cache::cache_file_path(&cache_dir, url),
        "definitely not json",
    )?;
    assert!(saved_cache::load(&cache_dir, url).is_err());
    Ok(())
}

#[test]
fn saved_cache_round_trips_the_provider_depth_limit() -> Result<(), Box<dyn Error>> {
    let mut folder = nested_root();
    for depth in 0..1023 {
        folder = CloudFolder {
            name: format!("level {depth}"),
            subfolders: vec![folder],
            ..CloudFolder::default()
        };
    }
    let json = saved_cache::serialize(&folder)?;
    let restored = saved_cache::deserialize(&json)?.ok_or("expected the restored tree")?;
    assert_eq!(restored.iter_files().count(), folder.iter_files().count());
    assert_eq!(restored.name, folder.name);
    Ok(())
}

#[test]
fn saved_cache_rejects_nesting_above_its_parse_budget() {
    let json = format!("{}null{}", "[".repeat(2200), "]".repeat(2200));
    assert!(matches!(
        saved_cache::deserialize(&json),
        Err(cfb_model::ModelError::InvalidInput(_))
    ));
}

#[test]
fn saved_cache_directory_at_file_path_is_an_error() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let url = "https://example.invalid/cache-path-conflict";
    std::fs::create_dir(saved_cache::cache_file_path(root.path(), url))?;
    assert!(matches!(
        saved_cache::load(root.path(), url),
        Err(cfb_model::ModelError::Io(_))
    ));
    Ok(())
}

#[test]
fn saved_folder_cache_load_missing_returns_none() -> Result<(), Box<dyn Error>> {
    let root = TempDir::new()?;
    let loaded = saved_cache::load(root.path(), "https://example.invalid/absent")?;
    assert!(loaded.is_none());
    Ok(())
}
