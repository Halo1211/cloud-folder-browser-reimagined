use reqwest::{Client, Method, Response};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use thiserror::Error;
use url::Url;

use crate::models::{
    ApiError, Disk, FilesResourceList, LastUploadedResourceList, Link, Operation, Resource,
    ResourceList,
};

const API_BASE_URL: &str = "https://cloud-api.yandex.net/";
type Query = Vec<(String, String)>;

/// Errors returned by the Yandex Disk client.
#[derive(Debug, Error)]
pub enum ClientError {
    #[error("request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("invalid JSON response: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Yandex Disk API returned an error: {0:?}")]
    Api(ApiError),
    #[error("invalid API base URL: {0}")]
    InvalidBaseUrl(String),
}

/// Asynchronous client for Yandex Disk API v1.
#[derive(Clone)]
pub struct RestClient {
    client: Client,
    access_token: Option<String>,
    base_url: String,
}

impl std::fmt::Debug for RestClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RestClient")
            .field("base_url", &self.base_url)
            .field("access_token", &"<redacted>")
            .finish_non_exhaustive()
    }
}

/// The default transport: a stalled server must not hang a request forever
/// (the C# client used a 100 s request timeout).
fn default_http_client() -> Client {
    Client::builder()
        .timeout(std::time::Duration::from_secs(100))
        .build()
        .unwrap_or_default()
}

impl RestClient {
    /// Create an authenticated client using the official API endpoint.
    pub fn new(access_token: impl Into<String>) -> Self {
        Self {
            client: default_http_client(),
            access_token: Some(access_token.into()),
            base_url: API_BASE_URL.to_owned(),
        }
    }

    /// Create a client with a custom base URL, useful for proxies and test servers.
    pub fn with_base_url(
        access_token: impl Into<String>,
        base_url: impl AsRef<str>,
    ) -> Result<Self, ClientError> {
        Self::with_http_client(default_http_client(), Some(access_token.into()), base_url)
    }

