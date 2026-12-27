use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, Utc};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, USER_AGENT};
use reqwest::{Method, Response, StatusCode, Url};
use thiserror::Error;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

const PROPFIND_BODY: &str = r#"<?xml version="1.0" encoding="utf-8" ?><d:propfind xmlns:d="DAV:" xmlns:s="http://sabredav.org/ns" xmlns:oc="http://owncloud.org/ns" xmlns:nc="http://nextcloud.org/ns" xmlns:ocs="http://open-collaboration-services.org/ns"><d:allprop/></d:propfind>"#;
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const MAX_MULTISTATUS_BYTES: usize = 32 * 1024 * 1024;
const MAX_MULTISTATUS_NODES: u32 = 500_000;

/// A metadata record returned by a WebDAV multistatus response.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Item {
    pub href: String,
    pub creation_date: Option<DateTime<Utc>>,
    pub etag: Option<String>,
    pub is_hidden: bool,
    pub is_collection: bool,
    pub content_type: Option<String>,
    pub last_modified: Option<DateTime<Utc>>,
    pub display_name: Option<String>,
    pub content_length: Option<u64>,
}

/// Errors returned by the WebDAV client and response parser.
#[derive(Debug, Error)]
pub enum WebDavError {
    #[error("invalid WebDAV server URL: {0}")]
    InvalidServer(String),
    #[error("WebDAV request failed: {0}")]
    Request(#[from] reqwest::Error),
    #[error("invalid WebDAV XML response: {0}")]
    InvalidXml(String),
    #[error("WebDAV response did not contain a resource item")]
    MissingItem,
    #[error("WebDAV request failed with HTTP status {status}: {message}")]
    HttpStatus { status: u16, message: String },
    #[error("WebDAV conflict (HTTP status {status}): {message}")]
    Conflict { status: u16, message: String },
    #[error("invalid WebDAV response: {0}")]
    InvalidResponse(String),
    #[error("invalid WebDAV request: {0}")]
    InvalidInput(String),
    #[error("WebDAV download was cancelled")]
    Cancelled,
    #[error("WebDAV download output failed: {0}")]
    Io(#[from] std::io::Error),
}

impl WebDavError {
    /// Returns the HTTP status code when the error came from an HTTP response.
    #[must_use]
    pub const fn http_status(&self) -> Option<u16> {
        match self {
            Self::HttpStatus { status, .. } | Self::Conflict { status, .. } => Some(*status),
            Self::InvalidServer(_)
            | Self::Request(_)
            | Self::InvalidXml(_)
            | Self::MissingItem
            | Self::InvalidResponse(_)
            | Self::InvalidInput(_)
            | Self::Cancelled
            | Self::Io(_) => None,
        }
    }
}

/// Parses the relevant resource properties in a WebDAV `multistatus` XML body.
pub fn parse_multistatus(xml: &str) -> Result<Vec<Item>, WebDavError> {
    let document = roxmltree::Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            nodes_limit: MAX_MULTISTATUS_NODES,
            ..roxmltree::ParsingOptions::default()
        },
    )
    .map_err(|error| WebDavError::InvalidXml(error.to_string()))?;
    let root = document.root_element();
    if !named(root, "multistatus") {
        return Err(WebDavError::InvalidXml(
            "expected a WebDAV multistatus root element".into(),
        ));
    }
    let mut items = Vec::new();

    for response in root
        .children()
        .filter(|node| node.is_element() && named(*node, "response"))
    {
        let Some(href) = child(response, "href").and_then(|node| node.text()) else {
            continue;
        };
        let href = href.trim();
        if href.is_empty()
            || !child(response, "status")
                .and_then(|node| node.text())
                .is_none_or(is_success_status)
        {
            continue;
        }

        let mut item = Item {
            href: href.replace('#', "%23"),
            ..Item::default()
        };

        for propstat in response
            .children()
            .filter(|node| node.is_element() && named(*node, "propstat"))
        {
            if !child(propstat, "status")
                .and_then(|node| node.text())
                .is_none_or(is_success_status)
            {
                continue;
            }
            let Some(properties) = child(propstat, "prop") else {
                continue;
            };
            for property in properties.children().filter(|node| node.is_element()) {
                read_property(&mut item, property);
            }
        }

        let trimmed_href = item.href.trim_end_matches('/').to_owned();
        if !item.is_collection {
            item.href.clone_from(&trimmed_href);
        }
        if item.display_name.as_deref().is_none_or(str::is_empty) {
            let last_segment = trimmed_href.rsplit('/').next().unwrap_or_default();
            item.display_name = Some(percent_decode(last_segment));
        }
        items.push(item);
    }
    Ok(items)
}

