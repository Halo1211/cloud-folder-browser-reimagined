//! Offline ports of the C# provider tests listed in
//! `docs/rust-migration/test-inventory.md` (ProviderRegistryTests,
//! AllsyncAuthenticationServiceTests, AllsyncPortableProviderTests, the
//! provider parts of AccountAndProviderTests, and related provider audit
//! entries). Network access is a loopback server or wiremock only.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use cfb_accounts::{
    AesGcmSecretProtector, CloudAccountProfile, CloudAccountProvider, SecretError, SecretProtector,
    ShareCredentialCacheCodec,
};
use cfb_model::CloudFolder;
use cfb_providers::web_index;
use cfb_providers::{
    AllsyncAuthenticationService, AllsyncLoadResult, AllsyncPublicShareProvider, BoxFuture,
    CloudFolderProvider, CloudFolderProviderV2, CloudProviderCapabilities, CloudProviderDescriptor,
    CloudProviderExecutionMode, CloudProviderHost, CloudProviderLoadContext, CloudProviderRegistry,
    CloudProviderV2, CloudServiceType, CredentialBroker, CredentialKind, CredentialPrompt,
    Credentials, DropboxPublicFileProvider, GenericHttpFileProvider, GoogleDrivePublicFileProvider,
    H5AiIndexProvider, MegaPublicFolderProvider, MegaPublicLinkSource, MegaPublicNode,
    MegaPublicNodeKind, ProviderError, ProviderLoad, PublicFileProvider,
    TeraBoxPublicShareProvider, YandexPublicFolderProvider, is_exact_byte_count, is_within_root,
    parse_allsync_address, parse_size_to_bytes,
};
use tokio_util::sync::CancellationToken;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn token() -> CancellationToken {
    CancellationToken::new()
}

fn url(value: &str) -> Url {
    Url::parse(value).unwrap_or_else(|error| panic!("test URL should parse: {error}"))
}

// ---------------------------------------------------------------- loopback

#[derive(Debug, Clone)]
struct LoopbackRequest {
    method: String,
    target: String,
    headers: HashMap<String, String>,
}

impl LoopbackRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }
    fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or(&self.target)
    }
    fn query(&self) -> &str {
        self.target.split('?').nth(1).unwrap_or("")
    }
}

struct LoopbackResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl LoopbackResponse {
    fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.into(),
        }
    }
    fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }
    fn text(status: u16, body: &str) -> Self {
        Self::new(status, body.as_bytes().to_vec())
            .header("Content-Type", "text/html; charset=utf-8")
    }
}

struct LoopbackServer {
    base_url: String,
    requests: Arc<Mutex<Vec<LoopbackRequest>>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl LoopbackServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(&LoopbackRequest) -> LoopbackResponse + Send + Sync + 'static,
    {
        let listener =
            TcpListener::bind("127.0.0.1:0").unwrap_or_else(|e| panic!("bind loopback: {e}"));
        listener
            .set_nonblocking(true)
            .unwrap_or_else(|e| panic!("nonblocking: {e}"));
        let addr = listener
            .local_addr()
            .unwrap_or_else(|e| panic!("local addr: {e}"));
        let requests: Arc<Mutex<Vec<LoopbackRequest>>> = Arc::new(Mutex::new(Vec::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let handler = Arc::new(handler);
        let thread_requests = Arc::clone(&requests);
        let thread_shutdown = Arc::clone(&shutdown);
        let handle = std::thread::spawn(move || {
            while !thread_shutdown.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let request = read_request(&mut stream);
                        if let Some(req) = &request {
                            if let Ok(mut recorded) = thread_requests.lock() {
                                recorded.push(req.clone());
                            }
                            let response = handler(req);
                            let reason = match response.status {
                                200 => "OK",
                                201 => "Created",
                                204 => "No Content",
                                205 => "Reset Content",
                                206 => "Partial Content",
                                302 => "Found",
                                401 => "Unauthorized",
                                403 => "Forbidden",
                                404 => "Not Found",
                                500 => "Internal Server Error",
                                504 => "Gateway Timeout",
                                207 => "Multi-Status",
                                _ => "Status",
                            };
                            let mut head = format!(
                                "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                                response.status,
                                reason,
                                response.body.len()
                            );
                            for (name, value) in &response.headers {
                                head.push_str(&format!("{name}: {value}\r\n"));
                            }
                            head.push_str("\r\n");
                            let _ = stream.write_all(head.as_bytes());
                            let _ = stream.write_all(&response.body);
                            let _ = stream.flush();
                        }
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            base_url: format!("http://{addr}"),
            requests,
            shutdown,
            handle: Some(handle),
        }
    }

    fn url(&self, suffix: &str) -> Url {
        url(&format!(
            "{}/{}",
            self.base_url.trim_end_matches('/'),
            suffix.trim_start_matches('/')
        ))
    }

    fn request_count(&self) -> usize {
        self.requests.lock().map_or(0, |r| r.len())
    }

    fn recorded(&self) -> Vec<LoopbackRequest> {
        self.requests
            .lock()
            .map_or_else(|_| Vec::new(), |r| r.clone())
    }
}

impl Drop for LoopbackServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_request(stream: &mut std::net::TcpStream) -> Option<LoopbackRequest> {
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 4096];
    let header_end = loop {
        if let Some(pos) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(n) => {
                buffer.extend_from_slice(&chunk[..n]);
                if buffer.len() > 1_048_576 {
                    return None;
                }
            }
        }
    };
    let head = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
    let mut lines = head.lines();
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_owned();
    let target = parts.next()?.to_owned();
    let mut headers = HashMap::new();
    let mut content_length = 0_usize;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let key = name.trim().to_ascii_lowercase();
            let value = value.trim().to_owned();
            if key == "content-length" {
                content_length = value.parse().unwrap_or(0);
            }
            headers.insert(key, value);
        }
    }
    while buffer.len() < header_end + content_length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buffer.extend_from_slice(&chunk[..n]),
        }
    }
    Some(LoopbackRequest {
        method,
        target,
        headers,
    })
}

// ------------------------------------------------------------------- fakes

#[derive(Clone)]
struct RecordingBroker {
    passwords: Arc<Mutex<VecDeque<Option<String>>>>,
    requests: Arc<Mutex<Vec<CredentialPrompt>>>,
}

impl RecordingBroker {
    fn new(passwords: Vec<Option<String>>) -> Self {
        Self {
            passwords: Arc::new(Mutex::new(passwords.into())),
            requests: Arc::new(Mutex::new(Vec::new())),
        }
    }
    fn requests(&self) -> Vec<CredentialPrompt> {
        self.requests
            .lock()
            .map_or_else(|_| Vec::new(), |r| r.clone())
    }
}

impl CredentialBroker for RecordingBroker {
    fn request<'a>(
        &'a self,
        prompt: CredentialPrompt,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Option<Credentials>> {
        if let Ok(mut recorded) = self.requests.lock() {
            recorded.push(prompt);
        }
        let queue = Arc::clone(&self.passwords);
        Box::pin(async move {
            queue
                .lock()
                .ok()
                .and_then(|mut q| q.pop_front())
                .flatten()
                .map(|password| Credentials {
                    password,
                    remember: true,
                    ..Credentials::default()
                })
        })
    }
}

fn folder_named(name: &str) -> CloudFolder {
    let mut folder = CloudFolder::new(
        name,
        cfb_model::min_datetime(),
        cfb_model::min_datetime(),
        0,
    );
    folder.path = "/".to_owned();
    folder
}

// Registry test doubles ----------------------------------------------------

struct PortableV2Provider;
impl CloudProviderDescriptor for PortableV2Provider {
    fn id(&self) -> &str {
        "portable-test"
    }
    fn display_name(&self) -> &str {
        "Portable test"
    }
    fn service_type(&self) -> CloudServiceType {
        CloudServiceType::Other
    }
    fn capabilities(&self) -> CloudProviderCapabilities {
        CloudProviderCapabilities::BROWSE
    }
    fn can_handle(&self, uri: &Url) -> bool {
        uri.host_str() == Some("portable.example")
    }
}
impl CloudProviderV2 for PortableV2Provider {}
impl CloudFolderProviderV2 for PortableV2Provider {
    fn load<'a>(
        &'a self,
        _context: &'a CloudProviderLoadContext,
        _url: &'a str,
        _progress: Option<cfb_providers::ProgressCallback>,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>> {
        Box::pin(async move { Ok(ProviderLoad::new(folder_named("portable"))) })
    }
}

struct LegacyV1Provider;
impl CloudProviderDescriptor for LegacyV1Provider {
    fn id(&self) -> &str {
        "legacy-test"
    }
    fn display_name(&self) -> &str {
        "Legacy test"
    }
    fn service_type(&self) -> CloudServiceType {
        CloudServiceType::Other
    }
    fn capabilities(&self) -> CloudProviderCapabilities {
        CloudProviderCapabilities::BROWSE
    }
    fn contract_version(&self) -> i32 {
        1
    }
    fn can_handle(&self, uri: &Url) -> bool {
        uri.host_str() == Some("legacy.example")
    }
}
impl CloudFolderProvider for LegacyV1Provider {
    fn load<'a>(
        &'a self,
        _url: &'a str,
        _progress: Option<cfb_providers::ProgressCallback>,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>> {
        Box::pin(async move { Ok(ProviderLoad::new(folder_named("legacy"))) })
    }
}

struct FutureProvider;
impl CloudProviderDescriptor for FutureProvider {
    fn id(&self) -> &str {
        "future-test"
    }
    fn display_name(&self) -> &str {
        "Future test"
    }
    fn service_type(&self) -> CloudServiceType {
        CloudServiceType::Other
    }
    fn capabilities(&self) -> CloudProviderCapabilities {
        CloudProviderCapabilities::NONE
    }
    fn contract_version(&self) -> i32 {
        99
    }
    fn can_handle(&self, _uri: &Url) -> bool {
        false
    }
}
impl CloudProviderV2 for FutureProvider {}
impl CloudFolderProviderV2 for FutureProvider {
    fn load<'a>(
        &'a self,
        _context: &'a CloudProviderLoadContext,
        _url: &'a str,
        _progress: Option<cfb_providers::ProgressCallback>,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>> {
        Box::pin(async move {
            Err(ProviderError::not_supported(
                "future provider has no loader",
            ))
        })
    }
}

struct RecordingHost {
    provider_id: Arc<Mutex<Option<String>>>,
}
impl CloudProviderHost for RecordingHost {
    fn load_host_integrated<'a>(
        &'a self,
        provider_id: &'a str,
        _url: &'a str,
        _progress: Option<cfb_providers::ProgressCallback>,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>> {
        if let Ok(mut slot) = self.provider_id.lock() {
            *slot = Some(provider_id.to_owned());
        }
        Box::pin(async move { Ok(ProviderLoad::new(folder_named("host"))) })
    }
}

struct MatcherProvider {
    id: &'static str,
    should_throw: bool,
}
impl CloudProviderDescriptor for MatcherProvider {
    fn id(&self) -> &str {
        self.id
    }
    fn display_name(&self) -> &str {
        self.id
    }
    fn service_type(&self) -> CloudServiceType {
        CloudServiceType::Other
    }
    fn capabilities(&self) -> CloudProviderCapabilities {
        CloudProviderCapabilities::BROWSE
    }
    fn can_handle(&self, uri: &Url) -> bool {
        if self.should_throw {
            panic!("plugin matcher failed");
        }
        uri.host_str() == Some("example.com")
    }
}

// ------------------------------------------------------- ProviderRegistryTests

#[test]
fn resolve_recognizes_builtin_providers() {
    let registry = CloudProviderRegistry::create_default();
    for (input, expected) in [
        ("https://mega.nz/folder/abc#key", CloudServiceType::Mega),
        (
            "https://example.allsync.com/s/key",
            CloudServiceType::Allsync,
        ),
        ("https://efss.qloud.example/s/key", CloudServiceType::QCloud),
        ("https://yadi.sk/d/example", CloudServiceType::Yadisk),
        (
            "https://www.terabox.com/s/example",
            CloudServiceType::TeraBox,
        ),
        (
            "https://mediafire.com/file/example",
            CloudServiceType::Other,
        ),
        (
            "https://www.dropbox.com/s/example/file.zip",
            CloudServiceType::Dropbox,
        ),
        (
            "https://drive.google.com/file/d/abc/view",
            CloudServiceType::GoogleDrive,
        ),
        (
            "https://www.1024terabox.com/s/1example",
            CloudServiceType::TeraBox,
        ),
    ] {
        let resolved = registry.resolve(input);
        assert_eq!(
            resolved.as_ref().map(|p| p.service_type()),
            Some(expected),
            "unexpected provider for {input}"
        );
    }
}

