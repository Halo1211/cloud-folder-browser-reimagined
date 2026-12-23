use num_bigint::BigUint;
use reqwest::blocking::Client as HttpClient;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use crate::{
    crypto::{decrypt_key, generate_auth_infos},
    download::decrypt_download_data,
    encoding::{decode_base64_url, encode_base64_url},
    error::{MegaError, Result},
    link::{parse_file_link, parse_folder_link},
    node::{Node, PublicNode, decode_nodes},
};

const API_URL: &str = "https://g.api.mega.co.nz/cs";

/// Network seam for the MEGA client. Tests can supply an in-memory transport
/// and never make an external request.
pub trait MegaTransport {
    fn post_json(&self, url: &str, body: &str) -> Result<String>;
    fn get_bytes(&self, url: &str) -> Result<Vec<u8>>;
}

#[derive(Clone)]
pub struct ReqwestTransport {
    client: HttpClient,
}

impl ReqwestTransport {
    /// Uses an existing blocking client, e.g. one that already carries the
    /// application's proxy and DNS settings.
    pub fn with_client(client: HttpClient) -> Self {
        Self { client }
    }
}

impl Default for ReqwestTransport {
    fn default() -> Self {
        Self {
            // A stalled server must not block the caller forever; API calls
            // also get a total timeout, downloads only a connect timeout.
            client: HttpClient::builder()
                .connect_timeout(std::time::Duration::from_secs(30))
                .build()
                .unwrap_or_default(),
        }
    }
}

impl MegaTransport for ReqwestTransport {
    fn post_json(&self, url: &str, body: &str) -> Result<String> {
        self.client
            .post(url)
            .timeout(std::time::Duration::from_secs(100))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_owned())
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .and_then(reqwest::blocking::Response::text)
            .map_err(|error| {
                MegaError::new(format!("MEGA API request failed: {}", error.without_url()))
            })
    }

    fn get_bytes(&self, url: &str) -> Result<Vec<u8>> {
        self.client
            .get(url)
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .and_then(reqwest::blocking::Response::bytes)
            .map(|bytes| bytes.to_vec())
            .map_err(|error| {
                MegaError::new(format!(
                    "MEGA download request failed: {}",
                    error.without_url()
                ))
            })
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionToken {
    #[serde(rename = "SessionId")]
    pub session_id: String,
    #[serde(rename = "MasterKey")]
    pub master_key: Vec<u8>,
}

impl std::fmt::Debug for SessionToken {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SessionToken")
            .field("session_id", &"<redacted>")
            .field("master_key", &"<redacted>")
            .finish()
    }
}

impl SessionToken {
    pub fn new(session_id: impl Into<String>, master_key: Vec<u8>) -> Result<Self> {
        let session_id = session_id.into();
        if session_id.is_empty() || master_key.len() != 16 {
            return Err(MegaError::invalid_data("invalid MEGA session token"));
        }
        Ok(Self {
            session_id,
            master_key,
        })
    }
}

pub struct MegaClient<T: MegaTransport> {
    transport: T,
    session: Option<SessionToken>,
    application_key: String,
    sequence_index: u32,
}