async fn read_dav_text(mut response: Response, limit: usize) -> Result<String, WebDavError> {
    let too_large =
        || WebDavError::InvalidResponse(format!("WebDAV response exceeds the {limit} byte limit"));
    if response
        .content_length()
        .is_some_and(|len| len > limit as u64)
    {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if chunk.len() > limit - bytes.len() {
            return Err(too_large());
        }
        bytes.extend_from_slice(&chunk);
    }
    if let Some(utf16) = bytes
        .strip_prefix(&[0xff, 0xfe])
        .or_else(|| bytes.strip_prefix(&[0xfe, 0xff]))
    {
        let little_endian = bytes[0] == 0xff;
        let (pairs, remainder) = utf16.as_chunks::<2>();
        if !remainder.is_empty() {
            return Err(WebDavError::InvalidXml(
                "incomplete UTF-16 code unit".into(),
            ));
        }
        let words = pairs.iter().copied().map(if little_endian {
            u16::from_le_bytes
        } else {
            u16::from_be_bytes
        });
        return Ok(char::decode_utf16(words)
            .map(|value| value.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect());
    }
    Ok(
        String::from_utf8_lossy(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
            .into_owned(),
    )
}

/// An asynchronous WebDAV client.
///
/// The underlying HTTP client is injectable so callers can configure TLS,
/// redirect behavior, proxies, and cookie jars, and tests can use loopback
/// fixtures without contacting an external server.
pub struct Client {
    server: Url,
    base_path: String,
    cached_base_href: Mutex<Option<String>>,
    credentials: Option<(String, String)>,
    custom_headers: HeaderMap,
    user_agent: Option<HeaderValue>,
    http: reqwest::Client,
}

impl Client {
    /// Creates a client for an HTTP or HTTPS WebDAV server.
    ///
    /// The default HTTP client applies a 10-minute request timeout, matching
    /// the C# client's `Timeout = TimeSpan(0, 10, 0)`. Automatic gzip/deflate
    /// decompression is enabled, mirroring `AutomaticDecompression = Deflate | GZip`.
    pub fn new(server: impl AsRef<str>) -> Result<Self, WebDavError> {
        let mut server = Url::parse(server.as_ref())
            .map_err(|error| WebDavError::InvalidServer(error.to_string()))?;
        if !matches!(server.scheme(), "http" | "https") || server.host_str().is_none() {
            return Err(WebDavError::InvalidServer(
                "only absolute HTTP and HTTPS URLs are supported".to_owned(),
            ));
        }
        server.set_path("/");
        server.set_query(None);
        server.set_fragment(None);
        Ok(Self {
            server,
            base_path: "/".to_owned(),
            cached_base_href: Mutex::new(None),
            credentials: None,
            custom_headers: HeaderMap::new(),
            user_agent: None,
            http: reqwest::Client::builder()
                .timeout(DEFAULT_REQUEST_TIMEOUT)
                // The C# handler kept cookies across requests (sessions,
                // Cloudflare); reqwest only does with an explicit store.
                .cookie_store(true)
                .build()?,
        })
    }

    /// Sets the root path used for WebDAV resources (default: `/`).
    #[must_use]
    pub fn with_base_path(mut self, path: impl AsRef<str>) -> Self {
        let trimmed = path.as_ref().trim_matches('/');
        self.base_path = if trimmed.is_empty() {
            "/".to_owned()
        } else {
            format!("/{trimmed}/")
        };
        self.cached_base_href = Mutex::new(None);
        self
    }

    /// Sets credentials used for HTTP Basic authentication.
    #[must_use]
    pub fn with_credentials(
        mut self,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        self.credentials = Some((username.into(), password.into()));
        self
    }

    /// Sets a caller-configured reqwest client.
    #[must_use]
    pub fn with_http_client(mut self, http: reqwest::Client) -> Self {
        self.http = http;
        self
    }

    /// Sets a custom User-Agent request header.
    pub fn with_user_agent(mut self, user_agent: &str) -> Result<Self, WebDavError> {
        self.user_agent = Some(HeaderValue::from_str(user_agent).map_err(|error| {
            WebDavError::InvalidInput(format!("invalid User-Agent header: {error}"))
        })?);
        Ok(self)
    }

    /// Adds a header that will be included in all requests.
    pub fn with_header(mut self, name: &str, value: &str) -> Result<Self, WebDavError> {
        let name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|error| WebDavError::InvalidInput(error.to_string()))?;
        let value = HeaderValue::from_str(value)
            .map_err(|error| WebDavError::InvalidInput(error.to_string()))?;
        self.custom_headers.insert(name, value);
        Ok(self)
    }

    /// Resolves a WebDAV path to an absolute URL, including base-path discovery.
    pub async fn get_server_url(
        &self,
        path: &str,
        append_trailing_slash: bool,
    ) -> Result<Url, WebDavError> {
        if let Ok(url) = Url::parse(path)
            && matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some()
        {
            return Ok(url);
        }

        let base_href = self.discover_base_href().await?;
        let mut root = self.resolve_href(&base_href, "")?;
        if path.is_empty() {
            return Ok(root);
        }

        let base_path = percent_decode(root.path().trim_end_matches('/'));
        let target_path = if path_starts_with_base(path, root.path()) {
            path.to_owned()
        } else {
            format!(
                "{}/{}",
                base_path.trim_end_matches('/'),
                path.trim_start_matches('/')
            )
        };
        root = root
            .join(&encode_plain_path(&target_path))
            .map_err(|error| WebDavError::InvalidInput(error.to_string()))?;
        if append_trailing_slash && !root.path().ends_with('/') {
            let new_path = format!("{}/", root.path());
            root = root
                .join(&new_path)
                .map_err(|error| WebDavError::InvalidInput(error.to_string()))?;
        }
        Ok(root)
    }

    /// Lists files and directories below `path`.
    pub async fn list(&self, path: &str, depth: Option<u32>) -> Result<Vec<Item>, WebDavError> {
        let url = self.get_server_url(path, true).await?;
        let response = self.propfind(url.clone(), depth).await?;
        let items = parse_multistatus(&read_dav_text(response, MAX_MULTISTATUS_BYTES).await?)?;
        Ok(items
            .into_iter()
            .filter(|item| !item.is_collection || !same_resource(&url, &item.href))
            .collect())
    }

    /// Lists an AllSync/Nextcloud-style shared path, explicitly using Basic auth.
    pub async fn list_shared(
        &self,
        path: &str,
        depth: Option<u32>,
    ) -> Result<Vec<Item>, WebDavError> {
        let url = self.shared_url(path)?;
        let response = self.propfind(url.clone(), depth).await?;
        let items = parse_multistatus(&read_dav_text(response, MAX_MULTISTATUS_BYTES).await?)?;
        Ok(items
            .into_iter()
            .filter(|item| !item.is_collection || !same_resource(&url, &item.href))
            .collect())
    }

    /// Compatibility alias for the former curl implementation.
    pub async fn list_shared_curl(
        &self,
        path: &str,
        depth: Option<u32>,
    ) -> Result<Vec<Item>, WebDavError> {
        self.list_shared(path, depth).await
    }

    /// Retrieves metadata for a directory.
    pub async fn get_folder(&self, path: &str) -> Result<Item, WebDavError> {
        self.get_item(path, true).await
    }

    /// Retrieves metadata for a file.
    pub async fn get_file(&self, path: &str) -> Result<Item, WebDavError> {
        self.get_item(path, false).await
    }

    /// Downloads a file and returns its bytes.
    pub async fn download(&self, path: &str) -> Result<Vec<u8>, WebDavError> {
        // The C# client accepts a server that answers with partial content.
        self.download_with_headers(path, None, &[StatusCode::OK, StatusCode::PARTIAL_CONTENT])
            .await
    }

    /// Downloads a byte range (inclusive endpoints), returning the response bytes.
    pub async fn download_partial(
        &self,
        path: &str,
        start: u64,
        end: u64,
    ) -> Result<Vec<u8>, WebDavError> {
        if end < start {
            return Err(WebDavError::InvalidInput(
                "range end must not be less than range start".to_owned(),
            ));
        }
        let range = HeaderValue::from_str(&format!("bytes={start}-{end}"))
            .map_err(|error| WebDavError::InvalidInput(error.to_string()))?;
        let mut headers = HeaderMap::new();
        headers.insert(
            HeaderName::from_static("translate"),
            HeaderValue::from_static("f"),
        );
        headers.insert(reqwest::header::RANGE, range);
        // A range request must be answered with 206: a 200 would be the whole
        // file and would silently corrupt the assembled download.
        let bytes = self
            .download_with_headers(path, Some(headers), &[StatusCode::PARTIAL_CONTENT])
            .await?;
        let expected = end - start + 1;
        if bytes.len() as u64 != expected {
            return Err(WebDavError::InvalidResponse(format!(
                "requested {expected} bytes for range {start}-{end}, received {}",
                bytes.len()
            )));
        }
        Ok(bytes)
    }

    /// Downloads a file or inclusive byte range directly into an async writer.
    ///
    /// The progress callback receives the cumulative number of bytes written
    /// and the response body's total size, if known. Cancellation returns
    /// [`WebDavError::Cancelled`]; bytes already written are left with the
    /// caller to keep or discard.
    pub async fn download_to_writer<W, F>(
        &self,
        path: &str,
        writer: &mut W,
        range: Option<(u64, u64)>,
        mut progress: F,
        cancellation: CancellationToken,
    ) -> Result<(), WebDavError>
    where
        W: AsyncWrite + Unpin,
        F: FnMut(u64, Option<u64>),
    {
        if cancellation.is_cancelled() {
            return Err(WebDavError::Cancelled);
        }

        let mut headers = merge_headers(&self.custom_headers, None);
        headers.insert(
            HeaderName::from_static("translate"),
            HeaderValue::from_static("f"),
        );
        if let Some((start, end)) = range {
            if end < start {
                return Err(WebDavError::InvalidInput(
                    "range end must not be less than range start".to_owned(),
                ));
            }
            headers.insert(
                reqwest::header::RANGE,
                HeaderValue::from_str(&format!("bytes={start}-{end}"))
                    .map_err(|error| WebDavError::InvalidInput(error.to_string()))?,
            );
        }

        let url = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(WebDavError::Cancelled),
            url = self.get_server_url(path, false) => url?,
        };
        let response = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(WebDavError::Cancelled),
            response = self.send(Method::GET, url, headers, None) => response?,
        };
        // A range request must be answered with 206 (and a plain one with
        // 200): accepting the full body for a segment would silently corrupt
        // the assembled file.
        let expected_status = if range.is_some() {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        };
        if response.status() != expected_status {
            return Err(status_error(response, "Failed retrieving file.", false).await);
        }

        let total = response.content_length();
        let mut response = response;
        let mut downloaded = 0_u64;
        loop {
            let chunk = tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Err(WebDavError::Cancelled),
                chunk = response.chunk() => chunk?,
            };
            let Some(chunk) = chunk else {
                break;
            };
            tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Err(WebDavError::Cancelled),
                result = writer.write_all(&chunk) => result?,
            }
            downloaded = downloaded.saturating_add(chunk.len() as u64);
            progress(downloaded, total);
        }
        tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(WebDavError::Cancelled),
            result = writer.flush() => result?,
        }
        if let Some((start, end)) = range {
            let expected = end - start + 1;
            if downloaded != expected {
                return Err(WebDavError::InvalidResponse(format!(
                    "requested {expected} bytes for range {start}-{end}, received {downloaded}"
                )));
            }
        }
        Ok(())
    }

    /// Uploads bytes to `name` inside `remote_path`.
    pub async fn upload(
        &self,
        remote_path: &str,
        content: &[u8],
        name: &str,
    ) -> Result<bool, WebDavError> {
        let path = join_resource(remote_path, name);
        let url = self.get_server_url(&path, false).await?;
        let response = self
            .send(
                Method::PUT,
                url,
                self.custom_headers.clone(),
                Some(content.to_vec()),
            )
            .await?;
        ensure_allowed(
            response,
            &[StatusCode::OK, StatusCode::NO_CONTENT, StatusCode::CREATED],
            "Failed uploading file.",
        )
        .await?;
        Ok(true)
    }

    /// Uploads a segment at the requested byte range.
    pub async fn upload_partial(
        &self,
        remote_path: &str,
        content: &[u8],
        name: &str,
        start: u64,
        end: u64,
    ) -> Result<bool, WebDavError> {
        if content.is_empty() {
            return Err(WebDavError::InvalidInput(
                "partial upload content must not be empty".to_owned(),
            ));
        }
        if start.checked_add(content.len() as u64) != Some(end) {
            return Err(WebDavError::InvalidInput(
                "content length plus start must equal end".to_owned(),
            ));
        }
        let path = join_resource(remote_path, name);
        let url = self.get_server_url(&path, false).await?;
        let mut headers = self.custom_headers.clone();
        headers.insert(
            reqwest::header::CONTENT_RANGE,
            // Content-Range is inclusive of the last byte; `end` is exclusive.
            HeaderValue::from_str(&format!("bytes {start}-{}/*", end - 1))
                .map_err(|error| WebDavError::InvalidInput(error.to_string()))?,
        );
        let response = self
            .send(Method::PUT, url, headers, Some(content.to_vec()))
            .await?;
        ensure_allowed(
            response,
            &[StatusCode::OK, StatusCode::NO_CONTENT, StatusCode::CREATED],
            "Failed uploading file.",
        )
        .await?;
        Ok(true)
    }

    /// Creates a directory.
    pub async fn create_dir(&self, remote_path: &str, name: &str) -> Result<bool, WebDavError> {
        let path = join_resource(remote_path, name);
        let url = self.get_server_url(&path, false).await?;
        let method = Method::from_bytes(b"MKCOL")
            .map_err(|error| WebDavError::InvalidInput(error.to_string()))?;
        let response = self
            .send(method, url, self.custom_headers.clone(), None)
            .await?;
        if response.status() == StatusCode::CONFLICT {
            return Err(status_error(response, "Failed creating folder.", true).await);
        }
        ensure_allowed(
            response,
            &[StatusCode::OK, StatusCode::NO_CONTENT, StatusCode::CREATED],
            "Failed creating folder.",
        )
        .await?;
        Ok(true)
    }

    /// Deletes a directory.
    pub async fn delete_folder(&self, path: &str) -> Result<(), WebDavError> {
        self.delete(path, true).await
    }

    /// Deletes a file.
    pub async fn delete_file(&self, path: &str) -> Result<(), WebDavError> {
        self.delete(path, false).await
    }

    /// Moves a directory.
    pub async fn move_folder(&self, source: &str, destination: &str) -> Result<bool, WebDavError> {
        self.transfer_resource("MOVE", source, destination, true)
            .await
    }

    /// Moves a file.
    pub async fn move_file(&self, source: &str, destination: &str) -> Result<bool, WebDavError> {
        self.transfer_resource("MOVE", source, destination, false)
            .await
    }

    /// Copies a file.
    pub async fn copy_file(&self, source: &str, destination: &str) -> Result<bool, WebDavError> {
        self.transfer_resource("COPY", source, destination, false)
            .await
    }

    /// Copies a directory.
    pub async fn copy_folder(&self, source: &str, destination: &str) -> Result<bool, WebDavError> {
        self.transfer_resource("COPY", source, destination, true)
            .await
    }

    async fn get_item(&self, path: &str, folder: bool) -> Result<Item, WebDavError> {
        let url = self.get_server_url(path, folder).await?;
        let response = self.propfind(url, Some(1)).await?;
        parse_multistatus(&read_dav_text(response, MAX_MULTISTATUS_BYTES).await?)?
            .into_iter()
            .next()
            .ok_or(WebDavError::MissingItem)
    }

    async fn propfind(&self, url: Url, depth: Option<u32>) -> Result<Response, WebDavError> {
        let mut headers = self.custom_headers.clone();
        if let Some(depth) = depth {
            headers.insert(
                HeaderName::from_static("depth"),
                HeaderValue::from_str(&depth.to_string())
                    .map_err(|error| WebDavError::InvalidInput(error.to_string()))?,
            );
        }
        headers.insert(
            reqwest::header::CONTENT_TYPE,
            HeaderValue::from_static("text/xml"),
        );
        let body = PROPFIND_BODY.as_bytes().to_vec();
        let response = self
            .send(
                Method::from_bytes(b"PROPFIND")
                    .map_err(|error| WebDavError::InvalidInput(error.to_string()))?,
                url,
                headers,
                Some(body),
            )
            .await?;
        ensure_allowed(
            response,
            &[StatusCode::OK, StatusCode::MULTI_STATUS],
            "Failed retrieving items in folder.",
        )
        .await
    }

    async fn download_with_headers(
        &self,
        path: &str,
        additional_headers: Option<HeaderMap>,
        allowed: &[StatusCode],
    ) -> Result<Vec<u8>, WebDavError> {
        let url = self.get_server_url(path, false).await?;
        let mut headers = merge_headers(&self.custom_headers, additional_headers);
        headers.insert(
            HeaderName::from_static("translate"),
            HeaderValue::from_static("f"),
        );
        let response = self.send(Method::GET, url, headers, None).await?;
        let response = ensure_allowed(response, allowed, "Failed retrieving file.").await?;
        Ok(response.bytes().await?.to_vec())
    }

    async fn delete(&self, path: &str, folder: bool) -> Result<(), WebDavError> {
        let url = self.get_server_url(path, folder).await?;
        let response = self
            .send(Method::DELETE, url, self.custom_headers.clone(), None)
            .await?;
        ensure_allowed(
            response,
            &[StatusCode::OK, StatusCode::NO_CONTENT],
            "Failed deleting item.",
        )
        .await?;
        Ok(())
    }

    async fn transfer_resource(
        &self,
        method: &str,
        source: &str,
        destination: &str,
        folder: bool,
    ) -> Result<bool, WebDavError> {
        let source_url = self.get_server_url(source, folder).await?;
        let destination_url = self.get_server_url(destination, folder).await?;
        let mut headers = self.custom_headers.clone();
        headers.insert(
            HeaderName::from_static("destination"),
            HeaderValue::from_str(destination_url.as_str())
                .map_err(|error| WebDavError::InvalidInput(error.to_string()))?,
        );
        let is_move = method == "MOVE";
        let method = Method::from_bytes(method.as_bytes())
            .map_err(|error| WebDavError::InvalidInput(error.to_string()))?;
        let body = method.as_str().as_bytes().to_vec();
        let response = self.send(method, source_url, headers, Some(body)).await?;
        ensure_allowed(
            response,
            // 204: the destination already existed and was overwritten.
            &[StatusCode::OK, StatusCode::CREATED, StatusCode::NO_CONTENT],
            if is_move {
                "Failed moving file."
            } else {
                "Failed copying file."
            },
        )
        .await?;
        Ok(true)
    }

    async fn discover_base_href(&self) -> Result<String, WebDavError> {
        if let Some(href) = self
            .cached_base_href
            .lock()
            .map_err(|error| WebDavError::InvalidInput(error.to_string()))?
            .clone()
        {
            return Ok(href);
        }
        let url = self.build_url(&self.base_path)?;
        let response = self.propfind(url, Some(1)).await?;
        let href = parse_multistatus(&read_dav_text(response, MAX_MULTISTATUS_BYTES).await?)?
            .into_iter()
            .next()
            .ok_or(WebDavError::MissingItem)?
            .href;
        *self
            .cached_base_href
            .lock()
            .map_err(|error| WebDavError::InvalidInput(error.to_string()))? = Some(href.clone());
        Ok(href)
    }

    fn shared_url(&self, path: &str) -> Result<Url, WebDavError> {
        let base = self.base_path.trim_end_matches('/');
        let normalized_path = path.replace('\\', "/");
        let encoded_path = encode_plain_path(&normalized_path);
        let joined = if encoded_path.trim_matches('/').is_empty() {
            if base.is_empty() {
                "/".to_owned()
            } else {
                format!("{base}/")
            }
        } else if base.is_empty() {
            format!("/{}/", encoded_path.trim_matches('/'))
        } else {
            format!("{base}/{}/", encoded_path.trim_matches('/'))
        };
        self.build_url(&joined)
    }

    fn build_url(&self, path: &str) -> Result<Url, WebDavError> {
        let path = encode_path(path);
        let absolute_path = if path.starts_with('/') {
            path
        } else {
            format!("/{path}")
        };
        self.server
            .join(&absolute_path)
            .map_err(|error| WebDavError::InvalidInput(error.to_string()))
    }

    fn resolve_href(&self, href: &str, relative_path: &str) -> Result<Url, WebDavError> {
        if let Ok(mut absolute) = Url::parse(href)
            && matches!(absolute.scheme(), "http" | "https")
            && absolute.host_str().is_some()
        {
            if !relative_path.is_empty() {
                let joined = format!(
                    "{}/{}",
                    absolute.path().trim_end_matches('/'),
                    relative_path.trim_start_matches('/')
                );
                absolute = absolute
                    .join(&encode_path(&joined))
                    .map_err(|error| WebDavError::InvalidInput(error.to_string()))?;
            }
            return Ok(absolute);
        }
        let base = if href.trim().is_empty() {
            self.base_path.as_str()
        } else {
            href
        };
        let path = if relative_path.is_empty() {
            base.to_owned()
        } else {
            format!(
                "{}/{}",
                base.trim_end_matches('/'),
                relative_path.trim_start_matches('/')
            )
        };
        self.build_url(&path)
    }

    async fn send(
        &self,
        method: Method,
        url: Url,
        mut headers: HeaderMap,
        body: Option<Vec<u8>>,
    ) -> Result<Response, WebDavError> {
        if let Some(user_agent) = &self.user_agent {
            headers.insert(USER_AGENT, user_agent.clone());
        } else {
            headers.insert(
                USER_AGENT,
                HeaderValue::from_static(concat!("webdav-client/", env!("CARGO_PKG_VERSION"))),
            );
        }
        // Basic credentials and caller-supplied sensitive headers belong to
        // the configured server only; a server-supplied absolute href must
        // not be able to redirect them to another origin.
        let trusted = same_origin(&self.server, &url);
        if !trusted {
            for name in self.custom_headers.keys() {
                headers.remove(name);
            }
        }
        let mut request = self.http.request(method, url).headers(headers);
        if trusted && let Some((username, password)) = self.credentials.as_ref() {
            request = request.basic_auth(username, Some(password));
        }
        if let Some(body) = body {
            request = request.body(body);
        }
        Ok(request.send().await?)
    }
}