#[test]
fn resolve_unsupported_scheme_returns_none() {
    let registry = CloudProviderRegistry::create_default();
    assert!(registry.resolve("ftp://example.com/files").is_none());
    assert!(registry.resolve("file.bin").is_none());
}

#[test]
fn qloud_provider_does_not_match_partial_host_label() {
    let registry = CloudProviderRegistry::create_default();
    let resolved = registry.resolve("https://notqloud.example/s/key");
    assert_eq!(
        resolved.as_ref().map(|p| p.id().to_owned()),
        Some("generic-http".to_owned())
    );
    assert_eq!(
        resolved.map(|p| p.service_type()),
        Some(CloudServiceType::Other)
    );
}

#[tokio::test]
async fn load_runs_portable_v2_provider_through_registry() {
    let registry = CloudProviderRegistry::new();
    registry
        .register_v2_folder(Arc::new(PortableV2Provider))
        .unwrap_or_else(|e| panic!("register portable: {e}"));
    let loaded = registry
        .load_portable_async("https://portable.example/share", None, &token())
        .await
        .unwrap_or_else(|e| panic!("load portable: {e}"));
    assert_eq!(loaded.folder.name, "portable");
}

#[tokio::test]
async fn load_keeps_v1_providers_compatible() {
    let registry = CloudProviderRegistry::new();
    registry
        .register_v1_folder(Arc::new(LegacyV1Provider))
        .unwrap_or_else(|e| panic!("register legacy: {e}"));
    let host = Arc::new(RecordingHost {
        provider_id: Arc::new(Mutex::new(None)),
    });
    let context = CloudProviderLoadContext::with_host(host);
    let loaded = registry
        .load_async("https://legacy.example/share", &context, None, &token())
        .await
        .unwrap_or_else(|e| panic!("load legacy: {e}"));
    assert_eq!(loaded.folder.name, "legacy");
}

#[tokio::test]
async fn load_portable_rejects_host_integrated_provider_clearly() {
    let registry = CloudProviderRegistry::create_default();
    let error = registry
        .load_portable_async("https://efss.qloud.example/s/example", None, &token())
        .await
        .err()
        .unwrap_or_else(|| panic!("host-integrated load should fail"));
    assert!(
        error.to_string().contains("requires an application host"),
        "unexpected error: {error}"
    );
}

#[test]
fn register_rejects_unsupported_contract_version() {
    let registry = CloudProviderRegistry::new();
    let error = registry
        .register_v2_folder(Arc::new(FutureProvider))
        .err()
        .unwrap_or_else(|| panic!("future provider should be rejected"));
    assert!(
        error.to_string().contains("contract v99"),
        "unexpected error: {error}"
    );
}

#[test]
fn builtins_expose_unique_v2_health_and_resolver_metadata() {
    let registry = CloudProviderRegistry::create_default();
    let providers = registry.providers();
    let mut ids: Vec<String> = providers
        .iter()
        .map(|p| p.id().to_ascii_lowercase())
        .collect();
    ids.sort();
    let unique: std::collections::HashSet<&String> = ids.iter().collect();
    assert_eq!(
        providers.len(),
        unique.len(),
        "provider ids must be unique: {ids:?}"
    );

    let health = registry.get_health_definitions();
    assert!(
        health.iter().any(|h| h.route_key == "Mega"),
        "Mega health missing"
    );
    assert!(
        health.iter().any(|h| h.route_key == "TorBox"),
        "TorBox health missing"
    );

    let profile = CloudAccountProfile {
        provider: CloudAccountProvider::REAL_DEBRID,
        display_name: "test".to_owned(),
        secret: "not-used".to_owned(),
        ..CloudAccountProfile::default()
    };
    assert!(registry.create_link_resolver(&profile).is_some());
    assert!(registry.supports_link_resolver(CloudAccountProvider::REAL_DEBRID));
}

#[test]
fn builtins_declare_their_execution_boundary() {
    let registry = CloudProviderRegistry::create_default();
    let providers = registry.providers();
    for (id, expected) in [
        ("yandex", CloudProviderExecutionMode::Portable),
        ("h5ai", CloudProviderExecutionMode::Portable),
        ("thetrove", CloudProviderExecutionMode::Portable),
        ("mega", CloudProviderExecutionMode::Portable),
        ("allsync", CloudProviderExecutionMode::Portable),
        ("qloud", CloudProviderExecutionMode::HostIntegrated),
    ] {
        let provider = providers
            .iter()
            .find(|p| p.id() == id)
            .unwrap_or_else(|| panic!("provider {id} missing"));
        assert_eq!(provider.execution_mode(), expected, "mode for {id}");
    }
}

#[test]
fn registry_continues_after_broken_plugin_matcher() {
    let registry = CloudProviderRegistry::new();
    registry
        .register_descriptor(Arc::new(MatcherProvider {
            id: "working",
            should_throw: false,
        }))
        .unwrap_or_else(|e| panic!("register working: {e}"));
    registry
        .register_descriptor(Arc::new(MatcherProvider {
            id: "broken",
            should_throw: true,
        }))
        .unwrap_or_else(|e| panic!("register broken: {e}"));
    // Registration inserts newest first, so the broken matcher runs first and
    // its panic must be swallowed like the C# catch block.
    let resolved = registry.resolve("https://example.com/file");
    assert_eq!(
        resolved.map(|p| p.id().to_owned()),
        Some("working".to_owned())
    );
}

// ------------------------------------------------------------- WebIndex utils

#[test]
fn web_index_size_parser_handles_decimal_and_binary_units() {
    for (value, expected) in [
        ("1 KB", 1000),
        ("1 KiB", 1024),
        ("1.5 MiB", 1_572_864),
        ("unknown", -1),
    ] {
        assert_eq!(parse_size_to_bytes(value), expected, "size {value}");
    }
}

#[test]
fn web_index_unknown_size_units_remain_unknown() {
    for value in ["12 bananas", "100 %", "1 XB"] {
        assert_eq!(parse_size_to_bytes(value), -1, "size {value}");
        assert!(!is_exact_byte_count(value), "exact {value}");
    }
}

#[test]
fn web_index_exact_large_byte_counts_do_not_lose_precision() {
    assert_eq!(
        parse_size_to_bytes("9007199254740993 B"),
        9_007_199_254_740_993
    );
    assert_eq!(parse_size_to_bytes("9223372036854775807"), i64::MAX);
    assert!(is_exact_byte_count("1234 B"));
    assert!(is_exact_byte_count("1234"));
    assert!(!is_exact_byte_count("1.2 MB"));
    assert!(!is_exact_byte_count("2 KiB"));
}

#[test]
fn web_index_rejects_ambiguous_escaped_traversal() {
    let root = url("https://host.example/root/");
    for candidate in [
        "https://host.example/root/%2e%2e/private.bin",
        "https://host.example/root/%252e%252e/private.bin",
        "https://host.example/root/sub%2f..%2fprivate.bin",
        "https://host.example/root/sub%5c..%5cprivate.bin",
    ] {
        assert!(
            !is_within_root(&root, &url(candidate)),
            "traversal accepted: {candidate}"
        );
    }
    assert!(is_within_root(
        &root,
        &url("https://host.example/root/a%20b.bin")
    ));
}

#[test]
fn web_index_root_path_comparison_preserves_remote_case() {
    let root = url("https://host.example/Library/");
    assert!(!is_within_root(
        &root,
        &url("https://host.example/library/private.bin")
    ));
    assert!(is_within_root(
        &root,
        &url("https://HOST.example/Library/file.bin")
    ));
    assert!(web_index::is_within_root(
        &root,
        &url("https://host.example/Library/file.bin")
    ));
}

// --------------------------------------------------------------- H5Ai provider

const H5AI_ROOT: &str = "<html><body><table>\
<tr><td><img alt=\"folder\"></td><td><a href=\"nested/\">nested</a></td><td>2026-01-01</td><td>-</td></tr>\
<tr><td><img alt=\"file\"></td><td><a href=\"root.bin\">root.bin</a></td><td>2026-01-02</td><td>1 KB</td></tr>\
</table></body></html>";
const H5AI_NESTED: &str = "<html><body><table>\
<tr><td><img alt=\"file\"></td><td><a href=\"child.bin\">child.bin</a></td><td>2026-01-03</td><td>2 KiB</td></tr>\
</table></body></html>";

#[tokio::test]
async fn h5ai_provider_parses_nested_index_without_main_form() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/h5ailink/nested/"))
        .respond_with(ResponseTemplate::new(200).set_body_string(H5AI_NESTED))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/h5ailink/"))
        .respond_with(ResponseTemplate::new(200).set_body_string(H5AI_ROOT))
        .mount(&server)
        .await;
    let provider = H5AiIndexProvider::with_http_client(reqwest::Client::new());
    let loaded = provider
        .load(
            &CloudProviderLoadContext::default(),
            &format!("{}/h5ailink/", server.uri()),
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("h5ai load: {e}"));
    let root = loaded.folder;
    assert_eq!(root.files.len(), 1);
    assert_eq!(root.files[0].name, "root.bin");
    assert_eq!(root.files[0].size, 1000);
    assert_eq!(root.subfolders.len(), 1);
    let nested = root.subfolders[0].clone();
    assert_eq!(nested.files.len(), 1);
    assert_eq!(nested.files[0].size, 2048);
    assert_eq!(nested.files[0].path, "/nested/child.bin");
    let requests = server.received_requests().await.unwrap_or_default();
    assert_eq!(requests.len(), 2);
}

#[tokio::test]
async fn h5ai_root_link_without_trailing_slash_still_lists_nested_files() {
    let server = LoopbackServer::start(|req: &LoopbackRequest| {
        if req.path() == "/h5ailink/nested/" {
            LoopbackResponse::text(200, H5AI_NESTED)
        } else if req.path() == "/h5ailink" {
            LoopbackResponse::text(200, H5AI_ROOT)
        } else {
            LoopbackResponse::text(404, "<html><body><table></table></body></html>")
        }
    });
    let provider = H5AiIndexProvider::with_http_client(reqwest::Client::new());
    // A pasted h5ai link commonly has no trailing slash. Relative hrefs
    // on that page must still resolve under the index root instead of
    // being dropped as outside it.
    let loaded = provider
        .load(
            &CloudProviderLoadContext::default(),
            server.url("h5ailink").as_ref(),
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("h5ai load: {e}"));
    let root = loaded.folder;
    assert_eq!(root.files.len(), 1, "root file resolved: {:?}", root.files);
    assert_eq!(root.files[0].name, "root.bin");
    assert_eq!(root.subfolders.len(), 1, "nested folder resolved");
    assert_eq!(root.subfolders[0].files.len(), 1);
    assert_eq!(root.subfolders[0].files[0].name, "child.bin");
    assert_eq!(root.subfolders[0].files[0].path, "/nested/child.bin");
}

#[tokio::test]
async fn h5ai_skips_malformed_link_and_keeps_valid_files() {
    let html = "<html><body><table>\
        <tr><td><img alt=\"file\"></td><td><a href=\"http://[\">broken.bin</a></td><td>2026-01-01</td><td>1 KB</td></tr>\
        <tr><td><img alt=\"file\"></td><td><a href=\"good.bin\">good.bin</a></td><td>2026-01-01</td><td>2 KB</td></tr>\
        </table></body></html>";
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/h5ailink/"))
        .respond_with(ResponseTemplate::new(200).set_body_string(html))
        .mount(&server)
        .await;
    let provider = H5AiIndexProvider::with_http_client(reqwest::Client::new());
    let loaded = provider
        .load(
            &CloudProviderLoadContext::default(),
            &format!("{}/h5ailink/", server.uri()),
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("h5ai load: {e}"));
    assert_eq!(loaded.folder.files.len(), 1);
    assert_eq!(loaded.folder.files[0].name, "good.bin");
}

