use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use reqwest::{Client, Method};
use serde_json::Value;
use thiserror::Error;
use tokio_util::sync::CancellationToken;
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebridProvider {
    AllDebrid,
    RealDebrid,
    DebridLink,
    Premiumize,
    TorBox,
}

impl DebridProvider {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::AllDebrid => "AllDebrid",
            Self::RealDebrid => "Real-Debrid",
            Self::DebridLink => "Debrid-Link",
            Self::Premiumize => "Premiumize.me",
            Self::TorBox => "TorBox",
        }
    }

    fn official_endpoint(self) -> &'static str {
        match self {
            Self::AllDebrid => "https://api.alldebrid.com/v4/link/unlock",
            Self::RealDebrid => "https://api.real-debrid.com/rest/1.0/unrestrict/link",
            Self::DebridLink => "https://debrid-link.com/api/v2/downloader/add",
            Self::Premiumize => "https://www.premiumize.me/api/transfer/directdl",
            Self::TorBox => "https://api.torbox.app/v1/api/webdl/createwebdownload",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebridResolvedLink {
    pub download_url: Url,
    pub file_name: Option<String>,
    pub file_size: Option<u64>,
    pub route_id: Option<String>,
    pub route_display_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DebridError {
    #[error("{0}: HTTP {1}: {2}")]
    Http(&'static str, u16, String),
    #[error("{0}: provider rejected the request: {1}")]
    Provider(&'static str, String),
    #[error("{0} returned invalid response data")]
    InvalidResponse(&'static str),
    #[error("{0} did not return a valid direct download URL")]
    InvalidLink(&'static str),
    #[error("debrid API endpoint is invalid")]
    InvalidEndpoint,
    #[error("request failed: {0}")]
    Request(String),
    #[error("{0}: {1}")]
    Timeout(&'static str, String),
    #[error("{0}: {1}")]
    Unsupported(&'static str, String),
    #[error("request was cancelled")]
    Cancelled,
}

/// A source capable of turning a share/page URL into a direct download link
/// (C# `IDownloadLinkResolver`).
pub trait DownloadLinkResolver: Send + Sync {
    fn display_name(&self) -> &str;

    fn resolve<'a>(
        &'a self,
        source: &'a Url,
        cancellation: &'a CancellationToken,
    ) -> Pin<Box<dyn Future<Output = Result<DebridResolvedLink, DebridError>> + Send + 'a>>;
}

/// Route id helpers (C# `DownloadRouteIds`).
pub mod route_ids {
    pub const AUTOMATIC: &str = "auto";
    pub const DIRECT: &str = "direct";
    pub const MEGA_NATIVE: &str = "mega-native";

    pub fn for_account(account_id: &str) -> String {
        format!("debrid:{account_id}")
    }

    pub fn account_id_from_route_id(route_id: &str) -> Option<&str> {
        let prefix = "debrid:";
        route_id
            .get(..prefix.len())
            .filter(|head| head.eq_ignore_ascii_case(prefix))
            .map(|_| &route_id[prefix.len()..])
            .filter(|account| !account.is_empty())
    }
}

const TORBOX_POLL_ATTEMPTS: usize = 60;
const ALLDEBRID_DELAYED_ATTEMPTS: usize = 12;
const MAX_ROUTE_CACHE_ENTRIES: usize = 4096;

fn make_room<K, V>(entries: &mut HashMap<K, V>, key: &K)
where
    K: Eq + std::hash::Hash + Clone,
{
    if entries.len() >= MAX_ROUTE_CACHE_ENTRIES
        && !entries.contains_key(key)
        && let Some(oldest) = entries.keys().next().cloned()
    {
        entries.remove(&oldest);
    }
}

#[derive(Clone)]
pub struct DebridLinkResolver {
    provider: DebridProvider,
    api_key: String,
    endpoint: Url,
    client: Client,
    poll_interval: Duration,
}

impl DebridLinkResolver {
    pub fn new(
        provider: DebridProvider,
        api_key: impl Into<String>,
        endpoint: impl AsRef<str>,
        client: Client,
    ) -> Result<Self, DebridError> {
        let endpoint = Url::parse(endpoint.as_ref()).map_err(|_| DebridError::InvalidEndpoint)?;
        Ok(Self {
            provider,
            api_key: api_key.into().trim().to_owned(),
            endpoint,
            client,
            poll_interval: Duration::from_secs(5),
        })
    }

    pub fn official(
        provider: DebridProvider,
        api_key: impl Into<String>,
        client: Client,
    ) -> Result<Self, DebridError> {
        Self::new(provider, api_key, provider.official_endpoint(), client)
    }

    /// Poll interval for delayed-link flows (TorBox preparation, AllDebrid
    /// delayed links). Tests use a short interval; production keeps 5s.
    pub fn with_poll_interval(mut self, interval: Duration) -> Self {
        self.poll_interval = interval;
        self
    }

    pub fn provider(&self) -> DebridProvider {
        self.provider
    }

    pub async fn resolve(
        &self,
        source: Url,
        route_id: Option<String>,
    ) -> Result<DebridResolvedLink, DebridError> {
        let mut link = self
            .resolve_internal(&source, &CancellationToken::new())
            .await?;
        link.route_id = route_id;
        link.route_display_name = Some(self.provider.display_name().to_owned());
        Ok(link)
    }

    async fn resolve_internal(
        &self,
        source: &Url,
        cancellation: &CancellationToken,
    ) -> Result<DebridResolvedLink, DebridError> {
        if cancellation.is_cancelled() {
            return Err(DebridError::Cancelled);
        }
        if self.api_key.is_empty() || !matches!(source.scheme(), "http" | "https") {
            return Err(DebridError::InvalidResponse(self.provider.display_name()));
        }
        match self.provider {
            DebridProvider::TorBox => self.resolve_torbox(source, cancellation).await,
            DebridProvider::AllDebrid => self.resolve_all_debrid(source, cancellation).await,
            DebridProvider::RealDebrid
            | DebridProvider::DebridLink
            | DebridProvider::Premiumize => {
                let request = self.post_request(source);
                let (status, json) = self.execute(request, cancellation).await?;
                if let Some(error) = http_error(self.provider, status, &json) {
                    return Err(error);
                }
                let body = ensure_success(self.provider, &json)?;
                let (url, file_name, file_size) = parse_response(self.provider, &body)?;
                Ok(plain_link(url, file_name, file_size))
            }
        }
    }

    fn request(&self, method: Method, url: Url) -> reqwest::RequestBuilder {
        self.client
            .request(method, url)
            .bearer_auth(&self.api_key)
            .header(reqwest::header::ACCEPT, "application/json")
            .header(reqwest::header::USER_AGENT, "CloudFolderBrowser/1.0")
            .timeout(Duration::from_secs(45))
    }

    fn post_request(&self, source: &Url) -> reqwest::RequestBuilder {
        let request = self.request(Method::POST, self.endpoint.clone());
        match self.provider {
            DebridProvider::DebridLink => {
                request.json(&serde_json::json!({ "url": source.as_str() }))
            }
            DebridProvider::Premiumize => request.form(&[("src", source.as_str())]),
            _ => request.form(&[("link", source.as_str())]),
        }
    }

    /// Sends a request and parses the JSON body when present. HTTP error
    /// statuses are returned to the caller (some flows inspect them, e.g.
    /// TorBox pending states) instead of failing here.
    async fn execute(
        &self,
        request: reqwest::RequestBuilder,
        cancellation: &CancellationToken,
    ) -> Result<(u16, Option<Value>), DebridError> {
        let name = self.provider.display_name();
        let response = tokio::select! {
            _ = cancellation.cancelled() => return Err(DebridError::Cancelled),
            result = request.send() => result.map_err(|error| {
                if error.is_timeout() {
                    DebridError::Timeout(name, error.without_url().to_string())
                } else {
                    DebridError::Request(error.without_url().to_string())
                }
            })?,
        };
        let status = response.status().as_u16();
        let text = tokio::select! {
            _ = cancellation.cancelled() => return Err(DebridError::Cancelled),
            result = response.text() => result.map_err(|error| DebridError::Request(error.without_url().to_string()))?,
        };
        let json = if text.trim().is_empty() {
            None
        } else {
            serde_json::from_str(&text).ok()
        };
        Ok((status, json))
    }

    fn endpoint_sibling(&self, file: &str) -> Url {
        let mut url = self.endpoint.clone();
        let path = url.path().to_owned();
        let directory = match path.rsplit_once('/') {
            Some((head, _)) => format!("{head}/"),
            None => "/".to_owned(),
        };
        url.set_path(&format!("{directory}{file}"));
        url.set_query(None);
        url.set_fragment(None);
        url
    }

    async fn sleep_poll(&self, cancellation: &CancellationToken) -> Result<(), DebridError> {
        if self.poll_interval.is_zero() {
            return if cancellation.is_cancelled() {
                Err(DebridError::Cancelled)
            } else {
                Ok(())
            };
        }
        tokio::select! {
            _ = cancellation.cancelled() => Err(DebridError::Cancelled),
            _ = tokio::time::sleep(self.poll_interval) => Ok(()),
        }
    }

    async fn resolve_all_debrid(
        &self,
        source: &Url,
        cancellation: &CancellationToken,
    ) -> Result<DebridResolvedLink, DebridError> {
        let name = self.provider.display_name();
        let request = self.post_request(source);
        let (status, json) = self.execute(request, cancellation).await?;
        if let Some(error) = http_error(self.provider, status, &json) {
            return Err(error);
        }
        let body = ensure_success(self.provider, &json)?;
        if body["status"].as_str() != Some("success") {
            return Err(DebridError::Provider(name, error_message(&body)));
        }
        let data = body["data"].clone();
        let mut link = data["link"].as_str().map(str::to_owned);
        if link.as_deref().is_none_or(str::is_empty)
            && let Some(delayed_id) = data["delayed"].as_i64()
        {
            link = Some(
                self.poll_all_debrid_delayed(delayed_id, cancellation)
                    .await?,
            );
        }
        let url = make_url(name, link.as_deref())?;
        Ok(plain_link(
            url,
            data["filename"].as_str().map(str::to_owned),
            data["filesize"].as_u64(),
        ))
    }

    async fn poll_all_debrid_delayed(
        &self,
        delayed_id: i64,
        cancellation: &CancellationToken,
    ) -> Result<String, DebridError> {
        let name = self.provider.display_name();
        for attempt in 0..ALLDEBRID_DELAYED_ATTEMPTS {
            if attempt > 0 {
                self.sleep_poll(cancellation).await?;
            }
            let request = self
                .request(Method::POST, self.endpoint_sibling("delayed"))
                .form(&[("id", delayed_id.to_string())]);
            let (status, json) = self.execute(request, cancellation).await?;
            if let Some(error) = http_error(self.provider, status, &json) {
                return Err(error);
            }
            let body = ensure_success(self.provider, &json)?;
            if body["status"].as_str() != Some("success") {
                return Err(DebridError::Provider(name, error_message(&body)));
            }
            let data = &body["data"];
            let status = data["status"].as_i64().unwrap_or(0);
            let link = data["link"].as_str().filter(|value| !value.is_empty());
            if status == 2
                && let Some(link) = link
            {
                return Ok(link.to_owned());
            }
            if status == 3 {
                return Err(DebridError::Provider(
                    name,
                    "AllDebrid could not generate the delayed link.".into(),
                ));
            }
        }
        Err(DebridError::Timeout(
            name,
            "AllDebrid did not finish generating the link within one minute.".into(),
        ))
    }

    async fn resolve_torbox(
        &self,
        source: &Url,
        cancellation: &CancellationToken,
    ) -> Result<DebridResolvedLink, DebridError> {
        let name = self.provider.display_name();
        let zip_link = is_terabox_host(source);
        if zip_link {
            self.ensure_torbox_terabox_available(source, cancellation)
                .await?;
        }
        let create_request = self
            .request(Method::POST, self.endpoint.clone())
            .form(&[("link", source.as_str()), ("as_queued", "false")]);
        let (status, json) = self.execute(create_request, cancellation).await?;
        if let Some(error) = http_error(self.provider, status, &json) {
            return Err(error);
        }
        let create_body = ensure_success(self.provider, &json)?;
        if create_body["success"].as_bool() != Some(true) {
            return Err(DebridError::Provider(name, error_message(&create_body)));
        }
        let web_download_id = find_long(
            &create_body,
            &["webdownload_id", "web_download_id", "web_id", "id"],
        )
        .ok_or(DebridError::InvalidResponse(name))?;

        for attempt in 0..TORBOX_POLL_ATTEMPTS {
            if attempt > 0 {
                self.sleep_poll(cancellation).await?;
            }
            let mut url = self.endpoint_sibling("requestdl");
            url.query_pairs_mut()
                .append_pair("token", &self.api_key)
                .append_pair("web_id", &web_download_id.to_string())
                .append_pair("file_id", "0")
                .append_pair("zip_link", if zip_link { "true" } else { "false" })
                .append_pair("redirect", "false")
                .append_pair("append_name", "true");
            let request = self.request(Method::GET, url);
            let (status, json) = self.execute(request, cancellation).await?;
            if let Some(body) = json.as_ref()
                && body["success"].as_bool() == Some(true)
                && let Some(link) =
                    find_string(body, &["download_url", "downloadUrl", "link", "url"])
                && !link.is_empty()
            {
                let mut file_name = find_string(&create_body, &["name", "filename"]);
                if zip_link
                    && let Some(existing) = file_name.as_deref()
                    && !existing.to_ascii_lowercase().ends_with(".zip")
                {
                    file_name = Some(format!("{existing}.zip"));
                }
                let url = make_url(name, Some(&link))?;
                return Ok(plain_link(url, file_name, None));
            }
            let error = json
                .as_ref()
                .map_or_else(|| "request failed".to_owned(), error_message);
            if !is_torbox_pending(&error) {
                return Err(DebridError::Http(name, status, error));
            }
        }
        Err(DebridError::Timeout(
            name,
            "TorBox did not finish preparing the download within five minutes.".into(),
        ))
    }

    async fn ensure_torbox_terabox_available(
        &self,
        source: &Url,
        cancellation: &CancellationToken,
    ) -> Result<(), DebridError> {
        let name = self.provider.display_name();
        let host = source.host_str().unwrap_or_default().to_ascii_lowercase();
        let request = self.request(Method::GET, self.endpoint_sibling("hosters"));
        let (status, json) = self.execute(request, cancellation).await?;
        if let Some(error) = http_error(self.provider, status, &json) {
            return Err(error);
        }
        let body = ensure_success(self.provider, &json)?;
        let hoster = body["data"].as_array().and_then(|items| {
            items.iter().find(|item| {
                item["domains"].as_array().is_some_and(|domains| {
                    domains.iter().filter_map(Value::as_str).any(|domain| {
                        let domain = domain.trim();
                        !domain.is_empty()
                            && (host.eq_ignore_ascii_case(domain)
                                || host.ends_with(&format!(".{}", domain.to_ascii_lowercase())))
                    })
                })
            })
        });
        let Some(hoster) = hoster else {
            return Err(DebridError::Unsupported(
                name,
                "TorBox does not currently list this TeraBox domain as a supported Web Download host.".into(),
            ));
        };
        if hoster["status"].as_bool() != Some(true) {
            return Err(DebridError::Provider(
                name,
                "TorBox currently reports TeraBox as unavailable. Choose another debrid route or try again after the host status recovers.".into(),
            ));
        }
        Ok(())
    }

    pub async fn validate_account(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<(), DebridError> {
        let (url, method) = match self.provider {
            DebridProvider::AllDebrid => ("https://api.alldebrid.com/v4/user", Method::GET),
            DebridProvider::RealDebrid => {
                ("https://api.real-debrid.com/rest/1.0/user", Method::GET)
            }
            DebridProvider::DebridLink => {
                ("https://debrid-link.com/api/v2/account/infos", Method::GET)
            }
            DebridProvider::Premiumize => {
                ("https://www.premiumize.me/api/account/info", Method::GET)
            }
            DebridProvider::TorBox => ("https://api.torbox.app/v1/api/user/me", Method::GET),
        };
        let request = self
            .client
            .request(method, url)
            .bearer_auth(&self.api_key)
            .header(reqwest::header::ACCEPT, "application/json");
        let (status, json) = self.execute(request, cancellation).await?;
        let body = json.unwrap_or(Value::Null);
        let valid = account_validation_succeeded(self.provider, status, &body);
        if valid {
            Ok(())
        } else {
            Err(DebridError::Provider(
                self.provider.display_name(),
                error_message(&body),
            ))
        }
    }
}

fn account_validation_succeeded(provider: DebridProvider, status: u16, body: &Value) -> bool {
    (200..300).contains(&status)
        && match provider {
            DebridProvider::AllDebrid | DebridProvider::Premiumize => {
                body["status"].as_str() == Some("success")
            }
            DebridProvider::DebridLink | DebridProvider::TorBox => {
                body["success"].as_bool() == Some(true)
            }
            DebridProvider::RealDebrid => body.get("id").is_some_and(|id| !id.is_null()),
        }
}

impl DownloadLinkResolver for DebridLinkResolver {
    fn display_name(&self) -> &str {
        self.provider.display_name()
    }

    fn resolve<'a>(
        &'a self,
        source: &'a Url,
        cancellation: &'a CancellationToken,
    ) -> Pin<Box<dyn Future<Output = Result<DebridResolvedLink, DebridError>> + Send + 'a>> {
        Box::pin(async move {
            let mut link = self.resolve_internal(source, cancellation).await?;
            link.route_display_name = Some(self.provider.display_name().to_owned());
            Ok(link)
        })
    }
}

fn plain_link(url: Url, file_name: Option<String>, file_size: Option<u64>) -> DebridResolvedLink {
    DebridResolvedLink {
        download_url: url,
        file_name,
        file_size,
        route_id: None,
        route_display_name: None,
    }
}

fn make_url(provider_name: &'static str, link: Option<&str>) -> Result<Url, DebridError> {
    let link = link
        .filter(|value| !value.trim().is_empty())
        .ok_or(DebridError::InvalidLink(provider_name))?;
    let url = Url::parse(link).map_err(|_| DebridError::InvalidLink(provider_name))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(DebridError::InvalidLink(provider_name));
    }
    Ok(url)
}

fn ensure_success(provider: DebridProvider, json: &Option<Value>) -> Result<Value, DebridError> {
    match json {
        Some(body) => Ok(body.clone()),
        None => Err(DebridError::InvalidResponse(provider.display_name())),
    }
}

/// HTTP-status aware variant used by generic flows: when the status is not
/// successful the provider error message is surfaced exactly like the C#
/// `SendAsync` helper.
fn http_error(provider: DebridProvider, status: u16, json: &Option<Value>) -> Option<DebridError> {
    if (200..300).contains(&status) {
        return None;
    }
    let detail = json
        .as_ref()
        .map_or_else(|| "request failed".to_owned(), error_message);
    Some(DebridError::Http(provider.display_name(), status, detail))
}

fn parse_response(
    provider: DebridProvider,
    body: &Value,
) -> Result<(Url, Option<String>, Option<u64>), DebridError> {
    let name = provider.display_name();
    let (link, file_name, file_size) = match provider {
        DebridProvider::AllDebrid => {
            if body["status"].as_str() != Some("success") {
                return Err(DebridError::Provider(name, error_message(body)));
            }
            let data = &body["data"];
            (
                data["link"].as_str(),
                data["filename"].as_str(),
                data["filesize"].as_u64(),
            )
        }
        DebridProvider::RealDebrid => {
            let data = body
                .as_array()
                .and_then(|array| array.first())
                .unwrap_or(body);
            (
                data["download"].as_str(),
                data["filename"].as_str(),
                data["filesize"].as_u64(),
            )
        }
        DebridProvider::DebridLink => {
            if body["success"].as_bool() != Some(true) {
                return Err(DebridError::Provider(name, error_message(body)));
            }
            let data = body["value"]
                .as_array()
                .and_then(|array| array.first())
                .unwrap_or(&body["value"]);
            (
                data["downloadUrl"].as_str(),
                data["name"].as_str(),
                data["size"].as_u64(),
            )
        }
        DebridProvider::Premiumize => {
            if body["status"].as_str() != Some("success") {
                return Err(DebridError::Provider(name, error_message(body)));
            }
            let content = body["content"]
                .as_array()
                .filter(|content| content.len() == 1)
                .and_then(|content| content.first())
                .ok_or(DebridError::InvalidResponse(name))?;
            (
                content["link"].as_str(),
                content["path"]
                    .as_str()
                    .map(|path| path.rsplit('/').next().unwrap_or(path)),
                content["size"].as_u64(),
            )
        }
        DebridProvider::TorBox => {
            // TorBox is handled by the dedicated multi-step flow; this arm is
            // only a defensive fallback for direct parse calls.
            if body["success"].as_bool() != Some(true) {
                return Err(DebridError::Provider(name, error_message(body)));
            }
            (
                body["data"].as_str().or_else(|| {
                    ["download_url", "downloadUrl", "link", "url"]
                        .iter()
                        .find_map(|field| body["data"][field].as_str())
                }),
                body["data"]["name"].as_str(),
                body["data"]["size"].as_u64(),
            )
        }
    };
    let url = make_url(name, link)?;
    Ok((url, file_name.map(str::to_owned), file_size))
}

fn error_message(body: &Value) -> String {
    body["error"]["message"]
        .as_str()
        .or_else(|| body["error"].as_str())
        .or_else(|| body["detail"].as_str())
        .or_else(|| body["message"].as_str())
        .or_else(|| body["ERR"].as_str())
        .unwrap_or("the service rejected the request")
        .chars()
        .take(180)
        .collect()
}

fn find_long(value: &Value, names: &[&str]) -> Option<i64> {
    // The `data` fallback applies only to the original token, like C#.
    find_long_property(value, names).or_else(|| value.get("data").and_then(Value::as_i64))
}

fn find_long_property(value: &Value, names: &[&str]) -> Option<i64> {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                if names.iter().any(|name| name.eq_ignore_ascii_case(key))
                    && let Some(number) = child.as_i64()
                {
                    return Some(number);
                }
            }
            map.values()
                .find_map(|child| find_long_property(child, names))
        }
        Value::Array(items) => items
            .iter()
            .find_map(|item| find_long_property(item, names)),
        _ => None,
    }
}

fn find_string(value: &Value, names: &[&str]) -> Option<String> {
    find_string_property(value, names).or_else(|| value["data"].as_str().map(str::to_owned))
}

fn find_string_property(value: &Value, names: &[&str]) -> Option<String> {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                if names.iter().any(|name| name.eq_ignore_ascii_case(key))
                    && let Some(text) = child.as_str()
                {
                    return Some(text.to_owned());
                }
            }
            map.values()
                .find_map(|child| find_string_property(child, names))
        }
        Value::Array(items) => items
            .iter()
            .find_map(|item| find_string_property(item, names)),
        _ => None,
    }
}

