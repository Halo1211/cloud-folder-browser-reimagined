//! Error type shared by the stub commands.
//!
//! Tauri commands must return a `Serialize` error value; the shell renders the
//! message directly, so the error serialises to its display string.

use serde::ser::{Serialize, Serializer};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("invalid input: {0}")]
    Validation(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("mock data is unavailable: {0}")]
    Mock(String),
    #[error("shared state is poisoned")]
    Poisoned,
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}
