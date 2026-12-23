use std::{
    collections::{HashMap, HashSet},
    future::Future,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use thiserror::Error;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UdpSocket},
    time::timeout,
};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::config::{
    DnsProviderMode, DnsTransport, NetworkConfiguration, NetworkConfigurationError,
    SecureDnsEndpoint,
};

const TYPE_A: u16 = 1;
const TYPE_AAAA: u16 = 28;
const MAX_DNS_CACHE_ENTRIES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DnsServerEndpoint {
    pub address: IpAddr,
    pub port: u16,
}

impl DnsServerEndpoint {
    pub fn parse(value: &str) -> Result<Self, DnsError> {
        let value = value.trim();
        if let Ok(address) = value.parse::<IpAddr>() {
            return Ok(Self { address, port: 53 });
        }
        let address: SocketAddr = value.parse().map_err(|_| DnsError::InvalidEndpoint)?;
        if address.port() == 0 {
            return Err(DnsError::InvalidEndpoint);
        }
        Ok(Self {
            address: address.ip(),
            port: address.port(),
        })
    }

    pub fn socket_addr(self) -> SocketAddr {
        SocketAddr::new(self.address, self.port)
    }
}

#[derive(Debug, Error, PartialEq)]
pub enum DnsError {
    #[error("invalid DNS server endpoint")]
    InvalidEndpoint,
    #[error("invalid DNS-over-TLS endpoint")]
    InvalidTlsEndpoint,
    #[error("DNS message is malformed, truncated, or unrelated to the query")]
    InvalidResponse,
    #[error("DNS query host is invalid")]
    InvalidHost,
    #[error("DNS server returned no addresses")]
    NoAddresses,
    #[error("DNS lookup timed out")]
    Timeout,
    #[error("DNS lookup was cancelled")]
    Cancelled,
    #[error("DNS transport failed: {0}")]
    Transport(String),
    #[error(transparent)]
    Configuration(#[from] NetworkConfigurationError),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DnsAnswer {
    pub addresses: Vec<IpAddr>,
    pub minimum_ttl: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnsTlsEndpoint {
    pub host: String,
    pub port: u16,
    pub server_name: String,
}

impl DnsTlsEndpoint {
    pub fn parse(value: &str) -> Result<Self, DnsError> {
        let value = crate::config::strip_tls_scheme(value);
        let parsed =
            Url::parse(&format!("tls://{value}")).map_err(|_| DnsError::InvalidTlsEndpoint)?;
        let host = parsed
            .host_str()
            .filter(|host| !host.is_empty())
            .ok_or(DnsError::InvalidTlsEndpoint)?
            .to_string();
        if !parsed.username().is_empty()
            || parsed.password().is_some()
            || !matches!(parsed.path(), "" | "/")
            || parsed.query().is_some()
            || parsed.fragment().is_some()
        {
            return Err(DnsError::InvalidTlsEndpoint);
        }
        Ok(Self {
            server_name: host.clone(),
            host,
            port: parsed.port().filter(|port| *port != 0).unwrap_or(853),
        })
    }
}

pub fn build_query(id: u16, host: &str, query_type: u16) -> Result<Vec<u8>, DnsError> {
    if !matches!(query_type, TYPE_A | TYPE_AAAA) {
        return Err(DnsError::InvalidHost);
    }
    let host =
        idna::domain_to_ascii(host.trim_end_matches('.')).map_err(|_| DnsError::InvalidHost)?;
    if host.is_empty() || host.len() > 253 {
        return Err(DnsError::InvalidHost);
    }
    let mut packet = vec![0_u8; 12];
    packet[0..2].copy_from_slice(&id.to_be_bytes());
    packet[2..4].copy_from_slice(&0x0100_u16.to_be_bytes());
    packet[4..6].copy_from_slice(&1_u16.to_be_bytes());
    for label in host.split('.') {
        if label.is_empty() || label.len() > 63 {
            return Err(DnsError::InvalidHost);
        }
        packet.push(label.len() as u8);
        packet.extend_from_slice(label.as_bytes());
    }
    packet.push(0);
    packet.extend_from_slice(&query_type.to_be_bytes());
    packet.extend_from_slice(&1_u16.to_be_bytes());
    Ok(packet)
}

pub fn parse_response(
    response: &[u8],
    expected_id: u16,
    expected_type: u16,
    expected_host: Option<&str>,
) -> Result<DnsAnswer, DnsError> {
    if response.len() < 12 || read_u16(response, 0)? != expected_id {
        return Err(DnsError::InvalidResponse);
    }
    let flags = read_u16(response, 2)?;
    if flags & 0x8000 == 0 || flags & 0x0200 != 0 || flags & 0x7800 != 0 {
        return Err(DnsError::InvalidResponse);
    }
    let rcode = flags & 0x000f;
    if read_u16(response, 4)? != 1 {
        return Err(DnsError::InvalidResponse);
    }
    let answer_count = read_u16(response, 6)? as usize;
    let mut offset = 12;
    let question = read_name(response, &mut offset)?;
    ensure(response, offset, 4)?;
    let question_type = read_u16(response, offset)?;
    let question_class = read_u16(response, offset + 2)?;
    offset += 4;
    if question_type != expected_type
        || question_class != 1
        || expected_host.is_some_and(|host| {
            idna::domain_to_ascii(host.trim_end_matches('.'))
                .map_or(true, |ascii| !question.eq_ignore_ascii_case(&ascii))
        })
    {
        return Err(DnsError::InvalidResponse);
    }
    if rcode == 3 {
        return Ok(DnsAnswer {
            addresses: Vec::new(),
            minimum_ttl: u32::MAX,
        });
    }
    if rcode != 0 {
        return Err(DnsError::InvalidResponse);
    }

    let mut records: Vec<(String, IpAddr, u32)> = Vec::new();
    let mut aliases: Vec<(String, String, u32)> = Vec::new();
    for _ in 0..answer_count {
        let owner = read_name(response, &mut offset)?;
        ensure(response, offset, 10)?;
        let kind = read_u16(response, offset)?;
        let class = read_u16(response, offset + 2)?;
        let ttl = read_u32(response, offset + 4)?;
        let data_len = read_u16(response, offset + 8)? as usize;
        offset += 10;
        ensure(response, offset, data_len)?;
        if class == 1 && kind == expected_type {
            match (kind, data_len) {
                (TYPE_A, 4) => records.push((
                    owner,
                    IpAddr::from([
                        response[offset],
                        response[offset + 1],
                        response[offset + 2],
                        response[offset + 3],
                    ]),
                    ttl,
                )),
                (TYPE_AAAA, 16) => {
                    let mut octets = [0_u8; 16];
                    octets.copy_from_slice(&response[offset..offset + data_len]);
                    records.push((owner, IpAddr::from(octets), ttl));
                }
                _ => {}
            }
        } else if class == 1 && kind == 5 {
            let mut alias_offset = offset;
            let target = read_name(response, &mut alias_offset)?;
            if alias_offset != offset + data_len {
                return Err(DnsError::InvalidResponse);
            }
            aliases.push((owner, target, ttl));
        }
        offset += data_len;
    }

    let mut reachable = HashMap::new();
    reachable.insert(question.to_ascii_lowercase(), u32::MAX);
    for _ in 0..aliases.len() {
        let mut changed = false;
        for (owner, target, ttl) in &aliases {
            if let Some(parent_ttl) = reachable.get(&owner.to_ascii_lowercase()).copied() {
                let alias_ttl = parent_ttl.min(*ttl);
                let target_key = target.to_ascii_lowercase();
                let replace = reachable
                    .get(&target_key)
                    .is_none_or(|current| alias_ttl < *current);
                if replace {
                    reachable.insert(target_key, alias_ttl);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }

    let mut addresses = Vec::new();
    let mut minimum_ttl = u32::MAX;
    for (owner, address, ttl) in records {
        if let Some(alias_ttl) = reachable.get(&owner.to_ascii_lowercase()) {
            addresses.push(address);
            minimum_ttl = minimum_ttl.min(*alias_ttl).min(ttl);
        }
    }
    Ok(DnsAnswer {
        addresses,
        minimum_ttl,
    })
}

fn read_name(buffer: &[u8], offset: &mut usize) -> Result<String, DnsError> {
    let mut cursor = *offset;
    let mut after_pointer = None;
    let mut labels: Vec<String> = Vec::new();
    let mut visited = HashSet::new();
    let mut expanded_len = 0_usize;
    loop {
        ensure(buffer, cursor, 1)?;
        let length = buffer[cursor];
        if length == 0 {
            *offset = after_pointer.unwrap_or(cursor + 1);
            return Ok(labels.join("."));
        }
        if length & 0xc0 == 0xc0 {
            ensure(buffer, cursor, 2)?;
            let target = (((length & 0x3f) as usize) << 8) | buffer[cursor + 1] as usize;
            if target < 12 || target >= cursor || !visited.insert(target) {
                return Err(DnsError::InvalidResponse);
            }
            after_pointer.get_or_insert(cursor + 2);
            cursor = target;
            continue;
        }
        if length & 0xc0 != 0 || length > 63 || labels.len() >= 127 {
            return Err(DnsError::InvalidResponse);
        }
        ensure(buffer, cursor + 1, length as usize)?;
        let label = std::str::from_utf8(&buffer[cursor + 1..cursor + 1 + length as usize])
            .map_err(|_| DnsError::InvalidResponse)?;
        expanded_len += length as usize + 1;
        if expanded_len > 255 {
            return Err(DnsError::InvalidResponse);
        }
        labels.push(label.to_owned());
        cursor += 1 + length as usize;
    }
}

fn ensure(data: &[u8], offset: usize, count: usize) -> Result<(), DnsError> {
    if offset.checked_add(count).is_none_or(|end| end > data.len()) {
        Err(DnsError::InvalidResponse)
    } else {
        Ok(())
    }
}

fn read_u16(data: &[u8], offset: usize) -> Result<u16, DnsError> {
    ensure(data, offset, 2)?;
    Ok(u16::from_be_bytes([data[offset], data[offset + 1]]))
}

fn read_u32(data: &[u8], offset: usize) -> Result<u32, DnsError> {
    ensure(data, offset, 4)?;
    Ok(u32::from_be_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ]))
}

#[derive(Clone)]
struct CachedAnswer {
    answer: DnsAnswer,
    expires: Instant,
}

#[derive(Clone)]
pub struct CustomDnsResolver {
    server: DnsServerEndpoint,
    query_timeout: Duration,
    cache: Arc<Mutex<HashMap<String, CachedAnswer>>>,
}

impl CustomDnsResolver {
    pub fn new(server: DnsServerEndpoint, query_timeout: Duration) -> Self {
        Self {
            server,
            query_timeout: if query_timeout.is_zero() {
                Duration::from_secs(5)
            } else {
                query_timeout
            },
            cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn resolve(
        &self,
        host: &str,
        prefer_ipv6: bool,
        cancellation: Option<&CancellationToken>,
    ) -> Result<Vec<IpAddr>, DnsError> {
        ensure_not_cancelled(cancellation)?;
        resolve_fast_path(host)?;
        if let Ok(address) = host.parse::<IpAddr>() {
            return Ok(vec![address]);
        }
        if host.eq_ignore_ascii_case("localhost") {
            return Ok(order_addresses(
                vec![
                    "127.0.0.1".parse().map_err(|_| DnsError::InvalidHost)?,
                    "::1".parse().map_err(|_| DnsError::InvalidHost)?,
                ],
                prefer_ipv6,
            ));
        }
        let key = format!(
            "{}:{}:{}",
            self.server.address,
            self.server.port,
            host.to_ascii_lowercase()
        );
        if let Some(answer) = self.cached(&key) {
            return Ok(order_addresses(answer.addresses, prefer_ipv6));
        }
        let (a, aaaa) = tokio::join!(
            self.query(host, TYPE_A, cancellation),
            self.query(host, TYPE_AAAA, cancellation)
        );
        ensure_not_cancelled(cancellation)?;
        let mut addresses = Vec::new();
        let mut ttl = u32::MAX;
        if let Ok(answer) = a {
            ttl = ttl.min(answer.minimum_ttl);
            addresses.extend(answer.addresses);
        }
        if let Ok(answer) = aaaa {
            ttl = ttl.min(answer.minimum_ttl);
            addresses.extend(answer.addresses);
        }
        let mut unique = HashSet::new();
        addresses.retain(|address| unique.insert(*address));
        if addresses.is_empty() {
            return Err(DnsError::NoAddresses);
        }
        let ttl = effective_cache_ttl(ttl);
        if ttl > 0 {
            let expiry = Instant::now() + Duration::from_secs(ttl.min(3600) as u64);
            if let Ok(mut cache) = self.cache.lock() {
                insert_cached_answer(
                    &mut cache,
                    key,
                    CachedAnswer {
                        answer: DnsAnswer {
                            addresses: addresses.clone(),
                            minimum_ttl: ttl,
                        },
                        expires: expiry,
                    },
                );
            }
        } else if let Ok(mut cache) = self.cache.lock() {
            cache.remove(&key);
        }
        Ok(order_addresses(addresses, prefer_ipv6))
    }

    pub fn clear_cache(&self) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.clear();
        }
    }

    fn cached(&self, key: &str) -> Option<DnsAnswer> {
        let mut cache = self.cache.lock().ok()?;
        if cache
            .get(key)
            .is_some_and(|entry| entry.expires <= Instant::now())
        {
            cache.remove(key);
        }
        cache.get(key).map(|entry| entry.answer.clone())
    }

    async fn query(
        &self,
        host: &str,
        query_type: u16,
        cancellation: Option<&CancellationToken>,
    ) -> Result<DnsAnswer, DnsError> {
        let id = random_id();
        let query = build_query(id, host, query_type)?;
        let operation = async {
            let socket = UdpSocket::bind(if self.server.address.is_ipv4() {
                "0.0.0.0:0"
            } else {
                "[::]:0"
            })
            .await
            .map_err(|error| DnsError::Transport(error.to_string()))?;
            socket
                .connect(self.server.socket_addr())
                .await
                .map_err(|error| DnsError::Transport(error.to_string()))?;
            socket
                .send(&query)
                .await
                .map_err(|error| DnsError::Transport(error.to_string()))?;
            let mut response = vec![0_u8; 65_535];
            let received = socket
                .recv(&mut response)
                .await
                .map_err(|error| DnsError::Transport(error.to_string()))?;
            response.truncate(received);
            parse_response(&response, id, query_type, Some(host))
        };
        let fallback = CancellationToken::new();
        let token = cancellation.unwrap_or(&fallback);
        tokio::select! {
            _ = token.cancelled() => Err(DnsError::Cancelled),
            result = timeout(self.query_timeout, operation) => {
                result.map_err(|_| DnsError::Timeout)?
            }
        }
    }
}

/// Configured resolver used by reqwest clients. It applies the selected
/// UDP/DoH/DoT backend and, when requested, falls back to the OS resolver.
#[derive(Clone)]
pub struct ConfiguredDnsResolver {
    resolver: ResolverKind,
    fallback_to_system: bool,
    prefer_ipv6: bool,
}

#[derive(Clone)]
enum ResolverKind {
    Udp(CustomDnsResolver),
    Secure(SecureDnsResolver),
}

impl ConfiguredDnsResolver {
    pub fn new(configuration: &NetworkConfiguration, timeout: Duration) -> Result<Self, DnsError> {
        configuration.validate()?;
        let resolver = match configuration.dns_transport {
            DnsTransport::Udp => ResolverKind::Udp(CustomDnsResolver::new(
                DnsServerEndpoint::parse(configuration.dns_server())?,
                timeout,
            )),
            DnsTransport::Https | DnsTransport::Tls => {
                ResolverKind::Secure(SecureDnsResolver::new(configuration, timeout)?)
            }
        };
        Ok(Self {
            resolver,
            fallback_to_system: configuration.fallback_to_system_dns,
            prefer_ipv6: configuration.prefer_ipv6,
        })
    }

    async fn resolve_host(&self, host: &str) -> Result<Vec<IpAddr>, DnsError> {
        let result = match &self.resolver {
            ResolverKind::Udp(resolver) => resolver.resolve(host, self.prefer_ipv6, None).await,
            ResolverKind::Secure(resolver) => resolver.resolve(host, self.prefer_ipv6, None).await,
        };
        match result {
            Ok(addresses) => Ok(addresses),
            Err(error) if self.fallback_to_system => {
                let lookup = tokio::time::timeout(
                    std::time::Duration::from_secs(10),
                    tokio::net::lookup_host((host, 0)),
                )
                .await;
                let addresses = match lookup {
                    Ok(Ok(addresses)) => addresses.map(|address| address.ip()).collect::<Vec<_>>(),
                    Ok(Err(fallback)) => {
                        return Err(DnsError::Transport(fallback.to_string()));
                    }
                    // The OS resolver can hang for minutes on a broken
                    // network; keep the original DNS error in that case.
                    Err(_) => return Err(error),
                };
                if addresses.is_empty() {
                    Err(error)
                } else {
                    Ok(order_addresses(addresses, self.prefer_ipv6))
                }
            }
            Err(error) => Err(error),
        }
    }
}

impl Resolve for ConfiguredDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        let resolver = self.clone();
        Box::pin(async move {
            let addresses = resolver
                .resolve_host(&host)
                .await
                .map_err(|error| Box::new(error) as Box<dyn std::error::Error + Send + Sync>)?;
            let addrs: Addrs = Box::new(addresses.into_iter().map(|ip| SocketAddr::new(ip, 0)));
            Ok(addrs)
        })
    }
}

/// Transport for secure DNS queries. The C# resolver accepts an injectable
/// `Func<byte[], CancellationToken, Task<byte[]>>`; this trait is its Rust
/// equivalent (used by tests to supply fixture responses without a network).
pub trait DohTransport: Send + Sync {
    fn query<'a>(
        &'a self,
        payload: &'a [u8],
        cancellation: &'a CancellationToken,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, DnsError>> + Send + 'a>>;
}

/// Default DNS-over-HTTPS transport backed by reqwest.
pub struct ReqwestDohTransport {
    client: reqwest::Client,
    endpoint: String,
}

struct TokioDotTransport {
    host: String,
    port: u16,
    server_name: String,
    connector: tokio_rustls::TlsConnector,
}

impl TokioDotTransport {
    fn new(endpoint: crate::config::DnsTlsEndpoint) -> Self {
        let roots =
            rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        Self::with_root_store(endpoint, roots)
    }