fn is_terabox_host(source: &Url) -> bool {
    const DOMAINS: &[&str] = &[
        "terabox.com",
        "teraboxapp.com",
        "terabox.app",
        "1024tera.com",
        "1024terabox.com",
        "dubox.com",
        "4funbox.com",
        "mirrobox.com",
        "gibibox.com",
    ];
    let host = source.host_str().unwrap_or_default().to_ascii_lowercase();
    DOMAINS
        .iter()
        .any(|domain| host.eq_ignore_ascii_case(domain) || host.ends_with(&format!(".{domain}")))
}

fn is_torbox_pending(error: &str) -> bool {
    [
        "not ready",
        "processing",
        "queued",
        "not finished",
        "still downloading",
        "download is not",
        "try again",
    ]
    .iter()
    .any(|needle| error.to_ascii_lowercase().contains(needle))
}

/// Failure reported by the download layer after an attempted transfer
/// (C# exception argument to `ReportFailure`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteFailure {
    HttpStatus(u16),
    Provider(String),
    Timeout,
    Other,
}

impl RouteFailure {
    fn is_access_failure(&self) -> bool {
        matches!(self, Self::HttpStatus(401 | 403 | 404 | 429 | 503))
    }

    fn cooldown(&self, consecutive_failures: u32) -> Duration {
        match self {
            Self::HttpStatus(429) => Duration::from_secs(300),
            Self::HttpStatus(401 | 403) => Duration::from_secs(120),
            Self::HttpStatus(502..=504) => Duration::from_secs(60),
            Self::HttpStatus(404) => Duration::from_secs(30),
            Self::HttpStatus(_) => exponential_cooldown(consecutive_failures),
            Self::Provider(_) => Duration::from_secs(60),
            Self::Timeout | Self::Other => exponential_cooldown(consecutive_failures),
        }
    }
}

