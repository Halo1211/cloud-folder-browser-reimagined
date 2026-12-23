use std::{
    net::IpAddr,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use reqwest::{Client, Method, Proxy, RequestBuilder, Response};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use thiserror::Error;
use tokio::sync::{Mutex as AsyncMutex, OwnedSemaphorePermit, Semaphore};
use url::Url;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DnsProviderMode {
    #[default]
    System,
    Cloudflare,
    Google,
    Quad9,
    AdGuard,
    Custom,
}

impl DnsProviderMode {
    /// Maps a persisted numeric mode (settings store `i32` values) to a defined
    /// variant. `None` is the Rust equivalent of the C# `Enum.IsDefined` check
    /// in `NetworkConfiguration.Validate`.
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::System),
            1 => Some(Self::Cloudflare),
            2 => Some(Self::Google),
            3 => Some(Self::Quad9),
            4 => Some(Self::AdGuard),
            5 => Some(Self::Custom),
            _ => None,
        }
    }

    pub fn raw(self) -> i32 {
        self as i32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyMode {
    Direct,
    #[default]
    System,
    Custom,
}

impl ProxyMode {
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Direct),
            1 => Some(Self::System),
            2 => Some(Self::Custom),
            _ => None,
        }
    }

    pub fn raw(self) -> i32 {
        self as i32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DnsTransport {
    #[default]
    Udp,
    Https,
    Tls,
}

impl DnsTransport {
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Udp),
            1 => Some(Self::Https),
            2 => Some(Self::Tls),
            _ => None,
        }
    }

    pub fn raw(self) -> i32 {
        self as i32
    }
}

#[derive(Clone)]
pub struct NetworkConfiguration {
    /// Persisted provider-specific proxy overrides made available to the
    /// client factory when `ClientOptions::route_key` is set.
    pub provider_proxy_rules: Vec<crate::ProviderProxyRule>,
    pub dns_provider: DnsProviderMode,
    pub dns_transport: DnsTransport,
    pub custom_dns_server: String,
    pub fallback_to_system_dns: bool,
    pub prefer_ipv6: bool,
    pub proxy_mode: ProxyMode,
    pub proxy_url: String,
    pub proxy_username: String,
    pub proxy_password: String,
    pub bypass_proxy_for_local: bool,
    pub connect_timeout: Duration,
}

impl std::fmt::Debug for NetworkConfiguration {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NetworkConfiguration")
            .field("provider_proxy_rules", &self.provider_proxy_rules)
            .field("dns_provider", &self.dns_provider)
            .field("dns_transport", &self.dns_transport)
            .field("custom_dns_server", &self.custom_dns_server)
            .field("fallback_to_system_dns", &self.fallback_to_system_dns)
            .field("prefer_ipv6", &self.prefer_ipv6)
            .field("proxy_mode", &self.proxy_mode)
            .field("proxy_url", &self.proxy_url)
            .field("proxy_username", &self.proxy_username)
            .field("proxy_password", &"[REDACTED]")
            .field("bypass_proxy_for_local", &self.bypass_proxy_for_local)
            .field("connect_timeout", &self.connect_timeout)
            .finish()
    }
}