async fn ensure_allowed(
    response: Response,
    allowed: &[StatusCode],
    message: &str,
) -> Result<Response, WebDavError> {
    if allowed.contains(&response.status()) {
        Ok(response)
    } else {
        Err(status_error(response, message, false).await)
    }
}

async fn status_error(response: Response, message: &str, conflict: bool) -> WebDavError {
    let status = response.status().as_u16();
    let response_message = read_dav_text(response, 64 * 1024).await.unwrap_or_default();
    let message = if response_message.is_empty() {
        message.to_owned()
    } else {
        format!("{message} {response_message}")
    };
    if conflict {
        WebDavError::Conflict { status, message }
    } else {
        WebDavError::HttpStatus { status, message }
    }
}

fn read_property(item: &mut Item, property: roxmltree::Node<'_, '_>) {
    let value = property.text().unwrap_or_default();
    match property.tag_name().name().to_ascii_lowercase().as_str() {
        "creationdate" => {
            if let Some(date) = parse_date(value) {
                item.creation_date = Some(date);
            }
        }
        "getlastmodified" => {
            if let Some(date) = parse_date(value) {
                item.last_modified = Some(date);
            }
        }
        "displayname" if !value.is_empty() => item.display_name = Some(value.to_owned()),
        "getcontentlength" => {
            // C# uses long.TryParse and rejects negatives; an out-of-range
            // u64 would otherwise become a "known" size of i64::MAX.
            if let Ok(length) = value.trim().parse::<i64>()
                && length >= 0
            {
                item.content_length = Some(length as u64);
            }
        }
        "getcontenttype" => item.content_type = Some(value.to_owned()),
        "getetag" => item.etag = Some(value.to_owned()),
        "iscollection" => item.is_collection = read_bool(value),
        "resourcetype" => {
            item.is_collection = property
                .children()
                .any(|node| node.is_element() && named(node, "collection"));
        }
        "hidden" | "ishidden" => {
            item.is_hidden = property.children().all(|node| !node.is_element())
                && value.trim().is_empty()
                || read_bool(value);
        }
        _ => {}
    }
}

