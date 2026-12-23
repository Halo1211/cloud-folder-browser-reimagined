use mega_client::{
    crypto::{decrypt_attributes, encrypt_attributes, encrypt_key},
    link::{parse_file_link, parse_folder_link},
    node::{NodeType, PublicNode, decode_nodes},
};
use serde_json::json;
use std::fmt::Debug;

#[test]
fn folder_links_parse_root_and_selected_nodes_without_network_access() {
    let root = must(parse_folder_link(
        "https://mega.nz/folder/sampleShareId#AQIDBAUGBwgJCgsMDQ4PEA",
    ));
    let folder = parse_folder_link(
        "https://mega.nz/folder/sampleShareId#AQIDBAUGBwgJCgsMDQ4PEA/folder/child1",
    );
    let file =
        parse_folder_link("https://mega.nz/folder/sampleShareId#AQIDBAUGBwgJCgsMDQ4PEA/file/file1");
    let folder = must(folder);
    let file = must(file);

    assert_eq!(root.share_id, "sampleShareId");
    assert_eq!(root.key.len(), 16);
    assert_eq!(root.selected_id, None);
    assert_eq!(folder.selected_id.as_deref(), Some("child1"));
    assert_eq!(file.selected_id.as_deref(), Some("file1"));
}

#[test]
fn links_with_a_trailing_slash_parse() {
    // The C# splits the path with RemoveEmptyEntries, so a pasted link with a
    // trailing slash is valid.
    let folder = must(parse_folder_link(
        "https://mega.nz/folder/sampleShareId/#AQIDBAUGBwgJCgsMDQ4PEA",
    ));
    assert_eq!(folder.share_id, "sampleShareId");
    let full_key: Vec<u8> = (1..=32).collect();
    let encoded =
        base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, &full_key);
    let file = must(parse_file_link(&format!(
        "https://mega.nz/file/file1/#{encoded}"
    )));
    assert_eq!(file.id, "file1");
}

#[test]
fn file_links_parse_file_key_iv_and_meta_mac_without_network_access() {
    let full_key: Vec<u8> = (1..=32).collect();
    let encoded =
        base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, &full_key);
    let link = format!("https://mega.nz/file/file1#{encoded}");

    let parts = must(parse_file_link(&link));

    assert_eq!(parts.id, "file1");
    assert_eq!(parts.iv.len(), 8);
    assert_eq!(parts.meta_mac.len(), 8);
    assert_eq!(parts.key.len(), 16);
}

#[test]
fn file_links_reject_fragments_with_multiple_nonempty_segments() {
    // C# GetPartsFromUri splits the fragment on '/' with RemoveEmptyEntries
    // and requires exactly one segment for a file link.
    let full_key: Vec<u8> = (1..=32).collect();
    let encoded = mega_client::encoding::encode_base64_url(&full_key);

    assert!(parse_file_link(&format!("https://mega.nz/file/file1#{encoded}/extra")).is_err());
    assert!(parse_file_link(&format!("https://mega.nz/file/file1#{encoded}/file/other")).is_err());
    // Empty segments are dropped (RemoveEmptyEntries), so a trailing '/'
    // still yields exactly one segment, as in C#.
    assert!(parse_file_link(&format!("https://mega.nz/file/file1#{encoded}/")).is_ok());
}

#[test]
fn file_links_reject_standard_base64_keys_split_by_slashes() {
    // A '/' inside standard base64 splits the fragment before decoding (as
    // in C#), so the remaining segment cannot decode to a 32-byte key.
    let full_key = [0xff; 32];
    let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, full_key);

    assert!(parse_file_link(&format!("https://mega.nz/file/file1#{encoded}")).is_err());
}

#[test]
fn wrong_attribute_key_returns_an_invalid_data_error() {
    let actual_key: Vec<u8> = (1..=16).collect();
    let wrong_key: Vec<u8> = (41..=56).collect();
    let encrypted = must(encrypt_attributes("real-file.txt", &actual_key));

    assert!(decrypt_attributes(&encrypted, &wrong_key).is_err());
}