#[tokio::test]
async fn h5ai_parses_anchor_text_once_and_ignores_quoted_gt_and_non_anchor_tags() {
    let html = "<html><body><table>\
        <tr><td><img alt=\"file\"></td><td><a title=\"a>b.bin\" href=\"b.bin\">b.bin</a></td><td>2026-01-01</td><td>1 KB</td></tr>\
        <tr><td><img alt=\"file\"></td><td><abbr title=\"x\">x</abbr><a href=\"real.bin\">real.bin</a></td><td>2026-01-01</td><td>1 KB</td></tr>\
        <tr><td><img alt=\"file\"></td><td><a href=\"amp.bin\">&amp;amp;.bin</a></td><td>2026-01-01</td><td>1 KB</td></tr>\
        </table></body></html>";
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/h5ailink/"))
        .respond_with(ResponseTemplate::new(200).set_body_string(html))
        .mount(&server)
        .await;
    let provider = H5AiIndexProvider::with_http_client(reqwest::Client::new());
    let loaded = provider
        .load(
            &CloudProviderLoadContext::default(),
            &format!("{}/h5ailink/", server.uri()),
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("h5ai load: {e}"));
    let names: Vec<&str> = loaded
        .folder
        .files
        .iter()
        .map(|file| file.name.as_str())
        .collect();
    // The title with `>` must not truncate the tag, `<abbr>` is not an anchor,
    // and the anchor text is decoded exactly once.
    assert_eq!(names, ["a>b.bin", "real.bin", "&amp;.bin"]);
}

#[tokio::test]
async fn web_index_loads_folders_differing_only_by_case() {
    let html = "<html><body><table>\
        <tr><td><img alt=\"folder\"></td><td><a href=\"A/\">A</a></td><td>2026-01-01</td><td>-</td></tr>\
        <tr><td><img alt=\"folder\"></td><td><a href=\"a/\">a</a></td><td>2026-01-01</td><td>-</td></tr>\
        </table></body></html>";
    let server = LoopbackServer::start(|req: &LoopbackRequest| {
        if req.path() == "/h5ailink/" {
            LoopbackResponse::text(200, html)
        } else {
            LoopbackResponse::text(200, "<html><body><table></table></body></html>")
        }
    });
    let provider = H5AiIndexProvider::with_http_client(reqwest::Client::new());
    let loaded = provider
        .load(
            &CloudProviderLoadContext::default(),
            server.url("h5ailink/").as_ref(),
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("h5ai load: {e}"));
    assert_eq!(loaded.folder.subfolders.len(), 2);
    assert_eq!(server.request_count(), 3);
}

#[tokio::test]
async fn web_index_only_byte_counts_are_exact() {
    for (size, exact) in [
        ("1.2 MB", false),
        ("2 KiB", false),
        ("1234 B", true),
        ("1234", true),
    ] {
        let html = format!(
            "<html><body><table><tr><td><img alt='file'/></td><td><a href='file.bin'>file.bin</a></td><td></td><td>{size}</td></tr></table></body></html>"
        );
        let server =
            LoopbackServer::start(move |_req: &LoopbackRequest| LoopbackResponse::text(200, &html));
        let provider = H5AiIndexProvider::with_http_client(reqwest::Client::new());
        let loaded = provider
            .load(
                &CloudProviderLoadContext::default(),
                server.url("h5ailink/").as_ref(),
                None,
                &token(),
            )
            .await
            .unwrap_or_else(|e| panic!("h5ai load: {e}"));
        assert_eq!(loaded.folder.files[0].has_known_size, exact, "size {size}");
    }
}

// ---------------------------------------------- AllsyncAuthenticationServiceTests

fn auth_service(
    saved_password: &str,
    load: Arc<dyn Fn(&str) -> i32 + Send + Sync>,
) -> AllsyncAuthenticationService {
    let saved = saved_password.to_owned();
    AllsyncAuthenticationService::new(
        Arc::new(|_url: String, _only: bool| Box::pin(async move { Ok(true) })),
        {
            let load = Arc::clone(&load);
            Arc::new(move |_share: String, password: String, _progress| {
                let load = Arc::clone(&load);
                Box::pin(async move { Ok(load(&password)) })
            })
        },
        Arc::new(|| "share-id".to_owned()),
        Arc::new(move || saved.clone()),
        None,
    )
}

#[tokio::test]
async fn rejected_saved_password_is_challenged_and_retried_outside_the_ui() {
    let loaded: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let loaded_clone = Arc::clone(&loaded);
    let service = auth_service(
        "stale-password",
        Arc::new(move |password: &str| {
            if let Ok(mut v) = loaded_clone.lock() {
                v.push(password.to_owned());
            }
            if password == "correct-password" {
                200
            } else {
                401
            }
        }),
    );
    let broker = RecordingBroker::new(vec![Some("correct-password".to_owned())]);
    let result = service
        .load_async(
            "https://example.allsync.com/s/share",
            false,
            &broker,
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("auth load: {e}"));
    assert!(result.success);
    let passwords = loaded.lock().map_or_else(|_| Vec::new(), |v| v.clone());
    assert_eq!(passwords, ["stale-password", "correct-password"]);
    let requests = broker.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].share, "share-id");
    assert_eq!(requests[0].kind, CredentialKind::Password);
    assert_eq!(requests[0].attempt, 1);
    assert!(requests[0].saved_credential_rejected);
}

#[tokio::test]
async fn repeated_unauthorized_responses_request_another_credential() {
    let service = auth_service(
        "",
        Arc::new(|password: &str| if password == "correct" { 200 } else { 401 }),
    );
    let broker = RecordingBroker::new(vec![Some("wrong".to_owned()), Some("correct".to_owned())]);
    let result = service
        .load_async(
            "https://example.allsync.com/s/share",
            false,
            &broker,
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("auth load: {e}"));
    assert!(result.success);
    let requests = broker.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests.iter().map(|r| r.attempt).collect::<Vec<_>>(),
        [1, 2]
    );
    assert!(requests.iter().all(|r| !r.saved_credential_rejected));
}

#[tokio::test]
async fn cancelled_credential_challenge_stops_without_another_request() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let calls_clone = Arc::clone(&calls);
    let service = auth_service(
        "",
        Arc::new(move |_password: &str| {
            calls_clone.fetch_add(1, Ordering::SeqCst);
            401
        }),
    );
    let broker = RecordingBroker::new(vec![None]);
    let result: AllsyncLoadResult = service
        .load_async(
            "https://example.allsync.com/s/share",
            false,
            &broker,
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("auth load: {e}"));
    assert!(!result.success);
    assert!(result.cancelled);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn superseding_share_load_interrupts_an_in_flight_credential_challenge() {
    struct PendingBroker {
        started: tokio::sync::Notify,
    }

    impl CredentialBroker for PendingBroker {
        fn request<'a>(
            &'a self,
            _prompt: CredentialPrompt,
            cancellation: &'a CancellationToken,
        ) -> BoxFuture<'a, Option<Credentials>> {
            self.started.notify_one();
            Box::pin(async move {
                cancellation.cancelled().await;
                None
            })
        }
    }

    let service = auth_service("", Arc::new(|_| 401));
    let broker = PendingBroker {
        started: tokio::sync::Notify::new(),
    };
    let cancellation = token();
    let load = service.load_async(
        "https://example.allsync.com/s/share",
        false,
        &broker,
        None,
        &cancellation,
    );
    tokio::pin!(load);
    tokio::select! {
        _ = broker.started.notified() => {}
        result = &mut load => panic!("credential request completed before cancellation: {result:?}"),
    }

    cancellation.cancel();

    let result = tokio::time::timeout(std::time::Duration::from_secs(1), &mut load).await;
    assert!(matches!(result, Ok(Err(ProviderError::Cancelled))));
}

#[tokio::test]
async fn provider_status_is_mapped_without_a_winforms_dependency() {
    for (status, expected) in [
        (403, "Forbidden"),
        (500, "Server Error"),
        (504, "Connection Timeout"),
    ] {
        let service = auth_service("", Arc::new(move |_password: &str| status));
        let result = service
            .load_async(
                "https://example.allsync.com/s/share",
                false,
                &RecordingBroker::new(vec![]),
                None,
                &token(),
            )
            .await
            .unwrap_or_else(|e| panic!("auth load: {e}"));
        assert!(!result.success);
        let message = result.error_message.clone().unwrap_or_default();
        assert!(
            message.contains(expected),
            "status {status} message: {message}"
        );
    }
}

// ------------------------------------------------ AllsyncPortableProviderTests

const ALLSYNC_XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:multistatus xmlns:d="DAV:">
  <d:response>
    <d:href>/public.php/webdav/Library/</d:href>
    <d:propstat><d:prop>
      <d:displayname>Library</d:displayname>
      <d:resourcetype><d:collection /></d:resourcetype>
    </d:prop></d:propstat>
  </d:response>
  <d:response>
    <d:href>/public.php/webdav/Library/manual.pdf</d:href>
    <d:propstat><d:prop>
      <d:displayname>manual.pdf</d:displayname>
      <d:getcontentlength>1234</d:getcontentlength>
      <d:getlastmodified>Mon, 31 Aug 2026 10:00:00 GMT</d:getlastmodified>
      <d:resourcetype />
    </d:prop></d:propstat>
  </d:response>
</d:multistatus>"#;

type SavedPasswordSnapshot = Arc<Mutex<Option<BTreeMap<String, String>>>>;

fn allsync_provider(
    passwords: BTreeMap<String, String>,
) -> (AllsyncPublicShareProvider, SavedPasswordSnapshot) {
    let saved: SavedPasswordSnapshot = Arc::new(Mutex::new(None));
    let saved_clone = Arc::clone(&saved);
    let provider = AllsyncPublicShareProvider::with_password_store(
        Arc::new(move || passwords.clone()),
        Arc::new(move |values: &BTreeMap<String, String>| {
            if let Ok(mut slot) = saved_clone.lock() {
                *slot = Some(values.clone());
            }
            Ok(())
        }),
    );
    (provider, saved)
}

#[tokio::test]
async fn portable_provider_challenges_for_password_and_builds_tree_without_main_form() {
    let server = LoopbackServer::start(|req: &LoopbackRequest| {
        if req.header("authorization") == Some("Basic c2hhcmUtaWQ6Y29ycmVjdC1wYXNzd29yZA==") {
            LoopbackResponse::new(207, ALLSYNC_XML.as_bytes().to_vec())
                .header("Content-Type", "application/xml; charset=utf-8")
        } else {
            LoopbackResponse::new(401, Vec::new())
        }
    });
    let (provider, _saved) = allsync_provider(BTreeMap::new());
    let broker = RecordingBroker::new(vec![Some("correct-password".to_owned())]);
    let context =
        CloudProviderLoadContext::default().with_credential_broker(Arc::new(broker.clone()));
    let loaded = provider
        .load(&context, server.url("s/share-id").as_ref(), None, &token())
        .await
        .unwrap_or_else(|e| panic!("allsync load: {e}"));
    assert_eq!(loaded.folder.name, "share-id");
    assert_eq!(loaded.folder.subfolders.len(), 1);
    let library = loaded.folder.subfolders[0].clone();
    assert_eq!(library.files.len(), 1);
    assert_eq!(library.files[0].name, "manual.pdf");
    assert_eq!(library.files[0].size, 1234);
    let public_url = loaded.folder.subfolders[0].files[0]
        .public_url
        .clone()
        .unwrap_or_default();
    assert!(
        public_url.contains("/s/share-id/download?path="),
        "public_url: {public_url}"
    );
    assert_eq!(broker.requests().len(), 1);
    assert_eq!(broker.requests()[0].share, "share-id");
    assert_eq!(server.request_count(), 2);
}

#[tokio::test]
async fn portable_provider_preserves_paths_and_unknown_size() {
    for (query, href, expected_path, include_size) in [
        ("/", "/public.php/webdav/a+b.bin", "/a+b.bin", false),
        (
            "/?path=%2FLibrary%2BA",
            "/public.php/webdav/Library+A/file.bin",
            "/Library+A/file.bin",
            false,
        ),
        ("/", "/public.php/webdav/file.bin", "/file.bin", true),
        ("/", "/public.php/webdav/file.bin", "/file.bin", false),
    ] {
        let size = if include_size {
            "<d:getcontentlength>0</d:getcontentlength>"
        } else {
            ""
        };
        let xml = format!(
            "<d:multistatus xmlns:d=\"DAV:\"><d:response><d:href>{href}</d:href><d:propstat><d:prop>{size}<d:resourcetype /></d:prop></d:propstat></d:response></d:multistatus>"
        );
        let server = LoopbackServer::start(move |_req: &LoopbackRequest| {
            LoopbackResponse::new(207, xml.clone().into_bytes())
                .header("Content-Type", "application/xml")
        });
        let (provider, _saved) = allsync_provider(BTreeMap::new());
        let url_with_query = if query == "/" {
            server.url("s/share-id").to_string()
        } else {
            format!("{}{}", server.url("s/share-id"), query)
        };
        let loaded = provider
            .load(
                &CloudProviderLoadContext::default(),
                &url_with_query,
                None,
                &token(),
            )
            .await
            .unwrap_or_else(|e| panic!("allsync load: {e}"));
        let files = loaded.folder.get_flat_files_list();
        assert_eq!(files.len(), 1, "case {query} {href}");
        assert_eq!(files[0].path, expected_path, "case {query} {href}");
        assert_eq!(files[0].has_known_size, include_size, "case {query} {href}");
    }
}