impl Default for NetworkConfiguration {
    fn default() -> Self {
        Self {
            provider_proxy_rules: Vec::new(),
            dns_provider: DnsProviderMode::System,
            dns_transport: DnsTransport::Udp,
            custom_dns_server: String::new(),
            fallback_to_system_dns: true,
            prefer_ipv6: false,
            proxy_mode: ProxyMode::System,
            proxy_url: String::new(),
            proxy_username: String::new(),
            proxy_password: String::new(),
            bypass_proxy_for_local: true,
            connect_timeout: Duration::from_secs(20),
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum NetworkConfigurationError {
    #[error("custom proxy URL is invalid")]
    InvalidProxy,
    #[error("DNS configuration is invalid")]
    InvalidDns,
    #[error("connection timeout must be between 1 second and 5 minutes")]
    InvalidTimeout,
    #[error("HTTP client configuration failed: {0}")]
    Client(String),
}

impl NetworkConfiguration {
    pub fn dns_server(&self) -> &str {
        match self.dns_provider {
            DnsProviderMode::Cloudflare => "1.1.1.1",
            DnsProviderMode::Google => "8.8.8.8",
            DnsProviderMode::Quad9 => "9.9.9.9",
            DnsProviderMode::AdGuard => "94.140.14.14",
            DnsProviderMode::Custom => self.custom_dns_server.trim(),
            DnsProviderMode::System => "",
        }
    }

    /// Human-readable route description used by health checks and diagnostics.
    /// Never includes proxy credentials, only the proxy host and port.
    pub fn describe_route(&self) -> String {
        match self.proxy_mode {
            ProxyMode::Direct => "Direct".to_owned(),
            ProxyMode::System => "System proxy".to_owned(),
            ProxyMode::Custom => Self::custom_proxy(&self.proxy_url)
                .map(|url| {
                    format!(
                        "Custom proxy ({}:{})",
                        url.host_str().unwrap_or("unknown"),
                        url.port_or_known_default().unwrap_or(0)
                    )
                })
                .unwrap_or_else(|_| "Unavailable".to_owned()),
        }
    }

    pub fn custom_proxy(value: &str) -> Result<Url, NetworkConfigurationError> {
        let value = value.trim();
        let input = if value.contains("://") {
            value.to_owned()
        } else {
            format!("http://{value}")
        };
        let url = Url::parse(&input).map_err(|_| NetworkConfigurationError::InvalidProxy)?;
        if !matches!(
            url.scheme(),
            "http" | "https" | "socks4" | "socks4a" | "socks5"
        ) || url.host_str().is_none()
            // Port 0 is not a usable proxy port (the C# validator rejects it).
            || url.port_or_known_default().is_none_or(|port| port == 0)
            || !url.username().is_empty()
            || url.password().is_some()
            || !matches!(url.path(), "" | "/")
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(NetworkConfigurationError::InvalidProxy);
        }
        // `url` serializes non-special schemes (socks5) without a trailing
        // slash; normalize to the C# `Uri.AbsoluteUri` form.
        let mut url = url;
        if url.path().is_empty() {
            url.set_path("/");
        }
        Ok(url)
    }

    pub fn validate(&self) -> Result<(), NetworkConfigurationError> {
        if self.connect_timeout < Duration::from_secs(1)
            || self.connect_timeout > Duration::from_secs(300)
        {
            return Err(NetworkConfigurationError::InvalidTimeout);
        }
        if self.proxy_mode == ProxyMode::Custom {
            Self::custom_proxy(&self.proxy_url)?;
        }
        match (self.dns_provider, self.dns_transport) {
            (DnsProviderMode::Custom, DnsTransport::Udp) => {
                crate::dns::DnsServerEndpoint::parse(&self.custom_dns_server)
                    .map_err(|_| NetworkConfigurationError::InvalidDns)?;
            }
            (DnsProviderMode::Custom, DnsTransport::Https) => {
                let url = Url::parse(&self.custom_dns_server)
                    .map_err(|_| NetworkConfigurationError::InvalidDns)?;
                if url.scheme() != "https" || url.host_str().is_none() || !url.username().is_empty()
                {
                    return Err(NetworkConfigurationError::InvalidDns);
                }
            }
            (DnsProviderMode::Custom, DnsTransport::Tls) => {
                crate::dns::DnsTlsEndpoint::parse(&self.custom_dns_server)
                    .map_err(|_| NetworkConfigurationError::InvalidDns)?;
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnsTlsEndpoint {
    pub host: String,
    pub port: u16,
    pub server_name: String,
}

/// Strips a leading `tls://` regardless of case, like the C# parser.
pub(crate) fn strip_tls_scheme(value: &str) -> &str {
    let value = value.trim();
    if value
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("tls://"))
    {
        value.get(6..).unwrap_or_default()
    } else {
        value
    }
}

impl DnsTlsEndpoint {
    pub fn parse(value: &str) -> Result<Self, NetworkConfigurationError> {
        let value = strip_tls_scheme(value);
        let uri = Url::parse(&format!("tls://{value}"))
            .map_err(|_| NetworkConfigurationError::InvalidDns)?;
        let host = uri
            .host_str()
            .filter(|host| !host.is_empty())
            .ok_or(NetworkConfigurationError::InvalidDns)?
            .to_owned();
        if !uri.username().is_empty()
            || uri.password().is_some()
            || !matches!(uri.path(), "" | "/")
            || uri.query().is_some()
            || uri.fragment().is_some()
        {
            return Err(NetworkConfigurationError::InvalidDns);
        }
        Ok(Self {
            server_name: host.clone(),
            host,
            port: uri.port().filter(|port| *port != 0).unwrap_or(853),
        })
    }
}

pub struct SecureDnsEndpoint;

impl SecureDnsEndpoint {
    pub fn doh_uri(
        configuration: &NetworkConfiguration,
    ) -> Result<String, NetworkConfigurationError> {
        let value = match configuration.dns_provider {
            DnsProviderMode::Cloudflare => "https://cloudflare-dns.com/dns-query",
            DnsProviderMode::Google => "https://dns.google/dns-query",
            DnsProviderMode::Quad9 => "https://dns.quad9.net/dns-query",
            DnsProviderMode::AdGuard => "https://dns.adguard-dns.com/dns-query",
            DnsProviderMode::Custom => configuration.custom_dns_server.as_str(),
            DnsProviderMode::System => return Err(NetworkConfigurationError::InvalidDns),
        };
        let parsed = Url::parse(value).map_err(|_| NetworkConfigurationError::InvalidDns)?;
        if parsed.scheme() != "https"
            || parsed.host_str().is_none()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.fragment().is_some()
        {
            return Err(NetworkConfigurationError::InvalidDns);
        }
        Ok(parsed.to_string())
    }

    pub fn dot_endpoint(
        configuration: &NetworkConfiguration,
    ) -> Result<DnsTlsEndpoint, NetworkConfigurationError> {
        let (host, server_name) = match configuration.dns_provider {
            DnsProviderMode::Cloudflare => ("1.1.1.1", "one.one.one.one"),
            DnsProviderMode::Google => ("8.8.8.8", "dns.google"),
            DnsProviderMode::Quad9 => ("9.9.9.9", "dns.quad9.net"),
            DnsProviderMode::AdGuard => ("94.140.14.14", "dns.adguard-dns.com"),
            DnsProviderMode::Custom => {
                return DnsTlsEndpoint::parse(&configuration.custom_dns_server);
            }
            DnsProviderMode::System => return Err(NetworkConfigurationError::InvalidDns),
        };
        Ok(DnsTlsEndpoint {
            host: host.into(),
            port: 853,
            server_name: server_name.into(),
        })
    }
}

#[derive(Debug, Clone)]
pub struct ClientOptions {
    pub timeout: Duration,
    pub allow_redirects: bool,
    pub max_connections_per_host: usize,
    pub route_key: Option<String>,
    /// Provider-scoped proxy overrides. `route_key` selects the matching
    /// entry; an empty collection preserves the global configuration.
    pub proxy_rules: Vec<crate::ProviderProxyRule>,
    /// Application-owned key/protector used to restore protected per-route
    /// proxy passwords before constructing the HTTP client.
    pub proxy_secret_protector: Option<std::sync::Arc<ProxySecretProtector>>,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(100),
            allow_redirects: true,
            max_connections_per_host: 0,
            route_key: None,
            proxy_rules: Vec::new(),
            proxy_secret_protector: None,
        }
    }
}

pub struct AppHttpClientFactory;

impl AppHttpClientFactory {
    pub fn create_client(
        configuration: &NetworkConfiguration,
        options: &ClientOptions,
    ) -> Result<AppHttpClient, NetworkConfigurationError> {
        let configuration = options.route_key.as_deref().map_or_else(
            || configuration.clone(),
            |route| {
                let rules = if options.proxy_rules.is_empty() {
                    &configuration.provider_proxy_rules
                } else {
                    &options.proxy_rules
                };
                if let Some(protector) = options.proxy_secret_protector.as_deref() {
                    crate::ProviderProxyRuleStore::apply_with_protector(
                        configuration,
                        route,
                        rules,
                        protector,
                    )
                } else {
                    crate::ProviderProxyRuleStore::apply(configuration, route, rules)
                }
            },
        );
        configuration.validate()?;
        let mut builder = Client::builder()
            .connect_timeout(configuration.connect_timeout)
            .timeout(options.timeout)
            .redirect(if options.allow_redirects {
                reqwest::redirect::Policy::limited(10)
            } else {
                reqwest::redirect::Policy::none()
            });
        match configuration.proxy_mode {
            ProxyMode::Direct => builder = builder.no_proxy(),
            ProxyMode::System => builder = crate::apply_system_proxy(builder),
            ProxyMode::Custom => {
                let mut proxy_url = NetworkConfiguration::custom_proxy(&configuration.proxy_url)?;
                let bypass_local = configuration.bypass_proxy_for_local;
                let proxy_username = configuration.proxy_username.trim().to_owned();
                let proxy_password = configuration.proxy_password.clone();
                // reqwest only applies basic_auth to HTTP proxies; the SOCKS
                // handshake authenticates from the proxy URI's userinfo.
                let socks = matches!(proxy_url.scheme(), "socks4" | "socks4a" | "socks5");
                if socks && !proxy_username.is_empty() {
                    proxy_url
                        .set_username(&proxy_username)
                        .map_err(|()| NetworkConfigurationError::InvalidProxy)?;
                    proxy_url
                        .set_password(Some(&proxy_password))
                        .map_err(|()| NetworkConfigurationError::InvalidProxy)?;
                }
                let proxy_uri = proxy_url.to_string();
                let mut proxy = Proxy::custom(move |target| {
                    if bypass_local && is_local_target(target) {
                        None
                    } else {
                        Some(proxy_uri.clone())
                    }
                });
                if !socks && !proxy_username.is_empty() {
                    proxy = proxy.basic_auth(&proxy_username, &proxy_password);
                }
                builder = builder.proxy(proxy);
            }
        }
        if configuration.dns_provider != DnsProviderMode::System {
            let resolver = crate::dns::ConfiguredDnsResolver::new(
                &configuration,
                configuration.connect_timeout,
            )
            .map_err(|error| NetworkConfigurationError::Client(error.to_string()))?;
            builder = builder.dns_resolver(std::sync::Arc::new(resolver));
        }
        let client = builder
            .build()
            .map_err(|error| NetworkConfigurationError::Client(error.to_string()))?;
        Ok(AppHttpClient {
            client,
            max_connections_per_host: options.max_connections_per_host,
            host_semaphores: std::sync::Arc::new(AsyncMutex::new(HashMap::new())),
        })
    }
}

/// Factory-created HTTP client with an in-flight request cap for each host.
/// The permit stays alive until the response body has been consumed or dropped.
#[derive(Clone)]
pub struct AppHttpClient {
    client: Client,
    max_connections_per_host: usize,
    host_semaphores: std::sync::Arc<AsyncMutex<HashMap<String, std::sync::Arc<Semaphore>>>>,
}

const MAX_CACHED_HOST_SEMAPHORES: usize = 1024;

fn prune_idle_host_semaphores(
    semaphores: &mut HashMap<String, std::sync::Arc<Semaphore>>,
    limit: usize,
) {
    semaphores.retain(|_, semaphore| {
        // A clone may already be queued on this semaphore outside the map;
        // evicting it would let a second semaphore for the same host run
        // past the per-host cap.
        std::sync::Arc::strong_count(semaphore) > 1 || semaphore.available_permits() < limit
    });
}

impl From<Client> for AppHttpClient {
    fn from(client: Client) -> Self {
        Self {
            client,
            max_connections_per_host: 0,
            host_semaphores: std::sync::Arc::new(AsyncMutex::new(HashMap::new())),
        }
    }
}

impl AppHttpClient {
    pub fn get(&self, url: Url) -> AppHttpRequestBuilder {
        self.request(Method::GET, url)
    }

    pub fn post(&self, url: Url) -> AppHttpRequestBuilder {
        self.request(Method::POST, url)
    }

    pub fn request(&self, method: Method, url: Url) -> AppHttpRequestBuilder {
        AppHttpRequestBuilder {
            inner: self.client.request(method, url.clone()),
            host: url.host_str().unwrap_or_default().to_ascii_lowercase(),
            owner: self.clone(),
        }
    }
}

pub struct AppHttpRequestBuilder {
    inner: RequestBuilder,
    host: String,
    owner: AppHttpClient,
}

impl AppHttpRequestBuilder {
    pub fn header(
        mut self,
        name: reqwest::header::HeaderName,
        value: reqwest::header::HeaderValue,
    ) -> Self {
        self.inner = self.inner.header(name, value);
        self
    }

    pub fn json<T: serde::Serialize + ?Sized>(mut self, value: &T) -> Self {
        self.inner = self.inner.json(value);
        self
    }

    pub async fn send(self) -> Result<AppHttpResponse, reqwest::Error> {
        let permit = if self.owner.max_connections_per_host == 0 {
            None
        } else {
            let semaphore = {
                let mut semaphores = self.owner.host_semaphores.lock().await;
                if semaphores.len() >= MAX_CACHED_HOST_SEMAPHORES {
                    prune_idle_host_semaphores(
                        &mut semaphores,
                        self.owner.max_connections_per_host,
                    );
                }
                std::sync::Arc::clone(semaphores.entry(self.host).or_insert_with(|| {
                    std::sync::Arc::new(Semaphore::new(self.owner.max_connections_per_host))
                }))
            };
            semaphore.acquire_owned().await.ok()
        };
        let response = self.inner.send().await?;
        Ok(AppHttpResponse {
            response,
            _permit: permit,
        })
    }
}

pub struct AppHttpResponse {
    response: Response,
    _permit: Option<OwnedSemaphorePermit>,
}

impl AppHttpResponse {
    pub fn status(&self) -> reqwest::StatusCode {
        self.response.status()
    }

    pub async fn json<T: DeserializeOwned>(self) -> Result<T, reqwest::Error> {
        let Self { response, _permit } = self;
        let result = response.json().await;
        drop(_permit);
        result
    }
}

/// True for hosts a proxy should usually bypass (loopback, private, local
/// names). Shared so every crate classifies a target the same way.
pub fn is_local_target(target: &Url) -> bool {
    let Some(host) = target.host_str() else {
        return false;
    };
    let host = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(address) = host.parse::<IpAddr>() {
        return match address.to_canonical() {
            IpAddr::V4(address) => {
                let octets = address.octets();
                address.is_unspecified()
                    || address.is_loopback()
                    || address.is_private()
                    || address.is_link_local()
                    || (octets[0] == 100 && (64..=127).contains(&octets[1]))
            }
            IpAddr::V6(address) => {
                address.is_unspecified()
                    || address.is_loopback()
                    || address.is_unique_local()
                    || address.is_unicast_link_local()
            }
        };
    }
    host.eq_ignore_ascii_case("localhost")
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || !host.contains('.')
}

/// Associated data binding for protected proxy passwords
/// (C# entropy `"CloudFolderBrowser.ProxyPassword.v1"`).
pub const PROXY_SECRET_PURPOSE: &[u8] = b"CloudFolderBrowser.ProxyPassword.v1";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProxySecretError {
    #[error("proxy secret key is invalid")]
    InvalidKey,
    #[error("secure random number generation failed")]
    Random,
    #[error("proxy secret encryption failed")]
    Encrypt,
}

/// Protects the proxy password at rest (C# `ProxySecretProtector`).
///
/// The C# implementation used Windows DPAPI (`ProtectedData`, current user)
/// with a fixed entropy string. This port uses AES-256-GCM with the same
/// purpose string as authenticated associated data; the caller supplies the
/// 32-byte master key (the application layer sources it from the OS credential
/// store, mirroring `cfb-accounts`' secret handling). Protected values are
/// Base64 of `nonce || ciphertext || tag` and never contain the plaintext.
pub struct ProxySecretProtector {
    key: LessSafeKey,
    rng: SystemRandom,
}

impl ProxySecretProtector {
    pub fn new(key: &[u8; 32]) -> Result<Self, ProxySecretError> {
        let unbound =
            UnboundKey::new(&AES_256_GCM, key).map_err(|_| ProxySecretError::InvalidKey)?;
        Ok(Self {
            key: LessSafeKey::new(unbound),
            rng: SystemRandom::new(),
        })
    }

    /// Empty values stay empty, matching C# `Protect`.
    pub fn protect(&self, value: &str) -> Result<String, ProxySecretError> {
        if value.is_empty() {
            return Ok(String::new());
        }
        let mut nonce_bytes = [0_u8; ring::aead::NONCE_LEN];
        self.rng
            .fill(&mut nonce_bytes)
            .map_err(|_| ProxySecretError::Random)?;
        // Zeroizing so the plaintext copy is wiped on every path, including a
        // sealing failure; reserve the tag up front to avoid a reallocation
        // leaving the plaintext in a freed buffer.
        let mut buffer = Vec::with_capacity(value.len() + 16);
        buffer.extend_from_slice(value.as_bytes());
        let mut sealed = Zeroizing::new(buffer);
        self.key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce_bytes),
                Aad::from(PROXY_SECRET_PURPOSE),
                &mut *sealed,
            )
            .map_err(|_| ProxySecretError::Encrypt)?;
        let mut output = Vec::with_capacity(nonce_bytes.len() + sealed.len());
        output.extend_from_slice(&nonce_bytes);
        output.extend_from_slice(&sealed[..]);
        Ok(BASE64.encode(output))
    }

    /// Blank or unreadable values become an empty string, matching C#
    /// `Unprotect` (it swallows format/crypto failures).
    pub fn unprotect(&self, value: &str) -> String {
        if value.trim().is_empty() {
            return String::new();
        }
        let Ok(protected) = BASE64.decode(value) else {
            return String::new();
        };
        if protected.len() < ring::aead::NONCE_LEN + 16 {
            return String::new();
        }
        let (nonce_bytes, sealed) = protected.split_at(ring::aead::NONCE_LEN);
        let Ok(nonce) = Nonce::try_assume_unique_for_key(nonce_bytes) else {
            return String::new();
        };
        // Zeroizing so decrypted-then-unverified bytes are wiped even when
        // `open_in_place` fails and the early return runs.
        let mut buffer = Zeroizing::new(sealed.to_vec());
        let Ok(clear) = self
            .key
            .open_in_place(nonce, Aad::from(PROXY_SECRET_PURPOSE), &mut buffer)
        else {
            return String::new();
        };
        String::from_utf8_lossy(clear).into_owned()
    }
}

impl std::fmt::Debug for ProxySecretProtector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProxySecretProtector")
            .finish_non_exhaustive()
    }
}

