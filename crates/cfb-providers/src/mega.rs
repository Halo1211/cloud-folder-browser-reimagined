use std::sync::Arc;

use cfb_model::{CloudFile, CloudFolder, min_datetime, paths::get_safe_path_name};
use cfb_net::NetworkConfiguration;
use chrono::{DateTime, Utc};
use mega_client::{
    MegaClient, MegaTransport, SessionToken,
    crypto::{aes_cbc_encrypt, encrypt_key},
    encoding::encode_base64_url,
    node::{NodeType, PublicNode},
};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::{
    BoxFuture, CloudFolderProviderV2, CloudProviderCapabilities, CloudProviderDescriptor,
    CloudProviderHealthDefinition, CloudProviderLoadContext, CloudProviderV2, CloudServiceType,
    ProgressCallback, ProviderError, ProviderLoad,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MegaPublicNodeKind {
    File,
    Directory,
}

#[derive(Clone, PartialEq, Eq)]
pub struct MegaPublicNode {
    pub id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub size: u64,
    pub kind: MegaPublicNodeKind,
    pub creation_time: Option<i64>,
    pub modification_time: Option<i64>,
    /// Full client node payload required by MEGA download operations; absent
    /// for injected metadata-only transports.
    pub mega_node: Option<PublicNode>,
}

impl std::fmt::Debug for MegaPublicNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MegaPublicNode")
            .field("id", &self.id)
            .field("parent_id", &self.parent_id)
            .field("name", &self.name)
            .field("size", &self.size)
            .field("kind", &self.kind)
            .field("creation_time", &self.creation_time)
            .field("modification_time", &self.modification_time)
            .field("has_mega_node_payload", &self.mega_node.is_some())
            .finish()
    }
}

pub trait MegaPublicLinkSource: Send + Sync {
    fn load_public_nodes(&self, url: &str) -> Result<Vec<MegaPublicNode>, ProviderError>;
}

/// Synchronous MEGA transport built from the load context's network
/// configuration (proxy/connect timeout), so public-link browsing honours
/// the same networking settings as the rest of the application instead of
/// always using a default blocking client.
#[derive(Clone)]
struct BlockingTransport {
    client: reqwest::blocking::Client,
    cancellation: CancellationToken,
}

impl BlockingTransport {
    fn from_network(network: &NetworkConfiguration, cancellation: CancellationToken) -> Self {
        Self {
            client: crate::contracts::build_blocking_client(network)
                .unwrap_or_else(|_| reqwest::blocking::Client::new()),
            cancellation,
        }
    }

    fn check_cancelled(&self) -> Result<(), mega_client::MegaError> {
        if self.cancellation.is_cancelled() {
            Err(mega_client::MegaError::new("request was cancelled"))
        } else {
            Ok(())
        }
    }
}

