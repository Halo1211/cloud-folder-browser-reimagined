//! Network settings helpers needed by the settings backup validation.
//!
//! These mirror the parts of `NetworkConfiguration`, `ProviderProxyRuleStore`
//! and the secure DNS endpoint parsers that the backup service depends on.

use std::fmt;
use std::net::IpAddr;

use url::Url;

pub use cfb_net::ProviderRouteCatalog;

use crate::secret::{
    PROXY_SECRET_PURPOSE, REDACTED_SECRET, SecretError, SecretProtector, protect_to_base64,
    unprotect_or_empty,
};

/// C# `ProxyMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProxyMode {
    Direct = 0,
    System = 1,
    Custom = 2,
}

impl ProxyMode {
    #[must_use]
    pub const fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Direct),
            1 => Some(Self::System),
            2 => Some(Self::Custom),
            _ => None,
        }
    }

    #[must_use]
    pub const fn raw(self) -> i32 {
        self as i32
    }
}

/// C# `DnsProviderMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DnsProviderMode {
    System = 0,
    Cloudflare = 1,
    Google = 2,
    Quad9 = 3,
    AdGuard = 4,
    Custom = 5,
}

impl DnsProviderMode {
    #[must_use]
    pub const fn from_i32(value: i32) -> Option<Self> {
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
}

/// C# `DnsTransport`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DnsTransport {
    Udp = 0,
    Https = 1,
    Tls = 2,
}

impl DnsTransport {
    #[must_use]
    pub const fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Udp),
            1 => Some(Self::Https),
            2 => Some(Self::Tls),
            _ => None,
        }
    }
}

/// Validates a proxy URL the same way `NetworkConfiguration.GetValidatedProxyUri` does.
pub fn validate_proxy_url(proxy_url: &str) -> Result<Url, NetworkConfigError> {
    let trimmed = proxy_url.trim();
    let value = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("http://{trimmed}")
    };
    let uri = Url::parse(&value).map_err(|_| NetworkConfigError::InvalidProxy)?;

    let supported_scheme = matches!(
        uri.scheme(),
        "http" | "https" | "socks4" | "socks4a" | "socks5"
    );
    let has_host = uri.host_str().is_some_and(|host| !host.is_empty());
    // Must agree with the runtime validator (cfb-net): a scheme with no
    // known default port needs an explicit one, and port 0 is invalid.
    let valid_port = uri.port_or_known_default().is_some_and(|port| port != 0);
    let no_credentials = uri.username().is_empty() && uri.password().is_none();
    // `url` leaves the path empty for non-special schemes such as socks5://host:1080.
    let clean_path = (uri.path().is_empty() || uri.path() == "/")
        && uri.query().is_none()
        && uri.fragment().is_none();

    if !(supported_scheme && has_host && valid_port && no_credentials && clean_path) {
        return Err(NetworkConfigError::InvalidProxy);
    }
    Ok(uri)
}

/// Parses `1.1.1.1` or `1.1.1.1:53` (C# `DnsServerEndpoint.Parse`).
pub fn parse_dns_server_endpoint(value: &str) -> Result<(IpAddr, u16), NetworkConfigError> {
    let value = value.trim();
    if let Ok(address) = value.parse::<IpAddr>() {
        return Ok((address, 53));
    }

    let uri =
        Url::parse(&format!("udp://{value}")).map_err(|_| NetworkConfigError::InvalidDnsServer)?;
    let no_credentials = uri.username().is_empty() && uri.password().is_none();
    let clean_path = (uri.path().is_empty() || uri.path() == "/")
        && uri.query().is_none()
        && uri.fragment().is_none();
    let address = uri
        .host_str()
        .map(|host| host.trim_start_matches('[').trim_end_matches(']'))
        .and_then(|host| host.parse::<IpAddr>().ok());
    match (no_credentials && clean_path, address, uri.port()) {
        (true, Some(address), Some(port)) if (1..=65535).contains(&port) => Ok((address, port)),
        _ => Err(NetworkConfigError::InvalidDnsServer),
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use super::parse_dns_server_endpoint;

    #[test]
    fn dns_server_endpoint_accepts_ipv4_and_bracketed_ipv6_with_ports() {
        assert!(
            parse_dns_server_endpoint("1.1.1.1").is_ok_and(|(address, port)| {
                address == IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)) && port == 53
            })
        );
        assert!(
            parse_dns_server_endpoint("1.1.1.1:5353").is_ok_and(|(address, port)| {
                address == IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)) && port == 5353
            })
        );
        assert!(
            parse_dns_server_endpoint("[::1]:5353").is_ok_and(|(address, port)| {
                address == IpAddr::V6(Ipv6Addr::LOCALHOST) && port == 5353
            })
        );
        assert!(parse_dns_server_endpoint("not-an-address").is_err());
        assert!(parse_dns_server_endpoint("1.1.1.1:0").is_err());
    }
}