/// Parses a server timestamp leniently, mirroring the C#
/// `DateTime.TryParse(value, InvariantCulture, AssumeUniversal | AdjustToUniversal)`:
/// values with an explicit offset are converted to UTC, and values with no
/// timezone at all are assumed to already be UTC.
fn parse_date(value: &str) -> Option<DateTime<Utc>> {
    let value = value.trim();
    if let Ok(date) = DateTime::parse_from_rfc3339(value) {
        return Some(date.with_timezone(&Utc));
    }
    if let Ok(date) = DateTime::parse_from_rfc2822(value) {
        return Some(date.with_timezone(&Utc));
    }
    // Offsets without a colon (e.g. `+0000`), which RFC 3339 parsing rejects.
    for format in ["%Y-%m-%dT%H:%M:%S%.f%z", "%Y-%m-%d %H:%M:%S%.f%z"] {
        if let Ok(date) = DateTime::parse_from_str(value, format) {
            return Some(date.with_timezone(&Utc));
        }
    }
    // Timezone-free datetimes are UTC (AssumeUniversal in the C# original).
    for format in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.fZ",
        "%Y/%m/%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
        "%a, %d %b %Y %H:%M:%S%.f",
        "%d %b %Y %H:%M:%S%.f",
        "%m/%d/%Y %H:%M:%S%.f",
        "%m/%d/%Y %H:%M",
    ] {
        if let Ok(date) = chrono::NaiveDateTime::parse_from_str(value, format) {
            return Some(date.and_utc());
        }
    }
    for format in ["%Y-%m-%d", "%Y/%m/%d", "%m/%d/%Y"] {
        if let Ok(date) = chrono::NaiveDate::parse_from_str(value, format)
            && let Some(date) = date.and_hms_opt(0, 0, 0)
        {
            return Some(date.and_utc());
        }
    }
    None
}

