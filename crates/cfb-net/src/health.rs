use std::time::{Duration, Instant};

use reqwest::{Method, StatusCode};
use thiserror::Error;
use url::Url;

use crate::{AppHttpClientFactory, ClientOptions, NetworkConfiguration};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderHealthState {
    Online,
    Degraded,
    Unreachable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderHealthTarget {
    pub route_key: String,
    pub display_name: String,
    pub endpoint: Url,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderHealthResult {
    pub target: ProviderHealthTarget,
    pub state: ProviderHealthState,
    pub elapsed: Duration,
    pub status_code: Option<u16>,
    pub route_description: String,
    pub detail: String,
}

#[derive(Debug, Error)]
pub enum ProviderHealthError {
    #[error("health request failed: {0}")]
    Request(String),
}

pub struct ProviderHealthCheckService;

impl ProviderHealthCheckService {
    pub fn classify(status_code: u16) -> ProviderHealthState {
        if matches!(status_code, 404 | 408 | 425 | 429) || status_code >= 500 {
            ProviderHealthState::Degraded
        } else {
            ProviderHealthState::Online
        }
    }

    pub fn create_safe_target(
        route_key: impl Into<String>,
        display_name: impl Into<String>,
        value: &str,
    ) -> Option<ProviderHealthTarget> {
        let mut endpoint = Url::parse(value.trim()).ok()?;
        if !matches!(endpoint.scheme(), "http" | "https")
            || endpoint.host_str().is_none()
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
        {
            return None;
        }
        endpoint.set_query(None);
        endpoint.set_fragment(None);
        Some(ProviderHealthTarget {
            route_key: route_key.into(),
            display_name: display_name.into(),
            endpoint,
        })
    }

    /// Minimal account view needed to build WebDAV health targets. The full
    /// account profile lives in the accounts crate; only these fields affect
    /// endpoint construction.
    pub fn create_targets(
        built_in_definitions: &[ProviderHealthTarget],
        accounts: &[(bool, &str, &str)],
        fog_link_address: Option<&str>,
        flare_solverr_enabled: bool,
        flare_solverr_address: Option<&str>,
    ) -> Vec<ProviderHealthTarget> {
        let mut targets: Vec<ProviderHealthTarget> = built_in_definitions.to_vec();
        for (is_webdav, display_name, server_url) in accounts {
            if !is_webdav {
                continue;
            }
            let Some(endpoint_owner) = Self::create_safe_target("WebDav", "", server_url) else {
                continue;
            };
            let name = if display_name.trim().is_empty() {
                "WebDAV".to_owned()
            } else {
                format!("WebDAV — {}", display_name.trim())
            };
            targets.push(ProviderHealthTarget {
                route_key: "WebDav".to_owned(),
                display_name: name,
                endpoint: endpoint_owner.endpoint,
            });
        }
        if let Some(fog_link) = fog_link_address
            && let Some(target) = Self::create_safe_target("FogLink", "FogLink", fog_link)
        {
            targets.push(target);
        }
        if flare_solverr_enabled
            && let Some(address) = flare_solverr_address
            && let Some(target) = Self::create_safe_target("FlareSolverr", "FlareSolverr", address)
        {
            targets.push(target);
        }
        let mut seen: Vec<String> = Vec::new();
        targets.retain(|target| {
            let key = format!(
                "{}\n{}",
                target.display_name.to_ascii_lowercase(),
                target.endpoint.as_str().to_ascii_lowercase()
            );
            if seen.contains(&key) {
                false
            } else {
                seen.push(key);
                true
            }
        });
        targets
    }

    pub async fn check(
        target: ProviderHealthTarget,
        configuration: &NetworkConfiguration,
    ) -> ProviderHealthResult {
        let started = Instant::now();
        let route = configuration.describe_route();
        let response = async {
            let client = AppHttpClientFactory::create_client(
                configuration,
                &ClientOptions {
                    timeout: Duration::from_secs(15),
                    route_key: Some(target.route_key.clone()),
                    ..ClientOptions::default()
                },
            )
            .map_err(|error| error.to_string())?;
            client
                .request(Method::HEAD, target.endpoint.clone())
                .header(
                    reqwest::header::USER_AGENT,
                    reqwest::header::HeaderValue::from_static("CloudFolderBrowser provider-health"),
                )
                .send()
                .await
                .map_err(|error| error.to_string())
        }
        .await;
        match response {
            Ok(response) => {
                let code = response.status();
                ProviderHealthResult {
                    target,
                    state: Self::classify(code.as_u16()),
                    elapsed: started.elapsed(),
                    status_code: Some(code.as_u16()),
                    route_description: route,
                    detail: describe_status(code),
                }
            }
            Err(error) => ProviderHealthResult {
                target,
                state: ProviderHealthState::Unreachable,
                elapsed: started.elapsed(),
                status_code: None,
                route_description: route,
                detail: sanitize_error(&error),
            },
        }
    }
}

fn describe_status(status: StatusCode) -> String {
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            "Reachable; authentication required".into()
        }
        StatusCode::METHOD_NOT_ALLOWED => "Reachable; HEAD is not supported".into(),
        StatusCode::NOT_FOUND => "Reachable; endpoint returned Not Found".into(),
        StatusCode::TOO_MANY_REQUESTS => "Provider is rate limiting requests".into(),
        code if code.is_server_error() => "Provider returned a server error".into(),
        code if code.is_client_error() => "Reachable; API request parameters required".into(),
        _ => "Endpoint responded normally".into(),
    }
}