#[tokio::test]
async fn allsync_uses_only_credentials_scoped_to_source() {
    let xml = "<d:multistatus xmlns:d=\"DAV:\"><d:response><d:href>/public.php/webdav/file.bin</d:href><d:propstat><d:prop><d:getcontentlength>1</d:getcontentlength></d:prop></d:propstat></d:response></d:multistatus>";
    for scoped in [true, false] {
        let server = LoopbackServer::start(|_req: &LoopbackRequest| {
            LoopbackResponse::new(207, xml.as_bytes().to_vec())
                .header("Content-Type", "application/xml")
        });
        let source = server.url("s/share");
        let key = if scoped {
            ShareCredentialCacheCodec::scope_key(&source, "share")
        } else {
            "share".to_owned()
        };
        let passwords = BTreeMap::from([(key, "fixture-password".to_owned())]);
        let (provider, saved) = allsync_provider(passwords);
        let loaded = provider
            .load(
                &CloudProviderLoadContext::default(),
                source.as_ref(),
                None,
                &token(),
            )
            .await
            .unwrap_or_else(|e| panic!("allsync load: {e}"));
        let requests = server.recorded();
        assert_eq!(requests.len(), 1);
        let expected = if scoped {
            "Basic c2hhcmU6Zml4dHVyZS1wYXNzd29yZA=="
        } else {
            "Basic c2hhcmU6bnVsbA=="
        };
        assert_eq!(
            requests[0].header("authorization"),
            Some(expected),
            "scoped={scoped}"
        );
        if scoped {
            let saved_map = saved.lock().map_or_else(|_| None, |slot| slot.clone());
            let scope = ShareCredentialCacheCodec::scope_key(&source, "share");
            assert_eq!(
                saved_map.and_then(|m| m.get(&scope).cloned()),
                Some("fixture-password".to_owned())
            );
        }
        let _ = loaded;
    }
}

#[tokio::test]
async fn allsync_encrypted_password_store_round_trips_without_plaintext() {
    let server = LoopbackServer::start(|_req: &LoopbackRequest| {
        LoopbackResponse::new(207, b"<d:multistatus xmlns:d='DAV:'/>".to_vec())
    });
    let source = server.url("s/share");
    let scope = ShareCredentialCacheCodec::scope_key(&source, "share");
    let values = BTreeMap::from([(scope, "encrypted-fixture-password".to_owned())]);
    let protector: Arc<dyn SecretProtector> = Arc::new(
        AesGcmSecretProtector::new(&[8_u8; 32])
            .unwrap_or_else(|error| panic!("test protector: {error}")),
    );
    let codec = ShareCredentialCacheCodec::new(protector);
    let stored = codec
        .serialize(&values)
        .unwrap_or_else(|error| panic!("serialize cache: {error}"));
    let stored_cell = Arc::new(Mutex::new(Some(stored)));
    let load_cell = Arc::clone(&stored_cell);
    let save_cell = Arc::clone(&stored_cell);
    let provider = AllsyncPublicShareProvider::with_encrypted_password_store(
        codec,
        Arc::new(move || load_cell.lock().ok().and_then(|value| value.clone())),
        Arc::new(move |value| {
            if let Ok(mut stored) = save_cell.lock() {
                *stored = Some(value);
            }
        }),
    );
    let loaded = provider
        .load(
            &CloudProviderLoadContext::default(),
            source.as_ref(),
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|error| panic!("load encrypted cache: {error}"));
    assert!(loaded.folder.files.is_empty());
    let serialized = stored_cell
        .lock()
        .ok()
        .and_then(|value| value.clone())
        .unwrap_or_default();
    assert!(ShareCredentialCacheCodec::is_protected(&serialized));
    assert!(!serialized.contains("encrypted-fixture-password"));
    assert_eq!(
        server.recorded()[0].header("authorization"),
        Some("Basic c2hhcmU6ZW5jcnlwdGVkLWZpeHR1cmUtcGFzc3dvcmQ=")
    );
    assert_eq!(server.recorded()[0].method, "PROPFIND");
}

#[tokio::test]
async fn allsync_accepts_absolute_same_origin_dav_hrefs() {
    for absolute in [false, true] {
        let server = LoopbackServer::start(move |req: &LoopbackRequest| {
            let href = if absolute {
                let host = req.header("host").unwrap_or("127.0.0.1");
                format!("http://{host}/public.php/webdav/file.bin")
            } else {
                "/public.php/webdav/file.bin".to_owned()
            };
            let xml = format!(
                "<d:multistatus xmlns:d=\"DAV:\"><d:response><d:href>{href}</d:href><d:propstat><d:prop><d:getcontentlength>1</d:getcontentlength></d:prop></d:propstat></d:response></d:multistatus>"
            );
            LoopbackResponse::new(207, xml.into_bytes()).header("Content-Type", "application/xml")
        });
        let (provider, _saved) = allsync_provider(BTreeMap::new());
        let loaded = provider
            .load(
                &CloudProviderLoadContext::default(),
                server.url("s/share").as_ref(),
                None,
                &token(),
            )
            .await
            .unwrap_or_else(|e| panic!("allsync load: {e}"));
        assert_eq!(loaded.folder.files.len(), 1, "absolute={absolute}");
        assert_eq!(
            loaded.folder.files[0].path, "/file.bin",
            "absolute={absolute}"
        );
    }
}

#[tokio::test]
async fn allsync_empty_share_loads_an_empty_root() {
    let server = LoopbackServer::start(|_req: &LoopbackRequest| {
        LoopbackResponse::new(207, b"<d:multistatus xmlns:d='DAV:'/>".to_vec())
            .header("Content-Type", "application/xml")
    });
    let (provider, _saved) = allsync_provider(BTreeMap::new());
    let loaded = provider
        .load(
            &CloudProviderLoadContext::default(),
            server.url("s/share").as_ref(),
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("allsync load: {e}"));
    assert!(loaded.folder.files.is_empty());
    assert!(loaded.folder.subfolders.is_empty());
}

#[tokio::test]
async fn allsync_returns_authenticated_download_context_without_serializing_secrets() {
    let xml = "<d:multistatus xmlns:d='DAV:'><d:response><d:href>/public.php/webdav/file.bin</d:href><d:propstat><d:prop/></d:propstat></d:response></d:multistatus>";
    let server = LoopbackServer::start(|_req: &LoopbackRequest| {
        LoopbackResponse::new(207, xml.as_bytes().to_vec())
            .header("Content-Type", "application/xml")
    });
    let source = server.url("s/share");
    let passwords = BTreeMap::from([(
        ShareCredentialCacheCodec::scope_key(&source, "share"),
        "fixture-password".to_owned(),
    )]);
    let (provider, _saved) = allsync_provider(passwords);
    let loaded = provider
        .load(
            &CloudProviderLoadContext::default(),
            source.as_ref(),
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("allsync load: {e}"));
    let credential = loaded
        .download_credential
        .clone()
        .unwrap_or_else(|| panic!("credential missing"));
    assert_eq!(credential.username, "share");
    assert_eq!(credential.password, "fixture-password");
    let serialized = serde_json::to_string(&loaded.folder).unwrap_or_default();
    assert!(
        !serialized.contains("fixture-password"),
        "secret leaked into folder JSON"
    );
}

#[tokio::test]
async fn allsync_preserves_case_sensitive_folder_identity() {
    let xml = "<d:multistatus xmlns:d='DAV:'><d:response><d:href>/public.php/webdav/Library/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response><d:response><d:href>/public.php/webdav/library/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response><d:response><d:href>/public.php/webdav/Library/a.bin</d:href><d:propstat><d:prop/></d:propstat></d:response><d:response><d:href>/public.php/webdav/library/b.bin</d:href><d:propstat><d:prop/></d:propstat></d:response></d:multistatus>";
    for requested in ["/Library/", "/library/"] {
        let server = LoopbackServer::start(|_req: &LoopbackRequest| {
            LoopbackResponse::new(207, xml.as_bytes().to_vec())
                .header("Content-Type", "application/xml")
        });
        let (provider, _saved) = allsync_provider(BTreeMap::new());
        let loaded = provider
            .load(
                &CloudProviderLoadContext::default(),
                server.url("s/share").as_ref(),
                None,
                &token(),
            )
            .await
            .unwrap_or_else(|e| panic!("allsync load: {e}"));
        let child = loaded
            .folder
            .subfolders
            .iter()
            .find(|f| f.path == requested)
            .unwrap_or_else(|| {
                panic!(
                    "folder {requested} missing: {:?}",
                    loaded
                        .folder
                        .subfolders
                        .iter()
                        .map(|f| f.path.clone())
                        .collect::<Vec<_>>()
                )
            });
        assert_eq!(child.files.len(), 1);
        assert!(child.files[0].path.starts_with(requested));
        assert_eq!(loaded.folder.get_flat_files_list().len(), 2);
    }
}

// ---------------------------------------------- AccountAndProviderTests (provider parts)

#[test]
fn dropbox_provider_normalizes_public_links() {
    let provider = DropboxPublicFileProvider::new();
    for (input, expected) in [
        (
            "https://www.dropbox.com/scl/fi/abc/report.pdf?rlkey=key&dl=0",
            "dl=1",
        ),
        (
            "https://www.dropbox.com/s/example/archive.zip?raw=1",
            "dl=1",
        ),
    ] {
        let result = provider
            .get_download_uri(&url(input))
            .unwrap_or_else(|e| panic!("dropbox uri: {e}"));
        let query = result.query().unwrap_or_default();
        assert!(query.contains(expected), "query {query}");
        assert!(!query.contains("raw="), "query {query}");
    }
}

#[test]
fn google_drive_provider_normalizes_public_file_links() {
    let provider = GoogleDrivePublicFileProvider::new();
    for (input, expected) in [
        (
            "https://drive.google.com/file/d/abc123/view",
            "https://drive.google.com/uc?export=download&id=abc123",
        ),
        (
            "https://docs.google.com/document/d/doc123/edit",
            "https://docs.google.com/document/d/doc123/export?format=docx",
        ),
    ] {
        let result = provider
            .get_download_uri(&url(input))
            .unwrap_or_else(|e| panic!("drive uri: {e}"));
        assert_eq!(result.as_str(), expected);
    }
}

#[test]
fn google_drive_provider_rejects_public_folder_without_oauth() {
    let provider = GoogleDrivePublicFileProvider::new();
    let error = provider
        .get_download_uri(&url("https://drive.google.com/drive/folders/abc123"))
        .err()
        .unwrap_or_else(|| panic!("folder link should be rejected"));
    assert!(error.to_string().contains("OAuth"), "error: {error}");
}

#[tokio::test]
async fn terabox_provider_preserves_share_for_debrid_routing() {
    let provider = TeraBoxPublicShareProvider::new();
    for input in [
        "https://www.terabox.com/s/1example",
        "https://1024terabox.com/s/1example",
        "https://www.dubox.com/s/1example",
    ] {
        let loaded = CloudFolderProviderV2::load(
            &provider,
            &CloudProviderLoadContext::default(),
            input,
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("terabox load: {e}"));
        assert_eq!(loaded.folder.files.len(), 1);
        let file = &loaded.folder.files[0];
        assert!(file.requires_link_resolver);
        assert_eq!(file.public_url.as_deref(), Some(input));
        assert!(
            file.name.to_ascii_lowercase().ends_with(".zip"),
            "name {}",
            file.name
        );
    }
}

#[test]
fn public_providers_reject_non_http_and_relative_uris() {
    let dropbox = DropboxPublicFileProvider::new();
    let drive = GoogleDrivePublicFileProvider::new();
    assert!(!CloudProviderDescriptor::can_handle(
        &dropbox,
        &url("ftp://www.dropbox.com/s/key/file.bin")
    ));
    assert!(!CloudProviderDescriptor::can_handle(
        &drive,
        &url("ftp://drive.google.com/file/d/key/view")
    ));
    let registry = CloudProviderRegistry::create_default();
    assert!(registry.resolve("file.bin").is_none());
}

