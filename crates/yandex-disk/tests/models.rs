use yandex_disk::models::{
    Disk, LastUploadedResourceList, Operation, OperationStatus, Resource, ResourceList,
};

#[test]
fn resource_deserializes_api_fields_and_preserves_size() -> Result<(), Box<dyn std::error::Error>> {
    let resource: Resource = serde_json::from_str(
        r#"{
            "public_key":"share-key",
            "name":"archive.bin",
            "created":"2025-01-02T03:04:05Z",
            "modified":"2025-01-03T03:04:05Z",
            "path":"/archive.bin",
            "mime_type":"application/octet-stream",
            "size":123456,
            "media_type":"data",
            "public_url":"https://disk.yandex.example/archive.bin",
            "type":"file",
            "custom_properties":{"tag":"backup"}
        }"#,
    )?;

    assert_eq!(resource.name, "archive.bin");
    assert_eq!(resource.size, 123_456);
    assert_eq!(
        resource.resource_type,
        Some(yandex_disk::models::ResourceType::File)
    );
    assert_eq!(resource.custom_properties["tag"], Some("backup".to_owned()));
    Ok(())
}

#[test]
fn last_uploaded_list_indexes_resources_and_exposes_a_read_only_slice()
-> Result<(), Box<dyn std::error::Error>> {
    let resources = LastUploadedResourceList::parse(
        r#"{"items":[{"name":"one.bin","size":7,"type":"file"}],"limit":20}"#,
    )?;

    assert_eq!(resources[0].name, "one.bin");
    assert_eq!(resources[0].size, 7);
    assert_eq!(resources.len(), 1);
    assert_eq!(resources.as_slice()[0].size, 7);
    Ok(())
}

#[test]
fn resource_list_deserializes_embedded_items_and_paging() -> Result<(), Box<dyn std::error::Error>>
{
    let resources: ResourceList = serde_json::from_str(
        r#"{"sort":"name","path":"/","limit":10,"offset":20,"total":31,
            "_embedded":{"items":[{"name":"item","size":4,"type":"file"}]}}"#,
    )?;

    assert_eq!(resources.sort.as_deref(), Some("name"));
    assert_eq!(resources.offset, 20);
    assert_eq!(resources.total, 31);
    assert_eq!(resources.items[0].name, "item");
    Ok(())
}

#[test]
fn resource_list_reads_paging_from_the_embedded_object() -> Result<(), Box<dyn std::error::Error>> {
    // The real API nests total/limit/offset inside `_embedded`; dropping them
    // silently truncated folder listings to the first page.
    let resources: ResourceList = serde_json::from_str(
        r#"{"public_key":"key","name":"folder","path":"/","type":"dir",
            "_embedded":{"items":[{"name":"one","size":4,"type":"file"}],"limit":1,"offset":0,"total":3}}"#,
    )?;

    assert_eq!(resources.total, 3);
    assert_eq!(resources.limit, 1);
    assert_eq!(resources.offset, 0);
    assert_eq!(resources.items.len(), 1);
    Ok(())
}

#[test]
fn disk_and_operation_models_decode_api_status_values() -> Result<(), Box<dyn std::error::Error>> {
    let disk: Disk = serde_json::from_str(
        r#"{"max_file_size":100,"total_space":200,"trash_size":5,"is_paid":true,
            "used_space":50,"revision":7,"system_folders":{"downloads":"disk:/Downloads"}}"#,
    )?;
    let operation: Operation = serde_json::from_str(r#"{"status":"in-progress"}"#)?;

    assert_eq!(disk.max_file_size, 100);
    assert_eq!(
        disk.system_folders
            .as_ref()
            .and_then(|folders| folders.downloads.as_deref()),
        Some("disk:/Downloads")
    );
    assert_eq!(operation.status, OperationStatus::InProgress);
    Ok(())
}

#[test]
fn operation_defaults_to_success_for_missing_or_unknown_status()
-> Result<(), Box<dyn std::error::Error>> {
    let missing = Operation::parse("{}")?;
    let unknown = Operation::parse(r#"{"status":"future-status"}"#)?;

    assert_eq!(missing.status, OperationStatus::Success);
    assert_eq!(unknown.status, OperationStatus::Success);
    Ok(())
}

#[test]
fn public_models_offer_fallible_parse_helpers() -> Result<(), Box<dyn std::error::Error>> {
    let resource = Resource::parse(r#"{"name":"parsed.bin","size":9}"#)?;
    let disk = Disk::parse(r#"{"total_space":99}"#)?;
    let operation = Operation::parse(r#"{"status":"success"}"#)?;

    assert_eq!(resource.name, "parsed.bin");
    assert_eq!(disk.total_space, 99);
    assert_eq!(operation.status, OperationStatus::Success);
    assert!(Resource::parse("{malformed").is_err());
    Ok(())
}

#[test]
fn resource_constructor_preserves_public_metadata_and_size() {
    let resource = Resource::new(
        "public-key",
        "archive.bin",
        "2025-01-02T03:04:05Z",
        "2025-01-03T03:04:05Z",
        "/archive.bin",
        "application/octet-stream",
        123_456,
        "data",
        "https://disk.yandex.example/archive.bin",
    );

    assert_eq!(resource.name, "archive.bin");
    assert_eq!(resource.size, 123_456);
    assert_eq!(resource.public_key.as_deref(), Some("public-key"));
}