    fn with_root_store(
        endpoint: crate::config::DnsTlsEndpoint,
        roots: rustls::RootCertStore,
    ) -> Self {
        let config = rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        Self {
            host: endpoint.host,
            port: endpoint.port,
            server_name: endpoint.server_name,
            connector: tokio_rustls::TlsConnector::from(Arc::new(config)),
        }
    }
}

impl DohTransport for TokioDotTransport {
    fn query<'a>(
        &'a self,
        payload: &'a [u8],
        cancellation: &'a CancellationToken,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, DnsError>> + Send + 'a>> {
        Box::pin(async move {
            let operation = async {
                let stream = TcpStream::connect((self.host.as_str(), self.port))
                    .await
                    .map_err(|error| DnsError::Transport(error.to_string()))?;
                let server_name = rustls::pki_types::ServerName::try_from(self.server_name.clone())
                    .map_err(|error| DnsError::Transport(error.to_string()))?;
                let mut tls = self
                    .connector
                    .connect(server_name, stream)
                    .await
                    .map_err(|error| DnsError::Transport(error.to_string()))?;
                let length = u16::try_from(payload.len()).map_err(|_| DnsError::InvalidResponse)?;
                tls.write_all(&length.to_be_bytes())
                    .await
                    .map_err(|error| DnsError::Transport(error.to_string()))?;
                tls.write_all(payload)
                    .await
                    .map_err(|error| DnsError::Transport(error.to_string()))?;
                tls.flush()
                    .await
                    .map_err(|error| DnsError::Transport(error.to_string()))?;
                let mut prefix = [0_u8; 2];
                tls.read_exact(&mut prefix)
                    .await
                    .map_err(|error| DnsError::Transport(error.to_string()))?;
                let response_length = u16::from_be_bytes(prefix) as usize;
                if !(12..=65_535).contains(&response_length) {
                    return Err(DnsError::InvalidResponse);
                }
                let mut response = vec![0_u8; response_length];
                tls.read_exact(&mut response)
                    .await
                    .map_err(|error| DnsError::Transport(error.to_string()))?;
                Ok(response)
            };
            tokio::select! {
                _ = cancellation.cancelled() => Err(DnsError::Cancelled),
                result = operation => result,
            }
        })
    }
}

impl ReqwestDohTransport {
    pub fn new(endpoint: impl Into<String>, timeout: Duration) -> Result<Self, DnsError> {
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .no_proxy()
            .build()
            .map_err(|error| DnsError::Transport(error.to_string()))?;
        Ok(Self {
            client,
            endpoint: endpoint.into(),
        })
    }
}

impl DohTransport for ReqwestDohTransport {
    fn query<'a>(
        &'a self,
        payload: &'a [u8],
        cancellation: &'a CancellationToken,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, DnsError>> + Send + 'a>> {
        Box::pin(async move {
            let operation = async {
                self.client
                    .post(&self.endpoint)
                    .header(ACCEPT, "application/dns-message")
                    .header(CONTENT_TYPE, "application/dns-message")
                    .body(payload.to_vec())
                    .send()
                    .await
                    .map_err(|error| DnsError::Transport(error.to_string()))?
                    .error_for_status()
                    .map_err(|error| DnsError::Transport(error.to_string()))?
                    .bytes()
                    .await
                    .map(|bytes| bytes.to_vec())
                    .map_err(|error| DnsError::Transport(error.to_string()))
            };
            tokio::select! {
                _ = cancellation.cancelled() => Err(DnsError::Cancelled),
                result = operation => result,
            }
        })
    }
}

#[derive(Clone)]
pub struct SecureDnsResolver {
    endpoint: String,
    timeout: Duration,
    transport: Arc<dyn DohTransport>,
    cache: Arc<Mutex<HashMap<String, CachedAnswer>>>,
}

impl SecureDnsResolver {
    pub fn new(
        configuration: &NetworkConfiguration,
        request_timeout: Duration,
    ) -> Result<Self, DnsError> {
        configuration.validate()?;
        let (endpoint, transport): (String, Arc<dyn DohTransport>) =
            match configuration.dns_transport {
                DnsTransport::Https => {
                    let endpoint = SecureDnsEndpoint::doh_uri(configuration)?;
                    let transport: Arc<dyn DohTransport> =
                        Arc::new(ReqwestDohTransport::new(endpoint.clone(), request_timeout)?);
                    (endpoint, transport)
                }
                DnsTransport::Tls => {
                    let dot = SecureDnsEndpoint::dot_endpoint(configuration)?;
                    let endpoint = format!("{}:{}", dot.host, dot.port);
                    let transport: Arc<dyn DohTransport> = Arc::new(TokioDotTransport::new(dot));
                    (endpoint, transport)
                }
                DnsTransport::Udp => return Err(DnsError::InvalidEndpoint),
            };
        Ok(Self {
            endpoint,
            timeout: if request_timeout.is_zero() {
                Duration::from_secs(8)
            } else {
                request_timeout
            },
            transport,
            cache: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    /// Creates a resolver with a caller-supplied transport (C# test ctor).
    pub fn with_transport(
        configuration: &NetworkConfiguration,
        request_timeout: Duration,
        transport: Arc<dyn DohTransport>,
    ) -> Result<Self, DnsError> {
        configuration.validate()?;
        let endpoint = match configuration.dns_transport {
            DnsTransport::Https => SecureDnsEndpoint::doh_uri(configuration)?,
            DnsTransport::Tls => {
                let dot = SecureDnsEndpoint::dot_endpoint(configuration)?;
                format!("{}:{}", dot.host, dot.port)
            }
            DnsTransport::Udp => configuration.custom_dns_server.clone(),
        };
        Ok(Self {
            endpoint,
            timeout: if request_timeout.is_zero() {
                Duration::from_secs(8)
            } else {
                request_timeout
            },
            transport,
            cache: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub async fn resolve(
        &self,
        host: &str,
        prefer_ipv6: bool,
        cancellation: Option<&CancellationToken>,
    ) -> Result<Vec<IpAddr>, DnsError> {
        ensure_not_cancelled(cancellation)?;
        resolve_fast_path(host)?;
        if let Ok(address) = host.parse::<IpAddr>() {
            return Ok(vec![address]);
        }
        if host.eq_ignore_ascii_case("localhost") {
            return Ok(order_addresses(
                vec![
                    "127.0.0.1".parse().map_err(|_| DnsError::InvalidHost)?,
                    "::1".parse().map_err(|_| DnsError::InvalidHost)?,
                ],
                prefer_ipv6,
            ));
        }
        let key = format!("{}:{}", self.endpoint, host.to_ascii_lowercase());
        if let Some(answer) = self.cached(&key) {
            return Ok(order_addresses(answer.addresses, prefer_ipv6));
        }
        let (a, aaaa) = tokio::join!(
            self.query(host, TYPE_A, cancellation),
            self.query(host, TYPE_AAAA, cancellation)
        );
        ensure_not_cancelled(cancellation)?;
        let mut addresses = Vec::new();
        let mut ttl = u32::MAX;
        if let Ok(answer) = a {
            ttl = ttl.min(answer.minimum_ttl);
            addresses.extend(answer.addresses);
        }
        if let Ok(answer) = aaaa {
            ttl = ttl.min(answer.minimum_ttl);
            addresses.extend(answer.addresses);
        }
        let mut unique = HashSet::new();
        addresses.retain(|address| unique.insert(*address));
        if addresses.is_empty() {
            return Err(DnsError::NoAddresses);
        }
        let ttl = effective_cache_ttl(ttl);
        if ttl > 0 {
            if let Ok(mut cache) = self.cache.lock() {
                insert_cached_answer(
                    &mut cache,
                    key,
                    CachedAnswer {
                        answer: DnsAnswer {
                            addresses: addresses.clone(),
                            minimum_ttl: ttl,
                        },
                        expires: Instant::now() + Duration::from_secs(ttl.min(3600) as u64),
                    },
                );
            }
        } else if let Ok(mut cache) = self.cache.lock() {
            cache.remove(&key);
        }
        Ok(order_addresses(addresses, prefer_ipv6))
    }

    pub fn clear_cache(&self) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.clear();
        }
    }

    fn cached(&self, key: &str) -> Option<DnsAnswer> {
        let mut cache = self.cache.lock().ok()?;
        if cache
            .get(key)
            .is_some_and(|entry| entry.expires <= Instant::now())
        {
            cache.remove(key);
        }
        cache.get(key).map(|entry| entry.answer.clone())
    }

    async fn query(
        &self,
        host: &str,
        query_type: u16,
        cancellation: Option<&CancellationToken>,
    ) -> Result<DnsAnswer, DnsError> {
        let id = random_id();
        let request = build_query(id, host, query_type)?;
        let fallback = CancellationToken::new();
        let token = cancellation.unwrap_or(&fallback);
        let response = tokio::select! {
            _ = token.cancelled() => return Err(DnsError::Cancelled),
            result = timeout(self.timeout, self.transport.query(&request, token)) => {
                result.map_err(|_| DnsError::Timeout)?
            }
        }?;
        if !(12..=65_535).contains(&response.len()) {
            return Err(DnsError::InvalidResponse);
        }
        parse_response(&response, id, query_type, Some(host))
    }
}

fn insert_cached_answer(
    cache: &mut HashMap<String, CachedAnswer>,
    key: String,
    value: CachedAnswer,
) {
    let now = Instant::now();
    cache.retain(|_, cached| cached.expires > now);
    if cache.len() >= MAX_DNS_CACHE_ENTRIES
        && !cache.contains_key(&key)
        && let Some(oldest) = cache.keys().next().cloned()
    {
        cache.remove(&oldest);
    }
    cache.insert(key, value);
}

fn ensure_not_cancelled(cancellation: Option<&CancellationToken>) -> Result<(), DnsError> {
    if cancellation.is_some_and(CancellationToken::is_cancelled) {
        Err(DnsError::Cancelled)
    } else {
        Ok(())
    }
}

/// C# cache TTL rule: no TTL from any family (`u32::MAX`) caches for 60s.
fn effective_cache_ttl(ttl: u32) -> u32 {
    if ttl == u32::MAX { 60 } else { ttl }
}

fn resolve_fast_path(host: &str) -> Result<(), DnsError> {
    if host.trim().is_empty() {
        Err(DnsError::InvalidHost)
    } else {
        Ok(())
    }
}

fn order_addresses(mut addresses: Vec<IpAddr>, prefer_ipv6: bool) -> Vec<IpAddr> {
    addresses.sort_by_key(|address| match (prefer_ipv6, address) {
        (true, IpAddr::V6(_)) | (false, IpAddr::V4(_)) => 0,
        _ => 1,
    });
    addresses
}

fn random_id() -> u16 {
    rand::random()
}

#[allow(dead_code)]
fn dns_preset_server(provider: DnsProviderMode) -> Option<&'static str> {
    match provider {
        DnsProviderMode::Cloudflare => Some("1.1.1.1"),
        DnsProviderMode::Google => Some("8.8.8.8"),
        DnsProviderMode::Quad9 => Some("9.9.9.9"),
        DnsProviderMode::AdGuard => Some("94.140.14.14"),
        DnsProviderMode::System | DnsProviderMode::Custom => None,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn dns_cache_insert_keeps_the_entry_count_bounded() {
        let now = Instant::now();
        let mut cache: HashMap<String, CachedAnswer> = (0..MAX_DNS_CACHE_ENTRIES)
            .map(|index| {
                (
                    index.to_string(),
                    CachedAnswer {
                        answer: DnsAnswer {
                            addresses: Vec::new(),
                            minimum_ttl: 1,
                        },
                        expires: now + Duration::from_secs(60),
                    },
                )
            })
            .collect();
        insert_cached_answer(
            &mut cache,
            "new-entry".to_owned(),
            CachedAnswer {
                answer: DnsAnswer {
                    addresses: Vec::new(),
                    minimum_ttl: 1,
                },
                expires: now + Duration::from_secs(60),
            },
        );

        assert_eq!(cache.len(), MAX_DNS_CACHE_ENTRIES);
        assert!(cache.contains_key("new-entry"));
    }

    fn parse_ip(value: &str) -> IpAddr {
        value
            .parse()
            .unwrap_or(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED))
    }

    /// C# NinthPass `Answer()` fixture: query for example.com rewritten as a
    /// standard response with one A record 192.0.2.1 TTL 120.
    fn standard_answer() -> Vec<u8> {
        let query = build_query(0x1234, "example.com", TYPE_A).unwrap_or_default();
        let mut response = query;
        response[2..4].copy_from_slice(&0x8180_u16.to_be_bytes());
        response[6..8].copy_from_slice(&1_u16.to_be_bytes());
        response.extend_from_slice(&[
            0xc0, 0x0c, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x78, 0x00, 0x04, 192, 0, 2, 1,
        ]);
        response
    }

    fn question_tail_offset(response: &[u8]) -> usize {
        response.len() - 20
    }

    #[test]
    fn dns_preserves_matching_standard_response() {
        let answer = parse_response(&standard_answer(), 0x1234, TYPE_A, None);
        assert_eq!(
            answer,
            Ok(DnsAnswer {
                addresses: vec![parse_ip("192.0.2.1")],
                minimum_ttl: 120,
            })
        );
    }

    #[test]
    fn dns_rejects_response_with_wrong_question_type() {
        let mut response = standard_answer();
        let tail = question_tail_offset(&response);
        response[tail..tail + 2].copy_from_slice(&28_u16.to_be_bytes());
        assert!(parse_response(&response, 0x1234, TYPE_A, None).is_err());
    }

    #[test]
    fn dns_rejects_response_with_wrong_question_class() {
        let mut response = standard_answer();
        let tail = question_tail_offset(&response);
        response[tail + 2..tail + 4].copy_from_slice(&3_u16.to_be_bytes());
        assert!(parse_response(&response, 0x1234, TYPE_A, None).is_err());
    }

    #[test]
    fn dns_rejects_response_with_unexpected_question_count() {
        for count in [0_u16, 2] {
            let mut response = standard_answer();
            response[4..6].copy_from_slice(&count.to_be_bytes());
            assert!(parse_response(&response, 0x1234, TYPE_A, None).is_err());
        }
    }

    #[test]
    fn dns_rejects_nonstandard_response_opcode() {
        let mut response = standard_answer();
        response[2..4].copy_from_slice(&0x8980_u16.to_be_bytes());
        assert!(parse_response(&response, 0x1234, TYPE_A, None).is_err());
    }

    #[test]
    fn dns_rejects_invalid_answer_compression_pointer() {
        let mut response = standard_answer();
        let answer_offset = response.len() - 16;
        response[answer_offset] = 0xc0;
        response[answer_offset + 1] = 0xff;
        assert!(parse_response(&response, 0x1234, TYPE_A, None).is_err());
    }

    #[test]
    fn dns_rejects_response_for_another_host() {
        let mut response = standard_answer();
        // First label of the question name: length byte at 12, text at 13.
        response[13] = b'x';
        assert!(parse_response(&response, 0x1234, TYPE_A, Some("example.com")).is_err());
    }

    #[test]
    fn dns_query_punycodes_idn_hosts() {
        let query = build_query(7, "münich.example", TYPE_A);
        assert!(query.is_ok());
        let query = query.unwrap_or_default();
        assert!(
            query
                .windows(b"xn--mnich-kva".len())
                .any(|part| part == b"xn--mnich-kva")
        );
    }

    #[test]
    fn dns_response_matches_unicode_query_host_after_punycode() {
        let query = build_query(0x4321, "münich.example", TYPE_A).unwrap_or_default();
        let mut response = query;
        response[2..4].copy_from_slice(&0x8180_u16.to_be_bytes());
        response[6..8].copy_from_slice(&1_u16.to_be_bytes());
        response.extend_from_slice(&[
            0xc0, 0x0c, 0x00, 0x01, 0x00, 0x01, 0, 0, 0, 30, 0, 4, 192, 0, 2, 1,
        ]);
        assert!(parse_response(&response, 0x4321, TYPE_A, Some("münich.example")).is_ok());
    }

    #[test]
    fn dns_order_preserves_upstream_order_within_address_family() {
        let addresses = vec![
            parse_ip("192.0.2.9"),
            parse_ip("192.0.2.1"),
            parse_ip("192.0.2.5"),
        ];
        assert_eq!(order_addresses(addresses.clone(), false), addresses);
    }

    fn write_name(buffer: &mut Vec<u8>, host: &str) {
        for label in host.split('.') {
            buffer.push(label.len() as u8);
            buffer.extend_from_slice(label.as_bytes());
        }
        buffer.push(0);
    }

    fn write_record(buffer: &mut Vec<u8>, owner: &str, kind: u16, ttl: u32, data: &[u8]) {
        write_name(buffer, owner);
        buffer.extend_from_slice(&kind.to_be_bytes());
        buffer.extend_from_slice(&1_u16.to_be_bytes());
        buffer.extend_from_slice(&ttl.to_be_bytes());
        buffer.extend_from_slice(&(data.len() as u16).to_be_bytes());
        buffer.extend_from_slice(data);
    }

    fn response_with_records(answer_count: u16, write: impl Fn(&mut Vec<u8>)) -> Vec<u8> {
        let query = build_query(0x1234, "example.com", TYPE_A).unwrap_or_default();
        let mut response = query;
        response[2..4].copy_from_slice(&0x8180_u16.to_be_bytes());
        response[6..8].copy_from_slice(&answer_count.to_be_bytes());
        write(&mut response);
        response
    }

    #[test]
    fn dns_ignores_address_for_unrelated_answer_owner() {
        let response = response_with_records(1, |buffer| {
            write_record(buffer, "other.example.com", TYPE_A, 120, &[192, 0, 2, 9]);
        });
        let answer = parse_response(&response, 0x1234, TYPE_A, Some("example.com"));
        assert_eq!(answer.map(|value| value.addresses), Ok(Vec::new()));
    }

    #[test]
    fn dns_accepts_cname_chain_and_uses_shortest_ttl() {
        let response = response_with_records(2, |buffer| {
            let mut target = Vec::new();
            write_name(&mut target, "alias.example.com");
            write_record(buffer, "example.com", 5, 30, &target);
            write_record(buffer, "alias.example.com", TYPE_A, 120, &[192, 0, 2, 7]);
        });
        let answer = parse_response(&response, 0x1234, TYPE_A, Some("example.com"));
        assert_eq!(
            answer,
            Ok(DnsAnswer {
                addresses: vec![parse_ip("192.0.2.7")],
                minimum_ttl: 30,
            })
        );
    }

    #[test]
    fn dns_cname_owner_matching_is_case_insensitive() {
        let response = response_with_records(2, |buffer| {
            let mut target = Vec::new();
            write_name(&mut target, "Alias.Example.com");
            write_record(buffer, "example.com", 5, 30, &target);
            write_record(buffer, "ALIAS.example.COM", TYPE_A, 120, &[192, 0, 2, 7]);
        });
        assert_eq!(
            parse_response(&response, 0x1234, TYPE_A, Some("example.com"))
                .map(|answer| answer.addresses),
            Ok(vec![parse_ip("192.0.2.7")])
        );
    }

    #[test]
    fn dns_server_endpoint_parses_address_and_optional_port() {
        let cases = [
            ("1.1.1.1", "1.1.1.1", 53),
            ("8.8.8.8:5353", "8.8.8.8", 5353),
            ("[2001:4860:4860::8888]:53", "2001:4860:4860::8888", 53),
        ];
        for (value, address, port) in cases {
            let endpoint = DnsServerEndpoint::parse(value);
            assert_eq!(
                endpoint,
                Ok(DnsServerEndpoint {
                    address: parse_ip(address),
                    port,
                })
            );
        }
    }

    #[test]
    fn dns_server_endpoint_rejects_unsafe_or_invalid_values() {
        for value in ["dns.example.com", "1.1.1.1:70000", ""] {
            assert!(DnsServerEndpoint::parse(value).is_err(), "{value}");
        }
    }

    #[test]
    fn dns_endpoint_rejects_components_that_would_be_silently_ignored() {
        for value in [
            "1.1.1.1:53/path",
            "user@1.1.1.1:53",
            "1.1.1.1:53?query=value",
            "1.1.1.1:53#fragment",
        ] {
            assert!(DnsServerEndpoint::parse(value).is_err(), "{value}");
        }
    }

    /// UDP fixture mirroring C# `DnsFixture`: answers A queries with a
    /// per-server counter suffix (192.0.2.N), AAAA with an empty answer.
    struct UdpDnsFixture {
        endpoint: DnsServerEndpoint,
        requests: Arc<AtomicUsize>,
        handle: tokio::task::JoinHandle<()>,
    }

    impl UdpDnsFixture {
        async fn start(ttl: u32) -> Self {
            let bound = match UdpSocket::bind("127.0.0.1:0").await {
                Ok(socket) => socket,
                Err(error) => panic!("UDP fixture should bind: {error}"),
            };
            let socket = Arc::new(bound);
            let local = match socket.local_addr() {
                Ok(address) => address,
                Err(error) => panic!("UDP fixture should have a local address: {error}"),
            };
            let requests = Arc::new(AtomicUsize::new(0));
            let ipv4_requests = Arc::new(AtomicUsize::new(0));
            let server = Arc::clone(&socket);
            let counter = Arc::clone(&requests);
            let v4_counter = Arc::clone(&ipv4_requests);
            let handle = tokio::spawn(async move {
                let mut buffer = vec![0_u8; 2048];
                loop {
                    let Ok((received, peer)) = server.recv_from(&mut buffer).await else {
                        break;
                    };
                    let query = buffer[..received].to_vec();
                    counter.fetch_add(1, Ordering::SeqCst);
                    let suffix = if query_type_of(&query) == TYPE_A {
                        v4_counter.fetch_add(1, Ordering::SeqCst) + 1
                    } else {
                        0
                    };
                    let response = fixture_answer(&query, ttl, suffix);
                    let _ = server.send_to(&response, peer).await;
                }
            });
            Self {
                endpoint: DnsServerEndpoint {
                    address: local.ip(),
                    port: local.port(),
                },
                requests,
                handle,
            }
        }

        fn request_count(&self) -> usize {
            self.requests.load(Ordering::SeqCst)
        }
    }

    impl Drop for UdpDnsFixture {
        fn drop(&mut self) {
            self.handle.abort();
        }
    }

    fn query_type_of(query: &[u8]) -> u16 {
        if query.len() < 4 {
            return 0;
        }
        u16::from_be_bytes([query[query.len() - 4], query[query.len() - 3]])
    }

    fn fixture_answer(query: &[u8], ttl: u32, address_suffix: usize) -> Vec<u8> {
        let ipv4 = query_type_of(query) == TYPE_A;
        let mut response = query.to_vec();
        if response.len() < 12 {
            return response;
        }
        response[2..4].copy_from_slice(&0x8180_u16.to_be_bytes());
        response[6..8].copy_from_slice(&if ipv4 { 1_u16 } else { 0 }.to_be_bytes());
        if ipv4 {
            response.extend_from_slice(&[0xc0, 0x0c, 0x00, 0x01, 0x00, 0x01]);
            response.extend_from_slice(&ttl.to_be_bytes());
            response.extend_from_slice(&[0x00, 0x04, 192, 0, 2, address_suffix as u8]);
        }
        response
    }

    fn unique_host() -> String {
        format!(
            "h{}-{}.example",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        )
    }

    #[tokio::test]
    async fn udp_resolver_reuses_an_unexpired_answer() {
        let fixture = UdpDnsFixture::start(120).await;
        let resolver = CustomDnsResolver::new(fixture.endpoint, Duration::from_secs(2));
        let host = unique_host();
        let first = resolver.resolve(&host, false, None).await;
        let second = resolver.resolve(&host, false, None).await;
        assert_eq!(first, Ok(vec![parse_ip("192.0.2.1")]));
        assert_eq!(first, second);
        assert_eq!(fixture.request_count(), 2);
    }

    #[tokio::test]
    async fn udp_resolver_does_not_use_addresses_past_their_ttl() {
        // TTL 0: never cached, server counter advances every resolve.
        let fixture = UdpDnsFixture::start(0).await;
        let resolver = CustomDnsResolver::new(fixture.endpoint, Duration::from_secs(2));
        let host = unique_host();
        assert_eq!(
            resolver.resolve(&host, false, None).await,
            Ok(vec![parse_ip("192.0.2.1")])
        );
        assert_eq!(
            resolver.resolve(&host, false, None).await,
            Ok(vec![parse_ip("192.0.2.2")])
        );
        assert_eq!(fixture.request_count(), 4);
    }

    #[tokio::test]
    async fn udp_resolver_expires_cached_answer_after_ttl() {
        let fixture = UdpDnsFixture::start(1).await;
        let resolver = CustomDnsResolver::new(fixture.endpoint, Duration::from_secs(2));
        let host = unique_host();
        assert_eq!(
            resolver.resolve(&host, false, None).await,
            Ok(vec![parse_ip("192.0.2.1")])
        );
        tokio::time::sleep(Duration::from_millis(1200)).await;
        assert_eq!(
            resolver.resolve(&host, false, None).await,
            Ok(vec![parse_ip("192.0.2.2")])
        );
        assert_eq!(fixture.request_count(), 4);
    }

    struct ClosureTransport<F>(F)
    where
        F: Fn(
                Vec<u8>,
                CancellationToken,
            ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, DnsError>> + Send>>
            + Send
            + Sync;

    impl<F> DohTransport for ClosureTransport<F>
    where
        F: Fn(
                Vec<u8>,
                CancellationToken,
            ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, DnsError>> + Send>>
            + Send
            + Sync,
    {
        fn query<'a>(
            &'a self,
            payload: &'a [u8],
            cancellation: &'a CancellationToken,
        ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, DnsError>> + Send + 'a>> {
            (self.0)(payload.to_vec(), cancellation.clone())
        }
    }

    fn secure_config() -> NetworkConfiguration {
        NetworkConfiguration {
            dns_provider: DnsProviderMode::Cloudflare,
            dns_transport: DnsTransport::Https,
            ..NetworkConfiguration::default()
        }
    }

    fn secure_with<F>(transport: F) -> SecureDnsResolver
    where
        F: Fn(
                Vec<u8>,
                CancellationToken,
            ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, DnsError>> + Send>>
            + Send
            + Sync
            + 'static,
    {
        match SecureDnsResolver::with_transport(
            &secure_config(),
            Duration::from_secs(2),
            Arc::new(ClosureTransport(transport)),
        ) {
            Ok(resolver) => resolver,
            Err(error) => panic!("fixture secure resolver should build: {error}"),
        }
    }

    #[tokio::test]
    async fn secure_resolver_zero_ttl_is_not_cached() {
        let requests = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&requests);
        let resolver = secure_with(move |query, _token| {
            let counter = Arc::clone(&counter);
            Box::pin(async move {
                let suffix = counter.fetch_add(1, Ordering::SeqCst) + 1;
                Ok(fixture_answer(&query, 0, suffix))
            })
        });
        let host = unique_host();
        assert!(resolver.resolve(&host, false, None).await.is_ok());
        assert!(resolver.resolve(&host, false, None).await.is_ok());
        assert_eq!(requests.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn secure_resolver_one_truncated_connection_does_not_discard_other_address_family() {
        let resolver = secure_with(|query, _token| {
            Box::pin(async move {
                if query_type_of(&query) == TYPE_A {
                    Ok(fixture_answer(&query, 120, 1))
                } else {
                    Err(DnsError::Transport("fixture truncated TLS response".into()))
                }
            })
        });
        let result = resolver.resolve(&unique_host(), false, None).await;
        assert_eq!(result, Ok(vec![parse_ip("192.0.2.1")]));
    }

    #[tokio::test]
    async fn secure_resolver_external_cancellation_is_propagated() {
        let resolver = secure_with(|_query, token| {
            Box::pin(async move {
                tokio::select! {
                    _ = token.cancelled() => Err(DnsError::Cancelled),
                    _ = tokio::time::sleep(Duration::from_secs(10)) => Ok(Vec::new()),
                }
            })
        });
        let cancellation = CancellationToken::new();
        let host = unique_host();
        let resolver = Arc::new(resolver);
        let spawned = tokio::spawn({
            let resolver = Arc::clone(&resolver);
            let cancellation = cancellation.clone();
            let host = host.clone();
            async move { resolver.resolve(&host, false, Some(&cancellation)).await }
        });
        cancellation.cancel();
        let result = spawned.await;
        assert!(matches!(result, Ok(Err(DnsError::Cancelled))));
    }

    #[tokio::test]
    async fn dns_cancelled_lookup_does_not_succeed_through_fast_paths() {
        let cancellation = CancellationToken::new();
        cancellation.cancel();
        let udp = CustomDnsResolver::new(
            DnsServerEndpoint {
                address: parse_ip("127.0.0.1"),
                port: 53,
            },
            Duration::from_secs(1),
        );
        let secure = match SecureDnsResolver::new(&secure_config(), Duration::from_secs(1)) {
            Ok(resolver) => resolver,
            Err(error) => panic!("secure resolver should build: {error}"),
        };
        for host in ["127.0.0.1", "localhost"] {
            assert_eq!(
                udp.resolve(host, false, Some(&cancellation)).await,
                Err(DnsError::Cancelled)
            );
            assert_eq!(
                secure.resolve(host, false, Some(&cancellation)).await,
                Err(DnsError::Cancelled)
            );
        }
    }

    #[test]
    fn secure_resolver_accepts_dot_transport() {
        let configuration = NetworkConfiguration {
            dns_provider: DnsProviderMode::Cloudflare,
            dns_transport: DnsTransport::Tls,
            ..NetworkConfiguration::default()
        };
        assert!(SecureDnsResolver::new(&configuration, Duration::from_secs(2)).is_ok());
    }

    #[tokio::test]
    async fn reqwest_doh_sends_dns_message_post_and_rejects_mismatched_id() {
        use wiremock::{
            Mock, MockServer, ResponseTemplate,
            matchers::{header, method, path},
        };

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/dns-query"))
            .and(header("content-type", "application/dns-message"))
            .respond_with(|request: &wiremock::Request| {
                let mut packet = request.body.clone();
                packet[0] ^= 0xff;
                ResponseTemplate::new(200)
                    .insert_header("content-type", "application/dns-message")
                    .set_body_bytes(packet)
            })
            .mount(&server)
            .await;
        let transport = match ReqwestDohTransport::new(
            format!("{}/dns-query", server.uri()),
            Duration::from_secs(2),
        ) {
            Ok(value) => value,
            Err(error) => panic!("fixture DoH client should build: {error}"),
        };
        let query = build_query(0x1234, "example.com", TYPE_A).unwrap_or_default();
        let response = transport.query(&query, &CancellationToken::new()).await;
        assert!(response.is_ok());
        assert!(
            parse_response(
                &response.unwrap_or_default(),
                0x1234,
                TYPE_A,
                Some("example.com")
            )
            .is_err()
        );
    }

    #[tokio::test]
    async fn app_http_client_uses_configured_udp_dns_for_hostname_resolution() {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

        let dns_socket = match UdpSocket::bind("127.0.0.1:0").await {
            Ok(socket) => Arc::new(socket),
            Err(error) => panic!("UDP fixture should bind: {error}"),
        };
        let dns_addr = match dns_socket.local_addr() {
            Ok(address) => address,
            Err(error) => panic!("fixture should have local address: {error}"),
        };
        let dns_server = Arc::clone(&dns_socket);
        let dns_task = tokio::spawn(async move {
            let mut query = vec![0_u8; 2048];
            while let Ok((length, peer)) = dns_server.recv_from(&mut query).await {
                let packet = &query[..length];
                let mut response = fixture_answer(packet, 30, 1);
                if query_type_of(packet) == TYPE_A && response.len() >= 4 {
                    let end = response.len();
                    response[end - 4..].copy_from_slice(&[127, 0, 0, 1]);
                }
                let _ = dns_server.send_to(&response, peer).await;
            }
        });

        let http_server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&http_server)
            .await;
        let http_port = match Url::parse(&http_server.uri()) {
            Ok(uri) => uri.port_or_known_default().unwrap_or_default(),
            Err(error) => panic!("fixture URL should parse: {error}"),
        };

        let configuration = NetworkConfiguration {
            dns_provider: DnsProviderMode::Custom,
            dns_transport: DnsTransport::Udp,
            custom_dns_server: dns_addr.to_string(),
            fallback_to_system_dns: false,
            proxy_mode: crate::ProxyMode::Direct,
            ..NetworkConfiguration::default()
        };
        let client = match crate::AppHttpClientFactory::create_client(
            &configuration,
            &crate::ClientOptions::default(),
        ) {
            Ok(client) => client,
            Err(error) => panic!("configured client should build: {error}"),
        };
        let target = match Url::parse(&format!("http://configured-dns.test:{http_port}/")) {
            Ok(url) => url,
            Err(error) => panic!("custom DNS target should parse: {error}"),
        };
        let response = client.get(target).send().await;
        assert!(
            response.is_ok(),
            "custom resolver should direct the request to loopback: {:?}",
            response.as_ref().err()
        );
        assert_eq!(
            response
                .map(|response| response.status().as_u16())
                .unwrap_or_default(),
            200
        );
        dns_task.abort();
    }

    #[tokio::test]
    async fn dot_transport_performs_tls_framed_dns_round_trip() {
        let cert = rustls::pki_types::CertificateDer::from(
            include_bytes!("../tests/fixtures/dot-cert.der").to_vec(),
        );
        let private_key =
            rustls::pki_types::PrivateKeyDer::Pkcs8(rustls::pki_types::PrivatePkcs8KeyDer::from(
                include_bytes!("../tests/fixtures/dot-key.der").to_vec(),
            ));
        let server_config = match rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(vec![cert.clone()], private_key)
        {
            Ok(config) => Arc::new(config),
            Err(error) => panic!("test TLS certificate should load: {error}"),
        };
        let listener = match tokio::net::TcpListener::bind("127.0.0.1:0").await {
            Ok(listener) => listener,
            Err(error) => panic!("DoT fixture should bind: {error}"),
        };
        let address = match listener.local_addr() {
            Ok(address) => address,
            Err(error) => panic!("DoT fixture should have an address: {error}"),
        };
        let acceptor = tokio_rustls::TlsAcceptor::from(server_config);
        let server = tokio::spawn(async move {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let Ok(mut stream) = acceptor.accept(stream).await else {
                return;
            };
            let mut prefix = [0_u8; 2];
            if stream.read_exact(&mut prefix).await.is_err() {
                return;
            }
            let mut query = vec![0_u8; u16::from_be_bytes(prefix) as usize];
            if stream.read_exact(&mut query).await.is_err() {
                return;
            }
            let response = fixture_answer(&query, 45, 1);
            let length = (response.len() as u16).to_be_bytes();
            let _ = stream.write_all(&length).await;
            let _ = stream.write_all(&response).await;
            let _ = stream.flush().await;
        });

        let mut roots = rustls::RootCertStore::empty();
        assert!(roots.add(cert).is_ok());
        let transport = TokioDotTransport::with_root_store(
            crate::config::DnsTlsEndpoint {
                host: address.ip().to_string(),
                port: address.port(),
                server_name: "localhost".into(),
            },
            roots,
        );
        let query = build_query(0x4242, "example.com", TYPE_A).unwrap_or_default();
        let response = transport.query(&query, &CancellationToken::new()).await;
        let answer = response
            .and_then(|payload| parse_response(&payload, 0x4242, TYPE_A, Some("example.com")));
        assert_eq!(
            answer.map(|answer| answer.addresses),
            Ok(vec![parse_ip("192.0.2.1")])
        );
        assert!(server.await.is_ok());
    }
}