fn exponential_cooldown(consecutive_failures: u32) -> Duration {
    let shift = consecutive_failures.saturating_sub(1).min(3);
    Duration::from_secs((15_u64 << shift).min(120))
}

#[derive(Default)]
struct RouteState {
    candidate_index: usize,
    failures_on_candidate: usize,
    current_is_direct: bool,
    current_route_id: Option<String>,
    order: Option<Vec<usize>>,
}

#[derive(Default)]
struct RouteHealth {
    consecutive_failures: u32,
    cooldown_until: Option<Instant>,
}

#[derive(Default)]
struct RoutePerformance {
    successes: u32,
    failures: u32,
    average_resolution_ms: f64,
}

struct RouteCandidate {
    route_id: String,
    display_name: String,
    resolver: Arc<dyn DownloadLinkResolver>,
}

/// Selects a direct route first when possible, then rotates through debrid
/// accounts. State is kept per download job so concurrent files do not
/// influence each other's fallback order (C# `AutomaticDownloadLinkResolver`).
pub struct AutomaticDownloadLinkResolver {
    candidates: Vec<RouteCandidate>,
    states: Mutex<HashMap<String, RouteState>>,
    health: Mutex<HashMap<(String, String), RouteHealth>>,
    performance: Mutex<HashMap<(String, String), RoutePerformance>>,
    clock: Arc<dyn Fn() -> Instant + Send + Sync>,
}