/// Snapshot of a network diagnostics run (C# `NetworkDiagnosticResult`).
/// The TLS probe fields are plain strings here because this crate has no TLS
/// stack of its own; the report formatting (which must never leak proxy
/// credentials) matches the C# `ToReport` output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkDiagnosticResult {
    pub addresses: Vec<IpAddr>,
    pub dns_elapsed: Duration,
    pub http_elapsed: Duration,
    pub status_code: u16,
    pub http_version: String,
    pub route_description: String,
    pub dns_description: String,
    pub used_system_dns_fallback: bool,
    pub tls_protocol: String,
    pub cipher_suite: Option<String>,
    pub certificate_subject: String,
    pub certificate_issuer: String,
    pub certificate_expiry_utc: String,
    pub tls_probe_error: String,
}

impl NetworkDiagnosticResult {
    pub fn to_report(&self) -> String {
        let mut report = String::new();
        report.push_str("Cloud Folder Browser network diagnostics\n");
        report.push_str(&format!(
            "Generated (UTC): {}\n",
            format_rfc3339_utc(SystemTime::now())
        ));
        report.push('\n');
        report.push_str(&format!("DNS: {}\n", self.dns_description));
        report.push_str(&format!(
            "DNS latency: {} ms\n",
            self.dns_elapsed.as_millis()
        ));
        report.push_str(&format!(
            "DNS fallback used: {}\n",
            if self.used_system_dns_fallback {
                "Yes"
            } else {
                "No"
            }
        ));
        let addresses = self
            .addresses
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        report.push_str(&format!("Resolved addresses: {addresses}\n"));
        report.push('\n');
        report.push_str(&format!(
            "Route: {}\n",
            self.route_description.to_ascii_lowercase()
        ));
        let reason = reqwest::StatusCode::from_u16(self.status_code)
            .map(|status| status.canonical_reason().unwrap_or("Unknown"))
            .unwrap_or("Unknown");
        report.push_str(&format!("HTTPS status: {} {}\n", self.status_code, reason));
        report.push_str(&format!("HTTP version: {}\n", self.http_version));
        report.push_str(&format!(
            "HTTPS latency: {} ms\n",
            self.http_elapsed.as_millis()
        ));
        report.push('\n');
        report.push_str("Direct TLS probe (example.com:443):\n");
        report.push_str(&format!("TLS protocol: {}\n", self.tls_protocol));
        report.push_str(&format!(
            "Cipher suite: {}\n",
            self.cipher_suite.as_deref().unwrap_or("Unavailable")
        ));
        report.push_str(&format!(
            "Certificate subject: {}\n",
            display_or_unavailable(&self.certificate_subject)
        ));
        report.push_str(&format!(
            "Certificate issuer: {}\n",
            display_or_unavailable(&self.certificate_issuer)
        ));
        report.push_str(&format!(
            "Certificate expires (UTC): {}\n",
            display_or_unavailable(&self.certificate_expiry_utc)
        ));
        if !self.tls_probe_error.trim().is_empty() {
            report.push_str(&format!("TLS probe note: {}\n", self.tls_probe_error));
        }
        report
    }
}