#[test]
fn providers_relative_uris_are_rejected_without_throwing() {
    // In Rust can_handle takes an absolute Url; relative inputs fail parsing
    // in resolve/load instead of throwing from the matcher.
    let registry = CloudProviderRegistry::create_default();
    for id in [
        "yandex",
        "h5ai",
        "thetrove",
        "allsync",
        "mega",
        "generic-http",
        "terabox",
    ] {
        assert!(
            registry.providers().iter().any(|p| p.id() == id),
            "provider {id} should be registered"
        );
    }
    assert!(registry.resolve("relative.bin").is_none());
}

// ------------------------------------------------------- Public metadata probes

#[tokio::test]
async fn public_metadata_does_not_treat_non_file_responses_as_known_size() {
    for status in [204_u16, 205, 206] {
        let body: Vec<u8> = if status == 206 {
            vec![1, 2, 3, 4, 5]
        } else {
            Vec::new()
        };
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/archive.bin"))
            .respond_with(ResponseTemplate::new(status).set_body_bytes(body))
            .mount(&server)
            .await;
        let provider = GenericHttpFileProvider::new().with_http_client(reqwest::Client::new());
        let loaded = CloudFolderProviderV2::load(
            &provider,
            &CloudProviderLoadContext::default(),
            &format!("{}/archive.bin", server.uri()),
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("generic load: {e}"));
        let file = &loaded.folder.files[0];
        assert!(
            !file.has_known_size,
            "status {status} treated as known size"
        );
        assert_eq!(file.name, "archive.bin");
    }
}

#[tokio::test]
async fn public_metadata_does_not_use_html_challenge_size_or_redirect_as_file_identity() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/login"))
        .respond_with(ResponseTemplate::new(200).set_body_raw("<html>Sign in</html>", "text/html"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/archive.bin"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "/login"))
        .mount(&server)
        .await;
    let source = format!("{}/archive.bin", server.uri());
    let provider = GenericHttpFileProvider::new().with_http_client(reqwest::Client::new());
    let loaded = CloudFolderProviderV2::load(
        &provider,
        &CloudProviderLoadContext::default(),
        &source,
        None,
        &token(),
    )
    .await
    .unwrap_or_else(|e| panic!("generic load: {e}"));
    let file = &loaded.folder.files[0];
    assert!(
        !file.has_known_size,
        "redirect challenge became file metadata: file={file:?}, requests={:?}",
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .map(|request| request.url.as_str())
            .collect::<Vec<_>>()
    );
    assert_eq!(file.public_url.as_deref(), Some(source.as_str()));
}

#[tokio::test]
async fn public_metadata_blank_url_name_uses_the_display_name_fallback() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/%20"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_bytes(vec![1_u8])
                .insert_header("content-type", "application/octet-stream"),
        )
        .mount(&server)
        .await;
    let source = format!("{}/%20", server.uri());
    let provider = GenericHttpFileProvider::new().with_http_client(reqwest::Client::new());
    let loaded = CloudFolderProviderV2::load(
        &provider,
        &CloudProviderLoadContext::default(),
        &source,
        None,
        &token(),
    )
    .await
    .unwrap_or_else(|e| panic!("generic load: {e}"));
    assert_eq!(loaded.folder.files[0].name, "Web link download");
}

#[tokio::test]
async fn public_metadata_dots_only_filename_uses_the_display_name_fallback() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/dots"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_bytes(vec![1_u8])
                .insert_header("content-type", "application/octet-stream")
                .insert_header("content-disposition", "attachment; filename=\"...\""),
        )
        .mount(&server)
        .await;
    let provider = GenericHttpFileProvider::new().with_http_client(reqwest::Client::new());
    let loaded = CloudFolderProviderV2::load(
        &provider,
        &CloudProviderLoadContext::default(),
        &format!("{}/dots", server.uri()),
        None,
        &token(),
    )
    .await
    .unwrap_or_else(|e| panic!("generic load: {e}"));
    // Trailing dots sanitize away; the C# checks emptiness after that trim.
    assert_eq!(loaded.folder.files[0].name, "Web link download");
}

#[tokio::test]
async fn public_metadata_still_accepts_html_files_and_empty_files() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/page.html"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("<html>Document</html>")
                .insert_header("content-type", "text/html"),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/empty.bin"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_bytes(Vec::<u8>::new())
                .insert_header("content-type", "application/octet-stream"),
        )
        .mount(&server)
        .await;
    let provider = GenericHttpFileProvider::new().with_http_client(reqwest::Client::new());
    let html = CloudFolderProviderV2::load(
        &provider,
        &CloudProviderLoadContext::default(),
        &format!("{}/page.html", server.uri()),
        None,
        &token(),
    )
    .await
    .unwrap_or_else(|e| panic!("generic load: {e}"));
    assert!(html.folder.files[0].has_known_size);
    assert_eq!(html.folder.files[0].size, 21);
    let empty = CloudFolderProviderV2::load(
        &provider,
        &CloudProviderLoadContext::default(),
        &format!("{}/empty.bin", server.uri()),
        None,
        &token(),
    )
    .await
    .unwrap_or_else(|e| panic!("generic load: {e}"));
    assert!(empty.folder.files[0].has_known_size);
    assert_eq!(empty.folder.files[0].size, 0);
}

#[tokio::test]
async fn public_metadata_preserves_literal_percent_names() {
    for name in ["report%20final.bin", "report%2Ffinal.bin"] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/file"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_bytes(vec![1_u8])
                    .insert_header(
                        "content-disposition",
                        format!("attachment; filename=\"{name}\""),
                    ),
            )
            .mount(&server)
            .await;
        let provider = GenericHttpFileProvider::new().with_http_client(reqwest::Client::new());
        let loaded = CloudFolderProviderV2::load(
            &provider,
            &CloudProviderLoadContext::default(),
            &format!("{}/file", server.uri()),
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("generic load: {e}"));
        let file = &loaded.folder.files[0];
        assert_eq!(file.name, name);
        let root = std::env::temp_dir();
        let safe = cfb_model::paths::get_safe_download_path(&root, &file.path)
            .unwrap_or_else(|e| panic!("safe path: {e}"));
        assert_eq!(
            safe.file_name().map(|s| s.to_string_lossy().into_owned()),
            Some(name.to_owned())
        );
    }
}

// ------------------------------------------------------------------- MEGA

struct FakeMegaLoader {
    nodes: Vec<MegaPublicNode>,
}

impl MegaPublicLinkSource for FakeMegaLoader {
    fn load_public_nodes(&self, _url: &str) -> Result<Vec<MegaPublicNode>, ProviderError> {
        Ok(self.nodes.clone())
    }
}

fn mega_node(
    id: &str,
    parent: Option<&str>,
    name: &str,
    size: u64,
    kind: MegaPublicNodeKind,
    created: i64,
    modified: Option<i64>,
) -> MegaPublicNode {
    MegaPublicNode {
        id: id.to_owned(),
        parent_id: parent.map(str::to_owned),
        name: name.to_owned(),
        size,
        kind,
        creation_time: Some(created),
        modification_time: modified,
        mega_node: None,
    }
}

#[tokio::test]
async fn mega_provider_builds_folder_tree_from_public_nodes() {
    let nodes = vec![
        mega_node(
            "root",
            None,
            "Share Root",
            0,
            MegaPublicNodeKind::Directory,
            1_700_000_000,
            None,
        ),
        mega_node(
            "dir1",
            Some("root"),
            "Docs",
            0,
            MegaPublicNodeKind::Directory,
            1_700_000_100,
            None,
        ),
        mega_node(
            "file1",
            Some("root"),
            "top.bin",
            10,
            MegaPublicNodeKind::File,
            1_700_000_200,
            Some(1_700_000_300),
        ),
        mega_node(
            "file2",
            Some("dir1"),
            "inner.bin",
            20,
            MegaPublicNodeKind::File,
            1_700_000_400,
            None,
        ),
    ];
    let provider = MegaPublicFolderProvider::with_loader(Arc::new(FakeMegaLoader {
        nodes: nodes.clone(),
    }));
    let loaded = provider
        .load(
            &CloudProviderLoadContext::default(),
            "https://mega.nz/folder/AbC123#AQIDBAUGBwgJCgsMDQ4PEA",
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("mega load: {e}"));
    let root = loaded.folder;
    assert_eq!(root.name, "Share Root");
    assert_eq!(root.public_key.as_deref(), Some("AbC123"));
    assert_eq!(
        root.public_decryption_key.as_deref(),
        Some("AQIDBAUGBwgJCgsMDQ4PEA")
    );
    assert_eq!(root.files.len(), 1);
    assert_eq!(root.files[0].name, "top.bin");
    assert_eq!(
        root.files[0].public_url.as_deref(),
        Some("https://mega.nz/folder/AbC123#AQIDBAUGBwgJCgsMDQ4PEA/file/file1")
    );
    assert_eq!(root.subfolders.len(), 1);
    let docs = &root.subfolders[0];
    assert_eq!(docs.name, "Docs");
    assert_eq!(docs.path, "/Docs/");
    assert_eq!(docs.files.len(), 1);
    assert_eq!(docs.files[0].path, "/Docs/inner.bin");
    assert_eq!(root.size, 30);
    assert_eq!(loaded.mega_nodes.len(), 4);
}

#[tokio::test]
async fn mega_provider_builds_file_share_from_public_nodes() {
    let nodes = vec![mega_node(
        "file9",
        None,
        "solo.bin",
        42,
        MegaPublicNodeKind::File,
        1_700_000_000,
        Some(1_700_000_500),
    )];
    let provider = MegaPublicFolderProvider::with_loader(Arc::new(FakeMegaLoader { nodes }));
    let share = "https://mega.nz/file/file9#AQIDBAUGBwgJCgsMDQ4PEA";
    let loaded = provider
        .load(&CloudProviderLoadContext::default(), share, None, &token())
        .await
        .unwrap_or_else(|e| panic!("mega load: {e}"));
    assert_eq!(loaded.folder.files.len(), 1);
    assert_eq!(loaded.folder.files[0].name, "solo.bin");
    assert_eq!(loaded.folder.files[0].public_url.as_deref(), Some(share));
    assert_eq!(loaded.folder.size, 42);
}

#[test]
fn mega_legacy_url_normalization_and_file_link_building() {
    assert_eq!(
        cfb_providers::normalize_legacy_mega_url("https://mega.nz/#F!AbC!key"),
        "https://mega.nz/folder/AbC#key"
    );
    assert_eq!(
        cfb_providers::normalize_legacy_mega_url("https://mega.nz/#!AbC!key"),
        "https://mega.nz/##AbC#key"
    );
    let built = cfb_providers::build_mega_file_link("https://mega.nz/folder/AbC#key", "node 1")
        .unwrap_or_else(|e| panic!("build file link: {e}"));
    assert_eq!(
        built.as_str(),
        "https://mega.nz/folder/AbC#key/file/node%201"
    );
}

// ------------------------------------------------------------------ Yandex

#[tokio::test]
async fn yandex_provider_pages_root_and_subfolders() {
    let server = LoopbackServer::start(|req: &LoopbackRequest| {
        let is_sub = req.query().contains("%2FSub") || req.query().contains("path=%2FSub");
        if is_sub {
            LoopbackResponse::new(
                200,
                br#"{"public_key":"https://yadi.sk/d/key","name":"Sub","path":"/Sub","created":"2026-01-01T00:00:00+00:00","modified":"2026-01-01T00:00:00+00:00","total":1,"limit":200,"offset":0,"items":[{"name":"b.bin","path":"/Sub/b.bin","type":"file","size":7,"created":"2026-01-01T00:00:00+00:00","modified":"2026-01-02T00:00:00+00:00","public_url":"https://dl.example/b.bin"}]}"#.to_vec(),
            )
            .header("Content-Type", "application/json")
        } else {
            LoopbackResponse::new(
                200,
                br#"{"public_key":"https://yadi.sk/d/key","name":"Root","path":"/","created":"2026-01-01T00:00:00+00:00","modified":"2026-01-01T00:00:00+00:00","total":2,"limit":200,"offset":0,"items":[{"name":"Sub","path":"/Sub","type":"dir","size":0,"created":"2026-01-01T00:00:00+00:00","modified":"2026-01-01T00:00:00+00:00"},{"name":"a.bin","path":"/a.bin","type":"file","size":5,"created":"2026-01-01T00:00:00+00:00","modified":"2026-01-03T00:00:00+00:00","public_url":"https://dl.example/a.bin"}]}"#.to_vec(),
            )
            .header("Content-Type", "application/json")
        }
    });
    let client = yandex_disk::RestClient::with_base_url("", &server.base_url)
        .unwrap_or_else(|e| panic!("yandex client: {e}"));
    let provider = YandexPublicFolderProvider::with_client(client);
    let loaded = provider
        .load(
            &CloudProviderLoadContext::default(),
            "https://yadi.sk/d/example",
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("yandex load: {e}"));
    let root = loaded.folder;
    assert_eq!(root.name, "Root");
    assert_eq!(root.files.len(), 1);
    assert_eq!(root.files[0].name, "a.bin");
    assert_eq!(root.files[0].size, 5);
    assert_eq!(root.subfolders.len(), 1);
    assert_eq!(root.subfolders[0].files.len(), 1);
    assert_eq!(root.subfolders[0].files[0].name, "b.bin");
    assert_eq!(root.subfolders[0].files[0].size, 7);
    assert_eq!(root.size, 12);
}