impl MegaTransport for BlockingTransport {
    fn post_json(&self, url: &str, body: &str) -> Result<String, mega_client::MegaError> {
        self.check_cancelled()?;
        self.client
            .post(url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .timeout(std::time::Duration::from_secs(100))
            .body(body.to_owned())
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .and_then(reqwest::blocking::Response::text)
            .map_err(|error| {
                mega_client::MegaError::new(format!(
                    "MEGA API request failed: {}",
                    error.without_url()
                ))
            })
    }

    fn get_bytes(&self, url: &str) -> Result<Vec<u8>, mega_client::MegaError> {
        self.check_cancelled()?;
        self.client
            .get(url)
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .and_then(reqwest::blocking::Response::bytes)
            .map(|bytes| bytes.to_vec())
            .map_err(|error| {
                mega_client::MegaError::new(format!(
                    "MEGA download request failed: {}",
                    error.without_url()
                ))
            })
    }
}

struct NativeMegaSource {
    session: Option<SessionToken>,
    transport: BlockingTransport,
}

impl NativeMegaSource {
    fn new(
        session: Option<SessionToken>,
        network: &NetworkConfiguration,
        cancellation: CancellationToken,
    ) -> Self {
        Self {
            session,
            transport: BlockingTransport::from_network(network, cancellation),
        }
    }
}

impl MegaPublicLinkSource for NativeMegaSource {
    fn load_public_nodes(&self, source: &str) -> Result<Vec<MegaPublicNode>, ProviderError> {
        let transport = self.transport.clone();
        let anonymous_transport = transport.clone();
        load_nodes_with_fallback(
            self.session.clone(),
            move |session| {
                let mut client = MegaClient::new(transport.clone());
                client
                    .login_with_session_token(session)
                    .map_err(ProviderError::from)?;
                fetch_public_nodes(&mut client, source)
            },
            move || anonymous_session(&anonymous_transport),
        )
    }
}

fn fetch_public_nodes(
    client: &mut MegaClient<BlockingTransport>,
    source: &str,
) -> Result<Vec<MegaPublicNode>, ProviderError> {
    if Url::parse(source)
        .ok()
        .is_some_and(|url| url.path().to_ascii_lowercase().contains("/file/"))
    {
        let info = client
            .get_file_info_from_link(source)
            .map_err(ProviderError::from)?;
        return Ok(vec![MegaPublicNode {
            id: info.id,
            parent_id: None,
            name: info.name,
            size: info.size,
            kind: MegaPublicNodeKind::File,
            creation_time: None,
            modification_time: info.attributes.modification_time,
            mega_node: None,
        }]);
    }
    client
        .get_nodes_from_link(source)
        .map(|nodes| nodes.iter().map(map_mega_node).collect())
        .map_err(ProviderError::from)
}

/// Loads public nodes, falling back to an anonymous session when a supplied
/// (saved) session cannot be used. Mirrors the C# `LoginForPublicLinkAsync`,
/// which catches login failures for a stale saved token and retries
/// anonymously so public browsing keeps working. The Rust client's
/// `login_with_session_token` only installs local state, so a stale session
/// surfaces at the first API call; `load_with` therefore covers login plus
/// the node fetch, and any failure with the supplied session is retried
/// exactly once with a fresh anonymous session.
fn load_nodes_with_fallback(
    supplied: Option<SessionToken>,
    mut load_with: impl FnMut(SessionToken) -> Result<Vec<MegaPublicNode>, ProviderError>,
    mut anonymous: impl FnMut() -> Result<SessionToken, ProviderError>,
) -> Result<Vec<MegaPublicNode>, ProviderError> {
    match supplied {
        Some(session) => match load_with(session) {
            Ok(nodes) => Ok(nodes),
            Err(_) => {
                let session = anonymous()?;
                load_with(session)
            }
        },
        None => {
            let session = anonymous()?;
            load_with(session)
        }
    }
}

/// Builds the C#-compatible MEGA anonymous session using the shared
/// transport seam and existing encryption primitives. The handshake stays
/// in the provider because `mega-client` exposes no anonymous-login API;
/// it reuses the transport configured from the load context.
fn anonymous_session(transport: &BlockingTransport) -> Result<SessionToken, ProviderError> {
    const API_URL: &str = "https://g.api.mega.co.nz/cs?id=0&ak=axhQiYyQ";
    let rng = SystemRandom::new();
    let mut master_key = [0_u8; 16];
    let mut password_key = [0_u8; 16];
    let mut challenge = [0_u8; 16];
    rng.fill(&mut master_key)
        .map_err(|_| ProviderError::Request("secure random generation failed".to_owned()))?;
    rng.fill(&mut password_key)
        .map_err(|_| ProviderError::Request("secure random generation failed".to_owned()))?;
    rng.fill(&mut challenge)
        .map_err(|_| ProviderError::Request("secure random generation failed".to_owned()))?;
    let encrypted_master = encrypt_key(&master_key, &password_key).map_err(ProviderError::from)?;
    let encrypted_challenge =
        aes_cbc_encrypt(&challenge, &master_key, &[0; 16]).map_err(ProviderError::from)?;
    let mut session_challenge = challenge.to_vec();
    session_challenge.extend_from_slice(&encrypted_challenge);

    let upload_response = transport
        .post_json(
            API_URL,
            &serde_json::to_string(&json!([{
                "a": "up",
                "k": encode_base64_url(&encrypted_master),
                "ts": encode_base64_url(&session_challenge),
            }]))
            .map_err(|error| ProviderError::Request(error.to_string()))?,
        )
        .map_err(ProviderError::from)?;
    let upload: Value = serde_json::from_str(&upload_response)
        .map_err(|error| ProviderError::Request(error.to_string()))?;
    let handle = upload
        .as_array()
        .and_then(|values| values.first())
        .and_then(Value::as_str)
        .ok_or_else(|| {
            ProviderError::invalid_data("MEGA anonymous login response has no user handle.")
        })?;
    let login_response = transport
        .post_json(
            "https://g.api.mega.co.nz/cs?id=1&ak=axhQiYyQ",
            &serde_json::to_string(&json!([{"a":"us","user":handle}]))
                .map_err(|error| ProviderError::Request(error.to_string()))?,
        )
        .map_err(ProviderError::from)?;
    let login: Value = serde_json::from_str(&login_response)
        .map_err(|error| ProviderError::Request(error.to_string()))?;
    let session_id = login
        .as_array()
        .and_then(|values| values.first())
        .and_then(|value| value.get("tsid"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            ProviderError::invalid_data("MEGA anonymous login response has no temporary session.")
        })?;
    SessionToken::new(session_id, master_key.to_vec()).map_err(ProviderError::from)
}

fn map_mega_node(node: &PublicNode) -> MegaPublicNode {
    MegaPublicNode {
        id: node.id.clone(),
        parent_id: node.parent_id.clone(),
        name: node.name.clone().unwrap_or_default(),
        size: node.size,
        kind: if node.node_type == NodeType::File {
            MegaPublicNodeKind::File
        } else {
            MegaPublicNodeKind::Directory
        },
        creation_time: Some(node.creation_time),
        modification_time: node.modification_time(),
        mega_node: Some(node.clone()),
    }
}

pub struct MegaPublicFolderProvider {
    loader: Option<Arc<dyn MegaPublicLinkSource>>,
}

impl Default for MegaPublicFolderProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl MegaPublicFolderProvider {
    pub fn new() -> Self {
        Self { loader: None }
    }
    pub fn with_loader(loader: Arc<dyn MegaPublicLinkSource>) -> Self {
        Self {
            loader: Some(loader),
        }
    }
}

impl crate::CloudProviderDescriptor for MegaPublicFolderProvider {
    fn id(&self) -> &str {
        "mega"
    }
    fn display_name(&self) -> &str {
        "MEGA"
    }
    fn service_type(&self) -> CloudServiceType {
        CloudServiceType::Mega
    }
    fn contract_version(&self) -> i32 {
        2
    }
    fn capabilities(&self) -> CloudProviderCapabilities {
        CloudProviderCapabilities::BROWSE
            | CloudProviderCapabilities::DIRECT_DOWNLOAD
            | CloudProviderCapabilities::IMPORT
            | CloudProviderCapabilities::AUTHENTICATION
            | CloudProviderCapabilities::HEALTH_CHECK
    }
    fn account_provider(&self) -> Option<crate::CloudAccountProvider> {
        Some(crate::CloudAccountProvider::MEGA)
    }
    fn health_check(&self) -> Option<CloudProviderHealthDefinition> {
        crate::contracts::health("Mega", "MEGA", "https://g.api.mega.co.nz/")
    }
    fn can_handle(&self, uri: &Url) -> bool {
        matches!(uri.scheme(), "http" | "https")
            && uri.host_str().is_some_and(|host| {
                host.eq_ignore_ascii_case("mega.nz")
                    || host.to_ascii_lowercase().ends_with(".mega.nz")
            })
    }
}

impl CloudProviderV2 for MegaPublicFolderProvider {}

impl CloudFolderProviderV2 for MegaPublicFolderProvider {
    fn load<'a>(
        &'a self,
        context: &'a CloudProviderLoadContext,
        value: &'a str,
        progress: Option<ProgressCallback>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>> {
        Box::pin(async move {
            if cancellation.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
            let normalized = normalize_legacy_mega_url(value);
            let source_url = Url::parse(&normalized)
                .map_err(|error| ProviderError::invalid_url(error.to_string()))?;
            if !self.can_handle(&source_url) {
                return Err(ProviderError::invalid_input(
                    "This is not a supported MEGA public link.",
                ));
            }
            if let Some(report) = &progress {
                report(0);
            }
            let routed = crate::contracts::routed_network(context);
            let loader = context
                .mega_public_link_source()
                .cloned()
                .or_else(|| self.loader.clone())
                .unwrap_or_else(|| {
                    Arc::new(NativeMegaSource::new(
                        context.mega_session().cloned(),
                        &routed,
                        cancellation.clone(),
                    ))
                });
            let lookup = normalized.clone();
            let load = tokio::task::spawn_blocking(move || loader.load_public_nodes(&lookup));
            let nodes = tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Err(ProviderError::Cancelled),
                result = load => result
                    .map_err(|error| ProviderError::Request(error.to_string()))??,
            };
            if nodes.is_empty() {
                return Err(ProviderError::invalid_data(
                    "The MEGA share did not return any nodes.",
                ));
            }
            let mut root = if source_url.path().to_ascii_lowercase().contains("/file/") {
                build_file_share(&nodes[0], &source_url)?
            } else {
                build_folder_share(&nodes, &source_url)?
            };
            root.calculate_folder_size();
            if let Some(report) = &progress {
                report(2);
            }
            Ok(ProviderLoad {
                folder: root,
                mega_nodes: nodes,
                download_credential: None,
                cloudflare_session: None,
            })
        })
    }
}

