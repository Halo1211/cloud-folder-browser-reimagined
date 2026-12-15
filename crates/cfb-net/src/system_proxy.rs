use reqwest::ClientBuilder;
#[cfg(windows)]
use reqwest::Proxy;

/// A deliberately unresolvable proxy endpoint used when PAC/WPAD lookup fails.
/// `Proxy::custom` treats `None` as direct, so an error must not map to `None`.
#[cfg(any(windows, test))]
pub const SYSTEM_PROXY_FAILURE_URI: &str = "http://proxy-resolution-failed.invalid:9";

/// Adds the current-user Windows proxy/PAC resolver to a reqwest builder.
///
/// On other platforms this is a no-op, preserving reqwest's existing platform
/// behavior. Callers should invoke it only for `ProxyMode::System`.
pub fn apply_system_proxy(builder: ClientBuilder) -> ClientBuilder {
    #[cfg(windows)]
    {
        builder.proxy(Proxy::custom(|target| {
            let target = target.as_str();
            route_or_fail_closed(cfb_winproxy::resolve_proxy_for_url(target))
        }))
    }

    #[cfg(not(windows))]
    {
        builder
    }
}

/// Blocking-client counterpart of [`apply_system_proxy`], for the synchronous
/// MEGA transport.
pub fn apply_system_proxy_blocking(
    builder: reqwest::blocking::ClientBuilder,
) -> reqwest::blocking::ClientBuilder {
    #[cfg(windows)]
    {
        builder.proxy(reqwest::Proxy::custom(|target| {
            let target = target.as_str();
            route_or_fail_closed(cfb_winproxy::resolve_proxy_for_url(target))
        }))
    }

    #[cfg(not(windows))]
    {
        builder
    }
}

#[cfg(any(windows, test))]
fn route_or_fail_closed<E>(result: Result<Option<String>, E>) -> Option<String> {
    match result {
        Ok(route) => route,
        Err(_) => Some(SYSTEM_PROXY_FAILURE_URI.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::{SYSTEM_PROXY_FAILURE_URI, route_or_fail_closed};

    #[test]
    fn system_proxy_resolution_error_is_not_treated_as_direct() {
        assert_eq!(
            route_or_fail_closed::<&str>(Err("PAC resolution failed")),
            Some(SYSTEM_PROXY_FAILURE_URI.to_owned())
        );
    }

    #[test]
    fn explicit_direct_pac_result_remains_direct() {
        assert_eq!(route_or_fail_closed::<&str>(Ok(None)), None);
    }

    #[test]
    fn resolved_pac_proxy_is_preserved() {
        assert_eq!(
            route_or_fail_closed::<&str>(Ok(Some("http://proxy.example:8080".into()))),
            Some("http://proxy.example:8080".to_owned())
        );
    }
}
