//! Ported from the FogLink cases of
//! `CloudFolderBrowser.Tests/FourthPassAuditTests.cs` plus the pure helpers of
//! `CloudFolderBrowser/FogLink/` (server address validation, request URL
//! building and decode-response parsing).

use std::error::Error;

use cfb_export::{
    ExportError, FogLinkNode, FogLinkNodeType, FogLinkServer, ROOT_FOLDER_NAME, build_flat_folder,
    build_tree_folder, flatten_folders, parse_decoded_nodes, url_encode,
};
use chrono::{DateTime, Utc};

fn utc(year: i32, month: u32, day: u32) -> Result<DateTime<Utc>, Box<dyn Error>> {
    let naive = chrono::NaiveDate::from_ymd_opt(year, month, day)
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .ok_or("invalid fixture date")?;
    Ok(DateTime::from_naive_utc_and_offset(naive, Utc))
}

/// Naïve FogLink timestamps are local time (Json.NET `Unspecified` + C#
/// `ToUniversalTime`), so expectations must use the machine's zone.
fn local_utc(year: i32, month: u32, day: u32) -> Result<DateTime<Utc>, Box<dyn Error>> {
    use chrono::TimeZone as _;
    let naive = chrono::NaiveDate::from_ymd_opt(year, month, day)
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .ok_or("invalid fixture date")?;
    let local = chrono::Local
        .from_local_datetime(&naive)
        .earliest()
        .ok_or("fixture date does not exist in the local zone")?;
    Ok(local.with_timezone(&Utc))
}

fn node(id: &str, parent_id: &str, name: &str, is_file: bool, size: Option<i64>) -> FogLinkNode {
    FogLinkNode {
        id: id.to_owned(),
        parent_id: parent_id.to_owned(),
        name: name.to_owned(),
        is_file,
        size,
        ..FogLinkNode::default()
    }
}

fn file_node(id: &str, parent_id: &str, name: &str, size: i64) -> FogLinkNode {
    node(id, parent_id, name, true, Some(size))
}

#[test]
fn foglink_preserves_file_modification_timestamp() -> Result<(), Box<dyn Error>> {
    let created = utc(2020, 1, 1)?;
    let modified = utc(2025, 1, 1)?;
    let mut file = file_node("file", "root", "file.bin", 1);
    file.created = Some(created);
    file.modified = Some(modified);
    let mut root = node("root", "", "root", false, None);
    root.children = vec![file.clone()];

    for format in ["single", "tree", "flat"] {
        let folder = match format {
            "flat" => build_flat_folder(&[root.clone(), file.clone()], "foglink-fixture")?,
            "single" => build_tree_folder(&[file.clone()], "foglink-fixture")?,
            _ => build_tree_folder(&[root.clone()], "foglink-fixture")?,
        };
        let files = folder.get_flat_files_list();
        assert_eq!(files.len(), 1, "{format}");
        assert_eq!(files[0].modified, modified, "{format}");
        assert_eq!(files[0].created, created, "{format}");
    }
    Ok(())
}

#[test]
fn foglink_missing_size_remains_unknown() -> Result<(), Box<dyn Error>> {
    let file = node("file", "root", "file.bin", true, None);
    let mut root = node("root", "", "root", false, None);
    root.children = vec![file.clone()];

    for flat in [true, false] {
        let folder = if flat {
            build_flat_folder(&[root.clone(), file.clone()], "fixture")?
        } else {
            build_tree_folder(&[root.clone()], "fixture")?
        };
        let files = folder.get_flat_files_list();
        assert_eq!(files.len(), 1);
        assert!(!files[0].has_known_size);
        assert_eq!(files[0].size, 0);
    }
    Ok(())
}

#[test]
fn flat_foglink_loads_children_regardless_of_response_order() -> Result<(), Box<dyn Error>> {
    let root = node("root", "", "root", false, None);
    let child = node("child", "root", "child", false, None);
    let nested = node("nested", "child", "nested", false, None);
    let file = file_node("file", "nested", "file.bin", 7);

    for root_last in [false, true] {
        let nodes = if root_last {
            vec![file.clone(), nested.clone(), child.clone(), root.clone()]
        } else {
            vec![root.clone(), file.clone(), nested.clone(), child.clone()]
        };
        let folder = build_flat_folder(&nodes, "fixture")?;
        let files = folder.get_flat_files_list();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "/child/nested/file.bin");
        assert_eq!(folder.size, 7);
        assert_eq!(flatten_folders(&folder).len(), 4 - 1);
    }
    Ok(())
}

