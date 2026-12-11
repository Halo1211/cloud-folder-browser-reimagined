use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MegaSessionToken {
    #[serde(rename = "SessionId", alias = "sessionId", default)]
    pub session_id: String,
    #[serde(
        rename = "MasterKey",
        alias = "masterKey",
        default,
        with = "base64_bytes"
    )]
    pub master_key: Vec<u8>,
}

impl std::fmt::Debug for MegaSessionToken {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MegaSessionToken")
            .field("session_id", &"[REDACTED]")
            .field("master_key", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MegaSessionTokenError {
    #[error("stored MEGA session token is invalid JSON")]
    InvalidJson,
    #[error("stored MEGA session token is incomplete")]
    Incomplete,
}

pub struct MegaSessionTokenCodec;

impl MegaSessionTokenCodec {
    pub fn deserialize(json: &str) -> Result<Option<MegaSessionToken>, MegaSessionTokenError> {
        let token: Option<MegaSessionToken> =
            serde_json::from_str(json).map_err(|_| MegaSessionTokenError::InvalidJson)?;
        if token
            .as_ref()
            .is_some_and(|token| token.session_id.trim().is_empty() || token.master_key.len() != 16)
        {
            return Err(MegaSessionTokenError::Incomplete);
        }
        Ok(token)
    }

    pub fn serialize(token: &MegaSessionToken) -> Result<String, MegaSessionTokenError> {
        serde_json::to_string(token).map_err(|_| MegaSessionTokenError::InvalidJson)
    }
}

mod base64_bytes {
    use super::*;
    use serde::{Deserializer, Serializer};

    pub fn serialize<S>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Vec<u8>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let encoded = String::deserialize(deserializer)?;
        STANDARD.decode(encoded).map_err(serde::de::Error::custom)
    }
}
