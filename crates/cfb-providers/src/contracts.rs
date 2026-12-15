use std::{future::Future, pin::Pin, sync::Arc};

use cfb_accounts::{CloudAccountProfile, CloudAccountProvider};
use cfb_model::CloudFolder;
use cfb_net::{CloudflareSession, DownloadLinkResolver, NetworkConfiguration};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::{CloudServiceType, ProviderError};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type ProgressCallback = Arc<dyn Fn(i32) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloudProviderCapabilities(u32);

impl CloudProviderCapabilities {
    pub const NONE: Self = Self(0);
    pub const BROWSE: Self = Self(1);
    pub const DIRECT_DOWNLOAD: Self = Self(2);
    pub const RESUME: Self = Self(4);
    pub const IMPORT: Self = Self(8);
    pub const AUTHENTICATION: Self = Self(16);
    pub const HEALTH_CHECK: Self = Self(32);
    pub const ACCOUNT_VALIDATION: Self = Self(64);
    pub const LINK_RESOLVER: Self = Self(128);

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl std::ops::BitOr for CloudProviderCapabilities {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for CloudProviderCapabilities {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudProviderExecutionMode {
    Portable,
    HostIntegrated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudProviderHealthDefinition {
    pub route_key: String,
    pub display_name: String,
    pub endpoint: Url,
}

impl CloudProviderHealthDefinition {
    /// Creates a health definition, failing loudly on an invalid endpoint
    /// like the C# constructor (`new Uri(endpoint)` throws). Use
    /// [`Self::try_new`] when an invalid endpoint must be handled without
    /// panicking.
    ///
    /// # Panics
    /// Panics if `endpoint` is not a valid absolute URL.
    pub fn new(
        route_key: impl Into<String>,
        display_name: impl Into<String>,
        endpoint: &str,
    ) -> Self {
        Self::try_new(route_key, display_name, endpoint)
            .unwrap_or_else(|| panic!("invalid cloud provider health endpoint: {endpoint}"))
    }

    /// Fallible variant of [`Self::new`]; returns `None` for an invalid
    /// endpoint instead of panicking.
    pub fn try_new(
        route_key: impl Into<String>,
        display_name: impl Into<String>,
        endpoint: &str,
    ) -> Option<Self> {
        let endpoint = Url::parse(endpoint).ok()?;
        Some(Self {
            route_key: route_key.into(),
            display_name: display_name.into(),
            endpoint,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CredentialKind {
    Password,
    Login,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialPrompt {
    pub provider: String,
    pub share: String,
    pub kind: CredentialKind,
    pub attempt: u32,
    pub saved_credential_rejected: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Credentials {
    pub username: String,
    pub password: String,
    pub remember: bool,
}

pub trait CredentialBroker: Send + Sync {
    fn request<'a>(
        &'a self,
        prompt: CredentialPrompt,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Option<Credentials>>;
}

pub type CloudProviderCredentialRequest = CredentialPrompt;
pub type CredentialRequest = CredentialPrompt;

pub trait CloudProviderHost: Send + Sync {
    fn load_host_integrated<'a>(
        &'a self,
        provider_id: &'a str,
        url: &'a str,
        progress: Option<ProgressCallback>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>>;
}

#[derive(Clone, Default)]
pub struct CloudProviderLoadContext {
    host: Option<Arc<dyn CloudProviderHost>>,
    credential_broker: Option<Arc<dyn CredentialBroker>>,
    network: NetworkConfiguration,
    http_client: Option<reqwest::Client>,
    mega_session: Option<mega_client::SessionToken>,
    mega_public_link_source: Option<Arc<dyn crate::MegaPublicLinkSource>>,
    flare_solverr: Option<(String, std::time::Duration)>,
    route_key: Option<String>,
}

impl std::fmt::Debug for CloudProviderLoadContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudProviderLoadContext")
            .field("has_host", &self.host.is_some())
            .field("has_credential_broker", &self.credential_broker.is_some())
            .field("has_http_client", &self.http_client.is_some())
            .field("has_mega_session", &self.mega_session.is_some())
            .field("has_flare_solverr", &self.flare_solverr.is_some())
            .finish()
    }
}

impl CloudProviderLoadContext {
    pub fn with_host(host: Arc<dyn CloudProviderHost>) -> Self {
        Self {
            host: Some(host),
            ..Self::default()
        }
    }

    pub fn with_credential_broker(mut self, broker: Arc<dyn CredentialBroker>) -> Self {
        self.credential_broker = Some(broker);
        self
    }

    pub fn with_network(mut self, network: NetworkConfiguration) -> Self {
        self.network = network;
        self
    }

    pub fn with_route_key(mut self, route_key: impl Into<String>) -> Self {
        self.route_key = Some(route_key.into());
        self
    }

    pub fn with_http_client(mut self, client: reqwest::Client) -> Self {
        self.http_client = Some(client);
        self
    }

    pub fn with_mega_session(mut self, session: mega_client::SessionToken) -> Self {
        self.mega_session = Some(session);
        self
    }

    pub fn with_mega_public_link_source(
        mut self,
        source: Arc<dyn crate::MegaPublicLinkSource>,
    ) -> Self {
        self.mega_public_link_source = Some(source);
        self
    }

    pub fn with_flare_solverr(
        mut self,
        endpoint: impl Into<String>,
        timeout: std::time::Duration,
    ) -> Self {
        self.flare_solverr = Some((endpoint.into(), timeout));
        self
    }

    pub(crate) fn flare_solverr_config(&self) -> Option<(&str, &std::time::Duration)> {
        self.flare_solverr
            .as_ref()
            .map(|(endpoint, timeout)| (endpoint.as_str(), timeout))
    }

    pub fn credential_broker(&self) -> Option<&Arc<dyn CredentialBroker>> {
        self.credential_broker.as_ref()
    }

    pub fn network(&self) -> &NetworkConfiguration {
        &self.network
    }

    pub fn http_client(&self) -> Option<&reqwest::Client> {
        self.http_client.as_ref()
    }

    pub fn mega_session(&self) -> Option<&mega_client::SessionToken> {
        self.mega_session.as_ref()
    }

    pub fn mega_public_link_source(&self) -> Option<&Arc<dyn crate::MegaPublicLinkSource>> {
        self.mega_public_link_source.as_ref()
    }

    pub fn require_host(
        &self,
        provider_id: &str,
    ) -> Result<&Arc<dyn CloudProviderHost>, ProviderError> {
        self.host.as_ref().ok_or_else(|| {
            ProviderError::not_supported(format!(
                "Provider '{provider_id}' requires an application host and cannot run portably."
            ))
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct DownloadCredential {
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for DownloadCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DownloadCredential")
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .finish()
    }
}

#[derive(Clone, Default, PartialEq)]
pub struct ProviderLoad {
    pub folder: CloudFolder,
    /// Runtime-only data corresponding to the C# `[JsonIgnore]` state.
    pub mega_nodes: Vec<crate::MegaPublicNode>,
    pub download_credential: Option<DownloadCredential>,
    pub cloudflare_session: Option<CloudflareSession>,
}

impl ProviderLoad {
    pub fn new(folder: CloudFolder) -> Self {
        Self {
            folder,
            ..Self::default()
        }
    }
}

pub trait CloudProviderDescriptor: Send + Sync {
    fn id(&self) -> &str;
    fn display_name(&self) -> &str;
    fn service_type(&self) -> CloudServiceType;
    fn capabilities(&self) -> CloudProviderCapabilities;
    fn contract_version(&self) -> i32 {
        1
    }
    fn execution_mode(&self) -> CloudProviderExecutionMode {
        CloudProviderExecutionMode::Portable
    }
    fn account_provider(&self) -> Option<CloudAccountProvider> {
        None
    }
    fn health_check(&self) -> Option<CloudProviderHealthDefinition> {
        None
    }
    fn can_handle(&self, uri: &Url) -> bool;
}

pub trait CloudProviderV2: CloudProviderDescriptor {
    fn api_contract_version(&self) -> i32 {
        2
    }

    fn validate_account<'a>(
        &'a self,
        _profile: &'a CloudAccountProfile,
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), ProviderError>> {
        let name = self.display_name().to_owned();
        Box::pin(async move {
            Err(ProviderError::not_supported(format!(
                "Provider '{name}' does not support account validation through Provider API v2."
            )))
        })
    }

    fn create_link_resolver(
        &self,
        _profile: &CloudAccountProfile,
    ) -> Option<Box<dyn DownloadLinkResolver>> {
        None
    }
}

/// Original v1 folder loading contract.
pub trait CloudFolderProvider: CloudProviderDescriptor {
    fn load<'a>(
        &'a self,
        url: &'a str,
        progress: Option<ProgressCallback>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>>;
}

/// Version 2 adds an explicit portable/host context.
pub trait CloudFolderProviderV2: CloudProviderV2 {
    fn load<'a>(
        &'a self,
        context: &'a CloudProviderLoadContext,
        url: &'a str,
        progress: Option<ProgressCallback>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>>;
}

pub(crate) fn health(
    route: &str,
    name: &str,
    endpoint: &str,
) -> Option<CloudProviderHealthDefinition> {
    CloudProviderHealthDefinition::try_new(route, name, endpoint)
}

/// Proxy settings resolved from a [`NetworkConfiguration`] for building
/// fallback HTTP clients when the host did not inject one.
struct ProxySettings {
    direct: bool,
    url: Option<String>,
    username: String,
    password: String,
    bypass_local: bool,
}

fn proxy_settings(network: &NetworkConfiguration) -> ProxySettings {
    use cfb_net::ProxyMode;
    match network.proxy_mode {
        ProxyMode::Direct => ProxySettings {
            direct: true,
            url: None,
            username: String::new(),
            password: String::new(),
            bypass_local: network.bypass_proxy_for_local,
        },
        ProxyMode::System => ProxySettings {
            direct: false,
            url: None,
            username: String::new(),
            password: String::new(),
            bypass_local: network.bypass_proxy_for_local,
        },
        ProxyMode::Custom => ProxySettings {
            direct: false,
            url: NetworkConfiguration::custom_proxy(&network.proxy_url)
                .ok()
                .map(|url| url.to_string()),
            username: network.proxy_username.trim().to_owned(),
            password: network.proxy_password.clone(),
            bypass_local: network.bypass_proxy_for_local,
        },
    }
}

fn is_local_target(target: &Url) -> bool {
    use std::net::IpAddr;
    let Some(host) = target.host_str() else {
        return false;
    };
    if let Ok(address) = host.parse::<IpAddr>() {
        return match address {
            IpAddr::V4(address) => {
                address.is_loopback() || address.is_private() || address.is_link_local()
            }
            IpAddr::V6(address) => {
                address.is_loopback()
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

fn custom_proxy(settings: &ProxySettings) -> Option<reqwest::Proxy> {
    let proxy_url = settings.url.clone()?;
    let bypass_local = settings.bypass_local;
    let mut proxy = reqwest::Proxy::custom(move |target| {
        if bypass_local && is_local_target(target) {
            None
        } else {
            Some(proxy_url.clone())
        }
    });
    if !settings.username.is_empty() {
        proxy = proxy.basic_auth(&settings.username, &settings.password);
    }
    Some(proxy)
}

/// Resolves the HTTP client a provider should use: the client injected
/// through the load context wins, then a provider-local client, then a
/// fallback client built from the context's [`NetworkConfiguration`]
/// (proxy mode, custom proxy, connect timeout) so providers never silently
/// ignore the configured networking. Custom DNS (DoH/DoT/custom resolver)
/// can only be honoured by a host-injected client built with
/// `cfb-net`'s factory; the fallback builder does not install a custom
/// DNS resolver.
pub(crate) fn resolve_http_client(
    context: &CloudProviderLoadContext,
    injected: Option<&reqwest::Client>,
    timeout: std::time::Duration,
    allow_redirects: bool,
) -> reqwest::Client {
    if let Some(client) = context.http_client().cloned().or_else(|| injected.cloned()) {
        return client;
    }
    let routed_network = routed_network(context);
    let network = &routed_network;
    let settings = proxy_settings(network);
    let mut builder = reqwest::Client::builder()
        .connect_timeout(network.connect_timeout)
        .timeout(timeout)
        .redirect(if allow_redirects {
            reqwest::redirect::Policy::limited(10)
        } else {
            reqwest::redirect::Policy::none()
        });
    if settings.direct {
        builder = builder.no_proxy();
    } else if let Some(proxy) = custom_proxy(&settings) {
        builder = builder.proxy(proxy);
    } else {
        // ProxyMode::System (or an unusable custom URL): use the same
        // Windows/environment system-proxy resolution as the app client
        // instead of silently going direct.
        builder = cfb_net::apply_system_proxy(builder);
    }
    builder.build().unwrap_or_else(|_| reqwest::Client::new())
}

/// Blocking-client counterpart of [`resolve_http_client`] for the
/// synchronous MEGA transport, built from the same network configuration.
pub(crate) fn build_blocking_client(
    network: &NetworkConfiguration,
) -> Result<reqwest::blocking::Client, reqwest::Error> {
    let settings = proxy_settings(network);
    let mut builder = reqwest::blocking::Client::builder().connect_timeout(network.connect_timeout);
    if settings.direct {
        builder = builder.no_proxy();
    } else if let Some(proxy) = custom_proxy(&settings) {
        builder = builder.proxy(proxy);
    } else {
        builder = cfb_net::apply_system_proxy_blocking(builder);
    }
    builder.build()
}

fn routed_network(context: &CloudProviderLoadContext) -> NetworkConfiguration {
    let network = context.network();
    context.route_key.as_deref().map_or_else(
        || network.clone(),
        |route_key| {
            cfb_net::ProviderProxyRuleStore::apply(
                network,
                route_key,
                &network.provider_proxy_rules,
            )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_http_context_applies_only_its_matching_proxy_rule() {
        let network = NetworkConfiguration {
            provider_proxy_rules: vec![cfb_net::ProviderProxyRule {
                route_key: "mega".into(),
                mode: cfb_net::ProxyMode::Custom,
                proxy_url: "http://127.0.0.1:9988".into(),
                username: "route-user".into(),
                password: "route-pass".into(),
                protected_password: String::new(),
                bypass_local: false,
            }],
            ..NetworkConfiguration::default()
        };
        let mega = CloudProviderLoadContext::default()
            .with_network(network.clone())
            .with_route_key("MEGA");
        let other = CloudProviderLoadContext::default()
            .with_network(network)
            .with_route_key("yandex");
        assert_eq!(routed_network(&mega).proxy_url, "http://127.0.0.1:9988");
        assert_eq!(routed_network(&mega).proxy_password, "route-pass");
        assert_eq!(
            routed_network(&other).proxy_mode,
            cfb_net::ProxyMode::System
        );
    }
}