#[test]
fn node_uses_the_key_entry_matching_its_public_share_handle() {
    let share_key: Vec<u8> = (1..=16).collect();
    let other_key: Vec<u8> = (41..=56).collect();
    let node_key: Vec<u8> = (81..=96).collect();
    let attributes = must(encrypt_attributes("real-file.txt", &node_key));
    let unrelated_entry = must(encrypt_key(&node_key, &other_key));
    let matching_entry = must(encrypt_key(&node_key, &share_key));
    let payload = json!([{
        "h": "node1",
        "p": "root1",
        "t": NodeType::Directory as u8,
        "ts": 1,
        "a": mega_client::encoding::encode_base64_url(&attributes),
        "k": format!(
            "unrelated:{}/root1:{}",
            mega_client::encoding::encode_base64_url(&unrelated_entry),
            mega_client::encoding::encode_base64_url(&matching_entry)
        )
    }]);

    let nodes = must(decode_nodes(&payload.to_string(), &share_key, &[]));

    assert_eq!(nodes[0].name.as_deref(), Some("real-file.txt"));
}

#[test]
fn an_unknown_node_type_is_skipped_instead_of_failing_the_share() {
    let share_key: Vec<u8> = (1..=16).collect();
    let node_key: Vec<u8> = (81..=96).collect();
    let payload = json!([
        { "h": "future", "p": "root1", "t": 5, "ts": 1, "a": "", "k": "" },
        {
            "h": "root1",
            "p": "outside",
            "t": NodeType::Directory as u8,
            "ts": 1,
            "a": mega_client::encoding::encode_base64_url(
                &must(encrypt_attributes("root", &node_key))
            ),
            "k": format!(
                "root1:{}",
                mega_client::encoding::encode_base64_url(
                    &must(encrypt_key(&node_key, &share_key))
                )
            )
        }
    ]);

    let nodes = must(decode_nodes(&payload.to_string(), &share_key, &[]));

    assert!(nodes.iter().any(|node| node.id == "root1"));
    assert!(!nodes.iter().any(|node| node.id == "future"));
}

#[test]
fn public_share_root_has_root_type_and_no_parent() {
    let share_key: Vec<u8> = (1..=16).collect();
    let other_key: Vec<u8> = (41..=56).collect();
    let node_key: Vec<u8> = (81..=96).collect();
    let payload = json!([{
        "h": "root1",
        "p": "outside",
        "t": NodeType::Directory as u8,
        "ts": 1,
        "a": mega_client::encoding::encode_base64_url(
            &must(encrypt_attributes("root", &node_key))
        ),
        "k": format!(
            "unrelated:{}/root1:{}",
            mega_client::encoding::encode_base64_url(
                &must(encrypt_key(&node_key, &other_key))
            ),
            mega_client::encoding::encode_base64_url(
                &must(encrypt_key(&node_key, &share_key))
            )
        )
    }]);

    let nodes = must(decode_nodes(&payload.to_string(), &share_key, &[]));
    let root = PublicNode::new(nodes[0].clone(), "root1");

    assert!(nodes[0].is_share_root);
    assert_eq!(root.node_type, NodeType::Root);
    assert_eq!(root.parent_id, None);
}

#[test]
fn shared_root_key_is_used_for_following_children_without_an_explicit_key_list() {
    let master_key: Vec<u8> = (1..=16).collect();
    let share_key: Vec<u8> = (41..=56).collect();
    let root_key: Vec<u8> = (81..=96).collect();
    let child_key: Vec<u8> = (121..=136).collect();
    let shared_key = must(encrypt_key(&share_key, &master_key));
    let payload = json!([
        {
            "h": "root1",
            "t": NodeType::Directory as u8,
            "ts": 1,
            "sk": mega_client::encoding::encode_base64_url(&shared_key),
            "k": format!(
                "root1:{}",
                mega_client::encoding::encode_base64_url(
                    &must(encrypt_key(&root_key, &share_key))
                )
            ),
            "a": mega_client::encoding::encode_base64_url(
                &must(encrypt_attributes("root", &root_key))
            )
        },
        {
            "h": "child1",
            "p": "root1",
            "t": NodeType::Directory as u8,
            "ts": 1,
            "k": format!(
                "root1:{}",
                mega_client::encoding::encode_base64_url(
                    &must(encrypt_key(&child_key, &share_key))
                )
            ),
            "a": mega_client::encoding::encode_base64_url(
                &must(encrypt_attributes("child", &child_key))
            )
        }
    ]);

    let nodes = must(decode_nodes(&payload.to_string(), &master_key, &[]));

    assert_eq!(
        nodes
            .iter()
            .map(|node| node.name.as_deref().unwrap_or_default())
            .collect::<Vec<_>>(),
        ["root", "child"]
    );
}

fn must<T, E: Debug>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|error| panic!("unexpected error: {error:?}"))
}