impl<T: MegaTransport> MegaClient<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            session: None,
            application_key: "axhQiYyQ".to_owned(),
            sequence_index: 0,
        }
    }

    pub fn with_application_key(transport: T, application_key: impl Into<String>) -> Self {
        let mut client = Self::new(transport);
        client.application_key = application_key.into();
        client
    }

    pub fn is_logged_in(&self) -> bool {
        self.session.is_some()
    }

    pub fn session_token(&self) -> Option<&SessionToken> {
        self.session.as_ref()
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn into_transport(self) -> T {
        self.transport
    }

    pub fn login_with_session_token(&mut self, token: SessionToken) -> Result<()> {
        if self.is_logged_in() {
            return Err(MegaError::new("Already logged in"));
        }
        if token.session_id.is_empty() || token.master_key.len() != 16 {
            return Err(MegaError::invalid_data("invalid MEGA session token"));
        }
        self.session = Some(token);
        Ok(())
    }

    pub fn login_with_password(&mut self, email: &str, password: &str) -> Result<SessionToken> {
        if self.is_logged_in() {
            return Err(MegaError::new("Already logged in"));
        }
        let auth = generate_auth_infos(email, password)?;
        let response = self.api_request(
            json!({
                "a": "us",
                "user": auth.email,
                "uh": auth.password_hash
            }),
            &[],
        )?;
        let master_key = decode_base64_url(required_string(&response, "k")?)?;
        let master_key = decrypt_key(&master_key, &auth.password_aes_key)?;
        if master_key.len() != 16 {
            return Err(MegaError::invalid_data("invalid MEGA master key"));
        }
        let mut encrypted_private_key = decode_base64_url(required_string(&response, "privk")?)?;
        let padded_len = (encrypted_private_key.len() / 16 + 1) * 16;
        encrypted_private_key.resize(padded_len, 0);
        let decrypted_private_key = decrypt_key(&encrypted_private_key, &master_key)?;
        let (p, q, exponent) = read_rsa_private_components(&decrypted_private_key)?;
        let encrypted_session_id = decode_base64_url(required_string(&response, "csid")?)?;
        let encoded_mpi = parse_mpi(&encrypted_session_id, 0)?.0;
        let encrypted_sid = BigUint::from_bytes_be(encoded_mpi);
        let modulus = &p * &q;
        let sid = encrypted_sid.modpow(&exponent, &modulus);
        let session_id = encode_base64_url(&sid.to_bytes_be());
        let session_id = session_id
            .get(..58)
            .ok_or_else(|| MegaError::invalid_data("invalid decrypted MEGA session id"))?
            .to_owned();
        let token = SessionToken::new(session_id, master_key)?;
        self.session = Some(token.clone());
        Ok(token)
    }

    pub fn logout(&mut self) -> Result<()> {
        self.require_session()?;
        // "sml" is the logout action ("s" is not); the local session is
        // cleared even when the server call fails, so the user is not left
        // logged in.
        let result = self.api_request(json!({"a": "sml"}), &[]);
        self.session = None;
        result.map(|_| ())
    }

    pub fn get_nodes_from_link(&mut self, link: &str) -> Result<Vec<PublicNode>> {
        self.require_session()?;
        let parts = parse_folder_link(link)?;
        let response = self.api_request(
            json!({"a": "f", "c": 1, "r": 1}),
            &[("n", parts.share_id.as_str())],
        )?;
        let serialized = serde_json::to_string(&response)
            .map_err(|error| MegaError::new(format!("invalid node response: {error}")))?;
        let nodes = decode_nodes(&serialized, &parts.key, &[])?;
        let selected = match parts.selected_id {
            Some(selected_id) => nodes.iter().find(|node| node.id == selected_id).cloned(),
            None => {
                let ids: std::collections::HashSet<_> =
                    nodes.iter().map(|node| node.id.as_str()).collect();
                nodes
                    .iter()
                    .find(|node| {
                        node.node_type == crate::node::NodeType::Directory
                            && (node.is_share_root
                                || node.parent_id.is_none()
                                || node
                                    .parent_id
                                    .as_deref()
                                    .is_some_and(|parent| !ids.contains(parent)))
                    })
                    .cloned()
            }
        }
        .ok_or_else(|| {
            MegaError::invalid_data("The selected MEGA folder node was not found in the share.")
        })?;

        let mut filtered = vec![selected.clone()];
        if selected.node_type == crate::node::NodeType::Directory {
            append_descendants(&selected, &nodes, &mut filtered)?;
        }
        Ok(filtered
            .into_iter()
            .map(|node| PublicNode::new(node, parts.share_id.clone()))
            .collect())
    }

    pub fn get_all_nodes_from_link(&mut self, link: &str) -> Result<Vec<PublicNode>> {
        self.require_session()?;
        let parts = parse_folder_link(link)?;
        let response = self.api_request(
            json!({"a": "f", "c": 1, "r": 1}),
            &[("n", parts.share_id.as_str())],
        )?;
        let serialized = serde_json::to_string(&response)
            .map_err(|error| MegaError::new(format!("invalid node response: {error}")))?;
        decode_nodes(&serialized, &parts.key, &[]).map(|nodes| {
            nodes
                .into_iter()
                .map(|node| PublicNode::new(node, parts.share_id.clone()))
                .collect()
        })
    }

    pub fn download_file_link(&mut self, link: &str) -> Result<Vec<u8>> {
        self.download_file_link_from_folder_share(link, None)
    }

    pub fn download_file_link_from_folder_share(
        &mut self,
        link: &str,
        share_id: Option<&str>,
    ) -> Result<Vec<u8>> {
        self.require_session()?;
        let parts = parse_file_link(link)?;
        let extra_query = share_id.map_or_else(Vec::new, |id| vec![("n", id)]);
        let response = self.api_request(file_link_request(&parts.id, share_id), &extra_query)?;
        let download_url = required_string(&response, "g")?;
        let size = response
            .get("s")
            .and_then(Value::as_u64)
            .ok_or_else(|| MegaError::invalid_data("download response has no file size"))?;
        let ciphertext = self.transport.get_bytes(download_url)?;
        if ciphertext.len() as u64 != size {
            return Err(MegaError::invalid_data(
                "download size did not match MEGA response",
            ));
        }
        decrypt_download_data(&ciphertext, &parts.key, &parts.iv, &parts.meta_mac)
    }

    pub fn get_file_info_from_link(&mut self, link: &str) -> Result<FileInfo> {
        self.get_file_info_from_folder_share(link, None)
    }

    pub fn get_file_info_from_folder_share(
        &mut self,
        link: &str,
        share_id: Option<&str>,
    ) -> Result<FileInfo> {
        self.require_session()?;
        let parts = parse_file_link(link)?;
        let extra_query = share_id.map_or_else(Vec::new, |id| vec![("n", id)]);
        let response = self.api_request(file_link_request(&parts.id, share_id), &extra_query)?;
        let size = response
            .get("s")
            .and_then(Value::as_u64)
            .ok_or_else(|| MegaError::invalid_data("download response has no file size"))?;
        let attributes = decode_base64_url(required_string(&response, "at")?)?;
        let attributes = crate::crypto::decrypt_attributes(&attributes, &parts.key)?;
        Ok(FileInfo {
            id: parts.id,
            name: attributes.name.clone(),
            size,
            attributes,
        })
    }

    fn require_session(&self) -> Result<&SessionToken> {
        self.session
            .as_ref()
            .ok_or_else(|| MegaError::new("Not logged in"))
    }

    fn api_request(&mut self, payload: Value, extra_query: &[(&str, &str)]) -> Result<Value> {
        let body = serde_json::to_string(&json!([payload])).map_err(|error| {
            MegaError::new(format!("could not serialize MEGA request: {error}"))
        })?;
        let mut url = Url::parse(API_URL)
            .map_err(|error| MegaError::new(format!("invalid MEGA API URL: {error}")))?;
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("id", &self.sequence_index.to_string())
                .append_pair("ak", &self.application_key);
            if let Some(session) = &self.session {
                query.append_pair("sid", &session.session_id);
            }
            for (key, value) in extra_query {
                query.append_pair(key, value);
            }
        }
        self.sequence_index = self.sequence_index.wrapping_add(1);
        // MEGA signals temporary congestion with code -3 (EAGAIN); the C#
        // client retries it with exponential backoff instead of failing.
        const RETRY_ATTEMPTS: usize = 10;
        let mut delay = std::time::Duration::from_millis(500);
        for attempt in 0..RETRY_ATTEMPTS {
            let response = self.transport.post_json(url.as_str(), &body)?;
            let value: Value = match serde_json::from_str(&response) {
                Ok(value) => value,
                Err(_) if response.trim().is_empty() && attempt + 1 < RETRY_ATTEMPTS => {
                    std::thread::sleep(delay);
                    delay = (delay * 3 / 2).min(std::time::Duration::from_secs(10));
                    continue;
                }
                Err(error) => {
                    return Err(MegaError::new(format!(
                        "invalid MEGA API response: {error}"
                    )));
                }
            };
            // A JSON `null` body is a transient API hiccup (the C# client maps
            // it to RequestFailedRetry), not invalid data.
            if value.is_null() {
                if attempt + 1 < RETRY_ATTEMPTS {
                    std::thread::sleep(delay);
                    delay = (delay * 3 / 2).min(std::time::Duration::from_secs(10));
                    continue;
                }
                return Err(MegaError::new("MEGA API response was empty"));
            }
            // MEGA sometimes answers with a bare integer result code.
            if let Some(code) = value.as_i64() {
                if code == -3 && attempt + 1 < RETRY_ATTEMPTS {
                    std::thread::sleep(delay);
                    delay = (delay * 3 / 2).min(std::time::Duration::from_secs(10));
                    continue;
                }
                if code != 0 {
                    return Err(MegaError::new(format!("MEGA API response: {code}")));
                }
                return Ok(value);
            }
            let first = value
                .as_array()
                .and_then(|array| array.first())
                .ok_or_else(|| MegaError::invalid_data("MEGA API response is not an array"))?;
            if let Some(code) = first.as_i64() {
                if code == -3 && attempt + 1 < RETRY_ATTEMPTS {
                    std::thread::sleep(delay);
                    delay = (delay * 3 / 2).min(std::time::Duration::from_secs(10));
                    continue;
                }
                if code != 0 {
                    return Err(MegaError::new(format!("MEGA API response: {code}")));
                }
            }
            return Ok(first.clone());
        }
        Err(MegaError::new("MEGA API request was retried too often"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub attributes: crate::crypto::Attributes,
}

/// The `g` request for a file link: a plain link addresses the public handle
/// (`p`), a file inside a folder share the node handle (`n`) plus the share id
/// in the query string.
fn file_link_request(id: &str, share_id: Option<&str>) -> Value {
    let mut request = serde_json::Map::new();
    request.insert("a".into(), Value::String("g".into()));
    request.insert("g".into(), Value::from(1));
    request.insert(
        if share_id.is_some() { "n" } else { "p" }.into(),
        Value::String(id.to_owned()),
    );
    Value::Object(request)
}

fn required_string<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| MegaError::invalid_data(format!("MEGA API response is missing '{field}'")))
}