/// Resolves the DNS-over-HTTPS URI (C# `SecureDnsEndpoint.GetDohUri`).
pub fn doh_uri(provider: DnsProviderMode, custom: &str) -> Result<Url, NetworkConfigError> {
    let value = match provider {
        DnsProviderMode::Cloudflare => "https://cloudflare-dns.com/dns-query",
        DnsProviderMode::Google => "https://dns.google/dns-query",
        DnsProviderMode::Quad9 => "https://dns.quad9.net/dns-query",
        DnsProviderMode::AdGuard => "https://dns.adguard-dns.com/dns-query",
        DnsProviderMode::Custom => custom.trim(),
        DnsProviderMode::System => return Err(NetworkConfigError::SecureDnsNotUsed),
    };
    let uri = Url::parse(value).map_err(|_| NetworkConfigError::InvalidDohUrl)?;
    if uri.scheme() != "https"
        || uri.host_str().is_none_or(str::is_empty)
        || !uri.username().is_empty()
        || uri.password().is_some()
        || uri.fragment().is_some()
    {
        return Err(NetworkConfigError::InvalidDohUrl);
    }
    Ok(uri)
}

/// A DNS-over-TLS endpoint (C# `DnsTlsEndpoint`), including the SNI /
/// verification server name, which differs from the dial host for the
/// well-known providers (for example `1.1.1.1` is verified as
/// `one.one.one.one`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DnsTlsEndpoint {
    pub host: String,
    pub port: u16,
    pub server_name: String,
}

/// Resolves the DNS-over-TLS endpoint (C# `SecureDnsEndpoint.GetDotEndpoint`).
pub fn dot_endpoint(
    provider: DnsProviderMode,
    custom: &str,
) -> Result<DnsTlsEndpoint, NetworkConfigError> {
    let endpoint = |host: &str, server_name: &str| DnsTlsEndpoint {
        host: host.to_owned(),
        port: 853,
        server_name: server_name.to_owned(),
    };
    match provider {
        DnsProviderMode::Cloudflare => Ok(endpoint("1.1.1.1", "one.one.one.one")),
        DnsProviderMode::Google => Ok(endpoint("8.8.8.8", "dns.google")),
        DnsProviderMode::Quad9 => Ok(endpoint("9.9.9.9", "dns.quad9.net")),
        DnsProviderMode::AdGuard => Ok(endpoint("94.140.14.14", "dns.adguard-dns.com")),
        DnsProviderMode::Custom => parse_dot_endpoint(custom),
        DnsProviderMode::System => Err(NetworkConfigError::SecureDnsNotUsed),
    }
}

fn parse_dot_endpoint(value: &str) -> Result<DnsTlsEndpoint, NetworkConfigError> {
    let mut value = value.trim();
    // `get(..6)` (not `value[..6]`) so a multi-byte character straddling
    // byte 6 cannot panic; untrusted backup content reaches this parser.
    if value
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("tls://"))
    {
        value = value.get(6..).unwrap_or("");
    }
    let uri = Url::parse(&format!("tls://{value}"))
        .map_err(|_| NetworkConfigError::InvalidDotEndpoint)?;
    let host = uri
        .host_str()
        .filter(|host| !host.is_empty())
        .ok_or(NetworkConfigError::InvalidDotEndpoint)?;
    if !uri.username().is_empty()
        || uri.password().is_some()
        || !(uri.path().is_empty() || uri.path() == "/")
        || uri.query().is_some()
        || uri.fragment().is_some()
        || uri.port().is_some_and(|port| !(1..=65535).contains(&port))
    {
        return Err(NetworkConfigError::InvalidDotEndpoint);
    }
    Ok(DnsTlsEndpoint {
        host: host.to_owned(),
        port: uri.port().unwrap_or(853),
        server_name: host.to_owned(),
    })
}