fn read_bool(value: &str) -> bool {
    value.trim() == "1" || value.trim().eq_ignore_ascii_case("true")
}

fn is_success_status(status: &str) -> bool {
    if status.trim().is_empty() {
        return true;
    }
    status
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .is_some_and(|code| (200..300).contains(&code))
}

fn named(node: roxmltree::Node<'_, '_>, name: &str) -> bool {
    node.tag_name().name().eq_ignore_ascii_case(name)
}

fn child<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    name: &str,
) -> Option<roxmltree::Node<'a, 'input>> {
    node.children()
        .find(|child| child.is_element() && named(*child, name))
}

fn path_starts_with_base(path: &str, base_path: &str) -> bool {
    // The base comes from a URL (percent-escaped) while caller paths are plain
    // text, so compare the decoded forms.
    let path = percent_decode(path.trim_start_matches('/')).to_ascii_lowercase();
    let base = percent_decode(base_path.trim_matches('/')).to_ascii_lowercase();
    if base.is_empty() {
        return true;
    }
    path.strip_prefix(&base)
        .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('/'))
}

fn same_origin(server: &Url, target: &Url) -> bool {
    server.scheme() == target.scheme()
        && server.host_str() == target.host_str()
        && server.port_or_known_default() == target.port_or_known_default()
}