#[tokio::test]
async fn yandex_provider_uses_http_client_from_load_context() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/disk/public/resources"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "name": "Root",
            "path": "/",
            "total": 0,
            "items": []
        })))
        .mount(&server)
        .await;

    let client = yandex_disk::RestClient::with_base_url("", server.uri())
        .unwrap_or_else(|error| panic!("yandex client: {error}"));
    let provider = YandexPublicFolderProvider::with_client(client);
    let http = reqwest::Client::builder()
        .user_agent("context-yandex-client")
        .build()
        .unwrap_or_else(|error| panic!("context HTTP client: {error}"));
    let context = CloudProviderLoadContext::default().with_http_client(http);

    provider
        .load(&context, "https://yadi.sk/d/example", None, &token())
        .await
        .unwrap_or_else(|error| panic!("yandex load: {error}"));

    let requests = server
        .received_requests()
        .await
        .unwrap_or_else(|| panic!("mock server did not receive a request"));
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0]
            .headers
            .get("user-agent")
            .and_then(|value| value.to_str().ok()),
        Some("context-yandex-client")
    );
}

// ---------------------------------------------------------- Review fixes

struct AccountV2Provider {
    id: &'static str,
    account: CloudAccountProvider,
    validate_ok: bool,
}

impl CloudProviderDescriptor for AccountV2Provider {
    fn id(&self) -> &str {
        self.id
    }
    fn display_name(&self) -> &str {
        self.id
    }
    fn service_type(&self) -> CloudServiceType {
        CloudServiceType::Other
    }
    fn capabilities(&self) -> CloudProviderCapabilities {
        CloudProviderCapabilities::ACCOUNT_VALIDATION | CloudProviderCapabilities::LINK_RESOLVER
    }
    fn contract_version(&self) -> i32 {
        2
    }
    fn account_provider(&self) -> Option<CloudAccountProvider> {
        Some(self.account)
    }
    fn can_handle(&self, _uri: &Url) -> bool {
        false
    }
}

impl CloudProviderV2 for AccountV2Provider {
    fn validate_account<'a>(
        &'a self,
        _profile: &'a CloudAccountProfile,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), ProviderError>> {
        let ok = self.validate_ok;
        Box::pin(async move {
            if ok {
                Ok(())
            } else {
                Err(ProviderError::Request(
                    "custom validation failed".to_owned(),
                ))
            }
        })
    }
}

#[test]
fn register_descriptor_makes_v2_provider_visible_for_account() {
    let registry = CloudProviderRegistry::new();
    registry
        .register_descriptor(Arc::new(AccountV2Provider {
            id: "account-descriptor",
            account: CloudAccountProvider::REAL_DEBRID,
            validate_ok: true,
        }))
        .unwrap_or_else(|e| panic!("register descriptor: {e}"));
    assert!(
        registry
            .get_for_account(CloudAccountProvider::REAL_DEBRID)
            .is_some()
    );
    assert!(registry.supports_link_resolver(CloudAccountProvider::REAL_DEBRID));
}

#[tokio::test]
async fn register_v2_retains_custom_v2_behaviour() {
    let registry = CloudProviderRegistry::new();
    registry
        .register_v2(Arc::new(AccountV2Provider {
            id: "account-v2",
            account: CloudAccountProvider::ALL_DEBRID,
            validate_ok: true,
        }))
        .unwrap_or_else(|e| panic!("register v2: {e}"));
    let profile = CloudAccountProfile {
        provider: CloudAccountProvider::ALL_DEBRID,
        ..CloudAccountProfile::default()
    };
    registry
        .validate_account(&profile, &token())
        .await
        .unwrap_or_else(|e| panic!("custom validate: {e}"));
}

#[test]
fn registry_rejects_duplicate_ids_and_distinguishes_batch_duplicates() {
    let registry = CloudProviderRegistry::new();
    let provider = || {
        Arc::new(MatcherProvider {
            id: "dup-test",
            should_throw: false,
        }) as Arc<dyn CloudProviderDescriptor>
    };
    registry
        .register_descriptor(provider())
        .unwrap_or_else(|e| panic!("first register: {e}"));
    let error = registry
        .register_descriptor(provider())
        .err()
        .unwrap_or_else(|| panic!("duplicate should fail"));
    assert!(error.to_string().contains("already registered"), "{error}");

    let fresh = CloudProviderRegistry::new();
    let error = fresh
        .register_descriptors(vec![provider(), provider()])
        .err()
        .unwrap_or_else(|| panic!("batch duplicate should fail"));
    assert!(
        error.to_string().contains("more than one provider"),
        "{error}"
    );
    assert!(fresh.providers().is_empty());
}

#[tokio::test]
async fn every_browse_builtin_has_an_executable_loader() {
    let registry = CloudProviderRegistry::create_default();
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    for (id, sample) in [
        ("terabox", "https://www.terabox.com/s/x"),
        ("dropbox", "https://www.dropbox.com/s/x/f.zip"),
        ("google-drive", "https://drive.google.com/file/d/x/view"),
        ("mega", "https://mega.nz/folder/x#key"),
        ("yandex", "https://yadi.sk/d/x"),
        ("h5ai", "https://example.com/h5ailink/"),
        ("thetrove", "https://thetrove.is/some/folder/"),
        ("allsync", "https://example.allsync.com/s/key"),
        ("qloud", "https://efss.qloud.example/s/key"),
        ("generic-http", "https://example.com/file.bin"),
    ] {
        let error = registry
            .load_async(
                sample,
                &CloudProviderLoadContext::default(),
                None,
                &cancelled,
            )
            .await
            .err()
            .unwrap_or_else(|| panic!("{id} load should fail with a cancelled token"));
        let message = error.to_string();
        assert!(
            !message.contains("no folder loader"),
            "{id} has no executable loader: {message}"
        );
        assert!(
            message.contains("cancelled") || message.contains("application host"),
            "{id} unexpected error: {message}"
        );
    }
}

#[test]
fn default_registry_is_a_shared_instance() {
    let first = CloudProviderRegistry::default();
    first
        .register_descriptor(Arc::new(MatcherProvider {
            id: "default-singleton-test",
            should_throw: false,
        }))
        .unwrap_or_else(|e| panic!("register on default: {e}"));
    let second = CloudProviderRegistry::default();
    assert!(
        second
            .providers()
            .iter()
            .any(|p| p.id() == "default-singleton-test"),
        "registration on Default must be visible through every default handle"
    );
}

#[test]
fn provider_route_keys_follow_the_share_url() {
    let registry = CloudProviderRegistry::create_default();
    assert_eq!(
        registry
            .route_key_for_url("https://mega.nz/folder/a#b")
            .as_deref(),
        Some("Mega")
    );
    assert_eq!(
        registry
            .route_key_for_url("https://yadi.sk/d/example")
            .as_deref(),
        Some("Yadisk")
    );
    assert_eq!(registry.route_key_for_url("not a url"), None);
}

#[test]
fn invalid_health_endpoint_fails_loudly() {
    assert!(cfb_providers::CloudProviderHealthDefinition::try_new("X", "X", "not a url").is_none());
}

#[test]
#[should_panic(expected = "invalid cloud provider health endpoint")]
fn health_definition_new_panics_on_invalid_endpoint() {
    let _definition = cfb_providers::CloudProviderHealthDefinition::new("X", "X", "://bad");
}

#[test]
fn credentials_debug_redacts_the_password() {
    let credentials = Credentials {
        username: "user".to_owned(),
        password: "do-not-print".to_owned(),
        remember: true,
    };
    let rendered = format!("{credentials:?}");
    assert!(!rendered.contains("do-not-print"), "{rendered}");
    assert!(rendered.contains("user"), "{rendered}");
}

#[test]
fn debrid_resolver_requires_a_secret() {
    let registry = CloudProviderRegistry::create_default();
    let empty_secret = CloudAccountProfile {
        provider: CloudAccountProvider::REAL_DEBRID,
        secret: "  ".to_owned(),
        ..CloudAccountProfile::default()
    };
    assert!(registry.create_link_resolver(&empty_secret).is_none());
}

#[tokio::test]
async fn debrid_validation_requires_a_secret_without_network() {
    let registry = CloudProviderRegistry::create_default();
    let profile = CloudAccountProfile {
        provider: CloudAccountProvider::REAL_DEBRID,
        secret: String::new(),
        ..CloudAccountProfile::default()
    };
    let error = registry
        .validate_account(&profile, &token())
        .await
        .err()
        .unwrap_or_else(|| panic!("empty secret validation should fail"));
    assert!(error.to_string().contains("no API key"), "{error}");
}

#[test]
fn parse_allsync_address_decodes_query_path_once() {
    let parsed = parse_allsync_address("https://host.example/s/key?path=%2FLibrary%2BA")
        .unwrap_or_else(|e| panic!("parse: {e}"));
    assert_eq!(parsed.share_id, "key");
    assert_eq!(parsed.requested_path, "/Library+A/");
    // Double-encoded input decodes exactly once.
    let parsed = parse_allsync_address("https://host.example/s/key?path=%2FLibrary%2520A")
        .unwrap_or_else(|e| panic!("parse: {e}"));
    assert_eq!(parsed.requested_path, "/Library%20A/");
}

#[test]
fn parse_allsync_address_tolerates_empty_segments() {
    let parsed = parse_allsync_address("https://host.example/s//key")
        .unwrap_or_else(|e| panic!("parse: {e}"));
    assert_eq!(parsed.share_id, "key");
}

#[test]
fn parse_allsync_address_rejects_bad_shares() {
    for value in [
        "ftp://host.example/s/key",
        "https://host.example/library/key",
        "https://host.example/s/",
        "https://host.example/s",
    ] {
        assert!(parse_allsync_address(value).is_err(), "accepted {value}");
    }
}

#[tokio::test]
async fn allsync_401_without_broker_and_with_cancelled_broker_fail() {
    let server =
        LoopbackServer::start(|_req: &LoopbackRequest| LoopbackResponse::new(401, Vec::new()));
    let (provider, _saved) = allsync_provider(BTreeMap::new());
    let source = server.url("s/share").to_string();

    let error = provider
        .load(
            &CloudProviderLoadContext::default(),
            &source,
            None,
            &token(),
        )
        .await
        .err()
        .unwrap_or_else(|| panic!("401 without broker should fail"));
    assert!(error.to_string().contains("requires a password"), "{error}");

    for passwords in [vec![None], vec![Some(String::new())]] {
        let broker = RecordingBroker::new(passwords);
        let context = CloudProviderLoadContext::default().with_credential_broker(Arc::new(broker));
        let error = provider
            .load(&context, &source, None, &token())
            .await
            .err()
            .unwrap_or_else(|| panic!("cancelled/empty credential should fail"));
        assert!(
            matches!(error, ProviderError::CredentialCancelled),
            "{error}"
        );
    }
}