impl DownloadLinkResolver for AutomaticDownloadLinkResolver {
    fn display_name(&self) -> &str {
        "Automatic"
    }

    fn resolve<'a>(
        &'a self,
        source: &'a Url,
        cancellation: &'a CancellationToken,
    ) -> Pin<Box<dyn Future<Output = Result<DebridResolvedLink, DebridError>> + Send + 'a>> {
        // The per-file state is keyed by the source URL; a job that reaches
        // this resolver always requires one.
        Box::pin(async move {
            self.resolve(source.as_str(), source, true, cancellation)
                .await
        })
    }
}

impl AutomaticDownloadLinkResolver {
    pub fn new(resolvers: Vec<(String, DebridLinkResolver)>) -> Self {
        let candidates = resolvers
            .into_iter()
            .map(|(route_id, resolver)| RouteCandidate {
                display_name: resolver.provider.display_name().to_owned(),
                route_id,
                resolver: Arc::new(resolver),
            })
            .collect();
        Self::with_candidates(candidates, Arc::new(Instant::now))
    }

    pub fn with_resolvers(resolvers: Vec<(String, String, Arc<dyn DownloadLinkResolver>)>) -> Self {
        let candidates = resolvers
            .into_iter()
            .map(|(route_id, display_name, resolver)| RouteCandidate {
                route_id,
                display_name,
                resolver,
            })
            .collect();
        Self::with_candidates(candidates, Arc::new(Instant::now))
    }

    pub fn with_resolvers_and_clock(
        resolvers: Vec<(String, String, Arc<dyn DownloadLinkResolver>)>,
        clock: Arc<dyn Fn() -> Instant + Send + Sync>,
    ) -> Self {
        let candidates = resolvers
            .into_iter()
            .map(|(route_id, display_name, resolver)| RouteCandidate {
                route_id,
                display_name,
                resolver,
            })
            .collect();
        Self::with_candidates(candidates, clock)
    }

    fn with_candidates(
        candidates: Vec<RouteCandidate>,
        clock: Arc<dyn Fn() -> Instant + Send + Sync>,
    ) -> Self {
        Self {
            candidates,
            states: Mutex::new(HashMap::new()),
            health: Mutex::new(HashMap::new()),
            performance: Mutex::new(HashMap::new()),
            clock,
        }
    }