fn same_resource(parent: &Url, href: &str) -> bool {
    let resolved = parent.join(href);
    let Ok(resolved) = resolved else {
        return false;
    };
    // Like the C# full-URL comparison: same host, same query, same path.
    same_origin(parent, &resolved)
        && resolved.query() == parent.query()
        && percent_decode(resolved.path().trim_end_matches('/'))
            .eq_ignore_ascii_case(&percent_decode(parent.path().trim_end_matches('/')))
}

fn join_resource(parent: &str, name: &str) -> String {
    format!(
        "{}/{}",
        parent.trim_end_matches('/'),
        name.trim_start_matches('/')
    )
}

/// Encodes a path that may already contain percent escapes (an href).
fn encode_path(path: &str) -> String {
    encode_path_with(path, true)
}

/// Encodes a caller-supplied path: it is plain text, so a literal `%` is
/// escaped too (a folder named `100%41` must not address `100A`).
fn encode_plain_path(path: &str) -> String {
    encode_path_with(path, false)
}

fn encode_path_with(path: &str, keep_escapes: bool) -> String {
    let bytes = path.as_bytes();
    let mut encoded = String::with_capacity(path.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if keep_escapes
            && byte == b'%'
            && index + 2 < bytes.len()
            && bytes[index + 1].is_ascii_hexdigit()
            && bytes[index + 2].is_ascii_hexdigit()
        {
            encoded.push('%');
            encoded.push(char::from(bytes[index + 1]));
            encoded.push(char::from(bytes[index + 2]));
            index += 3;
        } else if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            encoded.push(char::from(byte));
            index += 1;
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{byte:02X}");
            index += 1;
        }
    }
    encoded
}