fn sanitize_error(error: &str) -> String {
    let first_line = error.lines().next().unwrap_or("HTTP connection failed");
    let safe = first_line
        .split_whitespace()
        .find(|token| token.contains("http://") || token.contains("https://"))
        .map(|_| "HTTP connection failed")
        .unwrap_or(first_line);
    safe.chars().take(180).collect()
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_health_classifies_transport_health() {
        assert_eq!(
            ProviderHealthCheckService::classify(200),
            ProviderHealthState::Online
        );
        assert_eq!(
            ProviderHealthCheckService::classify(401),
            ProviderHealthState::Online
        );
        assert_eq!(
            ProviderHealthCheckService::classify(405),
            ProviderHealthState::Online
        );
        assert_eq!(
            ProviderHealthCheckService::classify(404),
            ProviderHealthState::Degraded
        );
        assert_eq!(
            ProviderHealthCheckService::classify(429),
            ProviderHealthState::Degraded
        );
        assert_eq!(
            ProviderHealthCheckService::classify(502),
            ProviderHealthState::Degraded
        );
        assert_eq!(
            ProviderHealthCheckService::classify(503),
            ProviderHealthState::Degraded
        );
    }

    #[test]
    fn provider_health_targets_add_configured_services_without_leaking_url_credentials() {
        let accounts: &[(bool, &str, &str)] = &[
            (
                true,
                "Team storage",
                "https://cloud.example.test/remote.php/dav/files/team/?token=private",
            ),
            (true, "Unsafe", "https://user:secret@cloud.example.test/"),
            (false, "Other provider", "https://cloud.example.test/"),
        ];
        let targets = ProviderHealthCheckService::create_targets(
            &[],
            accounts,
            Some("https://fog.example.test/?key=private"),
            true,
            Some("http://127.0.0.1:8191/v1"),
        );
        let webdav = targets
            .iter()
            .find(|target| target.display_name == "WebDAV — Team storage");
        assert!(webdav.is_some_and(|target| target.endpoint.query().is_none()));
        assert!(
            !targets
                .iter()
                .any(|target| target.display_name.contains("Unsafe"))
        );
        assert!(
            targets.iter().any(|target| {
                target.route_key == "FogLink" && target.endpoint.query().is_none()
            })
        );
        assert!(
            targets
                .iter()
                .any(|target| target.route_key == "FlareSolverr")
        );
    }
}