const MAX_PUBLIC_TREE_DEPTH: usize = 1024;

fn append_descendants(parent: &Node, nodes: &[Node], output: &mut Vec<Node>) -> Result<()> {
    let mut pending = vec![(parent.id.as_str(), 0_usize)];
    while let Some((parent_id, depth)) = pending.pop() {
        if depth >= MAX_PUBLIC_TREE_DEPTH {
            return Err(MegaError::invalid_data(
                "MEGA public folder exceeds maximum depth",
            ));
        }
        let children: Vec<_> = nodes
            .iter()
            .filter(|node| node.parent_id.as_deref() == Some(parent_id))
            .collect();
        for child in children.iter().rev() {
            if child.node_type == crate::node::NodeType::Directory {
                pending.push((child.id.as_str(), depth + 1));
            }
        }
        output.extend(children.into_iter().cloned());
    }
    Ok(())
}

fn read_rsa_private_components(data: &[u8]) -> Result<(BigUint, BigUint, BigUint)> {
    let (p_bytes, next) = parse_mpi(data, 0)?;
    let (q_bytes, next) = parse_mpi(data, next)?;
    let (d_bytes, _) = parse_mpi(data, next)?;
    let p = BigUint::from_bytes_be(p_bytes);
    let q = BigUint::from_bytes_be(q_bytes);
    let d = BigUint::from_bytes_be(d_bytes);
    // These MPIs come from the server. A zero modulus panics num-bigint's
    // modpow and multi-thousand-bit values are a CPU denial of service;
    // real 2048-bit RSA components are 1024 bits per prime at most.
    const MAX_MPI_BITS: u64 = 4096;
    if [&p, &q, &d]
        .iter()
        .any(|value| !(1..=MAX_MPI_BITS).contains(&value.bits()))
    {
        return Err(MegaError::invalid_data("invalid MEGA RSA key components"));
    }
    Ok((p, q, d))
}