struct FailOnProtect;
impl SecretProtector for FailOnProtect {
    fn protect(&self, _purpose: &[u8], _plaintext: &[u8]) -> Result<Vec<u8>, SecretError> {
        Err(SecretError::Encrypt)
    }
    fn unprotect(&self, _purpose: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, SecretError> {
        let _ = ciphertext;
        Err(SecretError::Decrypt)
    }
}

#[tokio::test]
async fn rejected_saved_password_is_removed_when_replacement_not_remembered() {
    let server = LoopbackServer::start(|req: &LoopbackRequest| {
        if req.header("authorization") == Some("Basic c2hhcmU6Y29ycmVjdC1wYXNzd29yZA==") {
            LoopbackResponse::new(207, ALLSYNC_XML.as_bytes().to_vec())
                .header("Content-Type", "application/xml; charset=utf-8")
        } else {
            LoopbackResponse::new(401, Vec::new())
        }
    });
    let source = server.url("s/share");
    let scope = ShareCredentialCacheCodec::scope_key(&source, "share");
    let (provider, saved) = allsync_provider(BTreeMap::from([(
        scope.clone(),
        "stale-password".to_owned(),
    )]));

    struct NoRememberBroker;
    impl CredentialBroker for NoRememberBroker {
        fn request<'a>(
            &'a self,
            _prompt: CredentialPrompt,
            _cancellation: &'a CancellationToken,
        ) -> BoxFuture<'a, Option<Credentials>> {
            Box::pin(async {
                Some(Credentials {
                    password: "correct-password".to_owned(),
                    remember: false,
                    ..Credentials::default()
                })
            })
        }
    }

    let context =
        CloudProviderLoadContext::default().with_credential_broker(Arc::new(NoRememberBroker));
    let loaded = provider
        .load(&context, source.as_ref(), None, &token())
        .await
        .unwrap_or_else(|e| panic!("allsync load: {e}"));

    assert_eq!(loaded.folder.name, "share");
    assert_eq!(server.request_count(), 2);
    let saved_map = saved
        .lock()
        .map_or_else(|_| None, |slot| slot.clone())
        .unwrap_or_else(|| panic!("password store should be rewritten"));
    assert!(
        !saved_map.contains_key(&scope),
        "stale saved password must be removed when replacement is not remembered: {saved_map:?}"
    );
}

#[tokio::test]
async fn allsync_failed_password_save_is_not_silently_discarded() {
    let xml = "<d:multistatus xmlns:d='DAV:'><d:response><d:href>/public.php/webdav/file.bin</d:href><d:propstat><d:prop><d:getcontentlength>1</d:getcontentlength></d:prop></d:propstat></d:response></d:multistatus>";
    let server = LoopbackServer::start(|_req: &LoopbackRequest| {
        LoopbackResponse::new(207, xml.as_bytes().to_vec())
    });
    let source = server.url("s/share");
    // Plain-JSON cache loads without the protector; saving re-encrypts and
    // must surface the protector failure.
    let scope = ShareCredentialCacheCodec::scope_key(&source, "share");
    let plain = serde_json::to_string(&BTreeMap::from([(scope, "fixture-password".to_owned())]))
        .unwrap_or_default();
    let stored = Arc::new(Mutex::new(Some(plain)));
    let load_cell = Arc::clone(&stored);
    let codec: ShareCredentialCacheCodec = ShareCredentialCacheCodec::new(Arc::new(FailOnProtect));
    let provider = AllsyncPublicShareProvider::with_encrypted_password_store(
        codec,
        Arc::new(move || load_cell.lock().ok().and_then(|v| v.clone())),
        Arc::new(|_| {}),
    );
    let error = provider
        .load(
            &CloudProviderLoadContext::default(),
            source.as_ref(),
            None,
            &token(),
        )
        .await
        .err()
        .unwrap_or_else(|| panic!("failed save should fail the load"));
    assert!(
        error
            .to_string()
            .contains("failed to save AllSync share passwords"),
        "{error}"
    );
}

#[tokio::test]
async fn allsync_cancellation_after_listing_is_honoured() {
    let cancellation = CancellationToken::new();
    let cancel_in_handler = cancellation.clone();
    let xml = "<d:multistatus xmlns:d='DAV:'><d:response><d:href>/public.php/webdav/file.bin</d:href><d:propstat><d:prop/></d:propstat></d:response></d:multistatus>";
    let server = LoopbackServer::start(move |_req: &LoopbackRequest| {
        cancel_in_handler.cancel();
        LoopbackResponse::new(207, xml.as_bytes().to_vec())
    });
    let (provider, _saved) = allsync_provider(BTreeMap::new());
    let error = provider
        .load(
            &CloudProviderLoadContext::default(),
            server.url("s/share").as_ref(),
            None,
            &cancellation,
        )
        .await
        .err()
        .unwrap_or_else(|| panic!("cancelled listing should fail"));
    assert!(matches!(error, ProviderError::Cancelled), "{error}");
}

#[tokio::test]
async fn allsync_subfolder_order_is_insertion_not_lexicographic() {
    let xml = "<d:multistatus xmlns:d='DAV:'>\
        <d:response><d:href>/public.php/webdav/zebra/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>\
        <d:response><d:href>/public.php/webdav/apple/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>\
        <d:response><d:href>/public.php/webdav/zebra/inner/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>\
        <d:response><d:href>/public.php/webdav/apple/inner/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>\
        </d:multistatus>";
    let server = LoopbackServer::start(|_req: &LoopbackRequest| {
        LoopbackResponse::new(207, xml.as_bytes().to_vec())
    });
    let (provider, _saved) = allsync_provider(BTreeMap::new());
    let loaded = provider
        .load(
            &CloudProviderLoadContext::default(),
            server.url("s/share").as_ref(),
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("allsync load: {e}"));
    let names: Vec<&str> = loaded
        .folder
        .subfolders
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(names, ["zebra", "apple"]);
}

#[tokio::test]
async fn allsync_download_url_drops_fragment_and_encodes_spaces() {
    let xml = "<d:multistatus xmlns:d='DAV:'><d:response><d:href>/public.php/webdav/Lib%20A/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response><d:response><d:href>/public.php/webdav/Lib%20A/my%20file.bin</d:href><d:propstat><d:prop><d:getcontentlength>1</d:getcontentlength></d:prop></d:propstat></d:response></d:multistatus>";
    let server = LoopbackServer::start(|_req: &LoopbackRequest| {
        LoopbackResponse::new(207, xml.as_bytes().to_vec())
    });
    let (provider, _saved) = allsync_provider(BTreeMap::new());
    let source = format!("{}#frag", server.url("s/share"));
    let loaded = provider
        .load(
            &CloudProviderLoadContext::default(),
            &source,
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("allsync load: {e}"));
    let files = loaded.folder.get_flat_files_list();
    assert_eq!(files.len(), 1);
    let public_url = files[0].public_url.clone().unwrap_or_default();
    assert!(!public_url.contains('#'), "fragment leaked: {public_url}");
    assert!(
        public_url.contains("path=%2FLib%20A%2Fmy%20file.bin"),
        "public_url: {public_url}"
    );
    assert!(!public_url.contains('+'), "public_url: {public_url}");
}

#[tokio::test]
async fn allsync_password_store_reaches_the_default_registry_provider() {
    let xml = "<d:multistatus xmlns:d='DAV:'><d:response><d:href>/public.php/webdav/file.bin</d:href><d:propstat><d:prop><d:getcontentlength>1</d:getcontentlength></d:prop></d:propstat></d:response></d:multistatus>";
    let server = LoopbackServer::start(|req: &LoopbackRequest| {
        if req.header("authorization") == Some("Basic c2hhcmU6c3RvcmVkLXBhc3N3b3Jk") {
            LoopbackResponse::new(207, xml.as_bytes().to_vec())
        } else {
            LoopbackResponse::new(401, Vec::new())
        }
    });
    // Route the public AllSync host to the loopback server through the
    // injected HTTP client so registry resolution selects the AllSync
    // provider (a loopback URL would resolve to generic-http instead).
    let source = url("http://example.allsync.com/s/share");
    let scope = ShareCredentialCacheCodec::scope_key(&source, "share");
    let stored = BTreeMap::from([(scope, "stored-password".to_owned())]);
    let saved: Arc<Mutex<Option<BTreeMap<String, String>>>> = Arc::new(Mutex::new(None));
    let saved_clone = Arc::clone(&saved);
    let registry = CloudProviderRegistry::create_default_with_allsync_password_store(
        Arc::new(move || stored.clone()),
        Arc::new(move |values: &BTreeMap<String, String>| {
            if let Ok(mut slot) = saved_clone.lock() {
                *slot = Some(values.clone());
            }
            Ok(())
        }),
    );
    let loopback_addr: std::net::SocketAddr = server
        .base_url
        .trim_start_matches("http://")
        .parse()
        .unwrap_or_else(|e| panic!("loopback addr: {e}"));
    let http = reqwest::Client::builder()
        .resolve("example.allsync.com", loopback_addr)
        .build()
        .unwrap_or_else(|e| panic!("http client: {e}"));
    let context = CloudProviderLoadContext::default().with_http_client(http);
    let loaded = registry
        .load_async(source.as_ref(), &context, None, &token())
        .await
        .unwrap_or_else(|e| panic!("default registry allsync load: {e}"));
    assert_eq!(loaded.folder.files.len(), 1);
    assert!(saved.lock().is_ok_and(|slot| slot.is_some()));
}

#[tokio::test]
async fn h5ai_skips_rows_without_file_or_folder_marker() {
    let html = "<html><body><table>\
        <tr><td><img alt=\"\"></td><td><a href=\"mystery.bin\">mystery.bin</a></td><td>2026-01-01</td><td>1 KB</td></tr>\
        <tr><td><img alt=\"other\"></td><td><a href=\"other.bin\">other.bin</a></td><td>2026-01-01</td><td>1 KB</td></tr>\
        <tr><td><img alt=\"file\"></td><td><a href=\"real.bin\">real.bin</a></td><td>2026-01-01</td><td>1 KB</td></tr>\
        </table></body></html>";
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/h5ailink/"))
        .respond_with(ResponseTemplate::new(200).set_body_string(html))
        .mount(&server)
        .await;
    let provider = H5AiIndexProvider::with_http_client(reqwest::Client::new());
    let loaded = provider
        .load(
            &CloudProviderLoadContext::default(),
            &format!("{}/h5ailink/", server.uri()),
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("h5ai load: {e}"));
    assert_eq!(loaded.folder.files.len(), 1);
    assert_eq!(loaded.folder.files[0].name, "real.bin");
}

#[tokio::test]
async fn h5ai_folder_loop_is_reported() {
    let html = "<html><body><table>\
        <tr><td><img alt=\"folder\"></td><td><a href=\"/h5ailink/\">loop</a></td><td>2026-01-01</td><td>-</td></tr>\
        </table></body></html>";
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/h5ailink/"))
        .respond_with(ResponseTemplate::new(200).set_body_string(html))
        .mount(&server)
        .await;
    let provider = H5AiIndexProvider::with_http_client(reqwest::Client::new());
    let error = provider
        .load(
            &CloudProviderLoadContext::default(),
            &format!("{}/h5ailink/", server.uri()),
            None,
            &token(),
        )
        .await
        .err()
        .unwrap_or_else(|| panic!("loop should fail"));
    assert!(error.to_string().contains("folder loop"), "{error}");
}

#[tokio::test]
async fn trove_rejects_empty_and_oversized_roots_before_network() {
    let registry = CloudProviderRegistry::new();
    registry
        .register_v2_folder(Arc::new(cfb_providers::TheTroveIndexProvider::new()))
        .unwrap_or_else(|e| panic!("register trove: {e}"));
    let error = registry
        .load_portable_async("https://thetrove.is/", None, &token())
        .await
        .err()
        .unwrap_or_else(|| panic!("empty trove root should fail"));
    assert!(
        error.to_string().contains("specific The Trove folder"),
        "{error}"
    );
    let error = registry
        .load_portable_async("https://thetrove.is/browse/books/", None, &token())
        .await
        .err()
        .unwrap_or_else(|| panic!("oversized trove root should fail"));
    assert!(error.to_string().contains("too large"), "{error}");
}

#[test]
fn dropbox_usercontent_links_pass_through_unchanged() {
    let provider = DropboxPublicFileProvider::new();
    let source = "https://dl.dropboxusercontent.com/s/x/file.bin?dl=0";
    let result = provider
        .get_download_uri(&url(source))
        .unwrap_or_else(|e| panic!("dropbox uri: {e}"));
    assert_eq!(result.as_str(), source);
}

#[test]
fn google_drive_id_lookup_is_case_insensitive_and_usercontent_passes_through() {
    let provider = GoogleDrivePublicFileProvider::new();
    let result = provider
        .get_download_uri(&url("https://drive.google.com/uc?ID=abc123"))
        .unwrap_or_else(|e| panic!("drive uri: {e}"));
    assert_eq!(
        result.as_str(),
        "https://drive.google.com/uc?export=download&id=abc123"
    );
    let direct = "https://lh3.googleusercontent.com/d/abc123";
    let result = provider
        .get_download_uri(&url(direct))
        .unwrap_or_else(|e| panic!("usercontent uri: {e}"));
    assert_eq!(result.as_str(), direct);
}

#[test]
fn google_fallback_name_requires_docs_host() {
    let provider = GoogleDrivePublicFileProvider::new();
    assert_eq!(
        provider.fallback_name(&url("https://docs.google.com/document/d/doc123/edit")),
        "Google document.docx"
    );
    assert_eq!(
        provider.fallback_name(&url("https://drive.google.com/document/d/doc123/edit")),
        "Google Drive download"
    );
}

