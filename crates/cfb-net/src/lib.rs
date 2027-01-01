mod bandwidth;
mod checksum;
mod checksum_manifest;
mod config;
pub mod debrid;
pub mod dns;
pub mod flare_solverr;
mod health;
mod proxy;
mod segmented;
mod session_token;
mod system_proxy;

pub use bandwidth::{BandwidthError, BandwidthLimiter};
pub use checksum::{
    ChecksumAlgorithm, RemoteChecksum, RemoteChecksumMismatch, RemoteChecksumValidator,
};
pub use checksum_manifest::{ChecksumManifestEntry, ChecksumManifestError, ChecksumManifestStore};
pub use config::{
    AppHttpClient, AppHttpClientFactory, AppHttpResponse, ClientOptions, DnsProviderMode,
    DnsTransport, NetworkConfiguration, NetworkConfigurationError, NetworkDiagnosticResult,
    ProxyMode, ProxySecretError, ProxySecretProtector, SecureDnsEndpoint, is_local_target,
};
pub use debrid::{
    AutomaticDownloadLinkResolver, DebridError, DebridLinkResolver, DebridProvider,
    DebridResolvedLink, DownloadLinkResolver, RouteFailure, route_ids,
};
pub use flare_solverr::{
    CloudflareSession, CookieContainer, DEFAULT_FLARE_SOLVERR_URL, FlareSolverrClient,
    FlareSolverrCookie, FlareSolverrError,
};
pub use health::{ProviderHealthCheckService, ProviderHealthError, ProviderHealthState};
pub use proxy::{ProviderProxyRule, ProviderProxyRuleStore, ProviderRouteCatalog};
pub use segmented::{
    AdaptiveSegmentedDownloader, SegmentedDownloadError, SegmentedDownloadRequest,
    SegmentedDownloadResult,
};
pub use session_token::{MegaSessionToken, MegaSessionTokenCodec};
pub use system_proxy::{apply_system_proxy, apply_system_proxy_blocking};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dns_server_endpoint_parses_ipv4_and_ipv6() {
        assert_eq!(
            dns::DnsServerEndpoint::parse("8.8.8.8:5353").ok(),
            Some(dns::DnsServerEndpoint {
                address: "8.8.8.8"
                    .parse()
                    .ok()
                    .unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)),
                port: 5353,
            })
        );
        assert_eq!(
            dns::DnsServerEndpoint::parse("[2001:4860:4860::8888]:53")
                .map(|endpoint| endpoint.port)
                .unwrap_or_default(),
            53
        );
    }

    #[test]
    fn proxy_url_is_normalized_and_rejects_embedded_credentials() {
        assert_eq!(
            NetworkConfiguration::custom_proxy("127.0.0.1:8080")
                .map(|proxy| proxy.to_string())
                .unwrap_or_default(),
            "http://127.0.0.1:8080/"
        );
        assert!(NetworkConfiguration::custom_proxy("http://user:secret@localhost:8080").is_err());
    }

    #[test]
    fn secure_dns_preset_uses_expected_doh_url() {
        let config = NetworkConfiguration {
            dns_provider: DnsProviderMode::Cloudflare,
            dns_transport: DnsTransport::Https,
            ..NetworkConfiguration::default()
        };
        assert_eq!(
            SecureDnsEndpoint::doh_uri(&config).unwrap_or_default(),
            "https://cloudflare-dns.com/dns-query"
        );
    }

    #[test]
    fn dns_wire_parser_returns_address_and_ttl_and_checks_transaction() {
        let query = dns::build_query(0x1234, "example.com", 1).unwrap_or_default();
        let mut response = query.clone();
        response[2..4].copy_from_slice(&0x8180_u16.to_be_bytes());
        response[6..8].copy_from_slice(&1_u16.to_be_bytes());
        response.extend_from_slice(&[
            0xc0, 0x0c, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x78, 0x00, 0x04, 93, 184, 216,
            34,
        ]);
        let answer = dns::parse_response(&response, 0x1234, 1, Some("example.com"));
        assert!(answer.is_ok());
        let answer = answer.unwrap_or_default();
        assert_eq!(answer.minimum_ttl, 120);
        assert_eq!(
            answer.addresses,
            vec![
                "93.184.216.34"
                    .parse()
                    .unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED))
            ]
        );
        assert!(dns::parse_response(&response, 0x4321, 1, Some("example.com")).is_err());
    }

    #[test]
    fn provider_health_classifies_service_errors_as_degraded() {
        assert_eq!(
            ProviderHealthCheckService::classify(200),
            ProviderHealthState::Online
        );
        assert_eq!(
            ProviderHealthCheckService::classify(429),
            ProviderHealthState::Degraded
        );
        assert_eq!(
            ProviderHealthCheckService::classify(503),
            ProviderHealthState::Degraded
        );
    }

    #[tokio::test]
    async fn unlimited_bandwidth_limiter_does_not_wait() {
        let limiter = BandwidthLimiter::new(0);
        assert!(limiter.throttle(16 * 1024, None).await.is_ok());
        assert!(!limiter.is_limited());
        assert_eq!(limiter.bytes_per_second(), 0);
    }

    #[tokio::test]
    async fn checksum_validator_checks_the_whole_file() {
        let temp = std::env::temp_dir().join(format!("cfb-net-checksum-{}", std::process::id()));
        assert!(tokio::fs::write(&temp, [1_u8, 2, 3]).await.is_ok());
        let checksum = RemoteChecksum {
            algorithm: ChecksumAlgorithm::Sha256,
            expected: vec![
                3, 144, 88, 198, 242, 192, 203, 73, 44, 83, 59, 10, 77, 20, 239, 119, 204, 15, 78,
                63, 85, 104, 173, 39, 67, 55, 75, 156, 255, 0, 0, 0,
            ],
        };
        assert!(
            RemoteChecksumValidator::validate_file(&temp, &checksum)
                .await
                .is_err()
        );
        assert!(tokio::fs::remove_file(temp).await.is_ok());
    }

    #[test]
    fn flare_solverr_cookies_obey_domain_path_and_secure_rules() {
        let session = CloudflareSession::new(
            "browser",
            vec![FlareSolverrCookie {
                name: "clearance".into(),
                value: "ok".into(),
                domain: ".example.test".into(),
                path: "/files".into(),
                secure: true,
            }],
        );
        assert_eq!(
            session.cookie_header(&parse_url("https://cdn.example.test/files/a")),
            "clearance=ok"
        );
        assert!(
            session
                .cookie_header(&parse_url("http://cdn.example.test/files/a"))
                .is_empty()
        );
        assert!(
            session
                .cookie_header(&parse_url("https://notexample.test/files/a"))
                .is_empty()
        );
        assert!(
            session
                .cookie_header(&parse_url("https://cdn.example.test/files-old/a"))
                .is_empty()
        );
    }

    #[tokio::test]
    async fn debrid_all_debrid_parses_official_response_offline() {
        use wiremock::{
            Mock, MockServer, ResponseTemplate,
            matchers::{method, path},
        };
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/unlock"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "status": "success",
                "data": { "link": "https://cdn.example/file.bin", "filename": "file.bin", "filesize": 42 }
            })))
            .mount(&server)
            .await;
        let resolver = match DebridLinkResolver::new(
            DebridProvider::AllDebrid,
            "secret",
            format!("{}/unlock", server.uri()),
            reqwest::Client::new(),
        ) {
            Ok(resolver) => resolver,
            Err(error) => panic!("test debrid endpoint should parse: {error}"),
        };
        let result = resolver
            .resolve(parse_url("https://host.example/share"), None)
            .await
            .unwrap_or_else(|_| DebridResolvedLink {
                download_url: parse_url("http://invalid"),
                file_name: None,
                file_size: None,
                route_id: None,
                route_display_name: None,
            });
        assert_eq!(result.download_url.as_str(), "https://cdn.example/file.bin");
        assert_eq!(result.file_name.as_deref(), Some("file.bin"));
    }

    #[test]
    fn provider_proxy_rule_applies_only_its_route() {
        let rule = ProviderProxyRule {
            route_key: "Mega".into(),
            mode: ProxyMode::Custom,
            proxy_url: "socks5://127.0.0.1:1080".into(),
            username: "user".into(),
            password: "pass".into(),
            protected_password: "protected fixture".into(),
            bypass_local: false,
        };
        let global = NetworkConfiguration::default();
        let configured =
            ProviderProxyRuleStore::apply(&global, "mega", std::slice::from_ref(&rule));
        assert_eq!(configured.proxy_mode, ProxyMode::Custom);
        assert_eq!(configured.proxy_username, "user");
        assert_eq!(
            ProviderProxyRuleStore::apply(&global, "Yadisk", &[rule]).proxy_mode,
            ProxyMode::System
        );
        assert_eq!(ProviderRouteCatalog::display_name("Mega"), "MEGA");
    }

    #[tokio::test]
    async fn debrid_provider_error_is_not_accepted_as_a_link() {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "status": "error",
                "error": { "message": "host limit reached" }
            })))
            .mount(&server)
            .await;
        let resolver = match DebridLinkResolver::new(
            DebridProvider::AllDebrid,
            "token",
            format!("{}/resolve", server.uri()),
            reqwest::Client::new(),
        ) {
            Ok(value) => value,
            Err(error) => panic!("test endpoint should be valid: {error}"),
        };
        let result = resolver
            .resolve(parse_url("https://host.example/file"), None)
            .await;
        assert!(result.is_err());
        assert!(
            result
                .err()
                .is_some_and(|error| error.to_string().contains("host limit reached"))
        );
    }

    #[tokio::test]
    async fn flare_solverr_client_accepts_trawl_v1_response() {
        use wiremock::{
            Mock, MockServer, ResponseTemplate,
            matchers::{body_json, method, path},
        };
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1"))
            .and(body_json(serde_json::json!({
                "cmd": "request.get",
                "url": "https://www.example.test/",
                "maxTimeout": 2000,
                "returnOnlyCookies": true
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "status": "ok",
                "message": "Request successful",
                "version": "2.0.0",
                "solution": {
                    "url": "https://www.example.test/",
                    "status": 200,
                    "headers": { "content-type": "text/html" },
                    "userAgent": "fixture-agent",
                    "cookies": [{
                        "name": "cf_clearance",
                        "value": "pass",
                        "domain": ".example.test",
                        "path": "/",
                        "secure": true,
                        "httpOnly": true,
                        "expires": -1
                    }]
                }
            })))
            .mount(&server)
            .await;
        let base_url = server.uri();
        for endpoint in [base_url.clone(), format!("{base_url}/v1/")] {
            let client = match FlareSolverrClient::new(
                &endpoint,
                std::time::Duration::from_secs(2),
                reqwest::Client::new(),
            ) {
                Ok(client) => client,
                Err(error) => panic!("mock endpoint should be valid: {error}"),
            };
            let session = client
                .get_session(
                    &parse_url("https://www.example.test/"),
                    &tokio_util::sync::CancellationToken::new(),
                )
                .await;
            let session = match session {
                Ok(session) => session,
                Err(error) => panic!("TRAWL should return a valid session from /v1: {error}"),
            };
            assert_eq!(session.user_agent, "fixture-agent");
            assert_eq!(
                session.cookie_header(&parse_url("https://www.example.test/files")),
                "cf_clearance=pass"
            );
            assert_eq!(
                session.cookie_header(&parse_url("https://cdn.example.test/files")),
                ""
            );
        }
    }

    #[test]
    fn segmented_count_requires_large_known_file_and_caps_workers() {
        assert_eq!(
            AdaptiveSegmentedDownloader::calculate_segment_count(15 * 1024 * 1024, 8),
            1
        );
        assert_eq!(
            AdaptiveSegmentedDownloader::calculate_segment_count(64 * 1024 * 1024, 16),
            8
        );
        assert_eq!(
            AdaptiveSegmentedDownloader::calculate_segment_count(32 * 1024 * 1024, 2),
            2
        );
    }

    #[test]
    fn mega_token_codec_rejects_incomplete_legacy_session() {
        assert!(matches!(
            MegaSessionTokenCodec::deserialize(r#"{"SessionId":"token","MasterKey":"AQID"}"#),
            Err(session_token::MegaSessionTokenError::Incomplete)
        ));
    }

    #[tokio::test]
    async fn segmented_downloader_streams_validated_byte_ranges_offline() {
        use wiremock::{
            Mock, MockServer, ResponseTemplate,
            matchers::{header, method},
        };
        let server = MockServer::start().await;
        crate::segmented::forget_host_state(&format!("http://{}", server.address()));
        const SIZE: usize = 16 * 1024 * 1024;
        Mock::given(method("GET"))
            .and(header("range", "bytes=0-0"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", format!("bytes 0-0/{SIZE}"))
                    .set_body_bytes(vec![1]),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(header("range", "bytes=0-8388607"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", format!("bytes 0-8388607/{SIZE}"))
                    .insert_header("etag", "\"same-file\"")
                    .set_body_bytes(vec![1; SIZE / 2]),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(header("range", "bytes=8388608-16777215"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", format!("bytes 8388608-16777215/{SIZE}"))
                    .insert_header("etag", "\"same-file\"")
                    .set_body_bytes(vec![2; SIZE / 2]),
            )
            .mount(&server)
            .await;

        let directory =
            std::env::temp_dir().join(format!("cfb-net-segment-test-{}", std::process::id()));
        let _ = tokio::fs::remove_dir_all(&directory).await;
        assert!(tokio::fs::create_dir_all(&directory).await.is_ok());
        let output = directory.join("file.part");
        let downloader = AdaptiveSegmentedDownloader::new(
            reqwest::Client::new(),
            BandwidthLimiter::new(0),
            std::time::Duration::from_secs(3),
            std::time::Duration::from_secs(3),
            32 * 1024,
        );
        let cancellation = tokio_util::sync::CancellationToken::new();
        let request = SegmentedDownloadRequest {
            download_url: parse_url(&format!("{}/file", server.uri())),
            stable_identity: "fixture-file".into(),
            output_file: output.clone(),
            expected_length: SIZE as u64,
            maximum_segments: 2,
            validate_remote_checksum: false,
            persistent_byte_map: false,
            adaptive_workers: false,
            request_headers: reqwest::header::HeaderMap::new(),
        };
        let result = downloader
            .try_download(&request, &cancellation, |_, _| {})
            .await;
        assert!(
            result.as_ref().is_ok_and(|result| result.completed),
            "{result:?}"
        );
        let bytes = tokio::fs::read(&output).await;
        assert!(bytes.is_ok());
        let bytes = bytes.unwrap_or_default();
        assert_eq!(bytes.len(), SIZE);
        assert!(bytes[..SIZE / 2].iter().all(|byte| *byte == 1));
        assert!(bytes[SIZE / 2..].iter().all(|byte| *byte == 2));
        assert!(tokio::fs::remove_dir_all(directory).await.is_ok());
    }

    fn parse_url(value: &str) -> url::Url {
        match url::Url::parse(value) {
            Ok(url) => url,
            Err(error) => panic!("test URL should parse: {error}"),
        }
    }
}
