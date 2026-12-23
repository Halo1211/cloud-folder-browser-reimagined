use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    crypto::{Attributes, decrypt_attributes, decrypt_key},
    encoding::decode_base64_url,
    error::{MegaError, Result},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum NodeType {
    File = 0,
    Directory = 1,
    Root = 2,
    Inbox = 3,
    Trash = 4,
}

impl TryFrom<u64> for NodeType {
    type Error = MegaError;

    fn try_from(value: u64) -> Result<Self> {
        match value {
            0 => Ok(Self::File),
            1 => Ok(Self::Directory),
            2 => Ok(Self::Root),
            3 => Ok(Self::Inbox),
            4 => Ok(Self::Trash),
            _ => Err(MegaError::invalid_data(format!(
                "unknown MEGA node type: {value}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedKey {
    #[serde(rename = "h")]
    pub id: String,
    #[serde(rename = "k")]
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub id: String,
    pub parent_id: Option<String>,
    pub owner: Option<String>,
    pub sharing_id: Option<String>,
    pub name: Option<String>,
    pub size: u64,
    pub node_type: NodeType,
    pub creation_time: i64,
    pub attributes: Option<Attributes>,
    pub key: Option<Vec<u8>>,
    pub full_key: Option<Vec<u8>>,
    pub shared_key: Option<Vec<u8>>,
    pub iv: Option<Vec<u8>>,
    pub meta_mac: Option<Vec<u8>>,
    pub selected_key_handle: Option<String>,
    pub is_share_root: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicNode {
    pub id: String,
    pub share_id: String,
    pub parent_id: Option<String>,
    pub owner: Option<String>,
    pub name: Option<String>,
    pub size: u64,
    pub node_type: NodeType,
    pub creation_time: i64,
    pub attributes: Option<Attributes>,
    pub key: Option<Vec<u8>>,
    pub full_key: Option<Vec<u8>>,
    pub shared_key: Option<Vec<u8>>,
    pub iv: Option<Vec<u8>>,
    pub meta_mac: Option<Vec<u8>>,
}

impl Node {
    /// Modification time decoded from the node attributes fingerprint, in
    /// seconds since the Unix epoch (C# `INode.ModificationDate`).
    pub fn modification_time(&self) -> Option<i64> {
        self.attributes
            .as_ref()
            .and_then(|attributes| attributes.modification_time)
    }
}

impl PublicNode {
    /// Modification time decoded from the node attributes fingerprint, in
    /// seconds since the Unix epoch (C# `INode.ModificationDate`).
    pub fn modification_time(&self) -> Option<i64> {
        self.attributes
            .as_ref()
            .and_then(|attributes| attributes.modification_time)
    }

    pub fn new(node: Node, share_id: impl Into<String>) -> Self {
        let is_share_root = node.is_share_root;
        let node_type = if is_share_root && node.node_type == NodeType::Directory {
            NodeType::Root
        } else {
            node.node_type
        };
        Self {
            id: node.id,
            share_id: share_id.into(),
            parent_id: if is_share_root { None } else { node.parent_id },
            owner: node.owner,
            name: node.name,
            size: node.size,
            node_type,
            creation_time: node.creation_time,
            attributes: node.attributes,
            key: node.key,
            full_key: node.full_key,
            shared_key: node.shared_key,
            iv: node.iv,
            meta_mac: node.meta_mac,
        }
    }
}

/// Deserialize and decrypt MEGA node records. Input may be a bare node array or
/// the API response object containing `f` and optional shared-key records `ok`.
pub fn decode_nodes(json: &str, master_key: &[u8], shared_keys: &[SharedKey]) -> Result<Vec<Node>> {
    let response: Value = serde_json::from_str(json)
        .map_err(|error| MegaError::invalid_data(format!("invalid node JSON: {error}")))?;
    let incoming_shared_keys = response
        .get("ok")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| serde_json::from_value::<SharedKey>(item.clone()).ok())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let records = response
        .as_array()
        .or_else(|| response.get("f").and_then(Value::as_array))
        .ok_or_else(|| MegaError::invalid_data("MEGA node response has no node array"))?;
    let mut keys = shared_keys.to_vec();
    keys.extend(incoming_shared_keys);
    let mut nodes = Vec::with_capacity(records.len());

    for record in records {
        let id = string_field(record, "h")?;
        let raw_type = record
            .get("t")
            .and_then(Value::as_u64)
            .ok_or_else(|| MegaError::invalid_data("MEGA node has no valid type"))?;
        let node_type = match NodeType::try_from(raw_type) {
            Ok(node_type) => node_type,
            // A future node kind must not fail the whole share; the C#
            // client simply does not special-case it.
            Err(_) => continue,
        };
        let sharing_key = record.get("sk").and_then(Value::as_str);
        if let Some(sharing_key) = sharing_key
            && !keys.iter().any(|key| key.id == id)
        {
            keys.push(SharedKey {
                id: id.clone(),
                key: sharing_key.to_owned(),
            });
        }

        let mut node = Node {
            id: id.clone(),
            parent_id: optional_string_field(record, "p"),
            owner: optional_string_field(record, "u"),
            sharing_id: optional_string_field(record, "su"),
            name: None,
            size: record.get("s").and_then(Value::as_u64).unwrap_or_default(),
            node_type,
            creation_time: record.get("ts").and_then(Value::as_i64).unwrap_or_default(),
            attributes: None,
            key: None,
            full_key: None,
            shared_key: None,
            iv: None,
            meta_mac: None,
            selected_key_handle: None,
            is_share_root: false,
        };

        if matches!(node_type, NodeType::File | NodeType::Directory) {
            let serialized_keys = record
                .get("k")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| {
                    MegaError::invalid_data(format!("MEGA node '{id}' has no encrypted key."))
                })?;
            let attributes = record.get("a").and_then(Value::as_str).ok_or_else(|| {
                MegaError::invalid_data(format!("MEGA node '{id}' has no attributes"))
            })?;
            let encrypted_attributes = decode_base64_url(attributes)?;
            let mut selected = None;
            for entry in serialized_keys.split('/') {
                let Some((handle, encoded_key)) = entry.split_once(':') else {
                    continue;
                };
                let encrypted_key = match decode_base64_url(encoded_key) {
                    Ok(value) => value,
                    Err(_) => continue,
                };
                let expected_length = if node_type == NodeType::File { 32 } else { 16 };
                if encrypted_key.len() != expected_length {
                    continue;
                }
                let shared_key = keys.iter().find(|key| key.id == handle);
                let key_for_entry = match shared_key {
                    Some(shared_key) => {
                        let encrypted_share_key = match decode_base64_url(&shared_key.key) {
                            Ok(value) => value,
                            Err(_) => continue,
                        };
                        match decrypt_key(&encrypted_share_key, master_key) {
                            Ok(value) => value,
                            Err(_) => continue,
                        }
                    }
                    None => master_key.to_vec(),
                };
                let full_key = match decrypt_key(&encrypted_key, &key_for_entry) {
                    Ok(value) => value,
                    Err(_) => continue,
                };
                let (node_key, iv, meta_mac) = if node_type == NodeType::File {
                    match crate::crypto::extract_file_key_parts(&full_key) {
                        Ok((key, iv, mac)) => (key, Some(iv), Some(mac)),
                        Err(_) => continue,
                    }
                } else {
                    (full_key.clone(), None, None)
                };
                let decrypted_attributes =
                    match decrypt_attributes(&encrypted_attributes, &node_key) {
                        Ok(value) => value,
                        Err(_) => continue,
                    };
                node.name = Some(decrypted_attributes.name.clone());
                node.attributes = Some(decrypted_attributes);
                node.key = Some(node_key);
                node.full_key = Some(full_key.clone());
                node.iv = iv;
                node.meta_mac = meta_mac;
                node.selected_key_handle = Some(handle.to_owned());
                node.is_share_root = handle == id;
                if shared_key.is_some() {
                    node.shared_key = Some(if node_type == NodeType::Directory {
                        key_for_entry
                    } else {
                        full_key
                    });
                }
                selected = Some(());
                break;
            }
            if selected.is_none() {
                return Err(MegaError::invalid_data(format!(
                    "Unable to decrypt attributes for MEGA node '{id}' with any available key."
                )));
            }
        }
        nodes.push(node);
    }
    Ok(nodes)
}

fn string_field(record: &Value, name: &str) -> Result<String> {
    record
        .get(name)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| MegaError::invalid_data(format!("MEGA node is missing '{name}'")))
}

fn optional_string_field(record: &Value, name: &str) -> Option<String> {
    record.get(name).and_then(Value::as_str).map(str::to_owned)
}