    fn performance_score(&self, route_id: &str, host: &str) -> f64 {
        let key = (route_id.to_owned(), host.to_owned());
        let Ok(performance) = self.performance.lock() else {
            return 0.0;
        };
        match performance.get(&key) {
            None => 0.0,
            Some(record) => {
                f64::from(record.failures) * 10_000.0 + record.average_resolution_ms
                    - f64::from(record.successes * 25).min(1_000.0)
            }
        }
    }

    fn record_performance_success(&self, route_id: &str, host: &str, elapsed: Duration) {
        let key = (route_id.to_owned(), host.to_owned());
        if let Ok(mut performance) = self.performance.lock() {
            make_room(&mut performance, &key);
            let record = performance.entry(key).or_default();
            record.successes += 1;
            record.failures = record.failures.saturating_sub(1);
            if !elapsed.is_zero() {
                let sample = elapsed.as_secs_f64() * 1_000.0;
                record.average_resolution_ms = if record.average_resolution_ms <= 0.0 {
                    sample
                } else {
                    record.average_resolution_ms * 0.75 + sample * 0.25
                };
            }
        }
    }

    fn record_performance_failure(&self, route_id: &str, host: &str) {
        let key = (route_id.to_owned(), host.to_owned());
        if let Ok(mut performance) = self.performance.lock() {
            make_room(&mut performance, &key);
            let record = performance.entry(key).or_default();
            record.failures = (record.failures + 1).min(100);
        }
    }

    fn cooldown_remaining(&self, route_id: &str, host: &str) -> Option<Duration> {
        let key = (route_id.to_owned(), host.to_owned());
        let health = self.health.lock().ok()?;
        let record = health.get(&key)?;
        let until = record.cooldown_until?;
        let remaining = until.saturating_duration_since((self.clock)());
        if remaining.is_zero() {
            None
        } else {
            Some(remaining)
        }
    }

    fn record_route_success(&self, route_id: &str, host: &str) {
        let key = (route_id.to_owned(), host.to_owned());
        if let Ok(mut health) = self.health.lock()
            && let Some(record) = health.get_mut(&key)
        {
            record.consecutive_failures = 0;
            record.cooldown_until = None;
        }
    }

    fn record_route_failure(
        &self,
        route_id: &str,
        host: &str,
        cooldown: impl Fn(u32) -> Duration,
        immediate_cooldown: bool,
    ) {
        let key = (route_id.to_owned(), host.to_owned());
        let Ok(mut health) = self.health.lock() else {
            return;
        };
        make_room(&mut health, &key);
        let record = health.entry(key).or_default();
        record.consecutive_failures += 1;
        if !immediate_cooldown && record.consecutive_failures < 2 {
            return;
        }
        let until = (self.clock)() + cooldown(record.consecutive_failures);
        if record.cooldown_until.is_none_or(|current| until > current) {
            record.cooldown_until = Some(until);
        }
    }

    fn build_order(&self, host: &str) -> Vec<usize> {
        let mut scored: Vec<(usize, f64)> = self
            .candidates
            .iter()
            .enumerate()
            .map(|(index, candidate)| (index, self.performance_score(&candidate.route_id, host)))
            .collect();
        scored.sort_by(|left, right| {
            left.1
                .partial_cmp(&right.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| left.0.cmp(&right.0))
        });
        scored.into_iter().map(|(index, _)| index).collect()
    }

    fn advance_candidate(state: &mut RouteState, observed_candidate: usize) {
        if state.candidate_index == observed_candidate {
            state.candidate_index += 1;
        }
        state.failures_on_candidate = 0;
    }

    pub async fn resolve(
        &self,
        job_id: &str,
        source: &Url,
        requires_resolver: bool,
        cancellation: &CancellationToken,
    ) -> Result<DebridResolvedLink, DebridError> {
        let result = self
            .resolve_with_state(job_id, source, requires_resolver, cancellation)
            .await;
        // Terminal failures must not leak per-job state until the cache cap
        // evicts an arbitrary (possibly in-flight) entry.
        if result.is_err()
            && let Ok(mut states) = self.states.lock()
        {
            states.remove(job_id);
        }
        result
    }

    async fn resolve_with_state(
        &self,
        job_id: &str,
        source: &Url,
        requires_resolver: bool,
        cancellation: &CancellationToken,
    ) -> Result<DebridResolvedLink, DebridError> {
        let host = source.host_str().unwrap_or_default().to_ascii_lowercase();
        {
            let Ok(mut states) = self.states.lock() else {
                return Err(DebridError::Request("resolver state unavailable".into()));
            };
            make_room(&mut states, &job_id.to_owned());
            let state = states.entry(job_id.to_owned()).or_default();
            if state.order.is_none() {
                state.order = Some(self.build_order(&host));
            }
        }
        let mut failures: Vec<String> = Vec::new();
        loop {
            if cancellation.is_cancelled() {
                return Err(DebridError::Cancelled);
            }
            let (candidate_index, order) = {
                let Ok(states) = self.states.lock() else {
                    return Err(DebridError::Request("resolver state unavailable".into()));
                };
                let Some(state) = states.get(job_id) else {
                    return Err(DebridError::Request("resolver state unavailable".into()));
                };
                (
                    state.candidate_index,
                    state.order.clone().unwrap_or_default(),
                )
            };
            let direct_available = !requires_resolver;
            if direct_available && candidate_index == 0 {
                if let Ok(mut states) = self.states.lock()
                    && let Some(state) = states.get_mut(job_id)
                {
                    state.current_is_direct = true;
                    state.current_route_id = None;
                }
                return Ok(DebridResolvedLink {
                    download_url: source.clone(),
                    file_name: None,
                    file_size: None,
                    route_id: Some(route_ids::DIRECT.to_owned()),
                    route_display_name: Some("Direct".to_owned()),
                });
            }
            let account_position =
                candidate_index.saturating_sub(if direct_available { 1 } else { 0 });
            let Some(&candidate_position) = order.get(account_position) else {
                let detail = if failures.is_empty() {
                    "No active compatible debrid account is configured.".to_owned()
                } else {
                    failures.join(" | ")
                };
                return Err(DebridError::Provider(
                    "Automatic",
                    format!("Automatic route exhausted all candidates. {detail}"),
                ));
            };
            let candidate = &self.candidates[candidate_position];
            if let Some(remaining) = self.cooldown_remaining(&candidate.route_id, &host) {
                let seconds = remaining.as_secs_f64().ceil() as u64;
                failures.push(format!(
                    "{}: cooling down for {}s",
                    candidate.display_name, seconds
                ));
                if let Ok(mut states) = self.states.lock()
                    && let Some(state) = states.get_mut(job_id)
                {
                    Self::advance_candidate(state, candidate_index);
                }
                continue;
            }
            if let Ok(mut states) = self.states.lock()
                && let Some(state) = states.get_mut(job_id)
            {
                state.current_is_direct = false;
                state.current_route_id = Some(candidate.route_id.clone());
            }
            let started = Instant::now();
            match candidate.resolver.resolve(source, cancellation).await {
                Ok(mut link) => {
                    self.record_route_success(&candidate.route_id, &host);
                    self.record_performance_success(&candidate.route_id, &host, started.elapsed());
                    if link.route_id.as_deref().is_none_or(str::is_empty) {
                        link.route_id = Some(candidate.route_id.clone());
                    }
                    if link.route_display_name.as_deref().is_none_or(str::is_empty) {
                        link.route_display_name = Some(candidate.display_name.clone());
                    }
                    return Ok(link);
                }
                Err(DebridError::Cancelled) => return Err(DebridError::Cancelled),
                Err(error) => {
                    if cancellation.is_cancelled() {
                        return Err(DebridError::Cancelled);
                    }
                    failures.push(format!(
                        "{}: {}",
                        candidate.display_name,
                        sanitize_failure(&error.to_string())
                    ));
                    let cooldown_error = error_for_cooldown(&error);
                    self.record_route_failure(
                        &candidate.route_id,
                        &host,
                        move |consecutive| cooldown_error.clone().cooldown(consecutive),
                        true,
                    );
                    self.record_performance_failure(&candidate.route_id, &host);
                    if let Ok(mut states) = self.states.lock()
                        && let Some(state) = states.get_mut(job_id)
                    {
                        Self::advance_candidate(state, candidate_index);
                    }
                }
            }
        }
    }