fn build_file_share(node: &MegaPublicNode, source: &Url) -> Result<CloudFolder, ProviderError> {
    let (public_key, decryption_key) = parse_share_keys(source);
    let name = get_safe_path_name(&node.name);
    let mut root = CloudFolder::new(
        &node.name,
        mega_datetime(node.creation_time),
        min_datetime(),
        0,
    );
    root.path = "/".to_owned();
    root.original_string = Some(source.to_string());
    root.public_key = Some(public_key.clone());
    root.public_decryption_key = Some(decryption_key.clone());
    let mut file = CloudFile::new(
        &name,
        mega_datetime(node.creation_time),
        mega_datetime(node.modification_time),
        i64::try_from(node.size).unwrap_or(i64::MAX),
    );
    file.path = format!("/{name}");
    file.public_url = Some(source.to_string());
    root.size_top_directory_only = file.size;
    root.add_file(file);
    Ok(root)
}

fn build_folder_share(
    nodes: &[MegaPublicNode],
    source: &Url,
) -> Result<CloudFolder, ProviderError> {
    // A hostile share can chain folders arbitrarily deep; the tree is also
    // walked recursively afterwards (paths, sizes, Drop).
    const MAX_SHARE_TREE_DEPTH: usize = 256;
    let ids: std::collections::HashSet<&str> = nodes.iter().map(|node| node.id.as_str()).collect();
    let root_node = nodes
        .iter()
        .find(|node| {
            node.kind == MegaPublicNodeKind::Directory
                && node
                    .parent_id
                    .as_deref()
                    .is_none_or(|parent| !ids.contains(parent))
        })
        .unwrap_or(&nodes[0]);
    let (public_key, decryption_key) = parse_share_keys(source);
    #[allow(clippy::too_many_arguments)]
    fn build(
        node: &MegaPublicNode,
        nodes: &[MegaPublicNode],
        source: &Url,
        public_key: &str,
        decryption_key: &str,
        root: bool,
        depth: usize,
        visited: &mut std::collections::HashSet<String>,
    ) -> Result<CloudFolder, ProviderError> {
        if depth > MAX_SHARE_TREE_DEPTH {
            return Err(ProviderError::invalid_data(
                "The MEGA share is nested too deeply.",
            ));
        }
        if !visited.insert(node.id.clone()) {
            return Err(ProviderError::invalid_data(
                "The MEGA share contains a folder cycle.",
            ));
        }
        let mut folder = CloudFolder::new(
            get_safe_path_name(&node.name),
            mega_datetime(node.creation_time),
            min_datetime(),
            i64::try_from(node.size).unwrap_or(i64::MAX),
        );
        if root {
            folder.path = "/".to_owned();
            folder.original_string = Some(source.to_string());
            folder.public_key = Some(public_key.to_owned());
            folder.public_decryption_key = Some(decryption_key.to_owned());
        }
        for child in nodes
            .iter()
            .filter(|child| child.parent_id.as_deref() == Some(node.id.as_str()))
        {
            match child.kind {
                MegaPublicNodeKind::Directory => {
                    folder.subfolders.push(build(
                        child,
                        nodes,
                        source,
                        public_key,
                        decryption_key,
                        false,
                        depth + 1,
                        visited,
                    )?);
                }
                MegaPublicNodeKind::File => {
                    let name = get_safe_path_name(&child.name);
                    let mut file = CloudFile::new(
                        &name,
                        mega_datetime(child.creation_time),
                        mega_datetime(child.modification_time),
                        i64::try_from(child.size).unwrap_or(i64::MAX),
                    );
                    file.path = format!("{}{}", folder.path, name);
                    file.public_url =
                        Some(build_mega_file_link(source.as_str(), &child.id)?.to_string());
                    folder.size_top_directory_only =
                        folder.size_top_directory_only.saturating_add(file.size);
                    folder.add_file(file);
                }
            }
        }
        visited.remove(&node.id);
        Ok(folder)
    }
    let mut root = build(
        root_node,
        nodes,
        source,
        &public_key,
        &decryption_key,
        true,
        0,
        &mut std::collections::HashSet::new(),
    )?;
    assign_paths(&mut root);
    Ok(root)
}

