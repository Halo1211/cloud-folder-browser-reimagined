//! FogLink server addressing ported from `CloudFolderBrowser/FogLink/FogLink.cs`
//! (`ServerAddress`, `GetEncodedAsync`, `GetDecodedAsync`).
//!
//! Only the offline part is ported: validating/normalizing the server address
//! and building the two request URLs. The HTTP calls themselves belong to the
//! networking crate, which will feed [`parse_decoded_nodes`](super::parse_decoded_nodes).

use url::Url;

use crate::error::ExportError;

const ENCODE_PATH: &str = "MegaPrivater/encode";
const DECODE_PATH: &str = "MegaPrivater/decode";

/// A validated FogLink server address (C# `FogLink.ServerAddress`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FogLinkServer {
    base: Url,
}

impl FogLinkServer {
    /// Validates and normalizes a server address.
    ///
    /// Mirrors the C# setter: the URL must be absolute and use `http` or
    /// `https`, the default port is dropped, the path gains a trailing `/`
    /// and a query/fragment (which would corrupt the concatenated request
    /// paths) is discarded.
    ///
    /// # Errors
    ///
    /// [`ExportError::InvalidAddress`] for anything that is not an absolute
    /// HTTP(S) URL with a host.
    pub fn new(address: &str) -> Result<Self, ExportError> {
        let invalid = || ExportError::InvalidAddress(address.to_owned());
        let mut url = Url::parse(address).map_err(|_| invalid())?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            return Err(invalid());
        }
        if url.port() == Some(default_port(url.scheme())) {
            url.set_port(None).map_err(|_| invalid())?;
        }
        url.set_query(None);
        url.set_fragment(None);
        if !url.path().ends_with('/') {
            let mut path = url.path().to_owned();
            path.push('/');
            url.set_path(&path);
        }
        Ok(Self { base: url })
    }

    /// The normalized base address (always ends with `/`).
    #[must_use]
    pub fn base_url(&self) -> &Url {
        &self.base
    }

    /// The `MegaPrivater/encode?url=...` request URL.
    #[must_use]
    pub fn encode_request_url(&self, url: &str) -> String {
        format!("{}{ENCODE_PATH}?url={}", self.base, url_encode(url))
    }

    /// The `MegaPrivater/decode?encriptedLink=...` request URL.
    #[must_use]
    pub fn decode_request_url(&self, encrypted_link: &str) -> String {
        format!(
            "{}{DECODE_PATH}?encriptedLink={}",
            self.base,
            url_encode(encrypted_link)
        )
    }
}

/// The scheme's default port; callers validate `http`/`https` first.
fn default_port(scheme: &str) -> u16 {
    if scheme == "https" { 443 } else { 80 }
}

/// `System.Net.WebUtility.UrlEncode`: letters, digits and
/// `-_.!*'()` stay literal, a space becomes `+`, everything else is
/// percent-encoded as upper-case UTF-8 hex.
#[must_use]
pub fn url_encode(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";

    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'*'
            | b'\''
            | b'('
            | b')' => encoded.push(char::from(byte)),
            b' ' => encoded.push('+'),
            other => {
                encoded.push('%');
                encoded.push(char::from(HEX[usize::from(other >> 4)]));
                encoded.push(char::from(HEX[usize::from(other & 0x0F)]));
            }
        }
    }
    encoded
}