    pub fn report_failure(&self, job_id: &str, source: &Url, failure: RouteFailure) {
        let host = source.host_str().unwrap_or_default().to_ascii_lowercase();
        let (route_id, immediate_cooldown) = {
            let Ok(mut states) = self.states.lock() else {
                return;
            };
            let Some(state) = states.get_mut(job_id) else {
                return;
            };
            state.failures_on_candidate += 1;
            if (state.current_is_direct && failure.is_access_failure())
                || state.failures_on_candidate >= 2
            {
                state.candidate_index += 1;
                state.failures_on_candidate = 0;
            }
            if state.current_is_direct {
                return;
            }
            (
                state.current_route_id.clone(),
                state.failures_on_candidate == 0,
            )
        };
        if let Some(route_id) = route_id {
            self.record_route_failure(
                &route_id,
                &host,
                |consecutive| failure.cooldown(consecutive),
                immediate_cooldown,
            );
            self.record_performance_failure(&route_id, &host);
        }
    }

    pub fn report_success(&self, job_id: &str, source: &Url) {
        let host = source.host_str().unwrap_or_default().to_ascii_lowercase();
        let route_id = {
            let Ok(mut states) = self.states.lock() else {
                return;
            };
            let Some(state) = states.remove(job_id) else {
                return;
            };
            if state.current_is_direct {
                return;
            }
            state.current_route_id.clone()
        };
        if let Some(route_id) = route_id {
            self.record_performance_success(&route_id, &host, Duration::ZERO);
        }
    }
}

fn error_for_cooldown(error: &DebridError) -> RouteFailure {
    match error {
        DebridError::Http(_, status, _) => RouteFailure::HttpStatus(*status),
        DebridError::Provider(_, _)
        | DebridError::InvalidResponse(_)
        | DebridError::InvalidLink(_) => RouteFailure::Provider(String::new()),
        DebridError::Timeout(_, _) => RouteFailure::Timeout,
        _ => RouteFailure::Other,
    }
}