/// Merges configured headers with per-call ones. Per-call values replace a
/// configured value instead of appending a second header line (`Range` must
/// not be sent twice).
fn merge_headers(configured: &HeaderMap, per_call: Option<HeaderMap>) -> HeaderMap {
    let mut headers = configured.clone();
    if let Some(extra) = per_call {
        for (name, value) in extra.iter() {
            headers.insert(name.clone(), value.clone());
        }
    }
    headers
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let high = (bytes[index + 1] as char).to_digit(16);
            let low = (bytes[index + 2] as char).to_digit(16);
            if let (Some(high), Some(low)) = (high, low) {
                decoded.push(((high << 4) | low) as u8);
                index += 3;
                continue;
            }
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    match String::from_utf8(decoded) {
        Ok(text) => text,
        // .NET keeps escapes that are not valid UTF-8 literal; returning the
        // original keeps distinct names distinct instead of collapsing both
        // to U+FFFD.
        Err(_) => value.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{DEFAULT_REQUEST_TIMEOUT, merge_headers, parse_date, percent_decode, same_origin};

    #[test]
    fn percent_decoding_keeps_invalid_utf8_escapes_distinct() {
        assert_eq!(percent_decode("caf%C3%A9.txt"), "café.txt");
        assert_ne!(percent_decode("a%FF.bin"), percent_decode("a%FE.bin"));
    }

    #[test]
    fn per_call_headers_replace_configured_ones() {
        use reqwest::header::{HeaderMap, HeaderValue, RANGE};

        let mut configured = HeaderMap::new();
        configured.insert(RANGE, HeaderValue::from_static("bytes=0-9"));
        let mut per_call = HeaderMap::new();
        per_call.insert(RANGE, HeaderValue::from_static("bytes=5-7"));

        let merged = merge_headers(&configured, Some(per_call));

        assert_eq!(merged.get_all(RANGE).iter().count(), 1);
        assert_eq!(
            merged.get(RANGE).and_then(|value| value.to_str().ok()),
            Some("bytes=5-7")
        );
    }

    #[test]
    fn credentials_are_scoped_to_the_configured_origin() {
        let server = match url::Url::parse("https://dav.example.com/base") {
            Ok(url) => url,
            Err(error) => panic!("fixture URL should parse: {error}"),
        };
        for (target, expected) in [
            ("https://dav.example.com/other/file", true),
            ("https://dav.example.com:443/file", true),
            ("http://dav.example.com/file", false),
            ("https://dav.example.com:8443/file", false),
            ("https://evil.example/collect", false),
            ("https://dav.example.com.evil.example/", false),
        ] {
            let target = match url::Url::parse(target) {
                Ok(url) => url,
                Err(error) => panic!("fixture URL should parse: {error}"),
            };
            assert_eq!(same_origin(&server, &target), expected, "{target}");
        }
    }

    #[test]
    fn default_request_timeout_is_ten_minutes() {
        assert_eq!(DEFAULT_REQUEST_TIMEOUT, Duration::from_secs(10 * 60));
    }

    #[test]
    fn timezone_free_dates_are_treated_as_utc() {
        for (value, expected) in [
            ("2024-01-02T03:04:05", "2024-01-02T03:04:05+00:00"),
            ("2024-01-02T03:04:05.25", "2024-01-02T03:04:05.250+00:00"),
            ("2024-01-02 03:04:05", "2024-01-02T03:04:05+00:00"),
            ("2024-01-02 03:04:05Z", "2024-01-02T03:04:05+00:00"),
            ("2024/01/02 03:04:05", "2024-01-02T03:04:05+00:00"),
            ("2024-01-02T03:04", "2024-01-02T03:04:00+00:00"),
            ("Tue, 02 Jan 2024 03:04:05", "2024-01-02T03:04:05+00:00"),
            ("02 Jan 2024 03:04:05", "2024-01-02T03:04:05+00:00"),
            ("2024-01-02", "2024-01-02T00:00:00+00:00"),
        ] {
            assert_eq!(
                parse_date(value).map(|date| date.to_rfc3339()),
                Some(expected.to_owned()),
                "unexpected parse for {value}"
            );
        }
    }

    #[test]
    fn dates_with_offsets_are_converted_to_utc() {
        for (value, expected) in [
            ("2024-01-02T03:04:05Z", "2024-01-02T03:04:05+00:00"),
            ("2024-01-02T03:04:05+02:00", "2024-01-02T01:04:05+00:00"),
            ("2024-01-02T03:04:05+0200", "2024-01-02T01:04:05+00:00"),
            ("Tue, 02 Jan 2024 03:04:05 GMT", "2024-01-02T03:04:05+00:00"),
        ] {
            assert_eq!(
                parse_date(value).map(|date| date.to_rfc3339()),
                Some(expected.to_owned()),
                "unexpected parse for {value}"
            );
        }
    }

    #[test]
    fn unparseable_dates_stay_none() {
        assert_eq!(parse_date("not a date"), None);
        assert_eq!(parse_date(""), None);
    }
}