fn assign_paths(folder: &mut CloudFolder) {
    for file in &mut folder.files {
        file.path = format!("{}{}", folder.path, file.name);
    }
    for child in &mut folder.subfolders {
        child.path = format!("{}{}/", folder.path, child.name);
        assign_paths(child);
    }
}

fn parse_share_keys(source: &Url) -> (String, String) {
    let path: Vec<_> = source
        .path_segments()
        .map(Iterator::collect)
        .unwrap_or_default();
    let key_id = path
        .iter()
        .position(|value| {
            value.eq_ignore_ascii_case("folder") || value.eq_ignore_ascii_case("file")
        })
        .and_then(|index| path.get(index + 1))
        .map(|value| percent_decode(value))
        .unwrap_or_default();
    let decryption_key = source
        .fragment()
        .unwrap_or_default()
        .split('/')
        .next()
        .unwrap_or_default()
        .to_owned();
    (key_id, decryption_key)
}

fn mega_datetime(timestamp: Option<i64>) -> DateTime<Utc> {
    timestamp
        .and_then(|time| DateTime::from_timestamp(time, 0))
        .unwrap_or_else(min_datetime)
}

pub fn build_mega_file_link(share_url: &str, node_id: &str) -> Result<Url, ProviderError> {
    let share =
        Url::parse(share_url).map_err(|error| ProviderError::invalid_url(error.to_string()))?;
    if share.path().to_ascii_lowercase().contains("/file/") {
        return Ok(share);
    }
    if share.fragment().is_none() {
        return Err(ProviderError::invalid_input(
            "The MEGA folder link has no decryption fragment.",
        ));
    }
    let before_hash = share_url.split('#').next().unwrap_or(share_url);
    let fragment = share.fragment().unwrap_or_default().trim_end_matches('/');
    Url::parse(&format!(
        "{before_hash}#{fragment}/file/{}",
        escape_component(node_id)
    ))
    .map_err(|error| ProviderError::invalid_url(error.to_string()))
}