fn sanitize_failure(message: &str) -> String {
    if message.trim().is_empty() {
        return "route failed".to_owned();
    }
    let trimmed: String = message.chars().take(181).collect();
    if trimmed.chars().count() > 180 {
        format!("{}…", trimmed.chars().take(180).collect::<String>())
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    use super::*;

    #[test]
    fn nested_data_does_not_shadow_a_later_named_field() {
        assert_eq!(
            find_string(
                &serde_json::json!({"a": {"data": "wrong"}, "z": {"download_url": "right"}}),
                &["download_url"]
            ),
            Some("right".to_owned())
        );
        assert_eq!(
            find_long(
                &serde_json::json!({"a": {"data": 5}, "z": {"web_id": 7}}),
                &["web_id"]
            ),
            Some(7)
        );
        // The top-level `data` fallback is still honoured.
        assert_eq!(
            find_string(&serde_json::json!({"data": "top"}), &["download_url"]),
            Some("top".to_owned())
        );
    }

    fn parse_url(value: &str) -> Url {
        match Url::parse(value) {
            Ok(url) => url,
            Err(error) => panic!("test URL should parse: {error}"),
        }
    }

    fn stub_link(url: &str) -> DebridResolvedLink {
        DebridResolvedLink {
            download_url: parse_url(url),
            file_name: None,
            file_size: None,
            route_id: None,
            route_display_name: None,
        }
    }

    #[test]
    fn find_long_reads_integer_data_fallback_from_parent_response() {
        assert_eq!(
            find_long(&serde_json::json!({"data": 77}), &["id"]),
            Some(77)
        );
    }

    #[test]
    fn real_debrid_account_validation_requires_success_status_and_user_object() {
        let valid_body = serde_json::json!({"id": 123});
        let invalid_body = serde_json::json!({"error": "bad token"});
        assert!(account_validation_succeeded(
            DebridProvider::RealDebrid,
            200,
            &valid_body
        ));
        assert!(!account_validation_succeeded(
            DebridProvider::RealDebrid,
            401,
            &valid_body
        ));
        assert!(!account_validation_succeeded(
            DebridProvider::RealDebrid,
            200,
            &invalid_body
        ));
    }

    #[test]
    fn automatic_route_state_cache_is_bounded() {
        let mut states: HashMap<String, RouteState> = (0..MAX_ROUTE_CACHE_ENTRIES)
            .map(|index| (index.to_string(), RouteState::default()))
            .collect();
        make_room(&mut states, &"new-job".to_owned());
        states.insert("new-job".to_owned(), RouteState::default());

        assert_eq!(states.len(), MAX_ROUTE_CACHE_ENTRIES);
        assert!(states.contains_key("new-job"));
    }

    type Behavior = Arc<
        dyn Fn(usize, &CancellationToken) -> Result<DebridResolvedLink, DebridError> + Send + Sync,
    >;

    struct StubResolver {
        display: String,
        calls: Arc<AtomicUsize>,
        behavior: Behavior,
    }

    impl DownloadLinkResolver for StubResolver {
        fn display_name(&self) -> &str {
            &self.display
        }

        fn resolve<'a>(
            &'a self,
            _source: &'a Url,
            cancellation: &'a CancellationToken,
        ) -> Pin<Box<dyn Future<Output = Result<DebridResolvedLink, DebridError>> + Send + 'a>>
        {
            let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            let behavior = Arc::clone(&self.behavior);
            Box::pin(async move { behavior(call, cancellation) })
        }
    }

    fn stub(
        display: &str,
        behavior: Behavior,
    ) -> (Arc<dyn DownloadLinkResolver>, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        (
            Arc::new(StubResolver {
                display: display.to_owned(),
                calls: Arc::clone(&calls),
                behavior,
            }),
            calls,
        )
    }

    fn ok_stub(url: &'static str) -> (Arc<dyn DownloadLinkResolver>, Arc<AtomicUsize>) {
        stub(url, Arc::new(move |_, _| Ok(stub_link(url))))
    }

    fn failing_stub(message: &'static str) -> (Arc<dyn DownloadLinkResolver>, Arc<AtomicUsize>) {
        stub(
            "Failing",
            Arc::new(move |_, _| Err(DebridError::Provider("Stub", message.to_owned()))),
        )
    }

    fn automatic(
        entries: Vec<(String, String, Arc<dyn DownloadLinkResolver>)>,
    ) -> AutomaticDownloadLinkResolver {
        AutomaticDownloadLinkResolver::with_resolvers(entries)
    }

    #[tokio::test]
    async fn resolve_async_parses_official_provider_response() {
        let cases: &[(DebridProvider, &str, &str)] = &[
            (
                DebridProvider::RealDebrid,
                r#"{"download":"https://cdn.example/real.bin","filename":"real.bin","filesize":43}"#,
                "https://cdn.example/real.bin",
            ),
            (
                DebridProvider::DebridLink,
                r#"{"success":true,"value":{"downloadUrl":"https://cdn.example/link.bin","name":"link.bin","size":44}}"#,
                "https://cdn.example/link.bin",
            ),
            (
                DebridProvider::Premiumize,
                r#"{"status":"success","content":[{"path":"premium.bin","size":45,"link":"https://cdn.example/premium.bin"}]}"#,
                "https://cdn.example/premium.bin",
            ),
        ];
        for (provider, response_body, expected_url) in cases {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_raw(response_body.to_owned(), "application/json"),
                )
                .mount(&server)
                .await;
            let resolver = match DebridLinkResolver::new(
                *provider,
                "secret-token",
                format!("{}/resolve", server.uri()),
                Client::new(),
            ) {
                Ok(value) => value,
                Err(error) => panic!("test endpoint should parse: {error}"),
            };
            let result = resolver
                .resolve(parse_url("https://www.terabox.com/s/1example"), None)
                .await;
            let link = match result {
                Ok(link) => link,
                Err(error) => panic!("official response should parse: {error}"),
            };
            assert_eq!(link.download_url.as_str(), *expected_url);
            let requests = server.received_requests().await.unwrap_or_default();
            assert_eq!(requests.len(), 1);
            let request = &requests[0];
            assert_eq!(
                request
                    .headers
                    .get("authorization")
                    .map(|v| v.to_str().unwrap_or_default()),
                Some("Bearer secret-token")
            );
            assert!(String::from_utf8_lossy(&request.body).contains("terabox.com"));
        }
    }

    #[tokio::test]
    async fn torbox_terabox_share_requests_zip_and_returns_prepared_link() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/api/webdl/hosters"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "success": true,
                "data": [{"name": "Terabox", "domains": ["terabox.com", "dubox.com"], "status": true}]
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/api/webdl/createwebdownload"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "success": true,
                "data": {"webdownload_id": 77, "name": "Shared folder"}
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/api/webdl/requestdl"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "success": true,
                "data": "https://cdn.example/terabox-folder.zip"
            })))
            .mount(&server)
            .await;
        let resolver = match DebridLinkResolver::new(
            DebridProvider::TorBox,
            "torbox-token",
            format!("{}/v1/api/webdl/createwebdownload", server.uri()),
            Client::new(),
        ) {
            Ok(value) => value,
            Err(error) => panic!("test endpoint should parse: {error}"),
        };
        let result = resolver
            .resolve(parse_url("https://www.terabox.com/s/1example"), None)
            .await;
        let link = match result {
            Ok(link) => link,
            Err(error) => panic!("TorBox flow should succeed: {error}"),
        };
        assert_eq!(
            link.download_url.as_str(),
            "https://cdn.example/terabox-folder.zip"
        );
        assert_eq!(link.file_name.as_deref(), Some("Shared folder.zip"));
        let requests = server.received_requests().await.unwrap_or_default();
        assert_eq!(requests.len(), 3);
        assert!(requests[0].url.path().ends_with("/webdl/hosters"));
        assert!(String::from_utf8_lossy(&requests[1].body).contains("terabox.com"));
        let query = requests[2].url.query().unwrap_or_default();
        assert!(query.contains("zip_link=true"), "{query}");
        assert!(query.contains("token=torbox-token"), "{query}");
        assert!(query.contains("web_id=77"), "{query}");
    }

    #[tokio::test]
    async fn torbox_terabox_share_reports_temporarily_unavailable_host() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/api/webdl/hosters"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "success": true,
                "data": [{"name": "Terabox", "domains": ["terabox.com"], "status": false}]
            })))
            .mount(&server)
            .await;
        let resolver = match DebridLinkResolver::new(
            DebridProvider::TorBox,
            "token",
            format!("{}/v1/api/webdl/createwebdownload", server.uri()),
            Client::new(),
        ) {
            Ok(value) => value,
            Err(error) => panic!("test endpoint should parse: {error}"),
        };
        let result = resolver
            .resolve(parse_url("https://www.terabox.com/s/1example"), None)
            .await;
        assert!(result.err().is_some_and(|error| {
            error
                .to_string()
                .contains("currently reports TeraBox as unavailable")
        }));
    }

    #[tokio::test]
    async fn automatic_route_uses_direct_then_falls_back_to_debrid_after_access_failure() {
        let account_id = "account-1";
        let (fallback, fallback_calls) = {
            let (resolver, calls) = stub(
                "Real-Debrid",
                Arc::new(|_, _| Ok(stub_link("https://cdn.example/fallback.bin"))),
            );
            (resolver, calls)
        };
        let automatic = automatic(vec![(
            route_ids::for_account(account_id),
            "Real-Debrid".into(),
            fallback,
        )]);
        let job = "job-direct-fallback";
        let source = parse_url("https://hoster.example/file/1");
        let direct = automatic
            .resolve(job, &source, false, &CancellationToken::new())
            .await;
        assert_eq!(
            direct.map(|link| link.route_id),
            Ok(Some(route_ids::DIRECT.to_owned()))
        );
        automatic.report_failure(job, &source, RouteFailure::HttpStatus(403));
        let resolved = automatic
            .resolve(job, &source, false, &CancellationToken::new())
            .await;
        let link = match resolved {
            Ok(link) => link,
            Err(error) => panic!("fallback route should resolve: {error}"),
        };
        assert_eq!(
            link.download_url.as_str(),
            "https://cdn.example/fallback.bin"
        );
        assert_eq!(link.route_id.as_deref(), Some("debrid:account-1"));
        assert_eq!(link.route_display_name.as_deref(), Some("Real-Debrid"));
        assert_eq!(fallback_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn automatic_route_required_link_skips_direct_and_continues_after_provider_failure() {
        let (first, _first_calls) = failing_stub("host unsupported");
        let (second, second_calls) = stub(
            "TorBox",
            Arc::new(|_, _| Ok(stub_link("https://cdn.example/terabox.zip"))),
        );
        let automatic = automatic(vec![
            (route_ids::for_account("first"), "AllDebrid".into(), first),
            (route_ids::for_account("second"), "TorBox".into(), second),
        ]);
        let source = parse_url("https://www.terabox.com/s/example");
        let resolved = automatic
            .resolve("job-required", &source, true, &CancellationToken::new())
            .await;
        let link = match resolved {
            Ok(link) => link,
            Err(error) => panic!("second provider should resolve: {error}"),
        };
        assert_eq!(
            link.download_url.as_str(),
            "https://cdn.example/terabox.zip"
        );
        assert_eq!(link.route_id.as_deref(), Some("debrid:second"));
        assert_eq!(link.route_display_name.as_deref(), Some("TorBox"));
        assert_eq!(second_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn automatic_route_cools_down_failing_provider_for_other_files_on_same_host() {
        let (failing, failing_calls) = failing_stub("host temporarily unavailable");
        let (healthy, healthy_calls) = ok_stub("https://cdn.example/result.bin");
        let automatic = automatic(vec![
            (
                route_ids::for_account("unhealthy"),
                "AllDebrid".into(),
                failing,
            ),
            (route_ids::for_account("healthy"), "TorBox".into(), healthy),
        ]);
        let first = parse_url("https://hoster.example/file/one");
        let second = parse_url("https://hoster.example/file/two");
        assert!(
            automatic
                .resolve("job-cooldown-1", &first, true, &CancellationToken::new())
                .await
                .is_ok()
        );
        assert!(
            automatic
                .resolve("job-cooldown-2", &second, true, &CancellationToken::new())
                .await
                .is_ok()
        );
        assert_eq!(failing_calls.load(Ordering::SeqCst), 1);
        assert_eq!(healthy_calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn automatic_route_scoring_prefers_previously_successful_provider_after_cooldown() {
        // Shared with ThirdPass AutomaticRoute_CompatibilityFlagKeepsAutomaticScoringAfterCooldown:
        // scoring is applied during candidate ordering regardless of the legacy flag.
        let now = Arc::new(Mutex::new(Instant::now()));
        let clock_now = Arc::clone(&now);
        let clock: Arc<dyn Fn() -> Instant + Send + Sync> =
            Arc::new(move || *clock_now.lock().unwrap_or_else(|e| e.into_inner()));
        let (failing, failing_calls) = failing_stub("temporary resolver failure");
        let (healthy, healthy_calls) = ok_stub("https://cdn.example/scored.bin");
        let automatic = AutomaticDownloadLinkResolver::with_resolvers_and_clock(
            vec![
                (
                    route_ids::for_account("unreliable"),
                    "AllDebrid".into(),
                    failing,
                ),
                (route_ids::for_account("reliable"), "TorBox".into(), healthy),
            ],
            clock,
        );
        let learning = parse_url("https://scored-hoster.example/file/one");
        assert!(
            automatic
                .resolve("job-score-1", &learning, true, &CancellationToken::new())
                .await
                .is_ok()
        );
        if let Ok(mut value) = now.lock() {
            *value += Duration::from_secs(120);
        }
        let next = parse_url("https://scored-hoster.example/file/two");
        let resolved = automatic
            .resolve("job-score-2", &next, true, &CancellationToken::new())
            .await;
        let link = match resolved {
            Ok(link) => link,
            Err(error) => panic!("scored route should resolve: {error}"),
        };
        assert_eq!(link.route_id.as_deref(), Some("debrid:reliable"));
        assert_eq!(failing_calls.load(Ordering::SeqCst), 1);
        assert_eq!(healthy_calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn automatic_route_continues_after_unavailable_resolver() {
        for failure in [
            DebridError::Unsupported("Stub", "Resolver unavailable".into()),
            DebridError::Timeout("Stub", "Provider request timed out".into()),
            DebridError::Provider("Stub", "Resolver cannot initialize".into()),
        ] {
            let (first, _calls) = stub("AllDebrid", Arc::new(move |_, _| Err(failure.clone())));
            let (second, _second_calls) = ok_stub("https://cdn.example/result.bin");
            let automatic = automatic(vec![
                (route_ids::for_account("first"), "AllDebrid".into(), first),
                (route_ids::for_account("second"), "TorBox".into(), second),
            ]);
            let source = parse_url("https://hoster.example/file");
            let resolved = automatic
                .resolve("job-unavailable", &source, true, &CancellationToken::new())
                .await;
            let link = match resolved {
                Ok(link) => link,
                Err(error) => panic!("second provider should resolve after failure: {error}"),
            };
            assert_eq!(link.route_id.as_deref(), Some("debrid:second"));
        }
    }

    #[tokio::test]
    async fn automatic_route_user_cancellation_does_not_try_another_provider() {
        let cancellation = CancellationToken::new();
        let cancelling = cancellation.clone();
        let (first, _first_calls) = stub(
            "AllDebrid",
            Arc::new(move |_, _| {
                cancelling.cancel();
                Err(DebridError::Cancelled)
            }),
        );
        let (second, second_calls) = ok_stub("https://cdn.example/result.bin");
        let automatic = automatic(vec![
            (route_ids::for_account("first"), "AllDebrid".into(), first),
            (route_ids::for_account("second"), "TorBox".into(), second),
        ]);
        let source = parse_url("https://hoster.example/file");
        let result = automatic
            .resolve("job-cancel", &source, true, &cancellation)
            .await;
        assert!(matches!(result, Err(DebridError::Cancelled)));
        assert_eq!(second_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn automatic_route_reresolves_debrid_link_after_first_access_failure() {
        // ExpiredDebridLink_RefreshesResolverThenDownloadsReplacement (net core):
        // a debrid route gets one re-resolution before advancing to the next candidate.
        let (sequence, calls) = stub(
            "Real-Debrid",
            Arc::new(|call, _| {
                Ok(stub_link(if call == 1 {
                    "https://cdn.example/expired"
                } else {
                    "https://cdn.example/fresh"
                }))
            }),
        );
        let automatic = automatic(vec![(
            route_ids::for_account("account-1"),
            "Real-Debrid".into(),
            sequence,
        )]);
        let job = "job-expired-link";
        let source = parse_url("https://www.terabox.com/s/1refresh-test");
        let first = automatic
            .resolve(job, &source, true, &CancellationToken::new())
            .await;
        assert_eq!(
            first.map(|link| link.download_url.to_string()),
            Ok("https://cdn.example/expired".to_owned())
        );
        automatic.report_failure(job, &source, RouteFailure::HttpStatus(403));
        let second = automatic
            .resolve(job, &source, true, &CancellationToken::new())
            .await;
        assert_eq!(
            second.map(|link| link.download_url.to_string()),
            Ok("https://cdn.example/fresh".to_owned())
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn automatic_route_success_releases_per_job_state() {
        let (resolver, _) = ok_stub("https://cdn.example/completed.bin");
        let automatic = automatic(vec![(
            route_ids::for_account("account"),
            "Real-Debrid".into(),
            resolver,
        )]);
        let source = parse_url("https://hoster.example/file");
        assert!(
            automatic
                .resolve("finished-job", &source, true, &CancellationToken::new())
                .await
                .is_ok()
        );

        automatic.report_success("finished-job", &source);

        assert!(
            automatic
                .states
                .lock()
                .is_ok_and(|states| states.is_empty())
        );
    }

    #[tokio::test]
    async fn request_errors_do_not_expose_query_credentials() {
        let resolver = DebridLinkResolver::new(
            DebridProvider::TorBox,
            "api-secret",
            "http://127.0.0.1:1/path?token=url-secret",
            Client::builder()
                .no_proxy()
                .build()
                .unwrap_or_else(|error| panic!("client build: {error}")),
        );
        let resolver = match resolver {
            Ok(value) => value,
            Err(error) => panic!("test endpoint should be valid: {error}"),
        };
        let error = resolver
            .resolve(parse_url("https://source.example/file"), None)
            .await;
        let text = error
            .err()
            .map(|value| value.to_string())
            .unwrap_or_default();
        assert!(!text.contains("api-secret"));
        assert!(!text.contains("url-secret"));
        assert!(!text.contains("?token="));
    }
}