#[test]
fn flat_foglink_rejects_trees_beyond_the_depth_limit() {
    let mut nodes = vec![node("root", "", "root", false, None)];
    for index in 0..1026 {
        let parent = if index == 0 {
            "root".to_owned()
        } else {
            format!("folder-{}", index - 1)
        };
        nodes.push(node(
            &format!("folder-{index}"),
            &parent,
            "nested",
            false,
            None,
        ));
    }

    assert!(matches!(
        build_flat_folder(&nodes, "fixture"),
        Err(ExportError::InvalidData(message)) if message.contains("maximum depth")
    ));
}

#[test]
fn nested_foglink_rejects_trees_beyond_the_depth_limit() {
    let mut nested = file_node("leaf", "", "leaf", 1);
    for index in 0..1026 {
        let mut folder = node(&format!("folder-{index}"), "", "nested", false, None);
        folder.children.push(nested);
        nested = folder;
    }

    assert!(matches!(
        build_tree_folder(&[nested], "fixture"),
        Err(ExportError::InvalidData(message)) if message.contains("maximum depth")
    ));
}

#[test]
fn flat_foglink_rejects_invalid_tree() -> Result<(), Box<dyn Error>> {
    let root = node("root", "", "root", false, None);
    let first = file_node("first", "root", "first", 0);

    // The builder is pure: a rejected response never yields a folder, so a
    // previously loaded tree cannot be replaced by a partial one.
    let valid = build_flat_folder(&[root.clone(), first.clone()], "fixture")?;

    for kind in ["duplicate", "cycle", "orphan"] {
        let mut second = node("second", "first", "second", true, None);
        if kind == "duplicate" {
            second.id = first.id.clone();
        }
        if kind == "orphan" {
            second.parent_id = "missing".to_owned();
        }
        let mut cyclic_first = first.clone();
        if kind == "cycle" {
            cyclic_first.parent_id = second.id.clone();
            second.parent_id = cyclic_first.id.clone();
        }
        let result = build_flat_folder(&[root.clone(), cyclic_first, second], "fixture");
        assert!(
            matches!(result, Err(ExportError::InvalidData(_))),
            "{kind}: {result:?}"
        );
    }

    assert_eq!(valid.get_flat_files_list().len(), 1);
    Ok(())
}

#[test]
fn tree_foglink_does_not_double_count_reported_folder_sizes() -> Result<(), Box<dyn Error>> {
    let file = file_node("", "", "file.bin", 7);
    let mut child = node("", "", "child", false, Some(7));
    child.children = vec![file];
    let mut root = node("", "", "root", false, None);
    root.children = vec![child];

    let folder = build_tree_folder(&[root], "fixture")?;
    assert_eq!(folder.size, 7);
    Ok(())
}

#[test]
fn tree_foglink_preserves_remote_folder_path() -> Result<(), Box<dyn Error>> {
    for name in ["folder.", "folder "] {
        let file = file_node("", "", "file.bin", 1);
        let mut child = node("", "", name, false, None);
        child.children = vec![file];
        let mut root = node("", "", "root", false, None);
        root.children = vec![child];

        let folder = build_tree_folder(&[root], "fixture")?;
        let files = folder.get_flat_files_list();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, format!("/{name}/file.bin"));
        assert_eq!(folder.subfolders[0].name, "folder");
    }
    Ok(())
}

#[test]
fn flat_foglink_with_a_single_file_node_uses_the_file_response() -> Result<(), Box<dyn Error>> {
    // C# `LoadMega2` delegates a one-file response to `LoadMega`.
    let file = file_node("file", "", "file.bin", 3);
    let folder = build_flat_folder(std::slice::from_ref(&file), "fixture")?;
    assert_eq!(folder.name, ROOT_FOLDER_NAME);
    let files = folder.get_flat_files_list();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, "/file.bin");
    assert_eq!(folder.size, 3);
    Ok(())
}

#[test]
fn foglink_rejects_an_empty_response() {
    assert!(matches!(
        build_flat_folder(&[], "fixture"),
        Err(ExportError::InvalidData(_))
    ));
    assert!(matches!(
        build_tree_folder(&[], "fixture"),
        Err(ExportError::InvalidData(_))
    ));
}