fn display_or_unavailable(value: &str) -> &str {
    if value.trim().is_empty() {
        "Unavailable"
    } else {
        value
    }
}

/// Formats a `SystemTime` as RFC 3339 UTC (`2026-09-27T12:00:00.000Z` style),
/// used for diagnostics reports and checksum manifest timestamps.
pub(crate) fn format_rfc3339_utc(time: SystemTime) -> String {
    let (date, clock) = utc_date_clock(time);
    let ticks = time
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos() / 100)
        .unwrap_or(0);
    format!("{date}T{clock}.{ticks:07}Z")
}

fn utc_date_clock(time: SystemTime) -> (String, String) {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = seconds.div_euclid(86_400);
    let secs_of_day = seconds.rem_euclid(86_400);
    // Civil-from-days algorithm (Howard Hinnant), days since 1970-01-01.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    let date = format!("{year:04}-{month:02}-{day:02}");
    let clock = format!(
        "{:02}:{:02}:{:02}",
        secs_of_day / 3600,
        (secs_of_day % 3600) / 60,
        secs_of_day % 60
    );
    (date, clock)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tls_endpoint_scheme_is_case_insensitive() {
        let endpoint = DnsTlsEndpoint::parse("TLS://resolver.example")
            .unwrap_or_else(|error| panic!("uppercase tls scheme should parse: {error}"));
        assert_eq!(endpoint.host, "resolver.example");
        assert_eq!(endpoint.port, 853);
        // Port 0 is not a usable endpoint; fall back to the DoT default.
        assert_eq!(
            DnsTlsEndpoint::parse("resolver.example:0")
                .map(|endpoint| endpoint.port)
                .unwrap_or_default(),
            853
        );
    }

    #[test]
    fn idle_host_semaphores_are_pruned_from_the_cache() {
        let mut semaphores = HashMap::from([
            ("idle".to_owned(), std::sync::Arc::new(Semaphore::new(2))),
            ("busy".to_owned(), std::sync::Arc::new(Semaphore::new(1))),
        ]);
        prune_idle_host_semaphores(&mut semaphores, 2);

        assert!(!semaphores.contains_key("idle"));
        assert!(semaphores.contains_key("busy"));
    }

    #[test]
    fn network_configuration_debug_redacts_proxy_password() {
        let configuration = NetworkConfiguration {
            proxy_password: "do-not-log-this-proxy-password".to_owned(),
            ..NetworkConfiguration::default()
        };

        let rendered = format!("{configuration:?}");

        assert!(
            !rendered.contains("do-not-log-this-proxy-password"),
            "{rendered}"
        );
        assert!(rendered.contains("[REDACTED]"), "{rendered}");
    }

    #[test]
    fn mega_session_token_debug_redacts_master_key() {
        let token = crate::MegaSessionToken {
            session_id: "do-not-log-this-session-id".to_owned(),
            master_key: vec![231; 16],
        };

        let rendered = format!("{token:?}");

        assert!(
            !rendered.contains("do-not-log-this-session-id"),
            "{rendered}"
        );
        assert!(!rendered.contains("231"), "{rendered}");
        assert!(rendered.contains("[REDACTED]"), "{rendered}");
    }

    #[test]
    fn proxy_bypass_classifies_mapped_unspecified_and_cgnat_addresses_as_local() {
        for value in [
            "http://[::ffff:127.0.0.1]/",
            "http://0.0.0.0/",
            "http://[::]/",
            "http://100.64.0.1/",
            "http://100.127.255.254/",
        ] {
            let target = Url::parse(value);
            assert!(
                target.is_ok_and(|target| is_local_target(&target)),
                "{value} should bypass the proxy"
            );
        }

        for value in ["http://8.8.8.8/", "http://[2001:4860:4860::8888]/"] {
            let target = Url::parse(value);
            assert!(
                target.is_ok_and(|target| !is_local_target(&target)),
                "{value} should not bypass the proxy"
            );
        }
    }

    fn parse_url(value: &str) -> Url {
        match Url::parse(value) {
            Ok(url) => url,
            Err(error) => panic!("test URL should parse: {error}"),
        }
    }

    #[test]
    fn network_configuration_normalizes_supported_proxy_urls() {
        for (value, expected) in [
            ("127.0.0.1:8080", "http://127.0.0.1:8080/"),
            ("socks5://localhost:1080", "socks5://localhost:1080/"),
        ] {
            let configuration = NetworkConfiguration {
                proxy_mode: ProxyMode::Custom,
                proxy_url: value.into(),
                ..NetworkConfiguration::default()
            };
            assert!(configuration.validate().is_ok(), "{value}");
            assert_eq!(
                NetworkConfiguration::custom_proxy(value)
                    .map(|url| url.to_string())
                    .unwrap_or_default(),
                expected
            );
        }
    }

    #[test]
    fn network_configuration_rejects_unsupported_proxy_scheme() {
        let configuration = NetworkConfiguration {
            proxy_mode: ProxyMode::Custom,
            proxy_url: "ftp://127.0.0.1:21".into(),
            ..NetworkConfiguration::default()
        };
        assert!(configuration.validate().is_err());
    }

    #[test]
    fn network_configuration_rejects_proxy_secrets_or_paths_in_url() {
        for value in [
            "http://user:plaintext@127.0.0.1:8080",
            "http://127.0.0.1:8080/path",
            "http://127.0.0.1:8080?token=plaintext",
        ] {
            let configuration = NetworkConfiguration {
                proxy_mode: ProxyMode::Custom,
                proxy_url: value.into(),
                ..NetworkConfiguration::default()
            };
            assert!(configuration.validate().is_err(), "{value}");
        }
    }

    #[test]
    fn secure_dns_endpoint_maps_doh_presets() {
        for (provider, expected) in [
            (
                DnsProviderMode::Cloudflare,
                "https://cloudflare-dns.com/dns-query",
            ),
            (DnsProviderMode::Google, "https://dns.google/dns-query"),
            (DnsProviderMode::Quad9, "https://dns.quad9.net/dns-query"),
            (
                DnsProviderMode::AdGuard,
                "https://dns.adguard-dns.com/dns-query",
            ),
        ] {
            let configuration = NetworkConfiguration {
                dns_provider: provider,
                dns_transport: DnsTransport::Https,
                ..NetworkConfiguration::default()
            };
            assert_eq!(
                SecureDnsEndpoint::doh_uri(&configuration).unwrap_or_default(),
                expected
            );
        }
    }

    #[test]
    fn secure_dns_endpoint_validates_custom_doh_and_dot() {
        let doh = NetworkConfiguration {
            dns_provider: DnsProviderMode::Custom,
            dns_transport: DnsTransport::Https,
            custom_dns_server: "https://resolver.example/dns-query".into(),
            ..NetworkConfiguration::default()
        };
        let dot = NetworkConfiguration {
            dns_transport: DnsTransport::Tls,
            custom_dns_server: "tls://resolver.example:8853".into(),
            ..doh.clone()
        };
        assert!(doh.validate().is_ok());
        assert!(dot.validate().is_ok());
        assert_eq!(
            SecureDnsEndpoint::dot_endpoint(&dot).map(|endpoint| endpoint.port),
            Ok(8853)
        );
        let http_doh = NetworkConfiguration {
            custom_dns_server: "http://resolver.example".into(),
            ..doh.clone()
        };
        assert!(http_doh.validate().is_err());
        let credentialed_doh = NetworkConfiguration {
            custom_dns_server: "https://user:secret@resolver.example/dns-query".into(),
            ..doh
        };
        assert!(credentialed_doh.validate().is_err());
        let pathed_dot = NetworkConfiguration {
            custom_dns_server: "resolver.example:853/unexpected".into(),
            ..dot
        };
        assert!(pathed_dot.validate().is_err());
    }

    #[test]
    fn network_configuration_rejects_undefined_modes() {
        assert!(DnsProviderMode::from_i32(999).is_none());
        assert!(DnsTransport::from_i32(999).is_none());
        assert!(ProxyMode::from_i32(999).is_none());
        assert_eq!(
            DnsProviderMode::from_i32(1),
            Some(DnsProviderMode::Cloudflare)
        );
        assert_eq!(DnsTransport::from_i32(2), Some(DnsTransport::Tls));
        assert_eq!(ProxyMode::from_i32(0), Some(ProxyMode::Direct));
        assert!(NetworkConfiguration::default().validate().is_ok());
    }

    #[test]
    fn backup_timestamp_includes_full_time_and_milliseconds() {
        let time = UNIX_EPOCH + Duration::from_millis(1_735_689_600_123);
        assert_eq!(format_rfc3339_utc(time), "2025-01-01T00:00:00.1230000Z");
    }

    #[test]
    fn custom_proxy_bypasses_loopback_and_lan_targets_when_configured() {
        assert!(is_local_target(&parse_url("http://localhost:8080")));
        assert!(is_local_target(&parse_url("http://192.168.1.20")));
        assert!(!is_local_target(&parse_url("http://example.com")));
        assert!(!is_local_target(&parse_url("http://93.184.216.34")));
    }

    #[tokio::test]
    async fn app_client_applies_local_proxy_bypass_and_route_overrides() {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;
        let global = NetworkConfiguration {
            proxy_mode: ProxyMode::Custom,
            proxy_url: "http://127.0.0.1:1".into(),
            bypass_proxy_for_local: true,
            ..NetworkConfiguration::default()
        };
        let direct_local =
            match AppHttpClientFactory::create_client(&global, &ClientOptions::default()) {
                Ok(client) => client,
                Err(error) => panic!("test client should build: {error}"),
            };
        let response = direct_local.get(parse_url(&server.uri())).send().await;
        assert!(response.is_ok_and(|response| response.status().as_u16() == 200));

        let rule = crate::ProviderProxyRule {
            route_key: "Other".into(),
            mode: ProxyMode::Custom,
            proxy_url: "http://127.0.0.1:1".into(),
            username: String::new(),
            password: String::new(),
            protected_password: String::new(),
            bypass_local: false,
        };
        let route_configuration = NetworkConfiguration {
            proxy_mode: ProxyMode::Direct,
            provider_proxy_rules: vec![rule],
            ..global.clone()
        };
        let routed = AppHttpClientFactory::create_client(
            &route_configuration,
            &ClientOptions {
                route_key: Some("Other".into()),
                ..ClientOptions::default()
            },
        );
        let routed = match routed {
            Ok(client) => client,
            Err(error) => panic!("routed test client should build: {error}"),
        };
        assert!(routed.get(parse_url(&server.uri())).send().await.is_err());
    }

    #[tokio::test]
    async fn max_connections_per_host_limits_in_flight_requests_until_response_drop() {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;
        let direct_network = NetworkConfiguration {
            proxy_mode: ProxyMode::Direct,
            ..NetworkConfiguration::default()
        };
        let client = match AppHttpClientFactory::create_client(
            &direct_network,
            &ClientOptions {
                max_connections_per_host: 1,
                ..ClientOptions::default()
            },
        ) {
            Ok(client) => client,
            Err(error) => panic!("limited client should build: {error}"),
        };
        let target = parse_url(&server.uri());
        let (first_tx, first_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        let first = tokio::spawn({
            let client = client.clone();
            let target = target.clone();
            async move {
                let response = client.get(target).send().await;
                let _ = first_tx.send(response);
                let _ = release_rx.await;
            }
        });
        let held_response = match tokio::time::timeout(Duration::from_secs(2), first_rx).await {
            Ok(Ok(Ok(response))) => response,
            _ => panic!("first request should respond"),
        };
        let (second_tx, mut second_rx) = tokio::sync::mpsc::unbounded_channel();
        let second = tokio::spawn({
            let client = client.clone();
            async move {
                let response = client.get(target).send().await;
                let _ = second_tx.send(response);
            }
        });
        assert!(
            tokio::time::timeout(Duration::from_millis(50), second_rx.recv())
                .await
                .is_err()
        );
        drop(held_response);
        assert!(release_tx.send(()).is_ok());
        assert!(second.await.is_ok());
        let second_response = tokio::time::timeout(Duration::from_secs(2), second_rx.recv()).await;
        assert!(
            matches!(second_response, Ok(Some(Ok(response))) if response.status().as_u16() == 200)
        );
        assert!(first.await.is_ok());
    }

    #[tokio::test]
    async fn routed_http_client_restores_protected_proxy_password() {
        use wiremock::{
            Mock, MockServer, ResponseTemplate,
            matchers::{header, method},
        };

        let protector = match ProxySecretProtector::new(&[12_u8; 32]) {
            Ok(value) => std::sync::Arc::new(value),
            Err(error) => panic!("test protector should initialize: {error}"),
        };
        let server = MockServer::start().await;
        let proxy_url = match Url::parse(&server.uri()) {
            Ok(url) => url.to_string(),
            Err(error) => panic!("fixture proxy URL should parse: {error}"),
        };
        let rule = crate::ProviderProxyRule {
            route_key: "Other".into(),
            mode: ProxyMode::Custom,
            proxy_url: proxy_url.clone(),
            username: "route-user".into(),
            password: "route-secret".into(),
            protected_password: String::new(),
            bypass_local: false,
        };
        let saved = crate::ProviderProxyRuleStore::save_with_protector([rule], &protector)
            .unwrap_or_default();
        let rules = crate::ProviderProxyRuleStore::load(&saved);
        let auth = format!(
            "Basic {}",
            base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                "route-user:route-secret",
            )
        );
        Mock::given(method("GET"))
            .and(header("proxy-authorization", auth))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;
        let configuration = NetworkConfiguration {
            proxy_mode: ProxyMode::Direct,
            provider_proxy_rules: rules,
            ..NetworkConfiguration::default()
        };
        let client = AppHttpClientFactory::create_client(
            &configuration,
            &ClientOptions {
                route_key: Some("Other".into()),
                proxy_secret_protector: Some(protector),
                ..ClientOptions::default()
            },
        );
        let client = match client {
            Ok(client) => client,
            Err(error) => panic!("routed client should build: {error}"),
        };
        let target = parse_url("http://origin.example/resource");
        let response = client.get(target).send().await;
        assert!(response.is_ok_and(|response| response.status().as_u16() == 200));
    }

    #[test]
    fn proxy_secret_protector_round_trips_without_persisting_plaintext() {
        let protector = match ProxySecretProtector::new(&[7_u8; 32]) {
            Ok(value) => value,
            Err(error) => panic!("test key should be valid: {error}"),
        };
        let protected = protector.protect("proxy-secret-value").unwrap_or_default();
        assert_ne!(protected, "proxy-secret-value");
        assert!(!protected.contains("proxy-secret-value"));
        assert_eq!(protector.unprotect(&protected), "proxy-secret-value");
        assert_eq!(protector.protect("").unwrap_or_default(), "");
        assert_eq!(protector.unprotect("not!base64"), "");
        let other = match ProxySecretProtector::new(&[9_u8; 32]) {
            Ok(value) => value,
            Err(error) => panic!("test key should be valid: {error}"),
        };
        assert_eq!(other.unprotect(&protected), "");
    }

    #[test]
    fn network_diagnostics_report_does_not_expose_proxy_credentials() {
        let result = NetworkDiagnosticResult {
            addresses: vec![
                "93.184.216.34"
                    .parse()
                    .unwrap_or(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)),
            ],
            dns_elapsed: Duration::from_millis(12),
            http_elapsed: Duration::from_millis(34),
            status_code: 200,
            http_version: "2".into(),
            route_description: "custom proxy (proxy.example:8080)".into(),
            dns_description: "Cloudflare via Https".into(),
            used_system_dns_fallback: false,
            tls_protocol: "Tls13".into(),
            cipher_suite: Some("TLS_AES_128_GCM_SHA256".into()),
            certificate_subject: "CN=example.com".into(),
            certificate_issuer: "CN=Example CA".into(),
            certificate_expiry_utc: "2099-01-01T00:00:00.000Z".into(),
            tls_probe_error: String::new(),
        };
        let report = result.to_report().to_ascii_lowercase();
        assert!(report.contains("proxy.example:8080"));
        assert!(report.contains("route: custom proxy"));
        assert!(report.contains("https status: 200 ok"));
        assert!(report.contains("generated (utc): "));
        assert!(report.contains("z\n"));
        assert!(!report.contains("password"));
        assert!(!report.contains("username"));
    }
}
