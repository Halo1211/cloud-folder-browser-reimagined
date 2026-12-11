use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD},
};

use crate::error::{MegaError, Result};

pub fn encode_base64_url(data: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(data)
}

pub fn decode_base64_url(data: &str) -> Result<Vec<u8>> {
    let normalized = data.replace(',', "");
    URL_SAFE_NO_PAD
        .decode(&normalized)
        .or_else(|_| URL_SAFE.decode(&normalized))
        .or_else(|_| STANDARD_NO_PAD.decode(&normalized))
        .or_else(|_| STANDARD.decode(&normalized))
        .map_err(|error| MegaError::new(format!("invalid base64 data: {error}")))
}