    /// Create a client with an injected HTTP client and custom endpoint.
    pub fn with_http_client(
        client: Client,
        access_token: Option<String>,
        base_url: impl AsRef<str>,
    ) -> Result<Self, ClientError> {
        let value = base_url.as_ref();
        let mut parsed =
            Url::parse(value).map_err(|error| ClientError::InvalidBaseUrl(error.to_string()))?;
        if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
            return Err(ClientError::InvalidBaseUrl(value.to_owned()));
        }
        if !parsed.path().ends_with('/') {
            let path = format!("{}/", parsed.path());
            parsed.set_path(&path);
        }
        // Endpoints are appended to the base string, so a query or fragment
        // would swallow them ("...?token=xv1/disk/").
        parsed.set_query(None);
        parsed.set_fragment(None);
        Ok(Self {
            client,
            access_token,
            base_url: parsed.to_string(),
        })
    }

    /// Return the configured HTTP client.
    pub fn http_client(&self) -> &Client {
        &self.client
    }

    /// Clone this client with a different HTTP transport.
    ///
    /// The access token and API base URL are preserved.
    pub fn with_http_client_override(&self, client: Client) -> Self {
        Self {
            client,
            access_token: self.access_token.clone(),
            base_url: self.base_url.clone(),
        }
    }

    async fn execute<T: DeserializeOwned>(
        &self,
        method: Method,
        endpoint: &str,
        query: Query,
        authenticated: bool,
        body: Option<Value>,
    ) -> Result<T, ClientError> {
        let mut request = self
            .client
            .request(method, format!("{}{}", self.base_url, endpoint))
            .query(&query);
        if authenticated && let Some(token) = &self.access_token {
            request = request.header("authorization", format!("OAuth {token}"));
        }
        if let Some(body) = body {
            request = request.json(&body);
        }

        let response = request.send().await?;
        decode_response(response).await
    }

    pub async fn get_disk(&self, fields: Option<&[&str]>) -> Result<Disk, ClientError> {
        self.execute(Method::GET, "v1/disk/", fields_query(fields), true, None)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn get_resource(
        &self,
        path: &str,
        sort: Option<&str>,
        limit: Option<u32>,
        offset: Option<u32>,
        fields: Option<&[&str]>,
        preview_size: Option<&str>,
        preview_crop: bool,
    ) -> Result<Resource, ClientError> {
        let mut query = vec![("path".to_owned(), path.to_owned())];
        add_optional(&mut query, "sort", sort);
        add_optional_u32(&mut query, "limit", limit);
        add_optional_u32(&mut query, "offset", offset);
        add_fields(&mut query, fields);
        add_optional(&mut query, "preview_size", preview_size);
        add_true(&mut query, "preview_crop", preview_crop);
        self.execute(Method::GET, "v1/disk/resources", query, true, None)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn get_trash_resource(
        &self,
        path: &str,
        sort: Option<&str>,
        limit: Option<u32>,
        offset: Option<u32>,
        fields: Option<&[&str]>,
        preview_size: Option<&str>,
        preview_crop: bool,
    ) -> Result<Resource, ClientError> {
        let mut query = vec![("path".to_owned(), path.to_owned())];
        add_optional(&mut query, "sort", sort);
        add_optional_u32(&mut query, "limit", limit);
        add_optional_u32(&mut query, "offset", offset);
        add_fields(&mut query, fields);
        add_optional(&mut query, "preview_size", preview_size);
        add_true(&mut query, "preview_crop", preview_crop);
        self.execute(Method::GET, "v1/disk/trash/resources", query, true, None)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn get_flat_files_list(
        &self,
        limit: Option<u32>,
        media_types: Option<&[&str]>,
        offset: Option<u32>,
        fields: Option<&[&str]>,
        preview_size: Option<&str>,
        preview_crop: bool,
    ) -> Result<FilesResourceList, ClientError> {
        let mut query = Vec::new();
        add_optional_u32(&mut query, "limit", limit);
        add_list(&mut query, "media_type", media_types, ", ");
        add_optional_u32(&mut query, "offset", offset);
        add_fields(&mut query, fields);
        add_optional(&mut query, "preview_size", preview_size);
        add_true(&mut query, "preview_crop", preview_crop);
        self.execute(Method::GET, "v1/disk/resources/files", query, true, None)
            .await
    }

    pub async fn get_last_uploaded_files_list(
        &self,
        limit: Option<u32>,
        media_types: Option<&[&str]>,
        fields: Option<&[&str]>,
        preview_size: Option<&str>,
        preview_crop: bool,
    ) -> Result<LastUploadedResourceList, ClientError> {
        let mut query = Vec::new();
        add_optional_u32(&mut query, "limit", limit);
        add_list(&mut query, "media_type", media_types, ", ");
        add_fields(&mut query, fields);
        add_optional(&mut query, "preview_size", preview_size);
        add_true(&mut query, "preview_crop", preview_crop);
        self.execute(
            Method::GET,
            "v1/disk/resources/last-uploaded",
            query,
            true,
            None,
        )
        .await
    }

    pub async fn resource_patch(
        &self,
        path: &str,
        properties: &Map<String, Value>,
        fields: Option<&[&str]>,
    ) -> Result<Resource, ClientError> {
        let mut query = vec![("path".to_owned(), path.to_owned())];
        add_fields(&mut query, fields);
        let mut body = Map::new();
        body.insert(
            "custom_properties".to_owned(),
            Value::Object(properties.clone()),
        );
        self.execute(
            Method::PATCH,
            "v1/disk/resources",
            query,
            true,
            Some(Value::Object(body)),
        )
        .await
    }

    pub async fn get_resource_upload_link(
        &self,
        path: &str,
        overwrite: bool,
        fields: Option<&[&str]>,
    ) -> Result<Link, ClientError> {
        let mut query = vec![("path".to_owned(), path.to_owned())];
        add_true(&mut query, "overwrite", overwrite);
        add_fields(&mut query, fields);
        self.execute(Method::GET, "v1/disk/resources/upload", query, true, None)
            .await
    }

    pub async fn upload_external_resource(
        &self,
        url: &str,
        path: &str,
        fields: Option<&[&str]>,
        disable_redirects: bool,
    ) -> Result<Link, ClientError> {
        let mut query = vec![
            ("url".to_owned(), url.to_owned()),
            ("path".to_owned(), path.to_owned()),
        ];
        add_fields(&mut query, fields);
        add_true(&mut query, "disable_redirects", disable_redirects);
        self.execute(Method::GET, "v1/disk/resources/upload", query, true, None)
            .await
    }

    pub async fn get_resource_download_link(
        &self,
        path: &str,
        fields: Option<&[&str]>,
    ) -> Result<Link, ClientError> {
        let mut query = vec![("path".to_owned(), path.to_owned())];
        add_fields(&mut query, fields);
        self.execute(Method::GET, "v1/disk/resources/download", query, true, None)
            .await
    }

    pub async fn copy_resource(
        &self,
        from: &str,
        path: &str,
        overwrite: bool,
        fields: Option<&[&str]>,
    ) -> Result<Link, ClientError> {
        self.move_or_copy("copy", from, path, overwrite, fields)
            .await
    }

    pub async fn move_resource(
        &self,
        from: &str,
        path: &str,
        overwrite: bool,
        fields: Option<&[&str]>,
    ) -> Result<Link, ClientError> {
        self.move_or_copy("move", from, path, overwrite, fields)
            .await
    }

    async fn move_or_copy(
        &self,
        action: &str,
        from: &str,
        path: &str,
        overwrite: bool,
        fields: Option<&[&str]>,
    ) -> Result<Link, ClientError> {
        let mut query = vec![
            ("from".to_owned(), from.to_owned()),
            ("path".to_owned(), path.to_owned()),
        ];
        add_true(&mut query, "overwrite", overwrite);
        add_fields(&mut query, fields);
        self.execute(
            Method::POST,
            &format!("v1/disk/resources/{action}"),
            query,
            true,
            None,
        )
        .await
    }

    pub async fn delete_resource(
        &self,
        path: &str,
        permanently: bool,
        fields: Option<&[&str]>,
    ) -> Result<Link, ClientError> {
        let mut query = vec![("path".to_owned(), path.to_owned())];
        add_true(&mut query, "permanently", permanently);
        add_fields(&mut query, fields);
        self.execute(Method::DELETE, "v1/disk/resources", query, true, None)
            .await
    }

    pub async fn create_resource(
        &self,
        path: &str,
        fields: Option<&[&str]>,
    ) -> Result<Link, ClientError> {
        let mut query = vec![("path".to_owned(), path.to_owned())];
        add_fields(&mut query, fields);
        self.execute(Method::PUT, "v1/disk/resources", query, true, None)
            .await
    }

    pub async fn publish_resource(&self, path: &str) -> Result<Link, ClientError> {
        self.path_action(Method::PUT, "publish", path).await
    }

    pub async fn unpublish_resource(&self, path: &str) -> Result<Link, ClientError> {
        self.path_action(Method::PUT, "unpublish", path).await
    }

    async fn path_action(
        &self,
        method: Method,
        action: &str,
        path: &str,
    ) -> Result<Link, ClientError> {
        self.execute(
            method,
            &format!("v1/disk/resources/{action}"),
            vec![("path".to_owned(), path.to_owned())],
            true,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn list_public_resources(
        &self,
        limit: Option<u32>,
        offset: Option<u32>,
        resource_type: Option<&str>,
        fields: Option<&[&str]>,
        preview_size: Option<&str>,
        preview_crop: bool,
    ) -> Result<ResourceList, ClientError> {
        let mut query = Vec::new();
        add_optional_u32(&mut query, "limit", limit);
        add_optional_u32(&mut query, "offset", offset);
        add_optional(&mut query, "type", resource_type);
        add_fields(&mut query, fields);
        add_optional(&mut query, "preview_size", preview_size);
        add_true(&mut query, "preview_crop", preview_crop);
        self.execute(Method::GET, "v1/disk/resources/public", query, true, None)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn get_public_resource(
        &self,
        public_key: &str,
        path: Option<&str>,
        sort: Option<&str>,
        limit: Option<u32>,
        offset: Option<u32>,
        fields: Option<&[&str]>,
        preview_size: Option<&str>,
        preview_crop: bool,
    ) -> Result<ResourceList, ClientError> {
        let mut query = vec![("public_key".to_owned(), public_key.to_owned())];
        add_optional(&mut query, "path", path);
        add_optional(&mut query, "sort", sort);
        add_optional_u32(&mut query, "limit", limit);
        add_optional_u32(&mut query, "offset", offset);
        add_fields(&mut query, fields);
        add_optional(&mut query, "preview_size", preview_size);
        add_true(&mut query, "preview_crop", preview_crop);
        self.execute(Method::GET, "v1/disk/public/resources", query, false, None)
            .await
    }

    pub async fn get_public_resource_download_link(
        &self,
        public_key: &str,
        path: Option<&str>,
    ) -> Result<Link, ClientError> {
        let mut query = vec![("public_key".to_owned(), public_key.to_owned())];
        add_optional(&mut query, "path", path);
        self.execute(
            Method::GET,
            "v1/disk/public/resources/download",
            query,
            true,
            None,
        )
        .await
    }

    pub async fn save_to_disk_public_resource(
        &self,
        public_key: &str,
        name: Option<&str>,
        path: Option<&str>,
        save_path: Option<&str>,
    ) -> Result<Link, ClientError> {
        let mut query = vec![("public_key".to_owned(), public_key.to_owned())];
        add_optional(&mut query, "name", name);
        add_optional(&mut query, "path", path);
        add_optional(&mut query, "save_path", save_path);
        self.execute(
            Method::POST,
            "v1/disk/public/resources/save-to-disk",
            query,
            true,
            None,
        )
        .await
    }

    pub async fn clear_trash(&self, path: Option<&str>) -> Result<Link, ClientError> {
        let mut query = Vec::new();
        add_optional(&mut query, "path", path);
        self.execute(
            Method::DELETE,
            "v1/disk/trash/resources/",
            query,
            true,
            None,
        )
        .await
    }

    pub async fn restore_from_trash(
        &self,
        path: &str,
        name: Option<&str>,
        overwrite: bool,
        fields: Option<&[&str]>,
    ) -> Result<Link, ClientError> {
        let mut query = vec![("path".to_owned(), path.to_owned())];
        add_optional(&mut query, "name", name);
        add_true(&mut query, "overwrite", overwrite);
        add_fields(&mut query, fields);
        self.execute(
            Method::PUT,
            "v1/disk/trash/resources/restore",
            query,
            true,
            None,
        )
        .await
    }

    pub async fn get_operation_status(&self, operation_id: &str) -> Result<Operation, ClientError> {
        self.execute(
            Method::GET,
            &format!("v1/disk/operations/{}", encode_path_segment(operation_id)),
            Vec::new(),
            true,
            None,
        )
        .await
    }
}

async fn decode_response<T: DeserializeOwned>(response: Response) -> Result<T, ClientError> {
    let status = response.status();
    let body = response.bytes().await?;
    if !status.is_success() {
        let mut error = serde_json::from_slice::<ApiError>(&body).unwrap_or_default();
        error.status = status.as_u16();
        if error.message.is_none() && error.description.is_none() && error.error.is_none() {
            // A non-JSON error page (proxy, gateway) must not degrade to an
            // empty message that hides what the server said.
            let text = String::from_utf8_lossy(&body);
            let text = text.trim();
            if !text.is_empty() {
                error.message = Some(text.chars().take(300).collect());
            }
        }
        return Err(ClientError::Api(error));
    }
    if body.iter().all(|byte| byte.is_ascii_whitespace()) {
        // Bodyless successes (204 No Content on DELETE, for example) are not
        // JSON errors: the C# model constructors simply read nothing and keep
        // their defaults.
        return serde_json::from_slice(b"{}").map_err(ClientError::Json);
    }
    serde_json::from_slice(&body).map_err(ClientError::Json)
}

fn fields_query(fields: Option<&[&str]>) -> Query {
    let mut query = Vec::new();
    add_fields(&mut query, fields);
    query
}

fn add_fields(query: &mut Query, fields: Option<&[&str]>) {
    add_list(query, "fields", fields, ",");
}

fn add_list(query: &mut Query, name: &str, values: Option<&[&str]>, separator: &str) {
    if let Some(values) = values {
        query.push((name.to_owned(), values.join(separator)));
    }
}

fn add_optional(query: &mut Query, name: &str, value: Option<&str>) {
    if let Some(value) = value {
        query.push((name.to_owned(), value.to_owned()));
    }
}

fn add_optional_u32(query: &mut Query, name: &str, value: Option<u32>) {
    if let Some(value) = value {
        query.push((name.to_owned(), value.to_string()));
    }
}

fn add_true(query: &mut Query, name: &str, value: bool) {
    if value {
        query.push((name.to_owned(), "true".to_owned()));
    }
}

fn encode_path_segment(segment: &str) -> String {
    let mut encoded = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}
