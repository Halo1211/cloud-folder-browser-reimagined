use std::time::Duration;

use serde::Deserialize;
use thiserror::Error;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::{AppHttpClient, AppHttpClientFactory, ClientOptions, NetworkConfiguration};

pub const DEFAULT_FLARE_SOLVERR_URL: &str = "http://127.0.0.1:8191";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum FlareSolverrError {
    #[error("FlareSolverr endpoint or target URL is invalid")]
    InvalidUrl,
    #[error("FlareSolverr request failed: {0}")]
    Request(String),
    #[error("FlareSolverr returned invalid JSON")]
    InvalidResponse,
    #[error("{0}")]
    Service(String),
    #[error("FlareSolverr request was cancelled")]
    Cancelled,
}

#[derive(Clone, Deserialize, PartialEq, Eq)]
pub struct FlareSolverrCookie {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub domain: String,
    #[serde(default = "root_path")]
    pub path: String,
    #[serde(default)]
    pub secure: bool,
}

impl std::fmt::Debug for FlareSolverrCookie {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FlareSolverrCookie")
            .field("name", &self.name)
            .field("value", &"<redacted>")
            .field("domain", &self.domain)
            .field("path", &self.path)
            .field("secure", &self.secure)
            .finish()
    }
}

fn root_path() -> String {
    "/".into()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudflareSession {
    pub user_agent: String,
    pub cookies: Vec<FlareSolverrCookie>,
    origin: Option<SessionOrigin>,
}

impl CloudflareSession {
    pub fn new(user_agent: impl Into<String>, cookies: Vec<FlareSolverrCookie>) -> Self {
        Self {
            user_agent: user_agent.into(),
            cookies,
            origin: None,
        }
    }

    fn for_origin(mut self, url: &Url) -> Self {
        self.origin = SessionOrigin::from_url(url);
        self
    }

    /// Binds an unscoped session to the source URL without changing an origin
    /// already recorded by FlareSolverr.
    pub fn scoped_to_origin(mut self, url: &Url) -> Self {
        if self.origin.is_none() {
            self.origin = SessionOrigin::from_url(url);
        }
        self
    }

    /// Cookies are re-evaluated against every request URL, so a redirect to
    /// another host or path never carries cookies scoped to the origin.
    pub fn cookie_header(&self, request_url: &Url) -> String {
        if !matches!(request_url.scheme(), "http" | "https") || request_url.host_str().is_none() {
            return String::new();
        }
        if self
            .origin
            .as_ref()
            .is_some_and(|origin| !origin.matches(request_url))
        {
            return String::new();
        }
        let host = request_url.host_str().unwrap_or_default();
        let path = request_url.path();
        self.cookies
            .iter()
            .filter(|cookie| valid_cookie(cookie))
            .filter(|cookie| domain_matches(host, &cookie.domain))
            .filter(|cookie| path_matches(path, &cookie.path))
            .filter(|cookie| !cookie.secure || request_url.scheme() == "https")
            .map(|cookie| format!("{}={}", cookie.name, cookie.value))
            .collect::<Vec<_>>()
            .join("; ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SessionOrigin {
    scheme: String,
    host: String,
    port: u16,
}

impl SessionOrigin {
    fn from_url(url: &Url) -> Option<Self> {
        Some(Self {
            scheme: url.scheme().to_ascii_lowercase(),
            host: url.host_str()?.to_ascii_lowercase(),
            port: url.port_or_known_default()?,
        })
    }

    fn matches(&self, url: &Url) -> bool {
        Self::from_url(url).as_ref() == Some(self)
    }
}

/// Minimal browser-style cookie container (C# `CookieContainer` populated via
/// `CloudflareSession.ApplyCookies`). Cookies are scoped by domain, path and
/// the secure flag, and are re-evaluated for every request URL.
#[derive(Debug, Clone, Default)]
pub struct CookieContainer {
    cookies: Vec<ScopedCookie>,
}

#[derive(Debug, Clone)]
struct ScopedCookie {
    cookie: FlareSolverrCookie,
    origin: Option<SessionOrigin>,
}

impl CookieContainer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds the session's valid cookies. With `expire = true` the matching
    /// cookies are removed instead (C# `ApplyCookies(container, expire: true)`),
    /// so nothing is emitted for them afterwards.
    pub fn apply_session(&mut self, session: &CloudflareSession, expire: bool) {
        for cookie in session.cookies.iter().filter(|cookie| valid_cookie(cookie)) {
            self.cookies.retain(|existing| {
                !(existing.cookie.name == cookie.name
                    && existing.cookie.domain.eq_ignore_ascii_case(&cookie.domain)
                    && existing.cookie.path == cookie.path
                    && existing.origin == session.origin)
            });
            if !expire {
                self.cookies.push(ScopedCookie {
                    cookie: cookie.clone(),
                    origin: session.origin.clone(),
                });
            }
        }
    }

    pub fn cookie_header(&self, request_url: &Url) -> String {
        if !matches!(request_url.scheme(), "http" | "https") || request_url.host_str().is_none() {
            return String::new();
        }
        let host = request_url.host_str().unwrap_or_default();
        let path = request_url.path();
        self.cookies
            .iter()
            .filter(|stored| {
                stored
                    .origin
                    .as_ref()
                    .is_none_or(|origin| origin.matches(request_url))
            })
            .filter(|stored| valid_cookie(&stored.cookie))
            .filter(|stored| domain_matches(host, &stored.cookie.domain))
            .filter(|stored| path_matches(path, &stored.cookie.path))
            .filter(|stored| !stored.cookie.secure || request_url.scheme() == "https")
            .map(|stored| format!("{}={}", stored.cookie.name, stored.cookie.value))
            .collect::<Vec<_>>()
            .join("; ")
    }

    pub fn is_empty(&self) -> bool {
        self.cookies.is_empty()
    }

    pub fn len(&self) -> usize {
        self.cookies.len()
    }
}

#[derive(Clone)]
pub struct FlareSolverrClient {
    client: AppHttpClient,
    api_url: Url,
    timeout: Duration,
}

impl FlareSolverrClient {
    pub fn new<C: Into<AppHttpClient>>(
        endpoint: &str,
        timeout: Duration,
        client: C,
    ) -> Result<Self, FlareSolverrError> {
        let endpoint = if endpoint.trim().is_empty() {
            DEFAULT_FLARE_SOLVERR_URL
        } else {
            endpoint.trim()
        };
        let mut api_url = Url::parse(endpoint).map_err(|_| FlareSolverrError::InvalidUrl)?;
        if !matches!(api_url.scheme(), "http" | "https") {
            return Err(FlareSolverrError::InvalidUrl);
        }
        let path = api_url.path().trim_end_matches('/');
        let api_path = if path.to_ascii_lowercase().ends_with("/v1") {
            path.to_owned()
        } else {
            format!("{path}/v1")
        };
        api_url.set_path(&api_path);
        Ok(Self {
            client: client.into(),
            api_url,
            timeout: if timeout.is_zero() {
                Duration::from_secs(60)
            } else {
                timeout
            },
        })
    }

    pub fn from_configuration(
        endpoint: &str,
        timeout: Duration,
        configuration: &NetworkConfiguration,
    ) -> Result<Self, FlareSolverrError> {
        let client = AppHttpClientFactory::create_client(
            configuration,
            &ClientOptions {
                timeout: timeout.saturating_add(Duration::from_secs(10)),
                route_key: Some("FlareSolverr".into()),
                ..ClientOptions::default()
            },
        )
        .map_err(|error| FlareSolverrError::Request(error.to_string()))?;
        Self::new(endpoint, timeout, client)
    }

    pub async fn get_session(
        &self,
        target_url: &Url,
        cancellation: &CancellationToken,
    ) -> Result<CloudflareSession, FlareSolverrError> {
        // Target validation happens before any request (and before the
        // cancellation check), matching the C# argument validation order.
        if !matches!(target_url.scheme(), "http" | "https") || target_url.host_str().is_none() {
            return Err(FlareSolverrError::InvalidUrl);
        }
        if cancellation.is_cancelled() {
            return Err(FlareSolverrError::Cancelled);
        }
        let millis = self.timeout.as_millis().clamp(1_000, u64::MAX as u128) as u64;
        let request = self
            .client
            .post(self.api_url.clone())
            .json(&serde_json::json!({
                "cmd": "request.get",
                "url": target_url.as_str(),
                "maxTimeout": millis,
                "returnOnlyCookies": true
            }));
        let response = tokio::select! {
            _ = cancellation.cancelled() => return Err(FlareSolverrError::Cancelled),
            result = request.send() => result.map_err(|error| FlareSolverrError::Request(error.to_string()))?,
        };
        if !response.status().is_success() {
            return Err(FlareSolverrError::Service(format!(
                "FlareSolverr returned HTTP {}",
                response.status().as_u16()
            )));
        }
        let payload: FlareSolverrResponse = response
            .json()
            .await
            .map_err(|_| FlareSolverrError::InvalidResponse)?;
        if !payload.status.eq_ignore_ascii_case("ok") {
            return Err(FlareSolverrError::Service(if payload.message.is_empty() {
                "FlareSolverr could not create a browser session".into()
            } else {
                payload.message
            }));
        }
        let solution = payload.solution.ok_or(FlareSolverrError::InvalidResponse)?;
        if solution.user_agent.trim().is_empty() {
            return Err(FlareSolverrError::InvalidResponse);
        }
        Ok(CloudflareSession::new(solution.user_agent, solution.cookies).for_origin(target_url))
    }
}

#[derive(Deserialize)]
struct FlareSolverrResponse {
    #[serde(default)]
    status: String,
    #[serde(default)]
    message: String,
    solution: Option<FlareSolverrSolution>,
}

#[derive(Deserialize)]
struct FlareSolverrSolution {
    #[serde(rename = "userAgent", default)]
    user_agent: String,
    #[serde(default)]
    cookies: Vec<FlareSolverrCookie>,
}

fn valid_cookie(cookie: &FlareSolverrCookie) -> bool {
    !cookie.name.trim().is_empty()
        && !cookie.domain.trim().is_empty()
        && cookie
            .name
            .bytes()
            .all(|byte| byte > b' ' && byte < 127 && !b"()<>@,;:\\\"/[]?={}".contains(&byte))
        && !cookie
            .value
            .chars()
            .any(|character| character.is_control() || character == ';')
}

fn domain_matches(host: &str, domain: &str) -> bool {
    let host_only = !domain.starts_with('.');
    let domain = domain.trim_start_matches('.');
    !domain.is_empty()
        && (host.eq_ignore_ascii_case(domain)
            || (!host_only
                && host
                    .to_ascii_lowercase()
                    .strip_suffix(&format!(".{}", domain.to_ascii_lowercase()))
                    .is_some()))
}

fn path_matches(request_path: &str, cookie_path: &str) -> bool {
    if cookie_path.is_empty() || cookie_path == "/" {
        return true;
    }
    request_path.starts_with(cookie_path)
        && (request_path.len() == cookie_path.len()
            || cookie_path.ends_with('/')
            || request_path.as_bytes().get(cookie_path.len()) == Some(&b'/'))
}

#[cfg(test)]
mod tests {
    use reqwest::Client;
    use tokio_util::sync::CancellationToken;

    use super::*;

    fn parse_url(value: &str) -> Url {
        match Url::parse(value) {
            Ok(url) => url,
            Err(error) => panic!("test URL should parse: {error}"),
        }
    }

    fn cookie(name: &str, value: &str, domain: &str) -> FlareSolverrCookie {
        FlareSolverrCookie {
            name: name.into(),
            value: value.into(),
            domain: domain.into(),
            path: "/".into(),
            secure: false,
        }
    }

    #[test]
    fn flaresolverr_cookie_debug_redacts_secret_value() {
        let value = format!("{:?}", cookie("clearance", "secret-cookie", "example.com"));
        assert!(!value.contains("secret-cookie"));
        assert!(value.contains("<redacted>"));
    }

    #[test]
    fn host_only_cookie_does_not_match_subdomains() {
        assert!(domain_matches("example.com", "example.com"));
        assert!(!domain_matches("evil.example.com", "example.com"));
        assert!(domain_matches("evil.example.com", ".example.com"));
    }

    #[tokio::test]
    async fn flare_solverr_rejects_non_http_target_before_request() {
        let client = match FlareSolverrClient::new(
            "http://127.0.0.1:8191",
            Duration::from_secs(1),
            Client::new(),
        ) {
            Ok(client) => client,
            Err(error) => panic!("test endpoint should parse: {error}"),
        };
        let cancellation = CancellationToken::new();
        cancellation.cancel();
        let target = parse_url("file:///C:/secret.txt");
        assert_eq!(
            client.get_session(&target, &cancellation).await,
            Err(FlareSolverrError::InvalidUrl)
        );
    }

    #[test]
    fn flare_solverr_does_not_emit_cookies_for_other_schemes() {
        let session =
            CloudflareSession::new("fixture", vec![cookie("session", "secret", "example.com")]);
        assert_eq!(
            session.cookie_header(&parse_url("https://example.com/file")),
            "session=secret"
        );
        assert_eq!(
            session.cookie_header(&parse_url("ftp://example.com/file")),
            ""
        );
    }

    #[test]
    fn session_cookie_is_bound_to_the_origin_that_created_it() {
        let target = parse_url("https://example.com:8443/private/file");
        let session =
            CloudflareSession::new("fixture", vec![cookie("session", "secret", ".example.com")])
                .for_origin(&target);

        assert_eq!(
            session.cookie_header(&parse_url("https://example.com:8443/private/other")),
            "session=secret"
        );
        assert_eq!(
            session.cookie_header(&parse_url("http://example.com:8443/private/file")),
            ""
        );
        assert_eq!(
            session.cookie_header(&parse_url("https://example.com/private/file")),
            ""
        );
        assert_eq!(
            session.cookie_header(&parse_url("https://sub.example.com:8443/private/file")),
            ""
        );
        let mut container = CookieContainer::new();
        container.apply_session(&session, false);
        assert_eq!(
            container.cookie_header(&parse_url("https://example.com:8443/private/file")),
            "session=secret"
        );
        assert_eq!(
            container.cookie_header(&parse_url("https://example.com/private/file")),
            ""
        );
    }

    #[test]
    fn flare_solverr_does_not_emit_cookies_for_relative_uri() {
        // Rust `Url` cannot represent a relative reference at all, which is
        // the guarantee the C# test asserts: there is no URL to emit for.
        assert!(Url::parse("/file").is_err());
        let session =
            CloudflareSession::new("fixture", vec![cookie("session", "secret", "example.com")]);
        assert_eq!(
            session.cookie_header(&parse_url("ftp://example.com/file")),
            ""
        );
    }

    #[test]
    fn cookie_session_ignores_invalid_entries() {
        // C# CookieSession_IgnoresNullEntries: a null entry is filtered out;
        // the Rust equivalent filters entries that can never be valid.
        let session = CloudflareSession::new(
            "agent",
            vec![
                cookie("", "value", "example.com"),
                cookie("good", "value", "example.com"),
            ],
        );
        assert_eq!(
            session.cookie_header(&parse_url("https://example.com/file")),
            "good=value"
        );
    }

    #[test]
    fn cookie_session_does_not_treat_missing_domain_as_every_host() {
        let session = CloudflareSession::new("agent", vec![cookie("token", "fixture", "")]);
        assert_eq!(
            session.cookie_header(&parse_url("https://unrelated.example/file")),
            ""
        );
    }

    #[test]
    fn cookie_session_ignores_invalid_header_components() {
        for (name, value) in [
            ("bad\r\nname", "value"),
            ("bad;name", "value"),
            ("token", "value\r\nX-Test: injected"),
            ("token", "value; other=injected"),
        ] {
            let session = CloudflareSession::new("agent", vec![cookie(name, value, "example.com")]);
            assert_eq!(
                session.cookie_header(&parse_url("https://example.com/file")),
                "",
                "{name} / {value}"
            );
        }
    }

    #[test]
    fn cookie_session_preserves_valid_empty_value_with_domain_path_and_secure_rules() {
        let mut valid = cookie("session", "", ".example.com");
        valid.path = "/folder".into();
        valid.secure = true;
        let session = CloudflareSession::new("agent", vec![valid]);
        assert_eq!(
            session.cookie_header(&parse_url("https://sub.example.com/folder/file")),
            "session="
        );
        assert_eq!(
            session.cookie_header(&parse_url("http://sub.example.com/folder/file")),
            ""
        );
        assert_eq!(
            session.cookie_header(&parse_url("https://sub.example.com/folder-sibling/file")),
            ""
        );
    }

    #[test]
    fn cookie_path_does_not_match_sibling_prefix() {
        let mut jar = cookie("session", "value", "example.com");
        jar.path = "/foo".into();
        let session = CloudflareSession::new("agent", vec![jar]);
        assert_eq!(
            session.cookie_header(&parse_url("https://example.com/foo/bar")),
            "session=value"
        );
        assert_eq!(
            session.cookie_header(&parse_url("https://example.com/foobar")),
            ""
        );
    }

    #[test]
    fn browser_cookie_container_respects_secure_domain_and_path() {
        let mut clearance = cookie("clearance", "fixture", "one.example");
        clearance.path = "/private".into();
        clearance.secure = true;
        let session = CloudflareSession::new("fixture", vec![clearance]);
        let cases = [
            ("http://one.example/private/file", false),
            ("https://one.example/public/file", false),
            ("https://two.example/private/file", false),
            ("https://one.example/private/file", true),
        ];
        for (target, expected) in cases {
            let mut container = CookieContainer::new();
            container.apply_session(&session, false);
            let header = container.cookie_header(&parse_url(target));
            assert_eq!(header.contains("clearance=fixture"), expected, "{target}");
            container.apply_session(&session, true);
            assert_eq!(
                container.cookie_header(&parse_url("https://one.example/private/file")),
                "",
                "expired cookies must not be emitted"
            );
        }
    }

    #[test]
    fn tenth_pass_redirect_reevaluates_cookie_domain_and_path() {
        // A redirect target is re-evaluated: cookies scoped to the origin path
        // or host are not carried to the final URL.
        let mut by_path = cookie("clearance", "fixture-cookie", "127.0.0.1");
        by_path.path = "/private".into();
        let session = CloudflareSession::new("fixture-browser", vec![by_path]);
        assert_eq!(
            session.cookie_header(&parse_url("http://127.0.0.1:9/private/source")),
            "clearance=fixture-cookie"
        );
        assert_eq!(
            session.cookie_header(&parse_url("http://127.0.0.1:9/final")),
            ""
        );

        let mut by_host = cookie("clearance", "fixture-cookie", "127.0.0.1");
        by_host.path = "/".into();
        let session = CloudflareSession::new("fixture-browser", vec![by_host]);
        assert_eq!(
            session.cookie_header(&parse_url("http://localhost:9/final")),
            ""
        );
    }
}