#[test]
fn foglink_parses_pascal_case_decode_payload() -> Result<(), Box<dyn Error>> {
    let payload = r#"[
        {
            "Name": "root", "Id": "root", "ParentId": null, "IsFile": false,
            "Path": "/", "EncryptedLink": "https://fog.example.com/root",
            "Created": "2020-01-01T00:00:00", "Modified": "2025-01-01T00:00:00Z",
            "Children": [
                {
                    "Name": "file.bin", "Id": "file", "ParentId": "root",
                    "IsFile": true, "Size": 7, "Created": null, "Modified": null
                }
            ]
        }
    ]"#;

    let nodes = parse_decoded_nodes(payload)?;
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].name, "root");
    assert_eq!(nodes[0].created, Some(local_utc(2020, 1, 1)?));
    assert_eq!(nodes[0].modified, Some(utc(2025, 1, 1)?));
    assert_eq!(nodes[0].encrypted_link, "https://fog.example.com/root");
    assert_eq!(nodes[0].node_type(), FogLinkNodeType::Directory);
    assert_eq!(nodes[0].children.len(), 1);
    assert_eq!(nodes[0].children[0].size, Some(7));
    assert_eq!(
        nodes[0].children[0].creation_date(),
        cfb_model::min_datetime()
    );
    Ok(())
}

#[test]
fn foglink_parses_camel_case_decode_payload_without_size() -> Result<(), Box<dyn Error>> {
    let payload = r#"[{"name":"file.bin","id":"file","parentId":"root","isFile":true}]"#;
    let nodes = parse_decoded_nodes(payload)?;
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].name, "file.bin");
    assert_eq!(nodes[0].size, None);
    assert_eq!(nodes[0].size_or_zero(), 0);
    assert_eq!(nodes[0].node_type(), FogLinkNodeType::File);
    Ok(())
}

#[test]
fn foglink_rejects_null_or_invalid_decode_payload() {
    assert!(matches!(
        parse_decoded_nodes("null"),
        Err(ExportError::InvalidData(_))
    ));
    assert!(matches!(
        parse_decoded_nodes("{not json"),
        Err(ExportError::Json(_))
    ));
    // `JsonConvert.DeserializeObject<FogLinkFile[]>("[]")` yields an empty
    // list, not null; the folder builders are what reject an empty response.
    let empty = parse_decoded_nodes("[]");
    assert!(
        matches!(empty, Ok(ref nodes) if nodes.is_empty()),
        "{empty:?}"
    );
}

#[test]
fn foglink_server_address_is_normalized() -> Result<(), Box<dyn Error>> {
    for (input, expected) in [
        ("https://fog.example.com", "https://fog.example.com/"),
        (
            "https://fog.example.com/base",
            "https://fog.example.com/base/",
        ),
        (
            "http://fog.example.com:8080",
            "http://fog.example.com:8080/",
        ),
        ("https://fog.example.com:443", "https://fog.example.com/"),
        (
            "https://fog.example.com/?ignored=1",
            "https://fog.example.com/",
        ),
    ] {
        let server = FogLinkServer::new(input)?;
        assert_eq!(server.base_url().as_str(), expected, "{input}");
    }
    Ok(())
}

#[test]
fn foglink_server_rejects_invalid_addresses() {
    for input in [
        "",
        "relative/path",
        "ftp://fog.example.com",
        "mailto:fog@example.com",
    ] {
        assert!(
            matches!(
                FogLinkServer::new(input),
                Err(ExportError::InvalidAddress(_))
            ),
            "{input}"
        );
    }
}

#[test]
fn foglink_server_builds_encoded_request_urls() -> Result<(), Box<dyn Error>> {
    let server = FogLinkServer::new("https://fog.example.com")?;
    let mega = "https://mega.nz/file/abc#key?x=1&y=2";

    assert_eq!(
        server.encode_request_url(mega),
        "https://fog.example.com/MegaPrivater/encode?url=https%3A%2F%2Fmega.nz%2Ffile%2Fabc%23key%3Fx%3D1%26y%3D2"
    );
    assert_eq!(
        server.decode_request_url("https://fog.example.com/decoded"),
        "https://fog.example.com/MegaPrivater/decode?encriptedLink=https%3A%2F%2Ffog.example.com%2Fdecoded"
    );

    let prefixed = FogLinkServer::new("https://fog.example.com/api")?;
    assert_eq!(
        prefixed.encode_request_url("a b"),
        "https://fog.example.com/api/MegaPrivater/encode?url=a+b"
    );
    Ok(())
}

#[test]
fn foglink_url_encode_matches_dotnet_web_utility() {
    assert_eq!(url_encode("a b+c"), "a+b%2Bc");
    assert_eq!(url_encode("-_.!*'()"), "-_.!*'()");
    assert_eq!(url_encode("ü"), "%C3%BC");
    assert_eq!(url_encode("a/b?c=d&e#f"), "a%2Fb%3Fc%3Dd%26e%23f");
}
