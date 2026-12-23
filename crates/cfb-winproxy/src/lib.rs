use std::{error::Error, fmt};

/// Resolves the current user's Windows system proxy for one absolute URL.
///
/// `Ok(None)` means the system explicitly selected a direct route. Errors must
/// not be treated as direct routes by callers.
pub fn resolve_proxy_for_url(target: &str) -> Result<Option<String>, ProxyResolutionError> {
    #[cfg(windows)]
    {
        windows::resolve_proxy_for_url(target)
    }

    #[cfg(not(windows))]
    {
        let _ = target;
        Err(ProxyResolutionError(
            "Windows system proxy resolution is unavailable on this platform".to_owned(),
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyResolutionError(String);

impl ProxyResolutionError {
    #[cfg(any(windows, test))]
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for ProxyResolutionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Error for ProxyResolutionError {}

#[cfg(any(windows, test))]
fn proxy_for_scheme(
    scheme: &str,
    proxy_result: &str,
) -> Result<Option<String>, ProxyResolutionError> {
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https") {
        return Err(ProxyResolutionError::new(
            "system proxy target must use HTTP or HTTPS",
        ));
    }

    let entries: Vec<_> = proxy_result
        .split(';')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .collect();
    if entries.is_empty() {
        return Err(ProxyResolutionError::new(
            "system proxy resolution returned no route",
        ));
    }

    let scheme_route = entries.iter().find_map(|entry| {
        let (entry_scheme, address) = entry.split_once('=')?;
        entry_scheme
            .trim()
            .eq_ignore_ascii_case(&scheme)
            .then(|| address.trim().to_owned())
    });
    let socks_route = entries.iter().find_map(|entry| {
        let (entry_scheme, address) = entry.split_once('=')?;
        let address = address.trim();
        (entry_scheme.trim().eq_ignore_ascii_case("socks") && !address.is_empty())
            .then(|| format!("SOCKS5 {address}"))
    });
    let selected = scheme_route.or(socks_route).or_else(|| {
        entries
            .iter()
            .find(|entry| !entry.contains('='))
            .map(|entry| (*entry).to_owned())
    });
    let Some(selected) = selected else {
        // WinINET treats a per-protocol list without this scheme as direct.
        if entries.iter().any(|entry| entry.contains('=')) {
            return Ok(None);
        }
        return Err(ProxyResolutionError::new(
            "system proxy result has no route for this URL scheme",
        ));
    };

    let selected = selected.trim();
    if selected.is_empty() || selected.eq_ignore_ascii_case("DIRECT") {
        return Ok(None);
    }
    let (forced_scheme, address) = if let Some((kind, address)) = selected.split_once(' ') {
        let scheme = proxy_kind_scheme(kind).ok_or_else(|| {
            ProxyResolutionError::new("system proxy result contains an unknown proxy type")
        })?;
        (Some(scheme), address.trim())
    } else {
        (None, selected)
    };
    if address.is_empty() || address.chars().any(char::is_whitespace) {
        return Err(ProxyResolutionError::new(
            "system proxy result contains an invalid proxy address",
        ));
    }

    let uri = if address.contains("://") {
        address.to_owned()
    } else {
        format!("{}://{address}", forced_scheme.unwrap_or("http"))
    };
    let Some((proxy_scheme, authority)) = uri.split_once("://") else {
        return Err(ProxyResolutionError::new(
            "system proxy result contains an invalid URL",
        ));
    };
    if !matches!(
        proxy_scheme.to_ascii_lowercase().as_str(),
        "http" | "https" | "socks4" | "socks4a" | "socks5"
    ) || authority.is_empty()
        || authority.contains('@')
        || authority.contains('/')
        || authority.contains('?')
        || authority.contains('#')
    {
        return Err(ProxyResolutionError::new(
            "system proxy result contains an unsupported proxy URL",
        ));
    }
    Ok(Some(uri))
}

#[cfg(any(windows, test))]
fn proxy_kind_scheme(kind: &str) -> Option<&'static str> {
    match kind.to_ascii_uppercase().as_str() {
        "PROXY" | "HTTP" => Some("http"),
        "HTTPS" => Some("https"),
        "SOCKS" | "SOCKS5" => Some("socks5"),
        "SOCKS4" => Some("socks4"),
        "SOCKS4A" => Some("socks4a"),
        _ => None,
    }
}

#[cfg(windows)]
mod windows {
    use std::{ffi::c_void, io, ptr};

    use windows_sys::Win32::{
        Foundation::{GlobalFree, TRUE},
        Networking::WinHttp::{
            ERROR_WINHTTP_AUTODETECTION_FAILED, WINHTTP_ACCESS_TYPE_NO_PROXY,
            WINHTTP_AUTO_DETECT_TYPE_DHCP, WINHTTP_AUTO_DETECT_TYPE_DNS_A,
            WINHTTP_AUTOPROXY_AUTO_DETECT, WINHTTP_AUTOPROXY_CONFIG_URL, WINHTTP_AUTOPROXY_OPTIONS,
            WINHTTP_CURRENT_USER_IE_PROXY_CONFIG, WINHTTP_PROXY_INFO,
            WinHttpGetIEProxyConfigForCurrentUser, WinHttpGetProxyForUrl, WinHttpOpen,
        },
    };

    use crate::{ProxyResolutionError, proxy_for_scheme};

    /// One WinHTTP session per process: it caches the PAC script, so opening
    /// (and closing) a session per resolution would redo WPAD discovery and
    /// re-download the PAC on every connection. The handle lives until exit.
    fn shared_session() -> Result<*mut c_void, ProxyResolutionError> {
        static SESSION: std::sync::Mutex<Option<usize>> = std::sync::Mutex::new(None);
        let mut slot = SESSION
            .lock()
            .map_err(|_| ProxyResolutionError::new("WinHTTP session lock is poisoned"))?;
        if let Some(handle) = *slot {
            return Ok(handle as *mut c_void);
        }
        let user_agent: Vec<u16> = "CloudFolderBrowser/1.0"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: the user agent is NUL-terminated UTF-16 and no proxy is
        // passed; the returned handle is kept for the process lifetime.
        let handle = unsafe {
            WinHttpOpen(
                user_agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            )
        };
        if handle.is_null() {
            return Err(last_error("could not initialize WinHTTP"));
        }
        *slot = Some(handle as usize);
        Ok(handle)
    }

    struct IeProxyConfig(WINHTTP_CURRENT_USER_IE_PROXY_CONFIG);

    impl Drop for IeProxyConfig {
        fn drop(&mut self) {
            // SAFETY: WinHttpGetIEProxyConfigForCurrentUser allocates these strings
            // with the Windows global allocator, which requires GlobalFree.
            unsafe {
                free_global(self.0.lpszAutoConfigUrl);
                free_global(self.0.lpszProxy);
                free_global(self.0.lpszProxyBypass);
            }
        }
    }

    struct ProxyInfo(WINHTTP_PROXY_INFO);

    impl Drop for ProxyInfo {
        fn drop(&mut self) {
            // SAFETY: WinHttpGetProxyForUrl allocates both strings for the caller.
            unsafe {
                free_global(self.0.lpszProxy);
                free_global(self.0.lpszProxyBypass);
            }
        }
    }

    unsafe fn free_global(value: *mut u16) {
        if !value.is_null() {
            // SAFETY: the pointer is an allocation returned by a WinHTTP API.
            unsafe {
                GlobalFree(value.cast());
            }
        }
    }

    unsafe fn read_wide(value: *const u16) -> Option<String> {
        if value.is_null() {
            return None;
        }
        let mut length = 0;
        // SAFETY: WinHTTP returns a valid NUL-terminated UTF-16 allocation.
        unsafe {
            while *value.add(length) != 0 {
                length += 1;
            }
            String::from_utf16(std::slice::from_raw_parts(value, length)).ok()
        }
    }

    pub(super) fn resolve_proxy_for_url(
        target: &str,
    ) -> Result<Option<String>, ProxyResolutionError> {
        let mut config = IeProxyConfig(WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default());
        // SAFETY: the structure is initialized and WinHTTP fills its owned strings.
        if unsafe { WinHttpGetIEProxyConfigForCurrentUser(&mut config.0) } == 0 {
            return Err(last_error("could not read current-user proxy settings"));
        }

        let target_wide: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
        let auto_config_url = unsafe { read_wide(config.0.lpszAutoConfigUrl) };
        let auto_detect = config.0.fAutoDetect != 0;

        if auto_detect || auto_config_url.is_some() {
            // A shared no-proxy session: WinHttpGetProxyForUrl computes the
            // route from the current user's IE/PAC/WPAD settings below and
            // WinHTTP caches the PAC script in the session.
            let handle = shared_session()?;

            let mut options = WINHTTP_AUTOPROXY_OPTIONS::default();
            if auto_detect {
                options.dwFlags |= WINHTTP_AUTOPROXY_AUTO_DETECT;
                options.dwAutoDetectFlags =
                    WINHTTP_AUTO_DETECT_TYPE_DHCP | WINHTTP_AUTO_DETECT_TYPE_DNS_A;
            }
            let auto_config_wide = auto_config_url.map(|url| {
                url.encode_utf16()
                    .chain(std::iter::once(0))
                    .collect::<Vec<_>>()
            });
            if let Some(url) = auto_config_wide.as_ref() {
                options.dwFlags |= WINHTTP_AUTOPROXY_CONFIG_URL;
                options.lpszAutoConfigUrl = url.as_ptr();
            }
            options.fAutoLogonIfChallenged = TRUE;

            let mut proxy_info = ProxyInfo(WINHTTP_PROXY_INFO::default());
            // SAFETY: handles, URL, options, and output structure remain live for
            // the call; WinHTTP owns no references after it returns.
            if unsafe {
                WinHttpGetProxyForUrl(
                    handle,
                    target_wide.as_ptr(),
                    &mut options,
                    &mut proxy_info.0,
                )
            } == 0
            {
                let error = io::Error::last_os_error();
                // Automatic discovery is commonly enabled even on networks with no WPAD.
                // In that case use the user's manual configuration, if any.
                if auto_config_wide.is_some()
                    || error.raw_os_error() != Some(ERROR_WINHTTP_AUTODETECTION_FAILED as i32)
                {
                    return Err(ProxyResolutionError::new(format!(
                        "Windows PAC/WPAD proxy resolution failed: {error}"
                    )));
                }
            } else {
                if proxy_info.0.dwAccessType == WINHTTP_ACCESS_TYPE_NO_PROXY {
                    return Ok(None);
                }
                let Some(proxy) = (unsafe { read_wide(proxy_info.0.lpszProxy) }) else {
                    return Err(ProxyResolutionError::new(
                        "Windows PAC returned no proxy address",
                    ));
                };
                let scheme = target
                    .split_once("://")
                    .map(|(scheme, _)| scheme)
                    .unwrap_or_default();
                return proxy_for_scheme(scheme, &proxy);
            }
        }

        let Some(proxy) = (unsafe { read_wide(config.0.lpszProxy) }) else {
            return Ok(None);
        };
        let scheme = target
            .split_once("://")
            .map(|(scheme, _)| scheme)
            .unwrap_or_default();
        let host = url_host(target);
        let bypass = unsafe { read_wide(config.0.lpszProxyBypass) }.unwrap_or_default();
        if bypass
            .split(';')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .any(|entry| bypass_matches(entry, host))
        {
            return Ok(None);
        }
        proxy_for_scheme(scheme, &proxy)
    }

    fn url_host(target: &str) -> &str {
        let authority = target
            .split_once("://")
            .map(|(_, rest)| rest)
            .unwrap_or_default()
            .split(['/', '?', '#'])
            .next()
            .unwrap_or_default()
            .rsplit('@')
            .next()
            .unwrap_or_default();
        if let Some(ipv6_host) = authority.strip_prefix('[') {
            ipv6_host
                .split_once(']')
                .map(|(host, _)| host)
                .unwrap_or_default()
        } else {
            authority.split(':').next().unwrap_or_default()
        }
    }

    fn bypass_matches(entry: &str, host: &str) -> bool {
        let entry = entry.trim();
        if entry.eq_ignore_ascii_case("<local>") {
            return !host.contains('.');
        }
        wildcard_matches(entry, host)
    }

    fn wildcard_matches(pattern: &str, value: &str) -> bool {
        if let Some((prefix, suffix)) = pattern.split_once('*') {
            value.len() >= prefix.len() + suffix.len()
                && value
                    .get(..prefix.len())
                    .is_some_and(|part| part.eq_ignore_ascii_case(prefix))
                && value
                    .get(value.len().saturating_sub(suffix.len())..)
                    .is_some_and(|part| part.eq_ignore_ascii_case(suffix))
        } else {
            pattern.eq_ignore_ascii_case(value)
        }
    }

    fn last_error(context: &str) -> ProxyResolutionError {
        ProxyResolutionError::new(format!("{context}: {}", io::Error::last_os_error()))
    }

    #[cfg(test)]
    mod tests {
        use super::{bypass_matches, url_host, wildcard_matches};

        #[test]
        fn windows_bypass_patterns_match_hostnames() {
            assert!(bypass_matches("*.internal.example", "api.internal.example"));
            assert!(bypass_matches("<local>", "printer"));
            assert!(!bypass_matches("<local>", "printer.example"));
            assert!(!wildcard_matches(
                "*.internal.example",
                "internal.example.evil"
            ));
        }

        #[test]
        fn url_host_keeps_ipv6_literals_intact() {
            assert_eq!(url_host("http://[::1]:8080/path"), "::1");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::proxy_for_scheme;

    #[test]
    fn https_uses_https_specific_winhttp_proxy() {
        assert_eq!(
            proxy_for_scheme("https", "http=plain.proxy:8080;https=secure.proxy:8443"),
            Ok(Some("http://secure.proxy:8443".to_owned()))
        );
    }

    #[test]
    fn http_uses_http_specific_winhttp_proxy() {
        assert_eq!(
            proxy_for_scheme("http", "http=plain.proxy:8080;https=secure.proxy:8443"),
            Ok(Some("http://plain.proxy:8080".to_owned()))
        );
    }

    #[test]
    fn supported_pac_proxy_types_keep_their_transport_scheme() {
        assert_eq!(
            proxy_for_scheme("https", "HTTPS secure.proxy:8443"),
            Ok(Some("https://secure.proxy:8443".to_owned()))
        );
        assert_eq!(
            proxy_for_scheme("http", "SOCKS5 socks.proxy:1080"),
            Ok(Some("socks5://socks.proxy:1080".to_owned()))
        );
    }

    #[test]
    fn socks_proxy_is_used_when_no_scheme_specific_proxy_exists() {
        assert_eq!(
            proxy_for_scheme("https", "socks=socks.proxy:1080"),
            Ok(Some("socks5://socks.proxy:1080".to_owned()))
        );
    }

    #[test]
    fn explicit_directive_remains_direct() {
        assert_eq!(proxy_for_scheme("https", "DIRECT"), Ok(None));
    }

    #[test]
    fn missing_route_and_invalid_output_are_errors() {
        // A per-protocol list without this scheme means direct, like WinINET.
        assert_eq!(proxy_for_scheme("https", "http=plain.proxy:8080"), Ok(None));
        assert!(proxy_for_scheme("https", " ").is_err());
        assert!(proxy_for_scheme("https", "UNKNOWN proxy.example:8080").is_err());
    }

    #[test]
    fn an_empty_socks_entry_is_not_a_proxy_host() {
        assert_eq!(proxy_for_scheme("https", "socks="), Ok(None));
    }
}