pub fn normalize_legacy_mega_url(value: &str) -> String {
    if value.trim().is_empty() {
        return String::new();
    }
    // C# uses OrdinalIgnoreCase for the "#F!" markers, so lowercase legacy
    // links such as `https://mega.nz/#f!AbC!key` normalize too.
    let value = replace_ascii_ignore_case(value, "/#f!", "/folder/");
    let value = replace_ascii_ignore_case(&value, "#f!", "folder/");
    value.replace('!', "#")
}

fn replace_ascii_ignore_case(value: &str, needle: &str, replacement: &str) -> String {
    let lower = value.to_ascii_lowercase();
    let mut output = String::with_capacity(value.len());
    let mut cursor = 0;
    while let Some(relative) = lower[cursor..].find(needle) {
        let start = cursor + relative;
        output.push_str(&value[cursor..start]);
        output.push_str(replacement);
        cursor = start + needle.len();
    }
    output.push_str(&value[cursor..]);
    output
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(a), Some(b)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            decoded.push((a << 4) | b);
            i += 3;
            continue;
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}
fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
fn escape_component(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte))
        } else {
            encoded.push_str(&format!("%{byte:02X}"))
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Mutex, mpsc},
        time::Duration,
    };

    use super::*;

    fn valid_token(id: &str) -> SessionToken {
        SessionToken::new(id, vec![7_u8; 16]).unwrap_or_else(|e| panic!("token: {e}"))
    }

    fn dummy_node(id: &str) -> MegaPublicNode {
        MegaPublicNode {
            id: id.to_owned(),
            parent_id: None,
            name: id.to_owned(),
            size: 0,
            kind: MegaPublicNodeKind::Directory,
            creation_time: None,
            modification_time: None,
            mega_node: None,
        }
    }

    #[test]
    fn deeply_nested_share_is_rejected_instead_of_overflowing_the_stack() {
        let mut nodes = Vec::new();
        for index in 0_usize..300 {
            let mut node = dummy_node(&format!("n{index}"));
            node.parent_id = index.checked_sub(1).map(|parent| format!("n{parent}"));
            nodes.push(node);
        }
        let source = Url::parse("https://mega.nz/folder/abc#key")
            .unwrap_or_else(|error| panic!("share URL: {error}"));

        assert!(build_folder_share(&nodes, &source).is_err());
    }

    #[test]
    fn legacy_url_normalization_is_case_insensitive() {
        assert_eq!(
            normalize_legacy_mega_url("https://mega.nz/#f!AbC!key"),
            "https://mega.nz/folder/AbC#key"
        );
        assert_eq!(
            normalize_legacy_mega_url("https://mega.nz/#F!AbC!key"),
            "https://mega.nz/folder/AbC#key"
        );
        assert_eq!(
            normalize_legacy_mega_url("https://mega.nz#F!AbC!key"),
            "https://mega.nzfolder/AbC#key"
        );
    }

    #[test]
    fn stale_supplied_session_falls_back_to_anonymous() {
        let attempts: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&attempts);
        let result = load_nodes_with_fallback(
            Some(valid_token("stale")),
            move |session| {
                if let Ok(mut seen) = recorded.lock() {
                    seen.push(session.session_id.clone());
                }
                if session.session_id == "stale" {
                    Err(ProviderError::Request("session expired".to_owned()))
                } else {
                    Ok(vec![dummy_node(&session.session_id)])
                }
            },
            || Ok(valid_token("anonymous")),
        );
        let nodes = result.unwrap_or_else(|e| panic!("fallback load: {e}"));
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].id, "anonymous");
        let seen = attempts.lock().map_or_else(|_| Vec::new(), |v| v.clone());
        assert_eq!(seen, ["stale", "anonymous"]);
    }

    #[test]
    fn working_supplied_session_does_not_trigger_anonymous_login() {
        let anonymous_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&anonymous_calls);
        let result = load_nodes_with_fallback(
            Some(valid_token("saved")),
            |session| Ok(vec![dummy_node(&session.session_id)]),
            move || {
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(valid_token("anonymous"))
            },
        );
        let nodes = result.unwrap_or_else(|e| panic!("saved session load: {e}"));
        assert_eq!(nodes[0].id, "saved");
        assert_eq!(anonymous_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[test]
    fn anonymous_failure_after_stale_session_is_reported() {
        let result = load_nodes_with_fallback(
            Some(valid_token("stale")),
            |_session| Err(ProviderError::Request("expired".to_owned())),
            || Err(ProviderError::Request("anonymous login failed".to_owned())),
        );
        let error = result.err().unwrap_or_else(|| panic!("load should fail"));
        assert!(
            error.to_string().contains("anonymous login failed"),
            "{error}"
        );
    }

    struct NeverRespondingMegaSource {
        entered: mpsc::Sender<()>,
        release: Mutex<mpsc::Receiver<()>>,
    }

    impl MegaPublicLinkSource for NeverRespondingMegaSource {
        fn load_public_nodes(&self, _url: &str) -> Result<Vec<MegaPublicNode>, ProviderError> {
            let _ = self.entered.send(());
            if let Ok(receiver) = self.release.lock() {
                let _ = receiver.recv();
            }
            Ok(Vec::new())
        }
    }

    #[tokio::test]
    async fn mega_browse_cancellation_returns_immediately_for_unresponsive_transport() {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let provider = Arc::new(MegaPublicFolderProvider::with_loader(Arc::new(
            NeverRespondingMegaSource {
                entered: entered_tx,
                release: Mutex::new(release_rx),
            },
        )));
        let cancellation = CancellationToken::new();
        let context = CloudProviderLoadContext::default();
        let load_cancellation = cancellation.clone();
        let load = tokio::spawn(async move {
            provider
                .load(
                    &context,
                    "https://mega.nz/folder/share#key",
                    None,
                    &load_cancellation,
                )
                .await
        });

        let started = tokio::task::spawn_blocking(move || entered_rx.recv())
            .await
            .unwrap_or_else(|error| panic!("wait for fake transport: {error}"));
        assert!(started.is_ok(), "fake transport did not start");
        let began = std::time::Instant::now();
        cancellation.cancel();
        let result = tokio::time::timeout(Duration::from_secs(1), load)
            .await
            .unwrap_or_else(|_| panic!("MEGA browsing did not cancel within one second"))
            .unwrap_or_else(|error| panic!("MEGA browse task failed: {error}"));
        let _ = release_tx.send(());

        assert!(matches!(result, Err(ProviderError::Cancelled)));
        assert!(began.elapsed() < Duration::from_secs(1));
    }
}