/// Per-provider proxy override (C# `ProviderProxyRule`).
#[derive(Clone, PartialEq, Eq)]
pub struct ProviderProxyRule {
    pub route_key: String,
    pub mode: i32,
    pub proxy_url: String,
    pub username: String,
    pub protected_password: String,
    pub bypass_local: bool,
}

impl fmt::Debug for ProviderProxyRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderProxyRule")
            .field("route_key", &self.route_key)
            .field("mode", &self.mode)
            .field("proxy_url", &self.proxy_url)
            .field("username", &self.username)
            .field("protected_password", &REDACTED_SECRET)
            .field("bypass_local", &self.bypass_local)
            .finish()
    }
}

impl Default for ProviderProxyRule {
    fn default() -> Self {
        Self {
            route_key: String::new(),
            mode: ProxyMode::System.raw(),
            proxy_url: String::new(),
            username: String::new(),
            protected_password: String::new(),
            bypass_local: true,
        }
    }
}

impl ProviderProxyRule {
    /// Returns the unprotected password.
    #[must_use]
    pub fn password(&self, protector: &dyn SecretProtector) -> String {
        unprotect_or_empty(protector, PROXY_SECRET_PURPOSE, &self.protected_password)
    }

    /// Protects and stores `value`.
    pub fn set_password(
        &mut self,
        value: &str,
        protector: &dyn SecretProtector,
    ) -> Result<(), SecretError> {
        self.protected_password = protect_to_base64(protector, PROXY_SECRET_PURPOSE, value)?;
        Ok(())
    }

    /// Validates the route, mode and (for custom proxies) the proxy URL.
    pub fn validate(&self) -> Result<(), NetworkConfigError> {
        validate_proxy_rule(&self.route_key, self.mode, &self.proxy_url)
    }
}

/// Shared validation for `ProviderProxyRule` and `PortableProxyRule`.
pub(crate) fn validate_proxy_rule(
    route_key: &str,
    mode: i32,
    proxy_url: &str,
) -> Result<(), NetworkConfigError> {
    if !ProviderRouteCatalog::contains(route_key) {
        return Err(NetworkConfigError::UnsupportedProvider);
    }
    let mode =
        cfb_net::ProxyMode::from_i32(mode).ok_or(NetworkConfigError::UnsupportedProxyMode)?;
    let rule = cfb_net::ProviderProxyRule {
        route_key: route_key.to_owned(),
        mode,
        proxy_url: proxy_url.to_owned(),
        username: String::new(),
        password: String::new(),
        protected_password: String::new(),
        bypass_local: true,
    };
    cfb_net::ProviderProxyRuleStore::validate(&rule).map_err(|_| NetworkConfigError::InvalidProxy)
}

#[derive(Debug, thiserror::Error)]
pub enum NetworkConfigError {
    #[error(
        "Proxy must be an HTTP(S) or SOCKS server URL without credentials or a path, for example http://127.0.0.1:8080 or socks5://127.0.0.1:1080."
    )]
    InvalidProxy,
    #[error(
        "Custom DNS must be an IP address, optionally followed by a port (for example 1.1.1.1:53)."
    )]
    InvalidDnsServer,
    #[error("Custom DNS-over-HTTPS must be an absolute HTTPS URL.")]
    InvalidDohUrl,
    #[error(
        "DNS-over-TLS endpoint must be a host and optional port, for example dns.example.com:853."
    )]
    InvalidDotEndpoint,
    #[error("Secure DNS is not used with the system resolver.")]
    SecureDnsNotUsed,
    #[error("Select a supported provider.")]
    UnsupportedProvider,
    #[error("Select a supported proxy mode.")]
    UnsupportedProxyMode,
}