#[tokio::test]
async fn public_metadata_prefers_filename_star_over_filename() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/file"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_bytes(vec![1_u8])
                .insert_header(
                    "content-disposition",
                    "attachment; filename=\"plain.bin\"; filename*=UTF-8''star%20name.bin",
                ),
        )
        .mount(&server)
        .await;
    let provider = GenericHttpFileProvider::new().with_http_client(reqwest::Client::new());
    let loaded = CloudFolderProviderV2::load(
        &provider,
        &CloudProviderLoadContext::default(),
        &format!("{}/file", server.uri()),
        None,
        &token(),
    )
    .await
    .unwrap_or_else(|e| panic!("generic load: {e}"));
    assert_eq!(loaded.folder.files[0].name, "star name.bin");
}

#[tokio::test]
async fn public_metadata_dotless_html_name_is_not_an_html_file() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/archive.bin"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw("<html>challenge</html>", "text/html")
                .insert_header("content-disposition", "attachment; filename=\"html\""),
        )
        .mount(&server)
        .await;
    let provider = GenericHttpFileProvider::new().with_http_client(reqwest::Client::new());
    let loaded = CloudFolderProviderV2::load(
        &provider,
        &CloudProviderLoadContext::default(),
        &format!("{}/archive.bin", server.uri()),
        None,
        &token(),
    )
    .await
    .unwrap_or_else(|e| panic!("generic load: {e}"));
    let file = &loaded.folder.files[0];
    assert_eq!(file.name, "archive.bin");
    assert!(!file.has_known_size, "html challenge became file metadata");
}

#[tokio::test]
async fn yandex_provider_paginates_beyond_the_first_page() {
    let server = LoopbackServer::start(|req: &LoopbackRequest| {
        let body: &[u8] = if req.query().contains("offset=2") {
            br#"{"public_key":"https://yadi.sk/d/key","name":"Root","path":"/","created":"2026-01-01T00:00:00+00:00","modified":"2026-01-01T00:00:00+00:00","total":3,"limit":200,"offset":2,"items":[{"name":"c.bin","path":"/c.bin","type":"file","size":9,"created":"2026-01-01T00:00:00+00:00","modified":"2026-01-03T00:00:00+00:00","public_url":"https://dl.example/c.bin"}]}"#
        } else {
            br#"{"public_key":"https://yadi.sk/d/key","name":"Root","path":"/","created":"2026-01-01T00:00:00+00:00","modified":"2026-01-01T00:00:00+00:00","total":3,"limit":200,"offset":0,"items":[{"name":"a.bin","path":"/a.bin","type":"file","size":5,"created":"2026-01-01T00:00:00+00:00","modified":"2026-01-02T00:00:00+00:00","public_url":"https://dl.example/a.bin"},{"name":"b.bin","path":"/b.bin","type":"file","size":6,"created":"2026-01-01T00:00:00+00:00","modified":"2026-01-02T00:00:00+00:00","public_url":"https://dl.example/b.bin"}]}"#
        };
        LoopbackResponse::new(200, body.to_vec()).header("Content-Type", "application/json")
    });
    let client = yandex_disk::RestClient::with_base_url("", &server.base_url)
        .unwrap_or_else(|e| panic!("yandex client: {e}"));
    let provider = YandexPublicFolderProvider::with_client(client);
    let loaded = provider
        .load(
            &CloudProviderLoadContext::default(),
            "https://yadi.sk/d/example",
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("yandex load: {e}"));
    let names: Vec<&str> = loaded
        .folder
        .files
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(names, ["a.bin", "b.bin", "c.bin"]);
    assert_eq!(loaded.folder.size, 20);
}

#[tokio::test]
async fn yandex_provider_rejects_a_repeated_page_instead_of_returning_duplicate_files() {
    let server = LoopbackServer::start(|_req: &LoopbackRequest| {
        LoopbackResponse::new(200, br#"{"name":"Root","path":"/","total":2,"items":[{"name":"a.bin","path":"/a.bin","type":"file","size":1}]}"#.to_vec())
            .header("Content-Type", "application/json")
    });
    let client = yandex_disk::RestClient::with_base_url("", &server.base_url)
        .unwrap_or_else(|error| panic!("Yandex client: {error}"));
    let result = YandexPublicFolderProvider::with_client(client)
        .load(
            &CloudProviderLoadContext::default(),
            "https://yadi.sk/d/example",
            None,
            &token(),
        )
        .await;
    assert!(matches!(result, Err(ProviderError::InvalidData(_))));
}

#[tokio::test]
async fn yandex_provider_rejects_items_without_a_path() {
    let server = LoopbackServer::start(|_req: &LoopbackRequest| {
        LoopbackResponse::new(200, br#"{"name":"Root","path":"/","total":1,"items":[{"name":"a.bin","type":"file","size":1}]}"#.to_vec())
            .header("Content-Type", "application/json")
    });
    let client = yandex_disk::RestClient::with_base_url("", &server.base_url)
        .unwrap_or_else(|error| panic!("Yandex client: {error}"));
    let result = YandexPublicFolderProvider::with_client(client)
        .load(
            &CloudProviderLoadContext::default(),
            "https://yadi.sk/d/example",
            None,
            &token(),
        )
        .await;
    assert!(matches!(result, Err(ProviderError::InvalidData(_))));
}

#[tokio::test]
async fn yandex_provider_uses_root_path_when_listing_omits_it() {
    let server = LoopbackServer::start(|_req: &LoopbackRequest| {
        LoopbackResponse::new(200, br#"{"name":"Root","total":0,"items":[]}"#.to_vec())
            .header("Content-Type", "application/json")
    });
    let client = yandex_disk::RestClient::with_base_url("", &server.base_url)
        .unwrap_or_else(|error| panic!("Yandex client: {error}"));
    let result = YandexPublicFolderProvider::with_client(client)
        .load(
            &CloudProviderLoadContext::default(),
            "https://yadi.sk/d/example",
            None,
            &token(),
        )
        .await;
    assert!(result.is_ok_and(|loaded| loaded.folder.path == "/"));
}

#[tokio::test]
async fn yandex_public_file_uses_the_download_link_endpoint() {
    let server = LoopbackServer::start(|req: &LoopbackRequest| {
        let body = if req.target.contains("/resources/download?") {
            r#"{"href":"https://dl.example/report.bin","method":"GET"}"#
        } else {
            r#"{"name":"report.bin","path":"/","type":"file","size":42,"public_url":"https://yadi.sk/d/example"}"#
        };
        LoopbackResponse::new(200, body.as_bytes().to_vec())
            .header("Content-Type", "application/json")
    });
    let client = yandex_disk::RestClient::with_base_url("", &server.base_url)
        .unwrap_or_else(|error| panic!("Yandex client: {error}"));
    let result = YandexPublicFolderProvider::with_client(client)
        .load(
            &CloudProviderLoadContext::default(),
            "https://yadi.sk/d/example",
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|error| panic!("Public file: {error}"));
    assert_eq!(result.folder.files.len(), 1);
    let file = &result.folder.files[0];
    assert_eq!(file.path, "/report.bin");
    assert_eq!(file.size, 42);
    assert_eq!(
        file.public_url.as_deref(),
        Some("https://dl.example/report.bin")
    );
}

#[tokio::test]
async fn yandex_provider_keeps_resource_names_verbatim() {
    let server = LoopbackServer::start(|_req: &LoopbackRequest| {
        LoopbackResponse::new(
            200,
            br#"{"public_key":"https://yadi.sk/d/key","name":"Root","path":"/","created":"2026-01-01T00:00:00+00:00","modified":"2026-01-01T00:00:00+00:00","total":1,"limit":200,"offset":0,"items":[{"name":"a:b*c?.bin","path":"/a.bin","type":"file","size":5,"created":"2026-01-01T00:00:00+00:00","modified":"2026-01-02T00:00:00+00:00","public_url":"https://dl.example/a.bin"}]}"#.to_vec(),
        )
        .header("Content-Type", "application/json")
    });
    let client = yandex_disk::RestClient::with_base_url("", &server.base_url)
        .unwrap_or_else(|e| panic!("yandex client: {e}"));
    let provider = YandexPublicFolderProvider::with_client(client);
    let loaded = provider
        .load(
            &CloudProviderLoadContext::default(),
            "https://yadi.sk/d/example",
            None,
            &token(),
        )
        .await
        .unwrap_or_else(|e| panic!("yandex load: {e}"));
    assert_eq!(loaded.folder.files[0].name, "a:b*c?.bin");
}

#[tokio::test]
async fn yandex_provider_reports_http_errors_and_cancellation() {
    let server = LoopbackServer::start(|_req: &LoopbackRequest| {
        LoopbackResponse::new(500, b"boom".to_vec()).header("Content-Type", "text/plain")
    });
    let client = yandex_disk::RestClient::with_base_url("", &server.base_url)
        .unwrap_or_else(|e| panic!("yandex client: {e}"));
    let provider = YandexPublicFolderProvider::with_client(client);
    let error = provider
        .load(
            &CloudProviderLoadContext::default(),
            "https://yadi.sk/d/example",
            None,
            &token(),
        )
        .await
        .err()
        .unwrap_or_else(|| panic!("http 500 should fail"));
    assert!(error.to_string().contains("500"), "{error}");

    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let error = provider
        .load(
            &CloudProviderLoadContext::default(),
            "https://yadi.sk/d/example",
            None,
            &cancelled,
        )
        .await
        .err()
        .unwrap_or_else(|| panic!("cancelled load should fail"));
    assert!(matches!(error, ProviderError::Cancelled), "{error}");
}

#[tokio::test]
async fn web_index_body_read_is_cancellation_aware() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap_or_else(|e| panic!("bind: {e}"));
    let addr = listener
        .local_addr()
        .unwrap_or_else(|e| panic!("addr: {e}"));
    let server_thread = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buffer = [0_u8; 4096];
            let _ = stream.read(&mut buffer);
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 100\r\n\r\n<html>",
            );
            let _ = stream.flush();
            std::thread::sleep(std::time::Duration::from_millis(800));
            let _ = stream.write_all(vec![b'x'; 94].as_slice());
            let _ = stream.flush();
        }
    });
    let provider = H5AiIndexProvider::with_http_client(reqwest::Client::new());
    let cancellation = CancellationToken::new();
    let cancel_at = cancellation.clone();
    let canceller = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        cancel_at.cancel();
    });
    let started = std::time::Instant::now();
    let error = provider
        .load(
            &CloudProviderLoadContext::default(),
            &format!("http://{addr}/h5ailink/"),
            None,
            &cancellation,
        )
        .await
        .err()
        .unwrap_or_else(|| panic!("cancelled body read should fail"));
    assert!(matches!(error, ProviderError::Cancelled), "{error}");
    assert!(
        started.elapsed() < std::time::Duration::from_millis(700),
        "body read did not stop at cancellation: {:?}",
        started.elapsed()
    );
    let _ = canceller.await;
    let _ = server_thread.join();
}

#[tokio::test]
async fn fallback_http_client_honours_custom_proxy_from_network_config() {
    use cfb_net::{NetworkConfiguration, ProxyMode};
    // The loopback server doubles as an HTTP proxy: proxy requests carry
    // the absolute target URI in the request line.
    let server = LoopbackServer::start(|req: &LoopbackRequest| {
        if req.target.starts_with("http://example.test/") {
            LoopbackResponse::new(200, b"data".to_vec())
                .header("Content-Type", "application/octet-stream")
                .header(
                    "Content-Disposition",
                    "attachment; filename=\"proxied.bin\"",
                )
        } else {
            LoopbackResponse::new(404, Vec::new())
        }
    });
    let proxy_url = server.base_url.clone();
    let network = NetworkConfiguration {
        proxy_mode: ProxyMode::Custom,
        proxy_url,
        bypass_proxy_for_local: false,
        ..NetworkConfiguration::default()
    };
    let context = CloudProviderLoadContext::default().with_network(network);
    let provider = GenericHttpFileProvider::new();
    let loaded = CloudFolderProviderV2::load(
        &provider,
        &context,
        "http://example.test/file.bin",
        None,
        &token(),
    )
    .await
    .unwrap_or_else(|e| panic!("proxied generic load: {e}"));
    assert_eq!(loaded.folder.files[0].name, "proxied.bin");
    assert!(
        server
            .recorded()
            .iter()
            .any(|req| req.target.starts_with("http://example.test/")),
        "request did not go through the configured proxy: {:?}",
        server.recorded()
    );
}