fn parse_mpi(data: &[u8], offset: usize) -> Result<(&[u8], usize)> {
    let size_bytes = data
        .get(offset..offset + 2)
        .ok_or_else(|| MegaError::invalid_data("truncated MEGA MPI"))?;
    let bits = u16::from_be_bytes([size_bytes[0], size_bytes[1]]) as usize;
    let byte_length = bits.div_ceil(8);
    let start = offset + 2;
    let end = start
        .checked_add(byte_length)
        .filter(|end| *end <= data.len())
        .ok_or_else(|| MegaError::invalid_data("truncated MEGA MPI value"))?;
    Ok((&data[start..end], end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::Attributes;

    fn directory(id: String, parent_id: Option<String>) -> Node {
        Node {
            id,
            parent_id,
            owner: None,
            sharing_id: None,
            name: None,
            size: 0,
            node_type: crate::node::NodeType::Directory,
            creation_time: 0,
            attributes: Some(Attributes::new("")),
            key: None,
            full_key: None,
            shared_key: None,
            iv: None,
            meta_mac: None,
            selected_key_handle: None,
            is_share_root: false,
        }
    }

    #[test]
    fn mega_public_tree_depth_limit_rejects_excessive_depth() {
        let nodes: Vec<_> = (0..=MAX_PUBLIC_TREE_DEPTH)
            .map(|depth| {
                directory(
                    format!("node-{depth}"),
                    (depth > 0).then(|| format!("node-{}", depth - 1)),
                )
            })
            .collect();
        let mut output = Vec::new();

        assert!(append_descendants(&nodes[0], &nodes, &mut output).is_err());
    }
}
